//! Wire codec for the `inference.hspecs` custom WASM section.
//!
//! [`encode`] serializes an [`HSpecMap`] to the section *payload* (the
//! enclosing custom-section framing is added by the emitter, mirroring how
//! `inference.spec_funcs` is wrapped downstream); [`decode`] parses that
//! payload back, fully bounds-checked so a corrupt or adversarial `.wasm`
//! surfaces a clean [`DecodeError`] rather than a panic, an unbounded
//! allocation, or a stack overflow.
//!
//! The encoding is **canonical**: [`encode`] produces the same bytes for equal
//! maps regardless of insertion order (the symbol table and spec names are
//! sorted), and [`decode`] rejects any non-canonical ordering, so the two are
//! mutual inverses on well-formed input.
//!
//! ## Payload format (LEB128 throughout; `varu32` = unsigned LEB128)
//!
//! ```text
//! version      varu32 = 2
//! sym_count    varu32
//!   repeated sym_count times, STRICTLY ASCENDING and unique:
//!     name_len   varu32
//!     name_bytes utf-8              -- a function symbol; not NUL-terminated
//! spec_count   varu32
//!   repeated spec_count times, spec names STRICTLY ASCENDING and unique:
//!     name_len    varu32
//!     name_bytes  utf-8             -- folded spec name
//!     entry_count varu32
//!     repeated entry_count times, in source order:
//!       symbol_idx varu32           -- into the symbol table: the entry's fn symbol
//!       kind       u8               -- 0x00 Forall | 0x01 Exists | 0x02 Unique
//!       reach_meta                  -- present iff kind != 0x00:
//!         entry_arity varu32
//!         locs_count  varu32        -- at most MAX_VISIBLE_LOCS
//!         loc         varu32 * locs_count
//!                                   -- STRICTLY ASCENDING and unique, each
//!                                   -- at most MAX_VISIBLE_LOCS
//!       hassert                     -- preorder, tag-prefixed (see below)
//! ```
//!
//! Both `App`/`AppOk` inside a tree and each entry's own function symbol are
//! stored as a `varu32` index into the single shared symbol table. The kind
//! byte follows [`crate::ir::SpecKind`]'s declaration order; a `Forall` entry
//! carries no reachability metadata, so the universal common case costs one
//! byte.
//!
//! ### Tree tags
//!
//! ```text
//! hassert := tag:u8, then:
//!   0x00 True
//!   0x01 False
//!   0x02 Not      hassert
//!   0x03 And      hassert hassert
//!   0x04 Imp      hassert hassert
//!   0x05 Or       hassert hassert
//!   0x06 Ex       hassert
//!   0x07 TermEq   term term
//!   0x08 HasType  term numtype
//!   0x09 Defined  term
//!   0x0A AppOk    symbol_idx:varu32  arg_count:varu32  term * arg_count
//!   0x0B All      hassert
//!   0x0C WideDef  wideop:u8  operand operand  term term
//!                                   -- the out pair: lo, then hi
//!   0x0D WideDiv  widediv:u8  operand operand  term term  [term term]
//!                                   -- n, d, then the first witness pair (q,
//!                                   -- or m for RemS); the second pair (r) is
//!                                   -- present iff the form is RemU or RemS
//!
//! term := tag:u8, then:
//!   0x00 Const    hconst
//!   0x01 LVar     varu32
//!   0x02 Local    varu32
//!   0x03 App      symbol_idx:varu32  arg_count:varu32  term * arg_count
//!   0x04 Binop    numtype:u8  binop:u8  term term
//!   0x05 Relop    numtype:u8  relop:u8  term term
//!   0x06 Cvt      hcvt:u8  term
//!   0x07 WideRel  widerel:u8  operand operand
//!
//! hconst := tag:u8, then:
//!   0x00 I32      value: signed LEB128 (must fit i32)
//!   0x01 I64      value: signed LEB128
//!
//! operand := tag:u8, then:          -- a 128-bit operand (`HWideOperand`)
//!   0x00 Pair     term term         -- lo, then hi
//!   0x01 Const    lo:varu64 hi:varu64
//!                                   -- the two's-complement bits, low word first
//!   0x02 Ext      sign:u8  term     -- an i64 term extended
//!   0x03 Ext32    sign:u8  term     -- an i32 term extended
//!
//! numtype:u8   0x00 I32, 0x01 I64
//! binop:u8     0x00 Add  0x01 Sub  0x02 Mul  0x03 DivS 0x04 DivU 0x05 RemS 0x06 RemU
//!              0x07 And  0x08 Or   0x09 Xor  0x0A Shl  0x0B ShrS 0x0C ShrU
//! relop:u8     0x00 Eq   0x01 Ne   0x02 LtS  0x03 LtU  0x04 GtS  0x05 GtU
//!              0x06 LeS  0x07 LeU  0x08 GeS  0x09 GeU
//! hcvt:u8      0x00 WrapI64  0x01 ExtendS  0x02 ExtendU
//! sign:u8      0x00 unsigned (zero-extend)  0x01 signed (sign-extend)
//! wideop:u8    0x00 Add  0x01 Sub  0x02 Mul  0x03 And  0x04 Or   0x05 Xor
//! widerel:u8   0x00 Eq   0x01 Ne   0x02 LtU  0x03 LeU  0x04 GtU  0x05 GeU
//!              0x06 LtS  0x07 LeS  0x08 GtS  0x09 GeS
//! widediv:u8   0x00 DivU 0x01 RemU 0x02 DivS 0x03 RemS
//! ```
//!
//! `varu64` is unsigned LEB128 of at most 64 bits. A wide operand's terms sit
//! one level below the node that holds it, as an operator's operands do; the
//! terms of the two wide assertion nodes are budgeted from a fresh counter, as
//! `TermEq`'s are.
//!
//! The tag values are stable and part of the format: they follow each enum's
//! declaration order in [`crate::ir`]. A new constructor therefore appends both
//! a variant and a tag; it never takes a value in the middle, however closely it
//! is related to the variant it reads like.
//!
//! Adding a tag is *additive* and does not move [`HSPECS_SECTION_VERSION`]: a
//! decoder that predates the tag rejects the payload loudly with
//! [`DecodeError::UnknownHassertTag`] (an assertion tag) or
//! [`DecodeError::UnknownTermTag`] (a term tag), the section is proof-mode intermediate
//! data, and recompilation rather than migration is the compatibility story. A
//! version bump is for a change that reshapes entries the old decoder would
//! otherwise misread. The 128-bit nodes (#559) were added this way: assertion
//! tags `0x0C`/`0x0D` and term tag `0x07`, at version 2.

use crate::ir::{
    HAssert, HBinop, HConst, HCvt, HFnRef, HNumType, HRelop, HSpecEntry, HSpecMap, HTerm,
    HWideBits, HWideDef, HWideDiv, HWideOp, HWideOperand, HWidePair, HWideRel, ReachMeta,
    SpecKind,
};

/// Name of the custom WASM section carrying the per-program obligation map.
///
/// Sibling of `inference.spec_funcs` in the vendor-prefixed `inference.*`
/// namespace.
pub const HSPECS_SECTION_NAME: &str = "inference.hspecs";

/// Wire-format version emitted at the head of the payload. [`decode`] rejects
/// any other value — including the superseded version 1, whose entries carried
/// no quantifier kind — so a format revision breaks compatibility loudly
/// instead of silently misparsing. The section is proof-mode intermediate
/// data; recompilation, not migration, is the compatibility story.
pub const HSPECS_SECTION_VERSION: u32 = 2;

/// Upper bound, in bytes, on a single name in the payload — a spec-name key or,
/// chiefly, a function symbol.
///
/// This is a sanity bound, not an allocation bound: the decoder already caps
/// each name at the remaining payload length, so a hand-crafted over-advertised
/// length is rejected before allocation regardless. The value is deliberately
/// **larger** than `inference.spec_funcs`' 255-byte *spec-name* cap because an
/// `inference.hspecs` function symbol is a different, longer kind of string — a
/// folded spec name (itself up to 255 bytes) joined with struct/function
/// identifiers (`{spec}.{fn}`, `{spec}.{Struct}.{method}`). A symbol built from
/// a max-length spec name necessarily exceeds 255, so a 255-byte cap would
/// reject obligations for specs that `inference.spec_funcs` accepts. The cap
/// therefore only rejects absurdly long identifiers, well past anything a real
/// program produces, while still bounding the value for the fail-closed
/// producers that mirror it.
pub const MAX_NAME_LEN: usize = 1024;

/// Maximum nesting depth of a decoded assertion or term tree.
///
/// A recursive decode of an adversarially deep tree would overflow the stack —
/// an `abort()` that bypasses every `?`. Capping the recursion turns that into
/// a recoverable [`DecodeError::TreeTooDeep`]. The bound also guards
/// [`encode`] and the derived `Drop`: no value that round-trips through this
/// codec is deeper than the cap. Assertions and terms are budgeted apart, so the
/// deepest accepted value is an assertion spine at the cap over a term spine at
/// the cap; validating, encoding and decoding it fits a small (2 MiB) thread
/// stack even unoptimized, which
/// `a_tree_at_the_depth_cap_fits_a_two_mebibyte_stack` holds. The value matches
/// `wasm-to-v`'s `MAX_EXPRESSION_DEPTH`.
pub const MAX_TREE_DEPTH: usize = 256;

/// Sanity cap on a reachability entry's `visible_locs`: both the number of
/// listed slots and every slot index must be at most this value.
///
/// A visible slot indexes a WASM local of one function frame, and no function
/// codegen emits approaches 65 536 locals — the cap only rejects payloads no
/// producer writes, keeping an adversarial section from advertising an absurd
/// projection list while leaving every real obligation untouched.
pub const MAX_VISIBLE_LOCS: u32 = 65_536;

/// Encodes an [`HSpecMap`] into the canonical `inference.hspecs` payload bytes.
///
/// The output is deterministic: the symbol table and the spec list are sorted,
/// so two maps that are equal (regardless of how they were built) encode to
/// identical bytes.
///
/// # Contract
///
/// The map **must** satisfy [`validate`] — every name non-empty and within
/// [`MAX_NAME_LEN`], every tree within [`MAX_TREE_DEPTH`]. That is exactly the
/// input contract [`decode`] enforces, so an unvalidated map could otherwise
/// serialize into a payload the codec's own hardened decoder rejects (a corrupt
/// artifact), or overflow the stack while encoding a pathologically deep tree.
/// Callers pass either data that came from [`decode`] (which is guaranteed to
/// pass, see the crate tests) or data they have run through [`validate`]
/// themselves and turned into their own diagnostic. Code generation, the one
/// producer of fresh maps, gates on [`validate`] before reaching here.
///
/// # Panics
///
/// Panics if the map violates [`validate`] — a documented contract breach that
/// is strictly safer than emitting a decode-rejected artifact or overflowing
/// the stack. Also panics if a map holds more than `u32::MAX` symbols, specs,
/// entries, or call arguments, all unreachable for any real WASM module.
#[must_use = "the encoded payload is the return value"]
pub fn encode(map: &HSpecMap) -> Vec<u8> {
    if let Err(err) = validate(map) {
        panic!("inference.hspecs: refusing to encode a map its own decoder would reject: {err}");
    }

    // The symbol table is the sorted, de-duplicated union of every function
    // symbol referenced anywhere: each entry's own symbol plus every
    // `App`/`AppOk` symbol inside every tree.
    let mut symbols: Vec<&str> = Vec::new();
    for entries in map.values() {
        for entry in entries {
            symbols.push(entry.fn_symbol.0.as_str());
            collect_assert_symbols(&entry.hassert, &mut symbols);
        }
    }
    symbols.sort_unstable();
    symbols.dedup();

    let mut out = Vec::new();
    write_u32(&mut out, HSPECS_SECTION_VERSION);
    write_u32(&mut out, count(symbols.len()));
    for name in &symbols {
        write_str(&mut out, name);
    }

    let mut specs: Vec<(&str, &Vec<HSpecEntry>)> = map
        .iter()
        .map(|(name, entries)| (name.as_str(), entries))
        .collect();
    specs.sort_unstable_by(|a, b| a.0.cmp(b.0));

    write_u32(&mut out, count(specs.len()));
    for (name, entries) in specs {
        write_str(&mut out, name);
        write_u32(&mut out, count(entries.len()));
        for entry in entries {
            write_u32(&mut out, sym_index(&symbols, &entry.fn_symbol.0));
            encode_kind(&entry.kind, &mut out);
            encode_assert(&entry.hassert, &symbols, &mut out);
        }
    }

    out
}

/// Verifies that `map` satisfies [`decode`]'s input contract, so [`encode`] can
/// serialize it into a payload the decoder accepts.
///
/// Enforces, over the whole map, exactly the limits [`decode`] checks:
///
/// - every spec name and every function symbol (an obligation's own symbol and
///   every `App`/`AppOk` symbol inside its tree) is non-empty and at most
///   [`MAX_NAME_LEN`] bytes;
/// - every obligation's assertion/term tree nests at most [`MAX_TREE_DEPTH`]
///   deep, measured exactly as the decoder counts it;
/// - every reachability entry's `visible_locs` are strictly ascending (which
///   also rejects duplicates), with the count and every value at most
///   [`MAX_VISIBLE_LOCS`].
///
/// Specs are visited in sorted-name order, so the first reported violation is
/// deterministic. The tree walk is depth-limited — it stops descending past the
/// cap — so validating an adversarially deep map cannot itself overflow the
/// stack.
///
/// # Errors
///
/// Returns the first [`PayloadError`] found, or `Ok(())` when the map is
/// encodable.
pub fn validate(map: &HSpecMap) -> Result<(), PayloadError> {
    let mut spec_names: Vec<&String> = map.keys().collect();
    spec_names.sort_unstable();
    for spec in spec_names {
        if !name_len_ok(spec) {
            return Err(PayloadError::SpecName {
                name: spec.clone(),
                len: spec.len(),
            });
        }
        for entry in &map[spec] {
            let symbol = &entry.fn_symbol.0;
            if !name_len_ok(symbol) {
                return Err(PayloadError::FunctionSymbol {
                    spec: spec.clone(),
                    symbol: symbol.clone(),
                    len: symbol.len(),
                });
            }
            validate_kind(spec, symbol, &entry.kind)?;
            validate_assert(spec, symbol, &entry.hassert, 1)?;
        }
    }
    Ok(())
}

/// Whether `name`'s byte length is in the `1..=MAX_NAME_LEN` range the decoder
/// requires (`read_name` rejects both empty and over-cap names).
fn name_len_ok(name: &str) -> bool {
    (1..=MAX_NAME_LEN).contains(&name.len())
}

/// Validates one entry's quantifier kind: for the reachability kinds, the
/// `visible_locs` rules `decode_reach_meta` enforces — strictly ascending
/// (which also rejects duplicates), count and every value within
/// [`MAX_VISIBLE_LOCS`]. A `Forall` kind carries nothing to check.
fn validate_kind(spec: &str, function: &str, kind: &SpecKind) -> Result<(), PayloadError> {
    let (SpecKind::Exists(meta) | SpecKind::Unique(meta)) = kind else {
        return Ok(());
    };
    if meta.visible_locs.len() > MAX_VISIBLE_LOCS as usize {
        return Err(PayloadError::TooManyVisibleLocs {
            spec: spec.to_string(),
            function: function.to_string(),
            count: meta.visible_locs.len(),
        });
    }
    let mut prev: Option<u32> = None;
    for &loc in &meta.visible_locs {
        if loc > MAX_VISIBLE_LOCS {
            return Err(PayloadError::VisibleLocOutOfRange {
                spec: spec.to_string(),
                function: function.to_string(),
                loc,
            });
        }
        if prev.is_some_and(|prev| loc <= prev) {
            return Err(PayloadError::VisibleLocsNotAscending {
                spec: spec.to_string(),
                function: function.to_string(),
            });
        }
        prev = Some(loc);
    }
    Ok(())
}

