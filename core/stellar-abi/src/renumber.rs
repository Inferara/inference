//! Moving every function index of a module up, to make room for imports.
//!
//! WebAssembly numbers imported functions before defined ones, so a contract
//! that gains host imports has every function it already had renumbered by their
//! count. This module rewrites what names a function: the calls in the code
//! section, the name section's function-keyed maps, and the two `inference.*`
//! records that list functions by index. The export section is rebuilt by the
//! rewrite itself. Every other byte is copied.
//!
//! It runs only for a contract that imports something. A stale index would
//! still resolve, to the wrong function, so anything that could hold one and is
//! not understood here is refused rather than copied: see [`carries_no_index`]
//! and [`StellarAbiError::CannotRenumber`].

use inference_wasm_codegen::{
    BOUNDS_ELIDED_SECTION_NAME, BOUNDS_ELIDED_SECTION_VERSION, CHECKED_SECTION_NAME,
    CHECKED_SECTION_VERSION,
};
use wasm_encoder::Encode;
use wasmparser::{BinaryReader, FunctionBody, Operator};

use crate::error::StellarAbiError;
use crate::host::HostImports;

/// The name-section subsection holding function names: a map from function
/// index to name.
pub(crate) const FUNCTION_NAMES_SUBSECTION: u8 = 1;
/// The subsection holding local names: a map from function index to a map.
const LOCAL_NAMES_SUBSECTION: u8 = 2;
/// The subsection holding label names, of the same shape.
const LABEL_NAMES_SUBSECTION: u8 = 3;
/// The last subsection the name-section specification assigns. Of those, only
/// the three above are keyed by a function.
const LAST_KNOWN_SUBSECTION: u8 = 11;

/// The element section, whose entries list functions by index.
const ELEMENT_SECTION_ID: u8 = 9;

/// Whether the non-custom section `id` can be copied through a renumbering.
///
/// The type, function, import, export and code sections never reach this
/// question, being rebuilt; a start section is refused before it. An element
/// section lists functions, and code generation emits none, so it is refused
/// rather than taught to move.
pub(crate) fn carries_no_index(id: u8) -> bool {
    id != ELEMENT_SECTION_ID
}

/// The code section's entries with every call's target moved up by `shift`.
///
/// Each body is copied byte for byte but for the operand of its `call`s, so
/// what the module computes is untouched. Only the body's size changes when an
/// index needs one more LEB128 byte.
pub(crate) fn shift_code_entries(
    entries: &[u8],
    count: u32,
    shift: u32,
) -> Result<Vec<u8>, StellarAbiError> {
    let mut reader = Reader::new(entries);
    let mut out = Vec::with_capacity(entries.len());
    for _ in 0..count {
        let size = reader.u32()?;
        let body = shift_body(reader.bytes(size)?, shift)?;
        body.as_slice().encode(&mut out);
    }
    Ok(out)
}

/// One function body, without its size prefix.
fn shift_body(body: &[u8], shift: u32) -> Result<Vec<u8>, StellarAbiError> {
    let malformed = |err: wasmparser::BinaryReaderError| StellarAbiError::MalformedModule {
        reason: err.to_string(),
    };
    let mut operators = FunctionBody::new(BinaryReader::new(body, 0))
        .get_operators_reader()
        .map_err(malformed)?;
    let mut out = Vec::with_capacity(body.len());
    let mut copied = 0;
    while !operators.eof() {
        let start = operators.original_position();
        let operator = operators.read().map_err(malformed)?;
        match operator {
            Operator::Call { function_index } => {
                out.extend_from_slice(&body[copied..start]);
                wasm_encoder::Instruction::Call(moved(function_index, shift)?).encode(&mut out);
                copied = operators.original_position();
            }
            // The other instructions that name a function. None is WebAssembly
            // 1.0, so validation has refused them; one that got here would keep
            // a stale index if it were copied.
            Operator::ReturnCall { .. } | Operator::RefFunc { .. } => {
                return Err(StellarAbiError::CannotRenumber {
                    part: format!("the instruction {operator:?}"),
                });
            }
            _ => {}
        }
    }
    out.extend_from_slice(&body[copied..]);
    Ok(out)
}

