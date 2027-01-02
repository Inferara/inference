// Scalar adapters found in a module and run (#560): what the tests of calls that
// take a struct or an array and of calls that return one, or a 128-bit integer,
// share.

use super::wide_runtime::bodies;
use crate::utils::codegen_output_with_mode;
use inference_wasm_codegen::CompilationMode;
use wasmtime::{Engine, ExternType, Instance, Memory, Module, Store, Val, ValType};

/// The index and name of every scalar adapter `wasm` carries, in index order.
pub(crate) fn adapters(wasm: &[u8]) -> Vec<(u32, String)> {
    bodies(wasm)
        .into_iter()
        .filter(|body| body.name.contains('$'))
        .map(|body| (body.index, body.name))
        .collect()
}

/// `wasm` with every adapter exported under its own name.
fn with_adapters_exported(wasm: &[u8]) -> Vec<u8> {
    let wat = wasmprinter::print_bytes(wasm).expect("the module prints");
    let open = wat.trim_end().strip_suffix(')').expect("a module ends with its parenthesis");
    let exports: String = adapters(wasm)
        .into_iter()
        .map(|(index, name)| format!("  (export \"{name}\" (func {index}))\n"))
        .collect();
    wat::parse_str(format!("{open}{exports})")).expect("the exports are valid")
}

pub(crate) struct Runner {
    store: Store<()>,
    instance: Instance,
}

impl Runner {
    pub(crate) fn of(source: &str) -> Self {
        Self::of_module(codegen_output_with_mode(source, CompilationMode::Proof).wasm())
    }

    /// Runs a finished module, one the linker wrote for instance.
    pub(crate) fn of_module(wasm: &[u8]) -> Self {
        let engine = Engine::default();
        let module =
            Module::new(&engine, with_adapters_exported(wasm)).expect("the module compiles");
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[]).expect("it instantiates");
        Self { store, instance }
    }

    /// The parameter types of the export `name`.
    fn params(&mut self, name: &str) -> Vec<ValType> {
        let export = self.instance.get_export(&mut self.store, name);
        let ty = export.unwrap_or_else(|| panic!("no `{name}`")).ty(&self.store);
        let ExternType::Func(ty) = ty else { panic!("`{name}` is a function") };
        ty.params().collect()
    }

    /// The result of `name` on `args`, or `None` when it returns nothing. The
    /// stack pointer has to come back to where it was.
    pub(crate) fn call(&mut self, name: &str, args: &[i64]) -> Option<i64> {
        let before = self.stack_pointer();
        let result = self
            .try_call(name, args)
            .unwrap_or_else(|trap| panic!("`{name}` on {args:?}: {trap}"));
        assert_eq!(self.stack_pointer(), before, "`{name}` leaves the stack pointer moved");
        result
    }

    /// Runs `name` on `args`, each cut to its parameter's width.
    pub(crate) fn try_call(&mut self, name: &str, args: &[i64]) -> wasmtime::Result<Option<i64>> {
        let params = self.params(name);
        assert_eq!(params.len(), args.len(), "`{name}` takes one parameter per word");
        #[allow(clippy::cast_possible_truncation)]
        let args: Vec<Val> = params
            .iter()
            .zip(args)
            .map(|(ty, &arg)| match ty {
                ValType::I32 => Val::I32(arg as i32),
                ValType::I64 => Val::I64(arg),
                other => panic!("no program value has the type {other}"),
            })
            .collect();
        let func = self.instance.get_func(&mut self.store, name).expect("a function");
        let mut results = vec![Val::I32(0); func.ty(&self.store).results().len()];
        func.call(&mut self.store, &args, &mut results)?;
        Ok(match results.as_slice() {
            [] => None,
            [Val::I32(word)] => Some(i64::from(*word)),
            [Val::I64(word)] => Some(*word),
            other => panic!("one word at most: {other:?}"),
        })
    }

    fn memory(&mut self) -> Memory {
        self.instance.get_memory(&mut self.store, "memory").expect("the module has a memory")
    }

    pub(crate) fn write(&mut self, address: usize, bytes: &[u8]) {
        self.memory().write(&mut self.store, address, bytes).expect("inside the memory");
    }

    pub(crate) fn read(&mut self, address: usize, length: usize) -> Vec<u8> {
        self.memory().data(&self.store)[address..address + length].to_vec()
    }

    fn stack_pointer(&mut self) -> i32 {
        let global = self.instance.get_global(&mut self.store, "__stack_pointer");
        global.expect("a module with a frame exports it").get(&mut self.store).unwrap_i32()
    }
}