/// Validates one obligation's assertion tree in a single depth-limited pass:
/// the depth cap (mirroring `decode_assert`) plus the name contract on every
/// `App`/`AppOk` symbol reached. `spec`/`function` identify the obligation for a
/// [`PayloadError::TreeTooDeep`]. The early return past the cap bounds the
/// recursion, so it cannot overflow on a deep input.
fn validate_assert(
    spec: &str,
    function: &str,
    a: &HAssert,
    depth: usize,
) -> Result<(), PayloadError> {
    if depth > MAX_TREE_DEPTH {
        return Err(PayloadError::TreeTooDeep {
            spec: spec.to_string(),
            function: function.to_string(),
        });
    }
    match a {
        HAssert::True | HAssert::False => Ok(()),
        HAssert::Not(x) | HAssert::Ex(x) | HAssert::All(x) => {
            validate_assert(spec, function, x, depth + 1)
        }
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            validate_assert(spec, function, l, depth + 1)?;
            validate_assert(spec, function, r, depth + 1)
        }
        leaf => validate_assert_leaf(spec, function, leaf),
    }
}

/// Validates an assertion that has no assertion beneath it: the ones over
/// terms. Apart from [`validate_assert`] so that the iterators these arms hold
/// stay out of the frame the assertion recursion repeats at every level.
#[inline(never)]
fn validate_assert_leaf(spec: &str, function: &str, a: &HAssert) -> Result<(), PayloadError> {
    match a {
        HAssert::TermEq(l, r) => {
            validate_term(spec, function, l, 1)?;
            validate_term(spec, function, r, 1)
        }
        HAssert::HasType(t, _) | HAssert::Defined(t) => validate_term(spec, function, t, 1),
        HAssert::AppOk(f, args) => {
            check_symbol(spec, &f.0)?;
            for arg in args {
                validate_term(spec, function, arg, 1)?;
            }
            Ok(())
        }
        HAssert::WideDef(def) => {
            for t in def.terms() {
                validate_term(spec, function, t, 1)?;
            }
            Ok(())
        }
        HAssert::WideDiv(form) => {
            for t in form.terms() {
                validate_term(spec, function, t, 1)?;
            }
            Ok(())
        }
        HAssert::True
        | HAssert::False
        | HAssert::Not(_)
        | HAssert::Ex(_)
        | HAssert::All(_)
        | HAssert::And(..)
        | HAssert::Imp(..)
        | HAssert::Or(..) => Ok(()),
    }
}

/// Validates a term tree entered at `depth` 1 from its assertion position: the
/// depth cap (mirroring `decode_term`, which budgets terms from a fresh
/// counter) plus the name contract on every `App` symbol. Bounded like
/// [`validate_assert`].
fn validate_term(spec: &str, function: &str, t: &HTerm, depth: usize) -> Result<(), PayloadError> {
    if depth > MAX_TREE_DEPTH {
        return Err(PayloadError::TreeTooDeep {
            spec: spec.to_string(),
            function: function.to_string(),
        });
    }
    match t {
        HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => Ok(()),
        HTerm::App(f, args) => {
            check_symbol(spec, &f.0)?;
            for arg in args {
                validate_term(spec, function, arg, depth + 1)?;
            }
            Ok(())
        }
        HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => {
            validate_term(spec, function, l, depth + 1)?;
            validate_term(spec, function, r, depth + 1)
        }
        HTerm::Cvt(_, operand) => validate_term(spec, function, operand, depth + 1),
        HTerm::WideRel(_, a, b) => validate_wide_rel(spec, function, a, b, depth),
    }
}

/// Validates the operands of a 128-bit comparison at `depth`. Apart from
/// [`validate_term`] for the reason [`validate_assert_leaf`] is apart.
#[inline(never)]
fn validate_wide_rel(
    spec: &str,
    function: &str,
    a: &HWideOperand,
    b: &HWideOperand,
    depth: usize,
) -> Result<(), PayloadError> {
    for t in a.terms().chain(b.terms()) {
        validate_term(spec, function, t, depth + 1)?;
    }
    Ok(())
}

/// Enforces the name contract on a function symbol referenced within `spec`.
fn check_symbol(spec: &str, symbol: &str) -> Result<(), PayloadError> {
    if name_len_ok(symbol) {
        Ok(())
    } else {
        Err(PayloadError::FunctionSymbol {
            spec: spec.to_string(),
            symbol: symbol.to_string(),
            len: symbol.len(),
        })
    }
}

/// Decodes an `inference.hspecs` payload back into an [`HSpecMap`].
///
/// # Errors
///
/// Returns a [`DecodeError`] on any malformed input: an unrecognized version,
/// truncation, a bad LEB128 or over-`u32` integer, an over-advertised count,
/// an over-long or non-UTF-8 name, an empty name, a non-ascending symbol table
/// or spec list (which also rejects duplicates), an out-of-range symbol index,
/// an unknown tag (including a spec-kind tag), reachability `visible_locs`
/// that are non-ascending or past [`MAX_VISIBLE_LOCS`] in count or value, an
/// out-of-range constant, nesting past [`MAX_TREE_DEPTH`], or trailing bytes
/// after the declared payload.
pub fn decode(data: &[u8]) -> Result<HSpecMap, DecodeError> {
    let mut r = Reader::new(data);

    let version = r.read_u32()?;
    if version != HSPECS_SECTION_VERSION {
        return Err(DecodeError::UnsupportedVersion(version));
    }

    let symbols = decode_symbol_table(&mut r)?;

    let spec_count = r.read_u32()?;
    // Each spec consumes at least one payload byte; reject an advertisement
    // exceeding the remaining bytes before allocating.
    if spec_count as usize > r.remaining() {
        return Err(DecodeError::CountExceedsPayload {
            kind: "spec",
            count: spec_count,
        });
    }

    let mut map = HSpecMap::default();
    let mut prev_spec: Option<String> = None;
    for _ in 0..spec_count {
        let name = r.read_name()?;
        if !ascending(prev_spec.as_deref(), &name) {
            return Err(DecodeError::SpecNamesNotAscending);
        }

        let entry_count = r.read_u32()?;
        if entry_count as usize > r.remaining() {
            return Err(DecodeError::CountExceedsPayload {
                kind: "entry",
                count: entry_count,
            });
        }
        let mut entries = Vec::with_capacity(entry_count as usize);
        for _ in 0..entry_count {
            let fn_symbol = resolve_symbol(&symbols, r.read_u32()?)?;
            let kind = decode_kind(&mut r)?;
            let hassert = decode_assert(&mut r, &symbols, 1)?;
            entries.push(HSpecEntry {
                fn_symbol,
                hassert,
                kind,
            });
        }

        map.insert(name.clone(), entries);
        prev_spec = Some(name);
    }

    if !r.is_empty() {
        return Err(DecodeError::TrailingBytes(r.remaining()));
    }
    Ok(map)
}

fn decode_symbol_table(r: &mut Reader) -> Result<Vec<String>, DecodeError> {
    let sym_count = r.read_u32()?;
    if sym_count as usize > r.remaining() {
        return Err(DecodeError::CountExceedsPayload {
            kind: "symbol",
            count: sym_count,
        });
    }
    let mut symbols: Vec<String> = Vec::with_capacity(sym_count as usize);
    for _ in 0..sym_count {
        let name = r.read_name()?;
        if !ascending(symbols.last().map(String::as_str), &name) {
            return Err(DecodeError::SymbolsNotAscending);
        }
        symbols.push(name);
    }
    Ok(symbols)
}

/// Decodes an entry's kind byte and, for the reachability kinds, the
/// metadata block that follows it.
fn decode_kind(r: &mut Reader) -> Result<SpecKind, DecodeError> {
    match r.read_u8()? {
        0x00 => Ok(SpecKind::Forall),
        0x01 => Ok(SpecKind::Exists(decode_reach_meta(r)?)),
        0x02 => Ok(SpecKind::Unique(decode_reach_meta(r)?)),
        other => Err(DecodeError::UnknownSpecKindTag(other)),
    }
}

/// Decodes a reachability entry's metadata, enforcing the `visible_locs`
/// rules [`validate`] mirrors: count within [`MAX_VISIBLE_LOCS`] (checked
/// before the allocation bound so an absurd advertisement is rejected either
/// way), values strictly ascending and within the cap.
fn decode_reach_meta(r: &mut Reader) -> Result<ReachMeta, DecodeError> {
    let entry_arity = r.read_u32()?;
    let locs_count = r.read_u32()?;
    if locs_count > MAX_VISIBLE_LOCS {
        return Err(DecodeError::TooManyVisibleLocs(locs_count));
    }
    // Each visible local is at least a one-byte varu32; bound before
    // allocating.
    if locs_count as usize > r.remaining() {
        return Err(DecodeError::CountExceedsPayload {
            kind: "visible-local",
            count: locs_count,
        });
    }
    let mut visible_locs = Vec::with_capacity(locs_count as usize);
    for _ in 0..locs_count {
        let loc = r.read_u32()?;
        if loc > MAX_VISIBLE_LOCS {
            return Err(DecodeError::VisibleLocOutOfRange(loc));
        }
        if visible_locs.last().is_some_and(|&prev| loc <= prev) {
            return Err(DecodeError::VisibleLocsNotAscending);
        }
        visible_locs.push(loc);
    }
    Ok(ReachMeta {
        entry_arity,
        visible_locs,
    })
}

// The recursive decoders keep their own frames small. An unoptimized build
// gives every `match` arm its own stack slots, so a node value held by value in
// each arm costs the recursion kilobytes a level. Each child is therefore
// decoded straight into its `Box` by a helper that is never inlined, and the
// leaves that hold terms by value are decoded in a function of their own.
// `a_tree_at_the_depth_cap_fits_a_two_mebibyte_stack` holds the result.
fn decode_assert(r: &mut Reader, symbols: &[String], depth: usize) -> Result<HAssert, DecodeError> {
    if depth > MAX_TREE_DEPTH {
        return Err(DecodeError::TreeTooDeep);
    }
    let tag = r.read_u8()?;
    Ok(match tag {
        0x00 => HAssert::True,
        0x01 => HAssert::False,
        0x02 => HAssert::Not(decode_assert_child(r, symbols, depth)?),
        0x03 => {
            let lhs = decode_assert_child(r, symbols, depth)?;
            let rhs = decode_assert_child(r, symbols, depth)?;
            HAssert::And(lhs, rhs)
        }
        0x04 => {
            let lhs = decode_assert_child(r, symbols, depth)?;
            let rhs = decode_assert_child(r, symbols, depth)?;
            HAssert::Imp(lhs, rhs)
        }
        0x05 => {
            let lhs = decode_assert_child(r, symbols, depth)?;
            let rhs = decode_assert_child(r, symbols, depth)?;
            HAssert::Or(lhs, rhs)
        }
        0x06 => HAssert::Ex(decode_assert_child(r, symbols, depth)?),
        0x0B => HAssert::All(decode_assert_child(r, symbols, depth)?),
        other => return decode_assert_leaf(other, r, symbols),
    })
}

/// Decodes the child of an assertion node at `depth` into its box.
#[inline(never)]
fn decode_assert_child(
    r: &mut Reader,
    symbols: &[String],
    depth: usize,
) -> Result<Box<HAssert>, DecodeError> {
    decode_assert(r, symbols, depth + 1).map(Box::new)
}

/// Decodes an assertion that has no assertion beneath it: the ones over terms.
#[inline(never)]
fn decode_assert_leaf(tag: u8, r: &mut Reader, symbols: &[String]) -> Result<HAssert, DecodeError> {
    Ok(match tag {
        0x07 => {
            let lhs = decode_term(r, symbols, 1)?;
            let rhs = decode_term(r, symbols, 1)?;
            HAssert::TermEq(lhs, rhs)
        }
        0x08 => {
            let t = decode_term(r, symbols, 1)?;
            HAssert::HasType(t, decode_numtype(r)?)
        }
        0x09 => HAssert::Defined(decode_term(r, symbols, 1)?),
        0x0A => {
            let f = resolve_symbol(symbols, r.read_u32()?)?;
            HAssert::AppOk(f, decode_args(r, symbols, 1)?)
        }
        0x0C => HAssert::WideDef(decode_wide_def(r, symbols)?),
        0x0D => HAssert::WideDiv(decode_wide_div(r, symbols)?),
        other => return Err(DecodeError::UnknownHassertTag(other)),
    })
}

fn decode_term(r: &mut Reader, symbols: &[String], depth: usize) -> Result<HTerm, DecodeError> {
    if depth > MAX_TREE_DEPTH {
        return Err(DecodeError::TreeTooDeep);
    }
    let tag = r.read_u8()?;
    Ok(match tag {
        0x00 => HTerm::Const(decode_const(r)?),
        0x01 => HTerm::LVar(r.read_u32()?),
        0x02 => HTerm::Local(r.read_u32()?),
        0x03 => {
            let f = resolve_symbol(symbols, r.read_u32()?)?;
            HTerm::App(f, decode_args(r, symbols, depth + 1)?)
        }
        0x04 => {
            let ty = decode_numtype(r)?;
            let op = decode_binop(r)?;
            let lhs = decode_term_child(r, symbols, depth)?;
            let rhs = decode_term_child(r, symbols, depth)?;
            HTerm::Binop(ty, op, lhs, rhs)
        }
        0x05 => {
            let ty = decode_numtype(r)?;
            let op = decode_relop(r)?;
            let lhs = decode_term_child(r, symbols, depth)?;
            let rhs = decode_term_child(r, symbols, depth)?;
            HTerm::Relop(ty, op, lhs, rhs)
        }
        0x06 => {
            let op = decode_cvt(r)?;
            HTerm::Cvt(op, decode_term_child(r, symbols, depth)?)
        }
        0x07 => return decode_wide_rel_term(r, symbols, depth),
        other => return Err(DecodeError::UnknownTermTag(other)),
    })
}

/// Decodes the child of a term node at `depth` into its box.
#[inline(never)]
fn decode_term_child(
    r: &mut Reader,
    symbols: &[String],
    depth: usize,
) -> Result<Box<HTerm>, DecodeError> {
    decode_term(r, symbols, depth + 1).map(Box::new)
}

/// Decodes a 128-bit comparison at `depth`, after its tag.
#[inline(never)]
fn decode_wide_rel_term(
    r: &mut Reader,
    symbols: &[String],
    depth: usize,
) -> Result<HTerm, DecodeError> {
    let op = decode_wide_rel(r)?;
    let a = decode_wide_operand(r, symbols, depth)?;
    let b = decode_wide_operand(r, symbols, depth)?;
    Ok(HTerm::WideRel(op, a, b))
}

/// Decodes a 128-bit operand held by a node at `depth`; its terms sit one
/// level below (a wide assertion node passes 0, so they start the fresh term
/// budget at 1, as `TermEq`'s do).
fn decode_wide_operand(
    r: &mut Reader,
    symbols: &[String],
    depth: usize,
) -> Result<HWideOperand, DecodeError> {
    Ok(match r.read_u8()? {
        0x00 => {
            let lo = decode_term(r, symbols, depth + 1)?;
            let hi = decode_term(r, symbols, depth + 1)?;
            HWideOperand::pair(lo, hi)
        }
        0x01 => {
            let lo = r.read_u64()?;
            let hi = r.read_u64()?;
            HWideOperand::Const(HWideBits::from_words(lo, hi))
        }
        0x02 => {
            let signed = decode_sign(r)?;
            HWideOperand::ext(signed, decode_term(r, symbols, depth + 1)?)
        }
        0x03 => {
            let signed = decode_sign(r)?;
            HWideOperand::ext32(signed, decode_term(r, symbols, depth + 1)?)
        }
        other => return Err(DecodeError::UnknownWideOperand(other)),
    })
}

/// Decodes a witness pair held by a wide assertion node: two terms from a
/// fresh budget.
fn decode_wide_pair(r: &mut Reader, symbols: &[String]) -> Result<HWidePair, DecodeError> {
    let lo = decode_term(r, symbols, 1)?;
    let hi = decode_term(r, symbols, 1)?;
    Ok((lo, hi))
}

// The two wide nodes decode out of line, boxed, so that what they hold never
// takes space in `decode_assert`'s own frame: that frame is paid once per level
// of a tree up to `MAX_TREE_DEPTH` deep.
fn decode_wide_def(r: &mut Reader, symbols: &[String]) -> Result<Box<HWideDef>, DecodeError> {
    let op = decode_wide_op(r)?;
    let a = decode_wide_operand(r, symbols, 0)?;
    let b = decode_wide_operand(r, symbols, 0)?;
    let out = decode_wide_pair(r, symbols)?;
    Ok(Box::new(HWideDef { op, a, b, out }))
}