/// The body of the custom section `name`, moved up by `shift`.
///
/// The two sections code generation writes that list functions are understood;
/// any other section is refused, because whether it holds an index is something
/// only its producer knows.
pub(crate) fn shift_custom_section(
    name: &str,
    data: &[u8],
    function_count: u32,
    shift: u32,
) -> Result<Vec<u8>, StellarAbiError> {
    let exact_version = match name {
        CHECKED_SECTION_NAME => CHECKED_SECTION_VERSION,
        BOUNDS_ELIDED_SECTION_NAME => BOUNDS_ELIDED_SECTION_VERSION,
        _ => {
            return Err(StellarAbiError::CannotRenumber {
                part: format!("the custom section `{name}`"),
            });
        }
    };
    let mut reader = Reader::new(data);
    let version = reader.u32()?;
    if version != exact_version {
        // The second form of both sections is a version alone: it says that the
        // functions can no longer be named, so there is no index to move.
        if reader.is_at_end() {
            return Ok(data.to_vec());
        }
        return Err(StellarAbiError::CannotRenumber {
            part: format!("version {version} of the `{name}` section"),
        });
    }
    let mut out = Vec::with_capacity(data.len());
    version.encode(&mut out);
    let count = reader.u32()?;
    count.encode(&mut out);
    for _ in 0..count {
        let index = reader.u32()?;
        if index >= function_count {
            return Err(StellarAbiError::MalformedModule {
                reason: format!(
                    "the `{name}` section names function {index}, and the module has only \
                     {function_count}"
                ),
            });
        }
        moved(index, shift)?.encode(&mut out);
    }
    reader.expect_end(name)?;
    Ok(out)
}

/// The name section's body, name string included, with every function-keyed
/// entry moved up by the number of `imports` and each import given its
/// documented name.
pub(crate) fn shift_name_section(
    body: &[u8],
    imports: &HostImports,
) -> Result<Vec<u8>, StellarAbiError> {
    let shift = imports.count();
    let mut reader = Reader::new(body);
    let name_len = reader.u32()?;
    reader.bytes(name_len)?;
    let mut out = body[..reader.offset].to_vec();

    // The imports hold the lowest indices, so their names open the map.
    let mut import_names = Vec::new();
    for (index, function) in (0u32..).zip(imports.iter()) {
        index.encode(&mut import_names);
        function.documented_name().encode(&mut import_names);
    }

    let mut named_imports = false;
    while !reader.is_at_end() {
        let id = reader.byte()?;
        let size = reader.u32()?;
        let payload = reader.bytes(size)?;
        if id >= FUNCTION_NAMES_SUBSECTION && !named_imports {
            named_imports = true;
            if id != FUNCTION_NAMES_SUBSECTION {
                put_subsection(&mut out, FUNCTION_NAMES_SUBSECTION, shift, &import_names);
            }
        }
        let mut entries = Reader::new(payload);
        match id {
            FUNCTION_NAMES_SUBSECTION => {
                let count = entries.u32()?;
                let mut moved_entries = import_names.clone();
                for _ in 0..count {
                    moved(entries.u32()?, shift)?.encode(&mut moved_entries);
                    entries.copy_name(&mut moved_entries)?;
                }
                entries.expect_end("name")?;
                put_subsection(&mut out, id, moved(count, shift)?, &moved_entries);
            }
            LOCAL_NAMES_SUBSECTION | LABEL_NAMES_SUBSECTION => {
                let count = entries.u32()?;
                let mut moved_entries = Vec::with_capacity(payload.len());
                for _ in 0..count {
                    moved(entries.u32()?, shift)?.encode(&mut moved_entries);
                    let inner = entries.u32()?;
                    inner.encode(&mut moved_entries);
                    for _ in 0..inner {
                        entries.u32()?.encode(&mut moved_entries);
                        entries.copy_name(&mut moved_entries)?;
                    }
                }
                entries.expect_end("name")?;
                put_subsection(&mut out, id, count, &moved_entries);
            }
            0..=LAST_KNOWN_SUBSECTION => {
                out.push(id);
                payload.encode(&mut out);
            }
            _ => {
                return Err(StellarAbiError::CannotRenumber {
                    part: format!("subsection {id} of the `name` section"),
                });
            }
        }
    }
    if !named_imports {
        put_subsection(&mut out, FUNCTION_NAMES_SUBSECTION, shift, &import_names);
    }
    Ok(out)
}