/// The word a value of the source type `ty` is read back as once `word` has been
/// stored through it.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn stored(ty: &str, word: i64) -> i64 {
    match ty {
        "bool" | "u8" => i64::from(word as u8),
        "i8" => i64::from(word as i8),
        "u16" => i64::from(word as u16),
        "i16" => i64::from(word as i16),
        "i32" | "u32" => i64::from(word as i32),
        "i64" | "u64" => word,
        other => panic!("no width is recorded for `{other}`"),
    }
}

/// Words that sit on both sides of every width, and patterns with no repeated
/// byte, so that a swapped or shifted store cannot go unseen.
pub(crate) const WORDS: [i64; 16] = [
    0,
    1,
    -1,
    0x7F,
    0x80,
    0xFF,
    0x100,
    0x1FF,
    0x7FFF,
    0x8000,
    0x1_0000,
    0x7FFF_FFFF,
    0x8000_0000,
    0x0102_0304_0506_0708,
    i64::MIN,
    i64::MAX,
];

/// The word the `leaf`-th parameter of type `ty` takes on round `round`. A
/// `bool` leaf takes the words whose stored byte is one a program can store.
pub(crate) fn drawn(ty: &str, round: usize, leaf: usize) -> i64 {
    if ty == "bool" {
        return [0, 1, 0x100, 0x101][(round + leaf) % 4];
    }
    WORDS[(round * (2 * leaf + 1) + leaf) % WORDS.len()]
}

/// A scalar inside a struct or an array: its source type and its offset.
pub(crate) type Leaf = (&'static str, usize);

pub(crate) enum Param {
    Scalar(&'static str),
    /// A struct or an array, passed by address.
    Region(&'static [Leaf]),
}

pub(crate) fn width(ty: &str) -> usize {
    match ty {
        "bool" | "u8" | "i8" => 1,
        "u16" | "i16" => 2,
        "i32" | "u32" => 4,
        "i64" | "u64" => 8,
        other => panic!("no width is recorded for `{other}`"),
    }
}

const RESULT: usize = 64;
const ARGUMENTS: usize = 256;
const REGION: usize = 128;

/// Runs `callee` the way compiled code calls it, with the address of a region for
/// the result and the address of every struct or array argument, and compares the
/// bytes it leaves in the region, read at offsets the caller wrote out by hand,
/// with what the adapter of each component returns for the same words. The words
/// lie outside the parameters' types as well as inside them, except that a `bool`
/// stored in memory is drawn from the words whose stored byte is one a program can
/// store. `result` lists the components by path, and a 128-bit integer is two
/// `u64` ones, the low half first, as an argument and as a result.
pub(crate) fn assert_components_agree(
    source: &str,
    callee: &str,
    params: &[Param],
    result: &[(&str, Leaf)],
) {
    assert_components_agree_in(&mut Runner::of(source), source, callee, params, result);
}

/// [`assert_components_agree`] over a module already running; `source` is what a
/// failure shows.
pub(crate) fn assert_components_agree_in(
    runner: &mut Runner,
    source: &str,
    callee: &str,
    params: &[Param],
    result: &[(&str, Leaf)],
) {
    for round in 0..WORDS.len() {
        // What the adapter takes, and what the function behind it takes.
        let mut leaves = Vec::new();
        let mut args = vec![i64::try_from(RESULT).expect("a small address")];
        for (position, param) in params.iter().enumerate() {
            match param {
                Param::Scalar(ty) => {
                    let word = drawn(ty, round, leaves.len());
                    leaves.push(word);
                    args.push(word);
                }
                Param::Region(region) => {
                    let base = ARGUMENTS + position * REGION;
                    for &(ty, offset) in *region {
                        let word = drawn(ty, round, leaves.len());
                        runner.write(base + offset, &word.to_le_bytes()[..width(ty)]);
                        leaves.push(word);
                    }
                    args.push(i64::try_from(base).expect("a small address"));
                }
            }
        }
        runner.write(RESULT, &[0xAA; REGION]);
        assert_eq!(runner.call(callee, &args), None);
        for &(path, (ty, offset)) in result {
            let mut word = [0; 8];
            word[..width(ty)].copy_from_slice(&runner.read(RESULT + offset, width(ty)));
            assert_eq!(
                runner.call(&format!("{callee}$result.{path}"), &leaves),
                Some(stored(ty, i64::from_le_bytes(word))),
                "{callee}$result.{path} on {leaves:x?}, in:\n{source}"
            );
        }
    }
}