fn decode_wide_div(r: &mut Reader, symbols: &[String]) -> Result<Box<HWideDiv>, DecodeError> {
    let form = r.read_u8()?;
    let operands = |r: &mut Reader| -> Result<_, DecodeError> {
        let n = decode_wide_operand(r, symbols, 0)?;
        let d = decode_wide_operand(r, symbols, 0)?;
        Ok((n, d, decode_wide_pair(r, symbols)?))
    };
    Ok(Box::new(match form {
        0x00 => {
            let (n, d, q) = operands(r)?;
            HWideDiv::DivU { n, d, q }
        }
        0x01 => {
            let (n, d, q) = operands(r)?;
            let r = decode_wide_pair(r, symbols)?;
            HWideDiv::RemU { n, d, q, r }
        }
        0x02 => {
            let (n, d, q) = operands(r)?;
            HWideDiv::DivS { n, d, q }
        }
        0x03 => {
            let (n, d, m) = operands(r)?;
            let r = decode_wide_pair(r, symbols)?;
            HWideDiv::RemS { n, d, m, r }
        }
        other => return Err(DecodeError::UnknownWideDiv(other)),
    }))
}

fn decode_args(
    r: &mut Reader,
    symbols: &[String],
    depth: usize,
) -> Result<Vec<HTerm>, DecodeError> {
    let arg_count = r.read_u32()?;
    // Each argument term is at least a one-byte tag; bound before allocating.
    if arg_count as usize > r.remaining() {
        return Err(DecodeError::CountExceedsPayload {
            kind: "argument",
            count: arg_count,
        });
    }
    let mut args = Vec::with_capacity(arg_count as usize);
    for _ in 0..arg_count {
        args.push(decode_term(r, symbols, depth)?);
    }
    Ok(args)
}

fn decode_const(r: &mut Reader) -> Result<HConst, DecodeError> {
    match r.read_u8()? {
        0x00 => {
            let v = i32::try_from(r.read_i64()?).map_err(|_| DecodeError::ConstOutOfRange)?;
            Ok(HConst::I32(v))
        }
        0x01 => Ok(HConst::I64(r.read_i64()?)),
        other => Err(DecodeError::UnknownConstTag(other)),
    }
}

fn decode_numtype(r: &mut Reader) -> Result<HNumType, DecodeError> {
    match r.read_u8()? {
        0x00 => Ok(HNumType::I32),
        0x01 => Ok(HNumType::I64),
        other => Err(DecodeError::UnknownNumType(other)),
    }
}

fn decode_binop(r: &mut Reader) -> Result<HBinop, DecodeError> {
    Ok(match r.read_u8()? {
        0x00 => HBinop::Add,
        0x01 => HBinop::Sub,
        0x02 => HBinop::Mul,
        0x03 => HBinop::DivS,
        0x04 => HBinop::DivU,
        0x05 => HBinop::RemS,
        0x06 => HBinop::RemU,
        0x07 => HBinop::And,
        0x08 => HBinop::Or,
        0x09 => HBinop::Xor,
        0x0A => HBinop::Shl,
        0x0B => HBinop::ShrS,
        0x0C => HBinop::ShrU,
        other => return Err(DecodeError::UnknownBinop(other)),
    })
}

fn decode_relop(r: &mut Reader) -> Result<HRelop, DecodeError> {
    Ok(match r.read_u8()? {
        0x00 => HRelop::Eq,
        0x01 => HRelop::Ne,
        0x02 => HRelop::LtS,
        0x03 => HRelop::LtU,
        0x04 => HRelop::GtS,
        0x05 => HRelop::GtU,
        0x06 => HRelop::LeS,
        0x07 => HRelop::LeU,
        0x08 => HRelop::GeS,
        0x09 => HRelop::GeU,
        other => return Err(DecodeError::UnknownRelop(other)),
    })
}

fn decode_cvt(r: &mut Reader) -> Result<HCvt, DecodeError> {
    Ok(match r.read_u8()? {
        0x00 => HCvt::WrapI64,
        0x01 => HCvt::ExtendS,
        0x02 => HCvt::ExtendU,
        other => return Err(DecodeError::UnknownCvt(other)),
    })
}

fn decode_sign(r: &mut Reader) -> Result<bool, DecodeError> {
    match r.read_u8()? {
        0x00 => Ok(false),
        0x01 => Ok(true),
        other => Err(DecodeError::UnknownSignedness(other)),
    }
}

fn decode_wide_op(r: &mut Reader) -> Result<HWideOp, DecodeError> {
    Ok(match r.read_u8()? {
        0x00 => HWideOp::Add,
        0x01 => HWideOp::Sub,
        0x02 => HWideOp::Mul,
        0x03 => HWideOp::And,
        0x04 => HWideOp::Or,
        0x05 => HWideOp::Xor,
        other => return Err(DecodeError::UnknownWideOp(other)),
    })
}

fn decode_wide_rel(r: &mut Reader) -> Result<HWideRel, DecodeError> {
    Ok(match r.read_u8()? {
        0x00 => HWideRel::Eq,
        0x01 => HWideRel::Ne,
        0x02 => HWideRel::LtU,
        0x03 => HWideRel::LeU,
        0x04 => HWideRel::GtU,
        0x05 => HWideRel::GeU,
        0x06 => HWideRel::LtS,
        0x07 => HWideRel::LeS,
        0x08 => HWideRel::GtS,
        0x09 => HWideRel::GeS,
        other => return Err(DecodeError::UnknownWideRel(other)),
    })
}

fn resolve_symbol(symbols: &[String], index: u32) -> Result<HFnRef, DecodeError> {
    symbols
        .get(index as usize)
        .map(|s| HFnRef(s.clone()))
        .ok_or(DecodeError::SymbolIndexOutOfRange(index))
}

/// Whether `name` strictly follows `prev` lexicographically (with `None`
/// preceding everything), enforcing sorted order and, transitively, uniqueness.
fn ascending(prev: Option<&str>, name: &str) -> bool {
    prev.is_none_or(|prev| name > prev)
}

// -- Encoding helpers --------------------------------------------------------

fn collect_assert_symbols<'a>(a: &'a HAssert, acc: &mut Vec<&'a str>) {
    match a {
        HAssert::True | HAssert::False => {}
        HAssert::Not(x) | HAssert::Ex(x) | HAssert::All(x) => collect_assert_symbols(x, acc),
        HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
            collect_assert_symbols(l, acc);
            collect_assert_symbols(r, acc);
        }
        HAssert::TermEq(l, r) => {
            collect_term_symbols(l, acc);
            collect_term_symbols(r, acc);
        }
        HAssert::HasType(t, _) | HAssert::Defined(t) => collect_term_symbols(t, acc),
        HAssert::AppOk(f, args) => {
            acc.push(f.0.as_str());
            for arg in args {
                collect_term_symbols(arg, acc);
            }
        }
        HAssert::WideDef(def) => {
            for t in def.terms() {
                collect_term_symbols(t, acc);
            }
        }
        HAssert::WideDiv(form) => {
            for t in form.terms() {
                collect_term_symbols(t, acc);
            }
        }
    }
}

fn collect_term_symbols<'a>(t: &'a HTerm, acc: &mut Vec<&'a str>) {
    match t {
        HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => {}
        HTerm::App(f, args) => {
            acc.push(f.0.as_str());
            for arg in args {
                collect_term_symbols(arg, acc);
            }
        }
        HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => {
            collect_term_symbols(l, acc);
            collect_term_symbols(r, acc);
        }
        HTerm::Cvt(_, operand) => collect_term_symbols(operand, acc),
        HTerm::WideRel(_, a, b) => {
            for t in a.terms().chain(b.terms()) {
                collect_term_symbols(t, acc);
            }
        }
    }
}

/// Writes an entry's kind byte (the [`SpecKind`] declaration-order tag) and,
/// for the reachability kinds, the metadata block that follows it.
fn encode_kind(kind: &SpecKind, out: &mut Vec<u8>) {
    match kind {
        SpecKind::Forall => out.push(0x00),
        SpecKind::Exists(meta) => {
            out.push(0x01);
            encode_reach_meta(meta, out);
        }
        SpecKind::Unique(meta) => {
            out.push(0x02);
            encode_reach_meta(meta, out);
        }
    }
}

fn encode_reach_meta(meta: &ReachMeta, out: &mut Vec<u8>) {
    write_u32(out, meta.entry_arity);
    write_u32(out, count(meta.visible_locs.len()));
    for &loc in &meta.visible_locs {
        write_u32(out, loc);
    }
}

fn encode_assert(a: &HAssert, symbols: &[&str], out: &mut Vec<u8>) {
    match a {
        HAssert::True => out.push(0x00),
        HAssert::False => out.push(0x01),
        HAssert::Not(x) => {
            out.push(0x02);
            encode_assert(x, symbols, out);
        }
        HAssert::And(l, r) => {
            out.push(0x03);
            encode_assert(l, symbols, out);
            encode_assert(r, symbols, out);
        }
        HAssert::Imp(l, r) => {
            out.push(0x04);
            encode_assert(l, symbols, out);
            encode_assert(r, symbols, out);
        }
        HAssert::Or(l, r) => {
            out.push(0x05);
            encode_assert(l, symbols, out);
            encode_assert(r, symbols, out);
        }
        HAssert::Ex(x) => {
            out.push(0x06);
            encode_assert(x, symbols, out);
        }
        HAssert::TermEq(l, r) => {
            out.push(0x07);
            encode_term(l, symbols, out);
            encode_term(r, symbols, out);
        }
        HAssert::HasType(t, ty) => {
            out.push(0x08);
            encode_term(t, symbols, out);
            out.push(numtype_tag(*ty));
        }
        HAssert::Defined(t) => {
            out.push(0x09);
            encode_term(t, symbols, out);
        }
        HAssert::AppOk(f, args) => {
            out.push(0x0A);
            write_u32(out, sym_index(symbols, &f.0));
            write_u32(out, count(args.len()));
            for arg in args {
                encode_term(arg, symbols, out);
            }
        }
        HAssert::All(x) => {
            out.push(0x0B);
            encode_assert(x, symbols, out);
        }
        HAssert::WideDef(def) => {
            out.push(0x0C);
            out.push(wide_op_tag(def.op));
            encode_wide_operand(&def.a, symbols, out);
            encode_wide_operand(&def.b, symbols, out);
            encode_wide_pair(&def.out, symbols, out);
        }
        HAssert::WideDiv(form) => {
            out.push(0x0D);
            encode_wide_div(form, symbols, out);
        }
    }
}

fn encode_term(t: &HTerm, symbols: &[&str], out: &mut Vec<u8>) {
    match t {
        HTerm::Const(c) => {
            out.push(0x00);
            encode_const(*c, out);
        }
        HTerm::LVar(i) => {
            out.push(0x01);
            write_u32(out, *i);
        }
        HTerm::Local(i) => {
            out.push(0x02);
            write_u32(out, *i);
        }
        HTerm::App(f, args) => {
            out.push(0x03);
            write_u32(out, sym_index(symbols, &f.0));
            write_u32(out, count(args.len()));
            for arg in args {
                encode_term(arg, symbols, out);
            }
        }
        HTerm::Binop(ty, op, l, r) => {
            out.push(0x04);
            out.push(numtype_tag(*ty));
            out.push(binop_tag(*op));
            encode_term(l, symbols, out);
            encode_term(r, symbols, out);
        }
        HTerm::Relop(ty, op, l, r) => {
            out.push(0x05);
            out.push(numtype_tag(*ty));
            out.push(relop_tag(*op));
            encode_term(l, symbols, out);
            encode_term(r, symbols, out);
        }
        HTerm::Cvt(op, operand) => {
            out.push(0x06);
            out.push(cvt_tag(*op));
            encode_term(operand, symbols, out);
        }
        HTerm::WideRel(op, a, b) => {
            out.push(0x07);
            out.push(wide_rel_tag(*op));
            encode_wide_operand(a, symbols, out);
            encode_wide_operand(b, symbols, out);
        }
    }
}

fn encode_wide_operand(operand: &HWideOperand, symbols: &[&str], out: &mut Vec<u8>) {
    match operand {
        HWideOperand::Pair(lo, hi) => {
            out.push(0x00);
            encode_term(lo, symbols, out);
            encode_term(hi, symbols, out);
        }
        HWideOperand::Const(bits) => {
            out.push(0x01);
            write_u64(out, bits.lo());
            write_u64(out, bits.hi());
        }
        HWideOperand::Ext { signed, of } => {
            out.push(0x02);
            out.push(u8::from(*signed));
            encode_term(of, symbols, out);
        }
        HWideOperand::Ext32 { signed, of } => {
            out.push(0x03);
            out.push(u8::from(*signed));
            encode_term(of, symbols, out);
        }
    }
}

fn encode_wide_pair((lo, hi): &HWidePair, symbols: &[&str], out: &mut Vec<u8>) {
    encode_term(lo, symbols, out);
    encode_term(hi, symbols, out);
}

fn encode_wide_div(form: &HWideDiv, symbols: &[&str], out: &mut Vec<u8>) {
    let (tag, first, second) = match form {
        HWideDiv::DivU { q, .. } => (0x00, q, None),
        HWideDiv::RemU { q, r, .. } => (0x01, q, Some(r)),
        HWideDiv::DivS { q, .. } => (0x02, q, None),
        HWideDiv::RemS { m, r, .. } => (0x03, m, Some(r)),
    };
    out.push(tag);
    let (n, d) = form.operands();
    encode_wide_operand(n, symbols, out);
    encode_wide_operand(d, symbols, out);
    encode_wide_pair(first, symbols, out);
    if let Some(second) = second {
        encode_wide_pair(second, symbols, out);
    }
}

fn encode_const(c: HConst, out: &mut Vec<u8>) {
    match c {
        HConst::I32(v) => {
            out.push(0x00);
            write_i64(out, i64::from(v));
        }
        HConst::I64(v) => {
            out.push(0x01);
            write_i64(out, v);
        }
    }
}

fn numtype_tag(ty: HNumType) -> u8 {
    match ty {
        HNumType::I32 => 0x00,
        HNumType::I64 => 0x01,
    }
}

fn binop_tag(op: HBinop) -> u8 {
    match op {
        HBinop::Add => 0x00,
        HBinop::Sub => 0x01,
        HBinop::Mul => 0x02,
        HBinop::DivS => 0x03,
        HBinop::DivU => 0x04,
        HBinop::RemS => 0x05,
        HBinop::RemU => 0x06,
        HBinop::And => 0x07,
        HBinop::Or => 0x08,
        HBinop::Xor => 0x09,
        HBinop::Shl => 0x0A,
        HBinop::ShrS => 0x0B,
        HBinop::ShrU => 0x0C,
    }
}

fn cvt_tag(op: HCvt) -> u8 {
    match op {
        HCvt::WrapI64 => 0x00,
        HCvt::ExtendS => 0x01,
        HCvt::ExtendU => 0x02,
    }
}

fn wide_op_tag(op: HWideOp) -> u8 {
    match op {
        HWideOp::Add => 0x00,
        HWideOp::Sub => 0x01,
        HWideOp::Mul => 0x02,
        HWideOp::And => 0x03,
        HWideOp::Or => 0x04,
        HWideOp::Xor => 0x05,
    }
}

fn wide_rel_tag(op: HWideRel) -> u8 {
    match op {
        HWideRel::Eq => 0x00,
        HWideRel::Ne => 0x01,
        HWideRel::LtU => 0x02,
        HWideRel::LeU => 0x03,
        HWideRel::GtU => 0x04,
        HWideRel::GeU => 0x05,
        HWideRel::LtS => 0x06,
        HWideRel::LeS => 0x07,
        HWideRel::GtS => 0x08,
        HWideRel::GeS => 0x09,
    }
}

fn relop_tag(op: HRelop) -> u8 {
    match op {
        HRelop::Eq => 0x00,
        HRelop::Ne => 0x01,
        HRelop::LtS => 0x02,
        HRelop::LtU => 0x03,
        HRelop::GtS => 0x04,
        HRelop::GtU => 0x05,
        HRelop::LeS => 0x06,
        HRelop::LeU => 0x07,
        HRelop::GeS => 0x08,
        HRelop::GeU => 0x09,
    }
}

