// Scalar adapters found in a module and run (#560): what the tests of calls that
// take a struct or an array and of calls that return one share.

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
        let output = codegen_output_with_mode(source, CompilationMode::Proof);
        let engine = Engine::default();
        let module = Module::new(&engine, with_adapters_exported(output.wasm()))
            .expect("the module compiles");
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