/// Appends a name subsection holding `count` entries, already encoded.
fn put_subsection(out: &mut Vec<u8>, id: u8, count: u32, entries: &[u8]) {
    let mut payload = Vec::with_capacity(entries.len() + 1);
    count.encode(&mut payload);
    payload.extend_from_slice(entries);
    out.push(id);
    payload.as_slice().encode(out);
}

/// `index` moved up by `shift`.
fn moved(index: u32, shift: u32) -> Result<u32, StellarAbiError> {
    index
        .checked_add(shift)
        .ok_or_else(|| StellarAbiError::MalformedModule {
            reason: "the module has more functions than an index can name".to_string(),
        })
}

/// Reads one unsigned LEB128 `u32` at `offset`, advancing it.
pub(crate) fn read_u32_leb(bytes: &[u8], offset: &mut usize) -> Result<u32, StellarAbiError> {
    let mut result = 0u32;
    let mut shift = 0u32;
    loop {
        let byte = *bytes
            .get(*offset)
            .ok_or_else(|| StellarAbiError::MalformedModule {
                reason: "a section ended in the middle of a LEB128 value".to_string(),
            })?;
        *offset += 1;
        result |= u32::from(byte & 0x7f)
            .checked_shl(shift)
            .ok_or_else(|| StellarAbiError::MalformedModule {
                reason: "a LEB128 value does not fit in 32 bits".to_string(),
            })?;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
    }
}