/// Looks up a symbol's index in the sorted table. The table is the union of
/// every referenced symbol, so the lookup never misses.
fn sym_index(symbols: &[&str], name: &str) -> u32 {
    count(
        symbols
            .binary_search(&name)
            .expect("every referenced symbol is in the table"),
    )
}

/// Narrows a container length to the `u32` the wire format uses. A real module
/// never approaches `u32::MAX` symbols/specs/entries/arguments.
fn count(len: usize) -> u32 {
    u32::try_from(len).expect("count exceeds the u32 wire width")
}

fn write_u32(out: &mut Vec<u8>, v: u32) {
    leb128::write::unsigned(out, u64::from(v)).expect("writing to a Vec is infallible");
}

fn write_u64(out: &mut Vec<u8>, v: u64) {
    leb128::write::unsigned(out, v).expect("writing to a Vec is infallible");
}

fn write_i64(out: &mut Vec<u8>, v: i64) {
    leb128::write::signed(out, v).expect("writing to a Vec is infallible");
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    write_u32(out, count(s.len()));
    out.extend_from_slice(s.as_bytes());
}

/// Distinguishes running out of bytes (an EOF from the underlying slice
/// reader, i.e. truncation) from a genuinely malformed varint whose value
/// overflows `u64`.
fn map_leb_err(e: &leb128::read::Error) -> DecodeError {
    match e {
        leb128::read::Error::IoError(_) => DecodeError::Truncated,
        leb128::read::Error::Overflow => DecodeError::Leb128,
    }
}

/// A bounds-checked cursor over the payload. Every read either advances within
/// bounds or returns a [`DecodeError`]; no method can panic on malformed input.
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }

    fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    fn read_u8(&mut self) -> Result<u8, DecodeError> {
        let b = *self.data.get(self.pos).ok_or(DecodeError::Truncated)?;
        self.pos += 1;
        Ok(b)
    }

    fn read_u32(&mut self) -> Result<u32, DecodeError> {
        let mut cursor = &self.data[self.pos..];
        let before = cursor.len();
        let value = leb128::read::unsigned(&mut cursor).map_err(|e| map_leb_err(&e))?;
        self.pos += before - cursor.len();
        u32::try_from(value).map_err(|_| DecodeError::IntOverflow)
    }

    fn read_u64(&mut self) -> Result<u64, DecodeError> {
        let mut cursor = &self.data[self.pos..];
        let before = cursor.len();
        let value = leb128::read::unsigned(&mut cursor).map_err(|e| map_leb_err(&e))?;
        self.pos += before - cursor.len();
        Ok(value)
    }

    fn read_i64(&mut self) -> Result<i64, DecodeError> {
        let mut cursor = &self.data[self.pos..];
        let before = cursor.len();
        let value = leb128::read::signed(&mut cursor).map_err(|e| map_leb_err(&e))?;
        self.pos += before - cursor.len();
        Ok(value)
    }

    /// Reads a length-prefixed UTF-8 name, enforcing the length cap before the
    /// bounds check so an over-advertised length is rejected without touching
    /// memory, and requiring the name be non-empty.
    fn read_name(&mut self) -> Result<String, DecodeError> {
        let len = self.read_u32()? as usize;
        if len == 0 {
            return Err(DecodeError::EmptyName);
        }
        if len > MAX_NAME_LEN {
            return Err(DecodeError::NameTooLong(len));
        }
        if len > self.remaining() {
            return Err(DecodeError::Truncated);
        }
        let bytes = &self.data[self.pos..self.pos + len];
        let name = std::str::from_utf8(bytes)
            .map_err(|_| DecodeError::InvalidUtf8)?
            .to_string();
        self.pos += len;
        Ok(name)
    }
}

/// Why an [`HSpecMap`] would not survive an [`encode`]/[`decode`] round-trip:
/// the ways it can violate the decoder's input contract that [`validate`]
/// checks before [`encode`] serializes it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PayloadError {
    /// A spec name (map key) is empty or exceeds [`MAX_NAME_LEN`] bytes.
    #[error(
        "spec name {name:?} has invalid length {len} \
         (inference.hspecs names must be non-empty and within the byte cap)"
    )]
    SpecName { name: String, len: usize },
    /// A function symbol — an obligation's own symbol or one referenced by an
    /// `App`/`AppOk` inside its tree — is empty or exceeds [`MAX_NAME_LEN`]
    /// bytes.
    #[error(
        "function symbol {symbol:?} in spec {spec:?} has invalid length {len} \
         (inference.hspecs names must be non-empty and within the byte cap)"
    )]
    FunctionSymbol {
        spec: String,
        symbol: String,
        len: usize,
    },
    /// An obligation's assertion/term tree nests past [`MAX_TREE_DEPTH`].
    #[error(
        "the obligation for {function:?} in spec {spec:?} nests past the inference.hspecs depth cap"
    )]
    TreeTooDeep { spec: String, function: String },
    /// A reachability entry lists more `visible_locs` than
    /// [`MAX_VISIBLE_LOCS`].
    #[error(
        "the reachability metadata for {function:?} in spec {spec:?} lists {count} visible \
         locals, past the inference.hspecs cap"
    )]
    TooManyVisibleLocs {
        spec: String,
        function: String,
        count: usize,
    },
    /// A reachability entry names a visible local past [`MAX_VISIBLE_LOCS`].
    #[error(
        "the reachability metadata for {function:?} in spec {spec:?} names visible local {loc}, \
         past the inference.hspecs cap"
    )]
    VisibleLocOutOfRange {
        spec: String,
        function: String,
        loc: u32,
    },
    /// A reachability entry's `visible_locs` are not strictly ascending
    /// (which also rejects duplicates).
    #[error(
        "the reachability metadata for {function:?} in spec {spec:?} has visible locals out of \
         strictly ascending order"
    )]
    VisibleLocsNotAscending { spec: String, function: String },
}

/// Every way an `inference.hspecs` payload can be malformed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("unsupported inference.hspecs section version {0}")]
    UnsupportedVersion(u32),
    #[error("inference.hspecs payload is truncated")]
    Truncated,
    #[error("malformed LEB128 in inference.hspecs payload")]
    Leb128,
    #[error("integer in inference.hspecs payload exceeds the u32 wire width")]
    IntOverflow,
    #[error("declared {kind} count {count} exceeds the remaining payload")]
    CountExceedsPayload { kind: &'static str, count: u32 },
    #[error("name length {0} exceeds the inference.hspecs name cap")]
    NameTooLong(usize),
    #[error("empty name in inference.hspecs payload")]
    EmptyName,
    #[error("invalid UTF-8 in an inference.hspecs name")]
    InvalidUtf8,
    #[error("inference.hspecs symbol table is not strictly ascending")]
    SymbolsNotAscending,
    #[error("inference.hspecs spec names are not strictly ascending")]
    SpecNamesNotAscending,
    #[error("symbol index {0} is out of range of the symbol table")]
    SymbolIndexOutOfRange(u32),
    #[error("unknown spec-kind tag {0:#04x}")]
    UnknownSpecKindTag(u8),
    #[error("reachability metadata lists {0} visible locals, past the inference.hspecs cap")]
    TooManyVisibleLocs(u32),
    #[error("reachability metadata names visible local {0}, past the inference.hspecs cap")]
    VisibleLocOutOfRange(u32),
    #[error("reachability visible locals are not strictly ascending")]
    VisibleLocsNotAscending,
    #[error("unknown hassert tag {0:#04x}")]
    UnknownHassertTag(u8),
    #[error("unknown term tag {0:#04x}")]
    UnknownTermTag(u8),
    #[error("unknown const tag {0:#04x}")]
    UnknownConstTag(u8),
    #[error("unknown number-type tag {0:#04x}")]
    UnknownNumType(u8),
    #[error("unknown binop tag {0:#04x}")]
    UnknownBinop(u8),
    #[error("unknown relop tag {0:#04x}")]
    UnknownRelop(u8),
    #[error("unknown conversion tag {0:#04x}")]
    UnknownCvt(u8),
    #[error("unknown 128-bit operand tag {0:#04x}")]
    UnknownWideOperand(u8),
    #[error("unknown 128-bit operator tag {0:#04x}")]
    UnknownWideOp(u8),
    #[error("unknown 128-bit comparison tag {0:#04x}")]
    UnknownWideRel(u8),
    #[error("unknown 128-bit division form tag {0:#04x}")]
    UnknownWideDiv(u8),
    #[error("unknown signedness tag {0:#04x}")]
    UnknownSignedness(u8),
    #[error("i32 constant value out of range")]
    ConstOutOfRange,
    #[error("assertion or term nesting exceeds the inference.hspecs depth cap")]
    TreeTooDeep,
    #[error("{0} trailing byte(s) after the declared payload")]
    TrailingBytes(usize),
}

#[cfg(test)]
mod tests {
    use super::*;

    fn href(name: &str) -> HFnRef {
        HFnRef(name.to_string())
    }

    fn map_of(entries: Vec<(&str, Vec<HSpecEntry>)>) -> HSpecMap {
        entries
            .into_iter()
            .map(|(name, es)| (name.to_string(), es))
            .collect()
    }

    /// A universally quantified entry — the common case throughout the suite.
    fn forall(name: &str, hassert: HAssert) -> HSpecEntry {
        HSpecEntry::new(href(name), hassert, SpecKind::Forall)
    }

    fn reach(entry_arity: u32, visible_locs: &[u32]) -> ReachMeta {
        ReachMeta {
            entry_arity,
            visible_locs: visible_locs.to_vec(),
        }
    }

    /// A tree exercising every `HAssert`, `HTerm`, `HConst`, binop, relop, and
    /// number type, plus `App`/`AppOk` symbol references (one of them under a
    /// conversion). Both binders appear,
    /// nested one inside the other, so their tags cannot be swapped without
    /// this round trip noticing.
    fn kitchen_sink() -> HAssert {
        let call = HTerm::App(href("callee"), vec![HTerm::Local(0), HTerm::LVar(1)]);
        HAssert::And(
            Box::new(HAssert::Imp(
                Box::new(HAssert::Or(
                    Box::new(HAssert::Not(Box::new(HAssert::False))),
                    Box::new(HAssert::All(Box::new(HAssert::Ex(Box::new(
                        HAssert::Defined(HTerm::Const(HConst::I64(-9))),
                    ))))),
                )),
                Box::new(HAssert::HasType(
                    HTerm::Const(HConst::I32(-1)),
                    HNumType::I64,
                )),
            )),
            Box::new(HAssert::And(
                Box::new(HAssert::TermEq(
                    HTerm::Binop(
                        HNumType::I32,
                        HBinop::ShrU,
                        Box::new(HTerm::Local(2)),
                        Box::new(call.clone()),
                    ),
                    HTerm::Relop(
                        HNumType::I64,
                        HRelop::GeU,
                        Box::new(HTerm::Cvt(HCvt::ExtendU, Box::new(call.clone()))),
                        Box::new(HTerm::LVar(0)),
                    ),
                )),
                Box::new(HAssert::AppOk(
                    href("sink"),
                    vec![HTerm::Const(HConst::I32(0)), call],
                )),
            )),
        )
    }

    /// A term spanning every binop, relop and conversion so the tag tables
    /// round-trip in full.
    fn every_operator() -> HAssert {
        let binops = [
            HBinop::Add,
            HBinop::Sub,
            HBinop::Mul,
            HBinop::DivS,
            HBinop::DivU,
            HBinop::RemS,
            HBinop::RemU,
            HBinop::And,
            HBinop::Or,
            HBinop::Xor,
            HBinop::Shl,
            HBinop::ShrS,
            HBinop::ShrU,
        ];
        let relops = [
            HRelop::Eq,
            HRelop::Ne,
            HRelop::LtS,
            HRelop::LtU,
            HRelop::GtS,
            HRelop::GtU,
            HRelop::LeS,
            HRelop::LeU,
            HRelop::GeS,
            HRelop::GeU,
        ];
        let mut a = HAssert::True;
        for op in binops {
            let t = HTerm::Binop(
                HNumType::I64,
                op,
                Box::new(HTerm::Local(0)),
                Box::new(HTerm::Local(1)),
            );
            a = HAssert::and(a, HAssert::eqz(t));
        }
        for op in relops {
            let t = HTerm::Relop(
                HNumType::I32,
                op,
                Box::new(HTerm::Local(0)),
                Box::new(HTerm::Local(1)),
            );
            a = HAssert::and(a, HAssert::nz(t));
        }
        for op in [HCvt::WrapI64, HCvt::ExtendS, HCvt::ExtendU] {
            a = HAssert::and(a, HAssert::eqz(HTerm::Cvt(op, Box::new(HTerm::Local(0)))));
        }
        a = HAssert::and(a, every_wide_node());
        a
    }

    /// Every 128-bit node, comparison, operator, division form and operand
    /// shape, with constants at both ends of the range and on each side of the
    /// word boundary, and an application inside an operand.
    fn every_wide_node() -> HAssert {
        let pair = |lo: u32, hi: u32| HWideOperand::pair(HTerm::LVar(lo), HTerm::Local(hi));
        let operands = [
            pair(0, 1),
            HWideOperand::constant(0),
            HWideOperand::constant(u128::from(u64::MAX)),
            HWideOperand::constant(1 << 64),
            HWideOperand::constant(u128::MAX),
            HWideOperand::ext(true, HTerm::App(href("callee"), vec![HTerm::Local(2)])),
            HWideOperand::ext(false, HTerm::Const(HConst::I64(-1))),
            HWideOperand::ext32(true, HTerm::Local(3)),
            HWideOperand::ext32(false, HTerm::Const(HConst::I32(-1))),
        ];
        let rels = [
            HWideRel::Eq,
            HWideRel::Ne,
            HWideRel::LtU,
            HWideRel::LeU,
            HWideRel::GtU,
            HWideRel::GeU,
            HWideRel::LtS,
            HWideRel::LeS,
            HWideRel::GtS,
            HWideRel::GeS,
        ];
        let ops = [
            HWideOp::Add,
            HWideOp::Sub,
            HWideOp::Mul,
            HWideOp::And,
            HWideOp::Or,
            HWideOp::Xor,
        ];
        let out = |lo: u32| (HTerm::LVar(lo), HTerm::LVar(lo + 1));
        let mut a = HAssert::True;
        for (i, op) in rels.into_iter().enumerate() {
            let b = operands[i % operands.len()].clone();
            let lhs = operands[(i + 3) % operands.len()].clone();
            a = HAssert::and(a, HAssert::wide_holds(op, lhs, b));
        }
        for (i, op) in ops.into_iter().enumerate() {
            let b = operands[(i + 1) % operands.len()].clone();
            a = HAssert::and(a, HAssert::wide_def(op, operands[i].clone(), b, out(4)));
        }
        let forms = [
            HWideDiv::DivU {
                n: operands[0].clone(),
                d: operands[4].clone(),
                q: out(6),
            },
            HWideDiv::RemU {
                n: operands[5].clone(),
                d: operands[0].clone(),
                q: out(6),
                r: out(8),
            },
            HWideDiv::DivS {
                n: operands[7].clone(),
                d: operands[8].clone(),
                q: out(6),
            },
            HWideDiv::RemS {
                n: operands[3].clone(),
                d: operands[6].clone(),
                m: out(6),
                r: out(8),
            },
        ];
        for form in forms {
            a = HAssert::and(a, HAssert::wide_div(form));
        }
        a
    }

    fn nest(n: usize) -> HAssert {
        let mut a = HAssert::True;
        for _ in 1..n {
            a = HAssert::Not(Box::new(a));
        }
        a
    }

    #[test]
    fn empty_map_round_trips_to_a_minimal_payload() {
        let map = HSpecMap::default();
        let bytes = encode(&map);
        // version=2, sym_count=0, spec_count=0
        assert_eq!(bytes, vec![2, 0, 0]);
        assert_eq!(decode(&bytes).unwrap(), map);
    }

    #[test]
    fn empty_spec_list_round_trips() {
        let map = map_of(vec![("S", vec![])]);
        let bytes = encode(&map);
        // version=2, sym_count=0, spec_count=1, name_len=1 'S', entry_count=0
        assert_eq!(bytes, vec![2, 0, 1, 1, b'S', 0]);
        assert_eq!(decode(&bytes).unwrap(), map);
    }

    #[test]
    fn kitchen_sink_round_trips() {
        // The two exhaustive trees under all three quantifier kinds, so every
        // tag table round-trips under every kind byte.
        let map = map_of(vec![(
            "props",
            vec![
                forall("first", kitchen_sink()),
                HSpecEntry::new(
                    href("second"),
                    every_operator(),
                    SpecKind::Exists(reach(0, &[])),
                ),
                HSpecEntry::new(
                    href("third"),
                    kitchen_sink(),
                    SpecKind::Unique(reach(2, &[0, 1, 5])),
                ),
            ],
        )]);
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    #[test]
    fn multi_spec_multi_entry_round_trips() {
        let map = map_of(vec![
            (
                "alpha",
                vec![
                    forall(
                        "a_fn",
                        HAssert::nz(HTerm::App(href("z_fn"), vec![HTerm::Local(0)])),
                    ),
                    forall("b_fn", HAssert::True),
                ],
            ),
            (
                "beta",
                vec![HSpecEntry::new(
                    href("c_fn"),
                    HAssert::AppOk(href("a_fn"), vec![]),
                    SpecKind::Exists(reach(1, &[0])),
                )],
            ),
        ]);
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    #[test]
    fn encoding_is_deterministic_across_insertion_order() {
        // A reachability kind, so canonicality covers the metadata block too.
        let entry = |s: &str| {
            HSpecEntry::new(
                href(s),
                HAssert::nz(HTerm::App(href("shared"), vec![])),
                SpecKind::Unique(reach(1, &[0, 3])),
            )
        };
        let mut forward = HSpecMap::default();
        forward.insert("aaa".to_string(), vec![entry("m1")]);
        forward.insert("zzz".to_string(), vec![entry("m2")]);

        let mut backward = HSpecMap::default();
        backward.insert("zzz".to_string(), vec![entry("m2")]);
        backward.insert("aaa".to_string(), vec![entry("m1")]);

        assert_eq!(encode(&forward), encode(&backward));
    }

    #[test]
    fn symbol_table_is_sorted_and_deduplicated() {
        // `beta` is referenced by an entry symbol and inside a tree; `alpha`
        // only inside a tree. The table must be sorted and hold each once.
        let map = map_of(vec![(
            "s",
            vec![forall(
                "beta",
                HAssert::And(
                    Box::new(HAssert::AppOk(href("alpha"), vec![])),
                    Box::new(HAssert::AppOk(href("beta"), vec![])),
                ),
            )],
        )]);
        let bytes = encode(&map);
        // version=2, sym_count=2, len=5 "alpha", len=4 "beta", ...
        let mut expected = vec![2u8, 2, 5];
        expected.extend_from_slice(b"alpha");
        expected.push(4);
        expected.extend_from_slice(b"beta");
        assert_eq!(&bytes[..expected.len()], &expected[..]);
        assert_eq!(decode(&bytes).unwrap(), map);
    }

    #[test]
    fn accepts_a_tree_at_the_depth_cap() {
        let map = map_of(vec![("s", vec![forall("f", nest(MAX_TREE_DEPTH))])]);
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    /// The deepest value the codec accepts fits a 2 MiB thread stack, in the
    /// unoptimized build these tests run in, on every recursive path: an
    /// assertion spine at the cap whose leaf holds a term spine at the cap, the
    /// term budget being a fresh one. Each tree is validated, encoded, decoded
    /// and compared on a thread of exactly that size, so a recursive function
    /// whose frame grows shows up here as an abort and not as a failure on
    /// whichever platform has the largest frames.
    #[test]
    fn a_tree_at_the_depth_cap_fits_a_two_mebibyte_stack() {
        const STACK: usize = 2 * 1024 * 1024;
        let leaf = || HTerm::LVar(0);
        type GrowTerm = fn(HTerm) -> HTerm;
        type GrowAssert = fn(HAssert) -> HAssert;
        let term_spines: [(&str, GrowTerm); 4] = [
            ("binop", |t| {
                HTerm::Binop(HNumType::I64, HBinop::Add, Box::new(HTerm::LVar(0)), Box::new(t))
            }),
            ("relop", |t| {
                HTerm::Relop(HNumType::I64, HRelop::Eq, Box::new(t), Box::new(HTerm::LVar(0)))
            }),
            ("cvt", |t| HTerm::Cvt(HCvt::WrapI64, Box::new(t))),
            ("app", |t| HTerm::App(href("g"), vec![t])),
        ];
        let assert_spines: [(&str, GrowAssert); 3] = [
            ("not", |a| HAssert::Not(Box::new(a))),
            ("and", |a| HAssert::And(Box::new(HAssert::True), Box::new(a))),
            ("all", |a| HAssert::All(Box::new(a))),
        ];
        for (term_name, grow_term) in term_spines {
            for (assert_name, grow_assert) in assert_spines {
                let term = (1..MAX_TREE_DEPTH).fold(leaf(), |t, _| grow_term(t));
                let tree = (1..MAX_TREE_DEPTH)
                    .fold(HAssert::Defined(term), |a, _| grow_assert(a));
                let map = map_of(vec![("s", vec![forall("f", tree)])]);
                let round_trips = std::thread::Builder::new()
                    .stack_size(STACK)
                    .spawn(move || {
                        validate(&map).is_ok() && decode(&encode(&map)).as_ref() == Ok(&map)
                    })
                    .expect("the thread starts")
                    .join()
                    .expect("the thread finishes");
                assert!(round_trips, "a `{assert_name}` spine over a `{term_name}` spine");
            }
        }
    }

    #[test]
    fn rejects_a_tree_beyond_the_depth_cap() {
        // Hand-built payload: spec "s", entry symbol "f" (table index 0), the
        // Forall kind byte, then a `Not` spine one level past the cap. Built
        // directly rather than via `encode`, which now refuses an over-deep
        // tree by contract (see `encode_panics_on_a_tree_beyond_the_depth_cap`).
        let mut bytes = vec![2, 1, 1, b'f', 1, 1, b's', 1, 0, 0x00];
        bytes.resize(bytes.len() + MAX_TREE_DEPTH, 0x02); // MAX_TREE_DEPTH `Not` tags
        bytes.push(0x00); // a `True` leaf: total depth MAX_TREE_DEPTH + 1
        assert_eq!(decode(&bytes), Err(DecodeError::TreeTooDeep));
    }

    /// The universal binder costs a level exactly as every other one-child node
    /// does, on both the decode and the `validate` side. Built as a spine of
    /// `All`s so a node the depth walkers forgot to count would let a tree past
    /// the cap through.
    #[test]
    fn the_universal_binder_counts_a_depth_level() {
        let all_spine = |n: usize| (1..n).fold(HAssert::True, |acc, _| HAssert::All(Box::new(acc)));
        let at_cap = map_of(vec![("s", vec![forall("f", all_spine(MAX_TREE_DEPTH))])]);
        assert_eq!(validate(&at_cap), Ok(()));
        assert_eq!(decode(&encode(&at_cap)).unwrap(), at_cap);

        let past_cap = map_of(vec![(
            "s",
            vec![forall("f", all_spine(MAX_TREE_DEPTH + 1))],
        )]);
        assert_eq!(
            validate(&past_cap),
            Err(PayloadError::TreeTooDeep {
                spec: "s".to_string(),
                function: "f".to_string(),
            })
        );

        // Decode past the cap is reached through a hand-built spine, since
        // `encode` refuses an over-deep tree by contract. `validate` is an
        // independent walker, so only this half can catch a decode arm that
        // recurses without counting its level — the case that turns a crafted
        // payload into unbounded recursion instead of `TreeTooDeep`.
        let mut bytes = vec![2, 1, 1, b'f', 1, 1, b's', 1, 0, 0x00];
        bytes.resize(bytes.len() + MAX_TREE_DEPTH, 0x0B);
        bytes.push(0x00);
        assert_eq!(decode(&bytes), Err(DecodeError::TreeTooDeep));
    }

    /// The assertion tag table is closed at the 128-bit division form: the
    /// first unassigned value must still be a clean rejection, so a payload
    /// written by a *newer* producer fails loudly here instead of being
    /// misparsed.
    #[test]
    fn rejects_the_first_unassigned_hassert_tag() {
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x00, 0x0E]),
            Err(DecodeError::UnknownHassertTag(0x0E))
        );
    }

    #[test]
    fn rejects_an_unsupported_version() {
        // The sentinel must stay one past the current version: when the format
        // is bumped again, a stale sentinel equal to the new version would
        // invert this test into a false green.
        assert_eq!(decode(&[3, 0, 0]), Err(DecodeError::UnsupportedVersion(3)));
    }

    #[test]
    fn rejects_the_superseded_version_one() {
        // A v1 payload (no per-entry kind byte) must be rejected loudly, not
        // misparsed: strict version equality is the compatibility story.
        assert_eq!(decode(&[1, 0, 0]), Err(DecodeError::UnsupportedVersion(1)));
    }

    #[test]
    fn rejects_a_truncated_version() {
        assert_eq!(decode(&[]), Err(DecodeError::Truncated));
    }

    #[test]
    fn rejects_truncation_mid_tree() {
        // A valid prefix whose final entry's tree tag is missing.
        let map = map_of(vec![("s", vec![forall("f", HAssert::True)])]);
        let mut bytes = encode(&map);
        bytes.pop(); // drop the `True` tag byte
        assert_eq!(decode(&bytes), Err(DecodeError::Truncated));
    }

    #[test]
    fn rejects_an_over_advertised_symbol_count() {
        // version=2, sym_count=255 in a payload with far fewer bytes.
        assert_eq!(
            decode(&[2, 255, 1]),
            Err(DecodeError::CountExceedsPayload {
                kind: "symbol",
                count: 255
            })
        );
    }

    #[test]
    fn rejects_an_over_advertised_spec_count() {
        // version=2, sym_count=0, spec_count=255, then nothing.
        assert_eq!(
            decode(&[2, 0, 255, 1]),
            Err(DecodeError::CountExceedsPayload {
                kind: "spec",
                count: 255
            })
        );
    }

    #[test]
    fn rejects_an_over_advertised_entry_count() {
        // version=2, sym_count=0, spec_count=1, name "S", entry_count=255.
        assert_eq!(
            decode(&[2, 0, 1, 1, b'S', 255, 1]),
            Err(DecodeError::CountExceedsPayload {
                kind: "entry",
                count: 255
            })
        );
    }

    #[test]
    fn rejects_an_over_advertised_arg_count() {
        // A well-formed entry whose AppOk arg count is then overwritten to a
        // value larger than the remaining payload.
        let map = map_of(vec![(
            "s",
            vec![forall(
                "f",
                HAssert::AppOk(href("g"), vec![HTerm::Local(0)]),
            )],
        )]);
        let bytes = encode(&map);
        // The last two bytes are: arg_count(=1), then Local tag(0x02)+idx. Find
        // the arg_count byte (the `1` before the trailing `0x02 0x00`) and bump
        // it far past the remaining bytes.
        let arg_count_pos = bytes.len() - 3;
        assert_eq!(bytes[arg_count_pos], 1, "arg_count byte located");
        let mut corrupt = bytes.clone();
        corrupt[arg_count_pos] = 255;
        assert!(matches!(
            decode(&corrupt),
            Err(DecodeError::CountExceedsPayload {
                kind: "argument",
                ..
            })
        ));
    }

    #[test]
    fn rejects_invalid_utf8_in_a_name() {
        // version=2, sym_count=1, name_len=1, 0xFF (not valid UTF-8).
        assert_eq!(decode(&[2, 1, 1, 0xFF]), Err(DecodeError::InvalidUtf8));
    }

    #[test]
    fn rejects_an_over_long_name() {
        // version=2, sym_count=1, then an advertised name length one past the
        // cap (LEB-encoded, so the test tracks the constant) with no bytes: the
        // cap is checked before the payload-length bound, so no name body is
        // needed.
        let mut bytes = vec![2, 1];
        leb128::write::unsigned(&mut bytes, (MAX_NAME_LEN + 1) as u64)
            .expect("writing to a Vec is infallible");
        assert_eq!(
            decode(&bytes),
            Err(DecodeError::NameTooLong(MAX_NAME_LEN + 1))
        );
    }

    #[test]
    fn rejects_an_empty_name() {
        // version=2, sym_count=1, name_len=0.
        assert_eq!(decode(&[2, 1, 0]), Err(DecodeError::EmptyName));
    }

    #[test]
    fn rejects_an_unsorted_symbol_table() {
        // version=2, sym_count=2, "b" then "a" — descending.
        assert_eq!(
            decode(&[2, 2, 1, b'b', 1, b'a']),
            Err(DecodeError::SymbolsNotAscending)
        );
    }

    #[test]
    fn rejects_a_duplicate_symbol() {
        // version=2, sym_count=2, "a" then "a" — not strictly ascending.
        assert_eq!(
            decode(&[2, 2, 1, b'a', 1, b'a']),
            Err(DecodeError::SymbolsNotAscending)
        );
    }

    #[test]
    fn rejects_unsorted_spec_names() {
        // sym_count=0, spec_count=2, "b"/0 entries then "a"/0 entries.
        assert_eq!(
            decode(&[2, 0, 2, 1, b'b', 0, 1, b'a', 0]),
            Err(DecodeError::SpecNamesNotAscending)
        );
    }

    #[test]
    fn rejects_a_duplicate_spec_name() {
        // sym_count=0, spec_count=2, "a"/0 entries twice.
        assert_eq!(
            decode(&[2, 0, 2, 1, b'a', 0, 1, b'a', 0]),
            Err(DecodeError::SpecNamesNotAscending)
        );
    }

    #[test]
    fn rejects_an_out_of_range_symbol_index() {
        // sym_count=0, spec_count=1, "S", entry_count=1, symbol_idx=0 (empty
        // table); the index is read before the kind byte, so none is needed.
        assert_eq!(
            decode(&[2, 0, 1, 1, b'S', 1, 0]),
            Err(DecodeError::SymbolIndexOutOfRange(0))
        );
    }