/// A cursor over a section body.
struct Reader<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn is_at_end(&self) -> bool {
        self.offset == self.bytes.len()
    }

    fn byte(&mut self) -> Result<u8, StellarAbiError> {
        Ok(self.bytes(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, StellarAbiError> {
        read_u32_leb(self.bytes, &mut self.offset)
    }

    fn bytes(&mut self, len: u32) -> Result<&'a [u8], StellarAbiError> {
        let bytes = self
            .bytes
            .get(self.offset..)
            .and_then(|rest| rest.get(..len as usize))
            .ok_or_else(|| StellarAbiError::MalformedModule {
                reason: "a section ended before an entry it declares".to_string(),
            })?;
        self.offset += bytes.len();
        Ok(bytes)
    }

    /// Copies one length-prefixed name to `out`.
    fn copy_name(&mut self, out: &mut Vec<u8>) -> Result<(), StellarAbiError> {
        let len = self.u32()?;
        self.bytes(len)?.encode(out);
        Ok(())
    }

    fn expect_end(&self, section: &str) -> Result<(), StellarAbiError> {
        if self.is_at_end() {
            return Ok(());
        }
        Err(StellarAbiError::MalformedModule {
            reason: format!("the `{section}` section holds bytes past its last entry"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::HostFunction;

    fn two_imports() -> HostImports {
        HostImports::new([HostFunction::U128ToLo64, HostFunction::U128ToHi64])
    }

    /// An index crossing 127 takes a second LEB128 byte, so the body grows and
    /// its size prefix has to follow. Everything around the operand is copied,
    /// a `0x10` that is an immediate and not a `call` included.
    #[test]
    fn a_call_target_moves_and_the_bytes_around_it_do_not() {
        // No locals; i32.const 16; drop; call 126; call 3; end.
        let entry = [9, 0x00, 0x41, 0x10, 0x1a, 0x10, 0x7e, 0x10, 0x03, 0x0b];
        assert_eq!(
            shift_code_entries(&entry, 1, 2).expect("shifts"),
            [10, 0x00, 0x41, 0x10, 0x1a, 0x10, 0x80, 0x01, 0x10, 0x05, 0x0b]
        );
    }

    #[test]
    fn the_two_function_lists_move() {
        for name in [CHECKED_SECTION_NAME, BOUNDS_ELIDED_SECTION_NAME] {
            assert_eq!(
                shift_custom_section(name, &[1, 3, 0, 5, 126], 127, 2).expect("shifts"),
                [1, 3, 2, 7, 0x80, 0x01]
            );
        }
    }

    /// The form that says the functions can no longer be named lists none, so
    /// it stays as true after the move as it was before.
    #[test]
    fn a_function_list_that_names_none_is_copied() {
        assert_eq!(
            shift_custom_section(CHECKED_SECTION_NAME, &[2], 4, 2),
            Ok(vec![2])
        );
    }

    #[test]
    fn a_function_list_that_cannot_be_read_is_refused() {
        assert!(matches!(
            shift_custom_section(CHECKED_SECTION_NAME, &[7, 1, 0], 4, 2),
            Err(StellarAbiError::CannotRenumber { .. })
        ));
        for (payload, why) in [
            (&[1u8, 1, 4][..], "an index past the last function"),
            (&[1, 2, 0], "fewer indices than declared"),
            (&[1, 1, 0, 0], "bytes past the last index"),
        ] {
            assert!(
                matches!(
                    shift_custom_section(CHECKED_SECTION_NAME, payload, 4, 2),
                    Err(StellarAbiError::MalformedModule { .. })
                ),
                "{why}"
            );
        }
    }

    #[test]
    fn a_custom_section_this_crate_does_not_know_is_refused() {
        assert_eq!(
            shift_custom_section("inference.spec_funcs", &[], 4, 2),
            Err(StellarAbiError::CannotRenumber {
                part: "the custom section `inference.spec_funcs`".to_string()
            })
        );
    }

    /// `"name"`, then the subsections given as `(id, payload)`.
    fn name_section(subsections: &[(u8, &[u8])]) -> Vec<u8> {
        let mut out = b"\x04name".to_vec();
        for (id, payload) in subsections {
            out.push(*id);
            payload.encode(&mut out);
        }
        out
    }

    const IMPORT_NAMES: &[u8] = b"\x00\x10obj_to_u128_lo64\x01\x10obj_to_u128_hi64";

    /// A payload of `count` entries, the imports' names first.
    fn with_imports(count: u8, rest: &[u8]) -> Vec<u8> {
        [&[count], IMPORT_NAMES, rest].concat()
    }

    /// Function, local and label names are keyed by function and move; a local's
    /// own index inside its function does not, and neither does a global's.
    #[test]
    fn function_keyed_names_move_and_others_do_not() {
        let input = name_section(&[
            (0, b"\x01m"),
            (1, b"\x02\x00\x01f\x01\x01g"),
            (2, b"\x01\x01\x02\x00\x01a\x01\x01b"),
            (3, b"\x01\x00\x01\x00\x01l"),
            (7, b"\x01\x00\x02sp"),
        ]);
        assert_eq!(
            shift_name_section(&input, &two_imports()).expect("shifts"),
            name_section(&[
                (0, b"\x01m"),
                (1, &with_imports(4, b"\x02\x01f\x03\x01g")),
                (2, b"\x01\x03\x02\x00\x01a\x01\x01b"),
                (3, b"\x01\x02\x01\x00\x01l"),
                (7, b"\x01\x00\x02sp"),
            ])
        );
    }

    /// Subsections ascend by id, so a function map the input lacks goes between
    /// the module name and whatever follows it, or at the end.
    #[test]
    fn a_missing_function_map_is_created_in_its_place() {
        assert_eq!(
            shift_name_section(
                &name_section(&[(0, b"\x01m"), (2, b"\x01\x00\x01\x00\x01a")]),
                &two_imports()
            )
            .expect("shifts"),
            name_section(&[
                (0, b"\x01m"),
                (1, &with_imports(2, b"")),
                (2, b"\x01\x02\x01\x00\x01a"),
            ])
        );
        assert_eq!(
            shift_name_section(&name_section(&[(0, b"\x01m")]), &two_imports()).expect("shifts"),
            name_section(&[(0, b"\x01m"), (1, &with_imports(2, b""))])
        );
    }

    #[test]
    fn a_name_section_that_cannot_be_read_is_refused() {
        assert!(matches!(
            shift_name_section(&name_section(&[(12, b"\x00")]), &two_imports()),
            Err(StellarAbiError::CannotRenumber { .. })
        ));
        for payload in [&b"\x02\x00\x01f"[..], b"\x01\x00\x09f", b"\x01\x00\x01fX"] {
            assert!(matches!(
                shift_name_section(&name_section(&[(1, payload)]), &two_imports()),
                Err(StellarAbiError::MalformedModule { .. })
            ));
        }
    }
}