    #[test]
    fn rejects_an_unknown_hassert_tag() {
        // one symbol "f", one spec "S", one entry -> symbol_idx=0, kind=Forall,
        // tree tag=0x7F.
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x00, 0x7F]),
            Err(DecodeError::UnknownHassertTag(0x7F))
        );
    }

    #[test]
    fn rejects_an_unknown_term_tag() {
        // ... entry tree = Defined(<term tag 0x7F>).
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x00, 0x09, 0x7F]),
            Err(DecodeError::UnknownTermTag(0x7F))
        );
    }

    #[test]
    fn rejects_an_unknown_const_tag() {
        // ... tree = Defined(Const(<const tag 0x7F>)).
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x00, 0x09, 0x00, 0x7F]),
            Err(DecodeError::UnknownConstTag(0x7F))
        );
    }

    #[test]
    fn rejects_an_unknown_binop_tag() {
        // ... tree = Defined(Binop(I32, <binop 0x7F>, ...)).
        assert_eq!(
            decode(&[
                2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x00, 0x09, 0x04, 0x00, 0x7F
            ]),
            Err(DecodeError::UnknownBinop(0x7F))
        );
    }

    #[test]
    fn rejects_an_unknown_numtype_tag() {
        // ... tree = HasType(Local 0, <numtype 0x7F>).
        assert_eq!(
            decode(&[
                2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x00, 0x08, 0x02, 0x00, 0x7F
            ]),
            Err(DecodeError::UnknownNumType(0x7F))
        );
    }

    #[test]
    fn rejects_an_unknown_spec_kind_tag() {
        // ... symbol_idx=0, then a kind byte past the known range.
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x7F]),
            Err(DecodeError::UnknownSpecKindTag(0x7F))
        );
    }

    #[test]
    fn rejects_trailing_bytes() {
        let map = map_of(vec![("s", vec![forall("f", HAssert::True)])]);
        let mut bytes = encode(&map);
        bytes.extend_from_slice(&[0xAA, 0xBB]);
        assert_eq!(decode(&bytes), Err(DecodeError::TrailingBytes(2)));
    }

    #[test]
    fn rejects_a_u32_that_overflows() {
        // version encoded as a 5-byte LEB above u32::MAX.
        assert_eq!(
            decode(&[0x80, 0x80, 0x80, 0x80, 0x10]),
            Err(DecodeError::IntOverflow)
        );
    }

    #[test]
    fn i32_and_i64_const_extremes_round_trip() {
        let map = map_of(vec![(
            "s",
            vec![
                forall("f", HAssert::eqz(HTerm::Const(HConst::I32(i32::MIN)))),
                forall("g", HAssert::Defined(HTerm::Const(HConst::I64(i64::MAX)))),
                forall("h", HAssert::Defined(HTerm::Const(HConst::I64(i64::MIN)))),
            ],
        )]);
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    // -- reachability kinds: wire shape, round-trips, rejections -----------

    /// Pins the exact byte layout of a reachability entry: kind byte between
    /// the symbol index and the tree, then `entry_arity`, `locs_count`, and
    /// the ascending locs.
    #[test]
    fn reach_entry_wire_shape_is_exact() {
        let map = map_of(vec![(
            "S",
            vec![HSpecEntry::new(
                href("f"),
                HAssert::True,
                SpecKind::Exists(reach(2, &[0, 1, 5])),
            )],
        )]);
        let bytes = encode(&map);
        // version=2, sym_count=1, "f", spec_count=1, "S", entry_count=1,
        // symbol_idx=0, kind=Exists, entry_arity=2, locs_count=3, locs 0 1 5,
        // tree=True.
        assert_eq!(
            bytes,
            vec![2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x01, 2, 3, 0, 1, 5, 0x00]
        );
        assert_eq!(decode(&bytes).unwrap(), map);
    }

    /// The metadata matrix: `entry_arity` 0 and the full `u32` range (it is
    /// carried, never derived, so the wire must not narrow it), empty and
    /// non-empty `visible_locs`, and a loc at the cap — under both
    /// reachability kinds.
    #[test]
    fn reachability_metadata_round_trips_across_the_matrix() {
        let map = map_of(vec![(
            "s",
            vec![
                HSpecEntry::new(href("a"), HAssert::False, SpecKind::Exists(reach(0, &[]))),
                HSpecEntry::new(
                    href("b"),
                    HAssert::Defined(HTerm::Local(0)),
                    SpecKind::Exists(reach(u32::MAX, &[MAX_VISIBLE_LOCS])),
                ),
                HSpecEntry::new(
                    href("c"),
                    HAssert::nz(HTerm::Local(2)),
                    SpecKind::Unique(reach(3, &[0, 1, 2, 7])),
                ),
                HSpecEntry::new(href("d"), HAssert::False, SpecKind::Unique(reach(1, &[]))),
            ],
        )]);
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    /// The linker's carry path decodes the main module's payload and re-encodes
    /// it; canonical encoding makes that byte-identical, and the kind byte and
    /// metadata block must round-trip inside that identity.
    #[test]
    fn reencoding_a_decoded_kind_bearing_payload_is_byte_identical() {
        let map = map_of(vec![(
            "s",
            vec![
                forall("f", HAssert::nz(HTerm::Local(0))),
                HSpecEntry::new(
                    href("g"),
                    HAssert::eqz(HTerm::Local(1)),
                    SpecKind::Unique(reach(2, &[0, 1])),
                ),
            ],
        )]);
        let bytes = encode(&map);
        let reencoded = encode(&decode(&bytes).expect("canonical payload decodes"));
        assert_eq!(reencoded, bytes);
    }

    #[test]
    fn rejects_unsorted_visible_locs() {
        // ... kind=Exists, arity=0, locs_count=2, locs 5 then 3 — descending.
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x01, 0, 2, 5, 3]),
            Err(DecodeError::VisibleLocsNotAscending)
        );
    }

    #[test]
    fn rejects_duplicate_visible_locs() {
        // ... kind=Unique, arity=0, locs_count=2, locs 4 4 — not strictly
        // ascending.
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x02, 0, 2, 4, 4]),
            Err(DecodeError::VisibleLocsNotAscending)
        );
    }

    #[test]
    fn rejects_a_visible_locs_count_past_the_cap() {
        // ... kind=Unique, arity=0, then a locs count one past the cap
        // (LEB-encoded so the test tracks the constant). The cap is checked
        // before the payload-length bound, so no locs bytes are needed.
        let mut bytes = vec![2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x02, 0];
        leb128::write::unsigned(&mut bytes, u64::from(MAX_VISIBLE_LOCS) + 1)
            .expect("writing to a Vec is infallible");
        assert_eq!(
            decode(&bytes),
            Err(DecodeError::TooManyVisibleLocs(MAX_VISIBLE_LOCS + 1))
        );
    }

    #[test]
    fn rejects_a_visible_loc_past_the_cap() {
        // ... kind=Exists, arity=0, locs_count=1, then a loc one past the cap.
        let mut bytes = vec![2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x01, 0, 1];
        leb128::write::unsigned(&mut bytes, u64::from(MAX_VISIBLE_LOCS) + 1)
            .expect("writing to a Vec is infallible");
        assert_eq!(
            decode(&bytes),
            Err(DecodeError::VisibleLocOutOfRange(MAX_VISIBLE_LOCS + 1))
        );
    }

    #[test]
    fn rejects_an_over_advertised_visible_locs_count() {
        // ... kind=Exists, arity=0, locs_count=255 (two LEB bytes) with no
        // bytes left: within the cap, but past the remaining payload.
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x01, 0, 255, 1]),
            Err(DecodeError::CountExceedsPayload {
                kind: "visible-local",
                count: 255
            })
        );
    }

    #[test]
    fn rejects_reach_metadata_truncated_after_the_kind_byte() {
        // The payload ends where `entry_arity` should begin.
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x01]),
            Err(DecodeError::Truncated)
        );
    }

    // -- validate: the encode-side contract -------------------------------

    #[test]
    fn validate_accepts_a_well_formed_map() {
        let map = map_of(vec![(
            "props",
            vec![
                forall("first", kitchen_sink()),
                HSpecEntry::new(
                    href("second"),
                    every_operator(),
                    SpecKind::Exists(reach(2, &[0, 1])),
                ),
            ],
        )]);
        assert_eq!(validate(&map), Ok(()));
    }

    #[test]
    fn validate_accepts_names_at_the_length_cap() {
        let name = "a".repeat(MAX_NAME_LEN);
        let mut map = HSpecMap::default();
        map.insert(
            name.clone(),
            vec![HSpecEntry::new(
                HFnRef(name.clone()),
                HAssert::AppOk(HFnRef(name), vec![]),
                SpecKind::Forall,
            )],
        );
        assert_eq!(validate(&map), Ok(()));
        // ...and the whole thing round-trips, so the cap is truly the boundary.
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    #[test]
    fn validate_rejects_an_over_long_spec_name() {
        let name = "a".repeat(MAX_NAME_LEN + 1);
        let map = map_of(vec![(name.as_str(), vec![forall("f", HAssert::True)])]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::SpecName {
                name,
                len: MAX_NAME_LEN + 1,
            })
        );
    }

    #[test]
    fn validate_rejects_an_empty_spec_name() {
        let map = map_of(vec![("", vec![forall("f", HAssert::True)])]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::SpecName {
                name: String::new(),
                len: 0,
            })
        );
    }

    #[test]
    fn validate_rejects_an_over_long_entry_symbol() {
        let symbol = "z".repeat(MAX_NAME_LEN + 1);
        let map = map_of(vec![(
            "s",
            vec![HSpecEntry::new(
                HFnRef(symbol.clone()),
                HAssert::True,
                SpecKind::Forall,
            )],
        )]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::FunctionSymbol {
                spec: "s".to_string(),
                symbol,
                len: MAX_NAME_LEN + 1,
            })
        );
    }

    #[test]
    fn validate_rejects_an_empty_entry_symbol() {
        let map = map_of(vec![("s", vec![forall("", HAssert::True)])]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::FunctionSymbol {
                spec: "s".to_string(),
                symbol: String::new(),
                len: 0,
            })
        );
    }

    #[test]
    fn validate_rejects_an_over_long_symbol_referenced_in_a_tree() {
        // The entry's own symbol is fine, but an `App` inside its tree names an
        // over-long symbol — which the decoder would also reject, since it
        // enters the symbol table.
        let callee = "c".repeat(MAX_NAME_LEN + 1);
        let map = map_of(vec![(
            "s",
            vec![forall(
                "f",
                HAssert::nz(HTerm::App(HFnRef(callee.clone()), vec![HTerm::Local(0)])),
            )],
        )]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::FunctionSymbol {
                spec: "s".to_string(),
                symbol: callee,
                len: MAX_NAME_LEN + 1,
            })
        );
    }

    #[test]
    fn validate_accepts_a_tree_at_the_depth_cap() {
        let map = map_of(vec![("s", vec![forall("f", nest(MAX_TREE_DEPTH))])]);
        assert_eq!(validate(&map), Ok(()));
    }

    #[test]
    fn validate_rejects_a_tree_beyond_the_depth_cap() {
        let map = map_of(vec![("s", vec![forall("f", nest(MAX_TREE_DEPTH + 1))])]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::TreeTooDeep {
                spec: "s".to_string(),
                function: "f".to_string(),
            })
        );
    }

    /// Both caps are inclusive boundaries: a locs list at the count cap (whose
    /// values sit below it) and a single loc at the value cap must validate
    /// and round-trip.
    #[test]
    fn validate_accepts_reach_metadata_at_the_caps() {
        let full: Vec<u32> = (0..MAX_VISIBLE_LOCS).collect();
        let map = map_of(vec![(
            "s",
            vec![
                HSpecEntry::new(href("f"), HAssert::False, SpecKind::Exists(reach(0, &full))),
                HSpecEntry::new(
                    href("g"),
                    HAssert::False,
                    SpecKind::Unique(reach(0, &[MAX_VISIBLE_LOCS])),
                ),
            ],
        )]);
        assert_eq!(validate(&map), Ok(()));
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    #[test]
    fn validate_rejects_unsorted_visible_locs() {
        let map = map_of(vec![(
            "s",
            vec![HSpecEntry::new(
                href("f"),
                HAssert::False,
                SpecKind::Exists(reach(1, &[5, 3])),
            )],
        )]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::VisibleLocsNotAscending {
                spec: "s".to_string(),
                function: "f".to_string(),
            })
        );
    }

    #[test]
    fn validate_rejects_duplicate_visible_locs() {
        let map = map_of(vec![(
            "s",
            vec![HSpecEntry::new(
                href("f"),
                HAssert::False,
                SpecKind::Unique(reach(1, &[4, 4])),
            )],
        )]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::VisibleLocsNotAscending {
                spec: "s".to_string(),
                function: "f".to_string(),
            })
        );
    }

    #[test]
    fn validate_rejects_a_visible_locs_count_past_the_cap() {
        let over: Vec<u32> = (0..=MAX_VISIBLE_LOCS).collect();
        let map = map_of(vec![(
            "s",
            vec![HSpecEntry::new(
                href("f"),
                HAssert::False,
                SpecKind::Unique(reach(0, &over)),
            )],
        )]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::TooManyVisibleLocs {
                spec: "s".to_string(),
                function: "f".to_string(),
                count: MAX_VISIBLE_LOCS as usize + 1,
            })
        );
    }

    #[test]
    fn validate_rejects_a_visible_loc_past_the_cap() {
        let map = map_of(vec![(
            "s",
            vec![HSpecEntry::new(
                href("f"),
                HAssert::False,
                SpecKind::Exists(reach(0, &[MAX_VISIBLE_LOCS + 1])),
            )],
        )]);
        assert_eq!(
            validate(&map),
            Err(PayloadError::VisibleLocOutOfRange {
                spec: "s".to_string(),
                function: "f".to_string(),
                loc: MAX_VISIBLE_LOCS + 1,
            })
        );
    }

    #[test]
    #[should_panic(expected = "depth cap")]
    fn encode_panics_on_a_tree_beyond_the_depth_cap() {
        let map = map_of(vec![("s", vec![forall("f", nest(MAX_TREE_DEPTH + 1))])]);
        let _ = encode(&map);
    }

    #[test]
    #[should_panic(expected = "invalid length")]
    fn encode_panics_on_an_over_long_name() {
        let name = "a".repeat(MAX_NAME_LEN + 1);
        let map = map_of(vec![(name.as_str(), vec![forall("f", HAssert::True)])]);
        let _ = encode(&map);
    }

    /// The load-bearing invariant for the linker's decode-then-re-encode path
    /// (`merge.rs`): anything `decode` accepts satisfies `validate`, so the
    /// re-encode can never trip `encode`'s contract panic. Exercised across the
    /// representative round-trip corpus.
    #[test]
    fn every_decoded_map_satisfies_validate() {
        let name_at_cap = "a".repeat(MAX_NAME_LEN);
        let corpus = vec![
            HSpecMap::default(),
            map_of(vec![("s", vec![])]),
            map_of(vec![(
                "props",
                vec![
                    forall("first", kitchen_sink()),
                    forall("second", every_operator()),
                ],
            )]),
            map_of(vec![("s", vec![forall("f", nest(MAX_TREE_DEPTH))])]),
            map_of(vec![(
                name_at_cap.as_str(),
                vec![HSpecEntry::new(
                    HFnRef(name_at_cap.clone()),
                    HAssert::True,
                    SpecKind::Forall,
                )],
            )]),
            map_of(vec![(
                "kinds",
                vec![
                    HSpecEntry::new(href("e"), kitchen_sink(), SpecKind::Exists(reach(0, &[]))),
                    HSpecEntry::new(
                        href("u"),
                        every_operator(),
                        SpecKind::Unique(reach(2, &[0, 1, MAX_VISIBLE_LOCS])),
                    ),
                ],
            )]),
        ];
        for map in corpus {
            let decoded = decode(&encode(&map)).expect("valid map round-trips");
            assert_eq!(validate(&decoded), Ok(()), "decoded map must validate");
        }
    }

    // -- conversions: wire shape, round-trips, rejections ------------------

    const ALL_CONVERSIONS: [HCvt; 3] = [HCvt::WrapI64, HCvt::ExtendS, HCvt::ExtendU];

    fn cvt(op: HCvt, operand: HTerm) -> HTerm {
        HTerm::Cvt(op, Box::new(operand))
    }

    /// Each conversion survives the round trip in every position a term can
    /// take a sub-term — both operands of a binop and a relop, an `App` and an
    /// `AppOk` argument, under another conversion — so no encode arm writes an
    /// operand the decoder reads back into a neighbouring slot.
    #[test]
    fn every_conversion_round_trips_in_every_operand_position() {
        let entries: Vec<HSpecEntry> = ALL_CONVERSIONS
            .iter()
            .enumerate()
            .map(|(i, &op)| {
                let converted = cvt(op, HTerm::Local(1));
                let tree = HAssert::And(
                    Box::new(HAssert::TermEq(
                        HTerm::Binop(
                            HNumType::I64,
                            HBinop::Add,
                            Box::new(converted.clone()),
                            Box::new(HTerm::Const(HConst::I64(-1))),
                        ),
                        HTerm::Binop(
                            HNumType::I32,
                            HBinop::And,
                            Box::new(HTerm::Const(HConst::I32(0xFF))),
                            Box::new(converted.clone()),
                        ),
                    )),
                    Box::new(HAssert::And(
                        Box::new(HAssert::nz(HTerm::Relop(
                            HNumType::I64,
                            HRelop::LtU,
                            Box::new(converted.clone()),
                            Box::new(HTerm::App(
                                href("callee"),
                                vec![HTerm::LVar(0), converted.clone()],
                            )),
                        ))),
                        Box::new(HAssert::AppOk(
                            href("sink"),
                            vec![cvt(op, converted.clone()), HTerm::Local(0)],
                        )),
                    )),
                );
                forall(&format!("f{i}"), tree)
            })
            .collect();
        let map = map_of(vec![("s", entries)]);
        assert_eq!(validate(&map), Ok(()));
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    /// Pins the bytes of one conversion term: tag `0x06`, then the operator
    /// byte in declaration order, then the operand. The whole payload is
    /// version 2, one symbol `f`, one spec `s` with one entry at symbol 0, the
    /// `Forall` kind, then `Defined`, `Cvt`, the operator and `Local 3`.
    #[test]
    fn conversion_wire_shape_is_exact() {
        for (op, byte) in [
            (HCvt::WrapI64, 0x00),
            (HCvt::ExtendS, 0x01),
            (HCvt::ExtendU, 0x02),
        ] {
            let map = map_of(vec![(
                "s",
                vec![forall("f", HAssert::Defined(cvt(op, HTerm::Local(3))))],
            )]);
            let bytes = encode(&map);
            assert_eq!(
                bytes,
                vec![2, 1, 1, b'f', 1, 1, b's', 1, 0, 0x00, 0x09, 0x06, byte, 0x02, 3],
                "{op:?}"
            );
            assert_eq!(decode(&bytes).unwrap(), map, "{op:?}");
        }
    }

    /// An operator byte past the three assigned ones is a clean rejection,
    /// both the first unassigned value and a far one, read from an entry tree
    /// `Defined(Cvt(<op byte>, Local 0))`.
    #[test]
    fn rejects_an_unknown_conversion_tag() {
        for byte in [0x03, 0x7F] {
            let decoded = decode(&[
                2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x00, 0x09, 0x06, byte, 0x02, 0x00,
            ]);
            assert_eq!(decoded, Err(DecodeError::UnknownCvt(byte)));
        }
        assert_eq!(
            DecodeError::UnknownCvt(0x7F).to_string(),
            "unknown conversion tag 0x7f"
        );
    }

    /// The term tag table is closed at the 128-bit comparison: the first
    /// unassigned value is a clean rejection, so a payload written by a newer
    /// producer fails loudly here instead of being misparsed.
    #[test]
    fn rejects_the_first_unassigned_term_tag() {
        assert_eq!(
            decode(&[2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x00, 0x09, 0x08]),
            Err(DecodeError::UnknownTermTag(0x08))
        );
    }

    /// A payload cut off after the conversion tag, or after its operator byte,
    /// is reported as truncated rather than read past its end.
    #[test]
    fn rejects_a_conversion_truncated_after_its_tag_or_its_operator() {
        let prefix = [2, 1, 1, b'f', 1, 1, b'S', 1, 0, 0x00, 0x09, 0x06];
        assert_eq!(decode(&prefix), Err(DecodeError::Truncated));
        let mut with_operator = prefix.to_vec();
        with_operator.push(0x01);
        assert_eq!(decode(&with_operator), Err(DecodeError::Truncated));
        with_operator.push(0x02);
        assert_eq!(decode(&with_operator), Err(DecodeError::Truncated));
    }

    /// A conversion costs a term level exactly as every other one-child node
    /// does, on both the decode and the `validate` side. Built as a spine of
    /// conversions under one `Defined`, whose term is budgeted from a fresh
    /// counter, so the leaf of a spine of `n` terms sits at depth `n`. The
    /// decode half past the cap is a hand-built spine, since `encode` refuses
    /// an over-deep tree by contract.
    #[test]
    fn the_conversion_counts_a_depth_level() {
        let cvt_spine = |n: usize| {
            (1..n).fold(HTerm::Local(0), |acc, i| {
                cvt(ALL_CONVERSIONS[i % ALL_CONVERSIONS.len()], acc)
            })
        };
        let at_cap = map_of(vec![(
            "s",
            vec![forall("f", HAssert::Defined(cvt_spine(MAX_TREE_DEPTH)))],
        )]);
        assert_eq!(validate(&at_cap), Ok(()));
        assert_eq!(decode(&encode(&at_cap)).unwrap(), at_cap);

        let past_cap = map_of(vec![(
            "s",
            vec![forall("f", HAssert::Defined(cvt_spine(MAX_TREE_DEPTH + 1)))],
        )]);
        assert_eq!(
            validate(&past_cap),
            Err(PayloadError::TreeTooDeep {
                spec: "s".to_string(),
                function: "f".to_string(),
            })
        );

        let spine_bytes = |conversions: usize| {
            let mut bytes = vec![2, 1, 1, b'f', 1, 1, b's', 1, 0, 0x00, 0x09];
            for _ in 0..conversions {
                bytes.extend_from_slice(&[0x06, 0x01]);
            }
            bytes.extend_from_slice(&[0x02, 0x00]);
            bytes
        };
        assert!(decode(&spine_bytes(MAX_TREE_DEPTH - 1)).is_ok());
        assert_eq!(
            decode(&spine_bytes(MAX_TREE_DEPTH)),
            Err(DecodeError::TreeTooDeep)
        );
    }

    // -- the 128-bit nodes: round trips, wire shape, rejections, depth ------

    const ALL_WIDE_OPS: [HWideOp; 6] = [
        HWideOp::Add,
        HWideOp::Sub,
        HWideOp::Mul,
        HWideOp::And,
        HWideOp::Or,
        HWideOp::Xor,
    ];

    const ALL_WIDE_RELS: [HWideRel; 10] = [
        HWideRel::Eq,
        HWideRel::Ne,
        HWideRel::LtU,
        HWideRel::LeU,
        HWideRel::GtU,
        HWideRel::GeU,
        HWideRel::LtS,
        HWideRel::LeS,
        HWideRel::GtS,
        HWideRel::GeS,
    ];

    /// The 128-bit constants at the edges: both ends of the range, either side
    /// of the word boundary, and either side of the sign bit.
    const WIDE_EDGE_CONSTANTS: [u128; 8] = [
        0,
        1,
        u64::MAX as u128,
        1 << 64,
        (1 << 64) + 1,
        (1 << 127) - 1,
        1 << 127,
        u128::MAX,
    ];

    /// One operand of every kind and signedness, each built over a distinct
    /// term so a decoder that read one operand's terms into another's slot
    /// would not round-trip.
    fn every_wide_operand() -> Vec<HWideOperand> {
        vec![
            HWideOperand::pair(HTerm::Local(0), HTerm::LVar(1)),
            HWideOperand::pair(
                HTerm::Cvt(HCvt::ExtendU, Box::new(HTerm::Local(2))),
                HTerm::Const(HConst::I64(i64::MIN)),
            ),
            HWideOperand::constant(u128::MAX - 1),
            HWideOperand::ext(true, HTerm::Local(3)),
            HWideOperand::ext(false, HTerm::LVar(4)),
            HWideOperand::ext32(true, HTerm::Const(HConst::I32(i32::MIN))),
            HWideOperand::ext32(false, HTerm::App(href("callee"), vec![HTerm::Local(5)])),
        ]
    }

    /// The map holding one universal entry per assertion, in order.
    fn wide_map(trees: Vec<HAssert>) -> HSpecMap {
        let entries = trees
            .into_iter()
            .enumerate()
            .map(|(i, tree)| forall(&format!("f{i:03}"), tree))
            .collect();
        map_of(vec![("s", entries)])
    }

    /// The payload of a single universal entry `f` in spec `s` whose tree
    /// bytes are `tree`.
    fn single_entry_payload(tree: &[u8]) -> Vec<u8> {
        let mut bytes = vec![2, 1, 1, b'f', 1, 1, b's', 1, 0, 0x00];
        bytes.extend_from_slice(tree);
        bytes
    }

    /// Every operator against every ordered pair of operand kinds, and every
    /// comparison likewise: an encode arm that wrote an operand kind's tag or
    /// its sign byte for another kind, or an operator byte off by one, fails
    /// the round trip on at least one of the products.
    #[test]
    fn every_wide_operator_and_comparison_round_trips_over_every_operand_kind() {
        let operands = every_wide_operand();
        let mut trees = Vec::new();
        for (i, a) in operands.iter().enumerate() {
            for (j, b) in operands.iter().enumerate() {
                let op = ALL_WIDE_OPS[(i + j) % ALL_WIDE_OPS.len()];
                let rel = ALL_WIDE_RELS[(i * 3 + j) % ALL_WIDE_RELS.len()];
                trees.push(HAssert::wide_def(
                    op,
                    a.clone(),
                    b.clone(),
                    (HTerm::LVar(7), HTerm::LVar(6)),
                ));
                trees.push(HAssert::wide_holds(rel, a.clone(), b.clone()));
                trees.push(HAssert::wide_fails(rel, b.clone(), a.clone()));
            }
        }
        for op in ALL_WIDE_OPS {
            for operand in &operands {
                trees.push(HAssert::wide_def(
                    op,
                    operand.clone(),
                    HWideOperand::constant(3),
                    (HTerm::LVar(1), HTerm::LVar(0)),
                ));
            }
        }
        for rel in ALL_WIDE_RELS {
            for operand in &operands {
                trees.push(HAssert::wide_holds(
                    rel,
                    HWideOperand::constant(0),
                    operand.clone(),
                ));
            }
        }
        let map = wide_map(trees);
        assert_eq!(validate(&map), Ok(()));
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    /// The four division forms over every operand kind as dividend and as
    /// divisor, with witness pairs that are not plain variables, so the
    /// second witness pair of a remainder form cannot be dropped or swapped
    /// with the first without the round trip noticing.
    #[test]
    fn every_wide_division_form_round_trips_over_every_operand_kind() {
        let operands = every_wide_operand();
        let pair = |lo: u32, hi: u32| (HTerm::LVar(lo), HTerm::Local(hi));
        let mut trees = Vec::new();
        for n in &operands {
            for d in &operands {
                let (n, d) = (n.clone(), d.clone());
                trees.push(HAssert::wide_div(HWideDiv::DivU {
                    n: n.clone(),
                    d: d.clone(),
                    q: pair(1, 2),
                }));
                trees.push(HAssert::wide_div(HWideDiv::RemU {
                    n: n.clone(),
                    d: d.clone(),
                    q: pair(3, 4),
                    r: (HTerm::Const(HConst::I64(-1)), HTerm::LVar(9)),
                }));
                trees.push(HAssert::wide_div(HWideDiv::DivS {
                    n: n.clone(),
                    d: d.clone(),
                    q: pair(5, 6),
                }));
                trees.push(HAssert::wide_div(HWideDiv::RemS {
                    n,
                    d,
                    m: pair(7, 8),
                    r: (
                        HTerm::App(href("callee"), vec![HTerm::LVar(0)]),
                        HTerm::LVar(10),
                    ),
                }));
            }
        }
        let map = wide_map(trees);
        assert_eq!(validate(&map), Ok(()));
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    /// A 128-bit comparison is a term like any other: it round-trips in every
    /// position a term can stand in — both sides of a `TermEq`, a typing, a
    /// `Defined`, an `App` and an `AppOk` argument, both operands of a binop
    /// and a relop, under a conversion, under every binder and connective —
    /// and inside a half of another comparison's pair.
    #[test]
    fn a_wide_comparison_round_trips_in_every_term_position() {
        let rel = || {
            HTerm::wide_rel(
                HWideRel::LeS,
                HWideOperand::pair(HTerm::LVar(1), HTerm::LVar(0)),
                HWideOperand::constant(1 << 127),
            )
        };
        let binop = |l, r| HTerm::Binop(HNumType::I32, HBinop::Xor, Box::new(l), Box::new(r));
        let relop = |l, r| HTerm::Relop(HNumType::I32, HRelop::GeU, Box::new(l), Box::new(r));
        let nested = HTerm::wide_rel(
            HWideRel::Ne,
            HWideOperand::pair(rel(), HTerm::Local(0)),
            HWideOperand::ext32(true, rel()),
        );
        let trees = vec![
            HAssert::TermEq(rel(), HTerm::Const(HConst::I32(1))),
            HAssert::TermEq(HTerm::Const(HConst::I32(1)), rel()),
            HAssert::HasType(rel(), HNumType::I32),
            HAssert::Defined(rel()),
            HAssert::AppOk(href("sink"), vec![HTerm::Local(0), rel()]),
            HAssert::Defined(HTerm::App(href("callee"), vec![rel(), rel()])),
            HAssert::nz(binop(rel(), HTerm::Const(HConst::I32(1)))),
            HAssert::nz(binop(HTerm::Const(HConst::I32(1)), rel())),
            HAssert::eqz(relop(rel(), HTerm::Local(2))),
            HAssert::eqz(relop(HTerm::Local(2), rel())),
            HAssert::Defined(HTerm::Cvt(HCvt::ExtendS, Box::new(rel()))),
            HAssert::nz(nested.clone()),
            HAssert::all(HAssert::all(HAssert::imp(
                HAssert::and(
                    HAssert::HasType(HTerm::LVar(1), HNumType::I64),
                    HAssert::HasType(HTerm::LVar(0), HNumType::I64),
                ),
                HAssert::or(HAssert::nz(rel()), HAssert::Not(Box::new(HAssert::eqz(rel())))),
            ))),
            HAssert::ex(HAssert::ex(HAssert::and(
                HAssert::nz(nested),
                HAssert::wide_def(
                    HWideOp::Mul,
                    HWideOperand::pair(rel(), rel()),
                    HWideOperand::ext(false, rel()),
                    (rel(), HTerm::LVar(0)),
                ),
            ))),
        ];
        let map = wide_map(trees);
        assert_eq!(validate(&map), Ok(()));
        assert_eq!(decode(&encode(&map)).unwrap(), map);
    }

    /// Every edge constant round-trips in a comparison, a definition and a
    /// division form, and is written as its low word then its high word,
    /// each unsigned LEB128 — read back here word by word from the bytes.
    #[test]
    fn wide_constants_at_the_edges_round_trip_low_word_first() {
        for bits in WIDE_EDGE_CONSTANTS {
            let c = HWideOperand::constant(bits);
            let map = wide_map(vec![
                HAssert::wide_holds(HWideRel::Eq, c.clone(), HWideOperand::constant(0)),
                HAssert::wide_def(
                    HWideOp::Add,
                    HWideOperand::constant(0),
                    c.clone(),
                    (HTerm::LVar(1), HTerm::LVar(0)),
                ),
                HAssert::wide_div(HWideDiv::RemS {
                    n: c.clone(),
                    d: c.clone(),
                    m: (HTerm::LVar(3), HTerm::LVar(2)),
                    r: (HTerm::LVar(1), HTerm::LVar(0)),
                }),
            ]);
            assert_eq!(decode(&encode(&map)).unwrap(), map, "{bits:#x}");

            let single = map_of(vec![(
                "s",
                vec![forall(
                    "f",
                    HAssert::Defined(HTerm::wide_rel(
                        HWideRel::Eq,
                        c,
                        HWideOperand::constant(0),
                    )),
                )],
            )]);
            let bytes = encode(&single);
            let mut expected = single_entry_payload(&[0x09, 0x07, 0x00, 0x01]);
            #[allow(clippy::cast_possible_truncation)]
            for word in [bits as u64, (bits >> 64) as u64] {
                leb128::write::unsigned(&mut expected, word).unwrap();
            }
            expected.extend_from_slice(&[0x01, 0x00, 0x00]);
            assert_eq!(bytes, expected, "{bits:#x}");
            assert_eq!(decode(&bytes).unwrap(), single, "{bits:#x}");
        }
    }

    /// Pins the bytes of a `WideDef`: tag `0x0C`, the operator byte, both
    /// operands (a pair, then a constant whose low word takes ten LEB128
    /// bytes), then the out pair, low half first. The tree reads: `0x0C 0x02`
    /// is `WideDef` with `Mul`; `0x00 0x02 3 0x01 1` is `Pair(Local 3, LVar
    /// 1)`; `0x01`, ten bytes of `u64::MAX`, then `0x80 0x01` is the constant
    /// with `hi = 0x80`; and `0x01 0 0x01 5` is the out pair `(LVar 0, LVar
    /// 5)`.
    #[test]
    fn wide_def_wire_shape_is_exact() {
        let def = HAssert::wide_def(
            HWideOp::Mul,
            HWideOperand::pair(HTerm::Local(3), HTerm::LVar(1)),
            HWideOperand::Const(HWideBits::from_words(u64::MAX, 0x80)),
            (HTerm::LVar(0), HTerm::LVar(5)),
        );
        let map = map_of(vec![("s", vec![forall("f", def)])]);
        let bytes = encode(&map);
        let tree = [
            0x0C, 0x02, 0x00, 0x02, 3, 0x01, 1, 0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0xFF, 0xFF, 0xFF, 0x01, 0x80, 0x01, 0x01, 0, 0x01, 5,
        ];
        assert_eq!(bytes, single_entry_payload(&tree));
        assert_eq!(decode(&bytes).unwrap(), map);
        for (op, byte) in ALL_WIDE_OPS.into_iter().zip(0u8..) {
            let def = HAssert::wide_def(
                op,
                HWideOperand::constant(1),
                HWideOperand::constant(2),
                (HTerm::LVar(1), HTerm::LVar(0)),
            );
            let bytes = encode(&map_of(vec![("s", vec![forall("f", def)])]));
            assert_eq!(
                bytes,
                single_entry_payload(&[
                    0x0C, byte, 0x01, 1, 0, 0x01, 2, 0, 0x01, 1, 0x01, 0
                ]),
                "{op:?}"
            );
        }
    }

    /// Pins the bytes of each division form: tag `0x0D`, the form byte, the
    /// dividend, the divisor, the first witness pair, and — for the two
    /// remainder forms only — the second. The signed remainder's dividend and
    /// divisor are the two extensions, so the sign byte of each is pinned too.
    /// Its tree reads: `0x0D 0x03` is `WideDiv` with `RemS`; `0x02 0x01 0x02
    /// 2` is a signed `Ext` of `Local 2`; `0x03 0x00 0x00 0x00 0x7F` is an
    /// unsigned `Ext32` of `I32 -1`; then `m = (LVar 3, LVar 2)` and `r =
    /// (LVar 1, LVar 0)`.
    #[test]
    fn wide_division_wire_shape_is_exact() {
        let rem_s = HAssert::wide_div(HWideDiv::RemS {
            n: HWideOperand::ext(true, HTerm::Local(2)),
            d: HWideOperand::ext32(false, HTerm::Const(HConst::I32(-1))),
            m: (HTerm::LVar(3), HTerm::LVar(2)),
            r: (HTerm::LVar(1), HTerm::LVar(0)),
        });
        let tree = [
            0x0D, 0x03, 0x02, 0x01, 0x02, 2, 0x03, 0x00, 0x00, 0x00, 0x7F, 0x01, 3, 0x01, 2,
            0x01, 1, 0x01, 0,
        ];
        let map = map_of(vec![("s", vec![forall("f", rem_s)])]);
        assert_eq!(encode(&map), single_entry_payload(&tree));
        assert_eq!(decode(&single_entry_payload(&tree)).unwrap(), map);

        let operands = [0x01, 7, 0, 0x01, 9, 0];
        let first = [0x01, 1, 0x01, 0];
        let second = [0x01, 3, 0x01, 2];
        let n = || HWideOperand::constant(7);
        let d = || HWideOperand::constant(9);
        let q = || (HTerm::LVar(1), HTerm::LVar(0));
        let r = || (HTerm::LVar(3), HTerm::LVar(2));
        for (form, byte, remainder) in [
            (HWideDiv::DivU { n: n(), d: d(), q: q() }, 0x00, false),
            (
                HWideDiv::RemU {
                    n: n(),
                    d: d(),
                    q: q(),
                    r: r(),
                },
                0x01,
                true,
            ),
            (HWideDiv::DivS { n: n(), d: d(), q: q() }, 0x02, false),
            (
                HWideDiv::RemS {
                    n: n(),
                    d: d(),
                    m: q(),
                    r: r(),
                },
                0x03,
                true,
            ),
        ] {
            let mut tree = vec![0x0D, byte];
            tree.extend_from_slice(&operands);
            tree.extend_from_slice(&first);
            if remainder {
                tree.extend_from_slice(&second);
            }
            let map = map_of(vec![("s", vec![forall("f", HAssert::wide_div(form))])]);
            assert_eq!(encode(&map), single_entry_payload(&tree), "{byte:#x}");
            assert_eq!(decode(&single_entry_payload(&tree)).unwrap(), map, "{byte:#x}");
        }
    }

    /// Pins the bytes of a comparison term: tag `0x07`, the comparison byte
    /// in upstream's order (the unsigned four before the signed four), then
    /// both operands.
    #[test]
    fn wide_comparison_wire_shape_is_exact() {
        for (rel, byte) in ALL_WIDE_RELS.into_iter().zip(0u8..) {
            let tree = HAssert::Defined(HTerm::wide_rel(
                rel,
                HWideOperand::pair(HTerm::Local(0), HTerm::Local(1)),
                HWideOperand::ext32(true, HTerm::LVar(2)),
            ));
            let map = map_of(vec![("s", vec![forall("f", tree)])]);
            let bytes = encode(&map);
            assert_eq!(
                bytes,
                single_entry_payload(&[
                    0x09, 0x07, byte, 0x00, 0x02, 0, 0x02, 1, 0x03, 0x01, 0x01, 2
                ]),
                "{rel:?}"
            );
            assert_eq!(decode(&bytes).unwrap(), map, "{rel:?}");
        }
    }

    /// A byte past the assigned ones in each of the five new sub-tables is a
    /// clean rejection naming that table — the first unassigned value and a
    /// far one: the operator of a `WideDef`, the comparison of a `WideRel`,
    /// the kind of an operand (in a `WideDef`, a `WideRel` and a `WideDiv`),
    /// the division form, and the sign byte of either extension.
    #[test]
    fn rejects_an_unknown_tag_in_every_wide_sub_table() {
        for byte in [0x06, 0xFF] {
            assert_eq!(
                decode(&single_entry_payload(&[0x0C, byte])),
                Err(DecodeError::UnknownWideOp(byte))
            );
        }
        for byte in [0x0A, 0x80] {
            assert_eq!(
                decode(&single_entry_payload(&[0x09, 0x07, byte])),
                Err(DecodeError::UnknownWideRel(byte))
            );
        }
        for byte in [0x04, 0x7F] {
            for prefix in [
                vec![0x0C, 0x00],
                vec![0x0C, 0x00, 0x01, 0, 0],
                vec![0x09, 0x07, 0x00],
                vec![0x09, 0x07, 0x00, 0x00, 0x02, 0, 0x02, 1],
                vec![0x0D, 0x00],
                vec![0x0D, 0x03, 0x01, 0, 0],
            ] {
                let mut tree = prefix.clone();
                tree.push(byte);
                assert_eq!(
                    decode(&single_entry_payload(&tree)),
                    Err(DecodeError::UnknownWideOperand(byte)),
                    "{prefix:?}"
                );
            }
        }
        for byte in [0x04, 0xFF] {
            assert_eq!(
                decode(&single_entry_payload(&[0x0D, byte])),
                Err(DecodeError::UnknownWideDiv(byte))
            );
        }
        for byte in [0x02, 0xFF] {
            for kind in [0x02, 0x03] {
                assert_eq!(
                    decode(&single_entry_payload(&[0x09, 0x07, 0x00, kind, byte, 0x02, 0])),
                    Err(DecodeError::UnknownSignedness(byte)),
                    "{kind:#x}"
                );
            }
        }
        for (error, text) in [
            (DecodeError::UnknownWideOp(0x06), "unknown 128-bit operator tag 0x06"),
            (DecodeError::UnknownWideRel(0x0A), "unknown 128-bit comparison tag 0x0a"),
            (DecodeError::UnknownWideOperand(0x04), "unknown 128-bit operand tag 0x04"),
            (DecodeError::UnknownWideDiv(0x04), "unknown 128-bit division form tag 0x04"),
            (DecodeError::UnknownSignedness(0x02), "unknown signedness tag 0x02"),
        ] {
            assert_eq!(error.to_string(), text);
        }
    }

    /// A constant word wider than 64 bits is a LEB128 overflow, not a silently
    /// truncated word.
    #[test]
    fn rejects_a_wide_constant_word_past_64_bits() {
        let mut tree = vec![0x09, 0x07, 0x00, 0x01];
        tree.extend_from_slice(&[0xFF; 10]);
        tree.push(0x7F);
        assert_eq!(decode(&single_entry_payload(&tree)), Err(DecodeError::Leb128));
        let mut tree = vec![0x09, 0x07, 0x00, 0x01, 0x00];
        tree.extend_from_slice(&[0x80; 10]);
        tree.push(0x02);
        assert_eq!(decode(&single_entry_payload(&tree)), Err(DecodeError::Leb128));
    }

    /// A payload cut anywhere inside a wide node — in an operator, a
    /// comparison or a form byte, an operand kind, a sign byte, either word of
    /// a constant, either half of a pair, the second witness pair of a
    /// remainder — is reported as truncated, never read past its end and never
    /// decoded as a shorter tree.
    #[test]
    fn rejects_truncation_at_every_byte_inside_a_wide_node() {
        let trees = [
            HAssert::wide_def(
                HWideOp::Xor,
                HWideOperand::ext(true, HTerm::Local(300)),
                HWideOperand::constant(u128::MAX),
                (HTerm::LVar(1), HTerm::LVar(0)),
            ),
            HAssert::wide_div(HWideDiv::RemU {
                n: HWideOperand::pair(HTerm::Local(0), HTerm::Local(1)),
                d: HWideOperand::ext32(false, HTerm::Const(HConst::I32(-70_000))),
                q: (HTerm::LVar(3), HTerm::LVar(2)),
                r: (HTerm::LVar(1), HTerm::LVar(0)),
            }),
            HAssert::wide_fails(
                HWideRel::GtS,
                HWideOperand::constant(1 << 127),
                HWideOperand::pair(HTerm::LVar(1), HTerm::LVar(0)),
            ),
        ];
        for tree in trees {
            let map = map_of(vec![("s", vec![forall("f", tree)])]);
            let bytes = encode(&map);
            let header = single_entry_payload(&[]).len();
            for cut in header..bytes.len() {
                assert_eq!(
                    decode(&bytes[..cut]),
                    Err(DecodeError::Truncated),
                    "cut at {cut} of {bytes:?}"
                );
            }
            assert_eq!(decode(&bytes).unwrap(), map);
        }
    }

    /// The depth budget of the wide nodes, on the decode and the `validate`
    /// side alike. A comparison's operand terms sit one level below the
    /// comparison; the terms of a `WideDef`/`WideDiv` start a fresh budget at
    /// 1, as `TermEq`'s do; and the two wide assertion nodes cost an
    /// assertion level like any other node. Each is checked at the cap and
    /// one past it — the decode half past the cap by splicing one more level
    /// into the at-cap bytes, since `encode` refuses an over-deep tree. Each
    /// case is the tree at the cap, the same tree one level deeper, the byte
    /// offset after which one more level can be spliced, and the level
    /// spliced.
    #[test]
    fn wide_nodes_count_depth_levels_on_decode_and_validate() {
        let cvt_spine = |n: usize, leaf: HTerm| {
            (0..n).fold(leaf, |acc, _| HTerm::Cvt(HCvt::ExtendS, Box::new(acc)))
        };
        let rel_under = |conversions: usize| {
            HAssert::Defined(cvt_spine(
                conversions,
                HTerm::wide_rel(
                    HWideRel::Eq,
                    HWideOperand::pair(HTerm::Local(0), HTerm::Local(1)),
                    HWideOperand::constant(0),
                ),
            ))
        };
        let def_over = |conversions: usize| {
            HAssert::wide_def(
                HWideOp::Add,
                HWideOperand::constant(0),
                HWideOperand::ext(false, cvt_spine(conversions, HTerm::Local(0))),
                (HTerm::LVar(1), HTerm::LVar(0)),
            )
        };
        let div_over = |conversions: usize| {
            HAssert::wide_div(HWideDiv::RemS {
                n: HWideOperand::constant(1),
                d: HWideOperand::constant(1),
                m: (HTerm::LVar(3), HTerm::LVar(2)),
                r: (HTerm::LVar(1), cvt_spine(conversions, HTerm::Local(0))),
            })
        };
        let not_spine = |nots: usize, leaf: HAssert| {
            (0..nots).fold(leaf, |acc, _| HAssert::Not(Box::new(acc)))
        };
        let wide_leaf = || def_over(0);
        let cases: [(HAssert, HAssert, usize, &[u8]); 4] = [
            (
                rel_under(MAX_TREE_DEPTH - 2),
                rel_under(MAX_TREE_DEPTH - 1),
                1,
                &[0x06, 0x01],
            ),
            (
                def_over(MAX_TREE_DEPTH - 1),
                def_over(MAX_TREE_DEPTH),
                7,
                &[0x06, 0x01],
            ),
            (
                div_over(MAX_TREE_DEPTH - 1),
                div_over(MAX_TREE_DEPTH),
                16,
                &[0x06, 0x01],
            ),
            (
                not_spine(MAX_TREE_DEPTH - 1, wide_leaf()),
                not_spine(MAX_TREE_DEPTH, wide_leaf()),
                0,
                &[0x02],
            ),
        ];
        for (i, (at_cap, past_cap, splice_at, level)) in cases.into_iter().enumerate() {
            let at_cap = map_of(vec![("s", vec![forall("f", at_cap)])]);
            assert_eq!(validate(&at_cap), Ok(()), "case {i}");
            let bytes = encode(&at_cap);
            assert_eq!(decode(&bytes).unwrap(), at_cap, "case {i}");

            let past_cap = map_of(vec![("s", vec![forall("f", past_cap)])]);
            assert_eq!(
                validate(&past_cap),
                Err(PayloadError::TreeTooDeep {
                    spec: "s".to_string(),
                    function: "f".to_string(),
                }),
                "case {i}"
            );
            let header = single_entry_payload(&[]).len();
            let mut deeper = bytes[..header + splice_at].to_vec();
            deeper.extend_from_slice(level);
            deeper.extend_from_slice(&bytes[header + splice_at..]);
            assert_eq!(decode(&deeper), Err(DecodeError::TreeTooDeep), "case {i}");
        }
    }

    /// `validate` walks every term of every wide node for the name contract:
    /// an over-long symbol applied inside an extension, a pair half, a
    /// comparison operand, a definition's out pair, a division's divisor and
    /// its second witness pair is reported — and a well-formed wide tree
    /// with applications in all of those places validates.
    #[test]
    fn validate_checks_every_term_of_every_wide_node() {
        let long = "c".repeat(MAX_NAME_LEN + 1);
        let call = |name: &str| HTerm::App(HFnRef(name.to_string()), vec![HTerm::Local(0)]);
        let trees = |name: &str| {
            vec![
                HAssert::wide_def(
                    HWideOp::Or,
                    HWideOperand::ext(true, call(name)),
                    HWideOperand::constant(0),
                    (HTerm::LVar(1), HTerm::LVar(0)),
                ),
                HAssert::wide_def(
                    HWideOp::Or,
                    HWideOperand::constant(0),
                    HWideOperand::pair(HTerm::LVar(2), call(name)),
                    (HTerm::LVar(1), HTerm::LVar(0)),
                ),
                HAssert::wide_def(
                    HWideOp::Or,
                    HWideOperand::constant(0),
                    HWideOperand::constant(0),
                    (HTerm::LVar(1), call(name)),
                ),
                HAssert::wide_holds(
                    HWideRel::LtS,
                    HWideOperand::constant(0),
                    HWideOperand::ext32(false, call(name)),
                ),
                HAssert::wide_div(HWideDiv::DivU {
                    n: HWideOperand::constant(1),
                    d: HWideOperand::pair(call(name), HTerm::Local(1)),
                    q: (HTerm::LVar(1), HTerm::LVar(0)),
                }),
                HAssert::wide_div(HWideDiv::RemU {
                    n: HWideOperand::constant(1),
                    d: HWideOperand::constant(1),
                    q: (HTerm::LVar(3), HTerm::LVar(2)),
                    r: (call(name), HTerm::LVar(0)),
                }),
            ]
        };
        for (i, tree) in trees(&long).into_iter().enumerate() {
            let map = map_of(vec![("s", vec![forall("f", tree)])]);
            assert_eq!(
                validate(&map),
                Err(PayloadError::FunctionSymbol {
                    spec: "s".to_string(),
                    symbol: long.clone(),
                    len: MAX_NAME_LEN + 1,
                }),
                "tree {i}"
            );
        }
        let map = wide_map(trees("callee"));
        assert_eq!(validate(&map), Ok(()));
        let decoded = decode(&encode(&map)).unwrap();
        assert_eq!(validate(&decoded), Ok(()));
        assert_eq!(decoded, map);
    }
}
