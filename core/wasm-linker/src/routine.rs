//! The routines code generation synthesizes, and the copies of them a merged
//! module holds.
//!
//! Every module that applies `*`, `/` or `%` to a 128-bit value carries its own
//! copy of the routine that implements the operator. The merge keeps one: a
//! library's copy equal to one the output already has is dropped, and the calls
//! to it go to that one.
//!
//! ## Which functions qualify
//!
//! A [`Routine`] is a function whose name is an identifier starting with
//! [`RESERVED_ROUTINE_PREFIX`] and whose body is self-contained: it names no
//! function, type, global, table or segment. Two are one routine only when name,
//! signature and body bytes all agree. Each part is needed:
//!
//! - equal bytes mean equal behaviour only without an index in them, since the
//!   same index names a different thing in another module. The one memory is
//!   shared, so an access to it may stay;
//! - equal names alone would be unsafe, because another version of the compiler
//!   may give a routine another body. Such a library keeps its own copy;
//! - equal bytes alone would join functions that people wrote, each of which an
//!   obligation may name on its own.

use std::collections::{BTreeMap, BTreeSet};

use inf_wasmparser::{BinaryReader, BlockType, FunctionBody, Operator, ValType};
use inference_fn_key::{RESERVED_ROUTINE_PREFIX, merged_name};

use crate::parse::{FuncSig, ParsedModule};
use crate::safety::check_operator;

/// The identity of a self-contained routine. Equal values behave the same in
/// every module.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Routine<'a> {
    name: &'a str,
    sig: &'a FuncSig,
    /// The body as its module encodes it, locals included.
    body: &'a [u8],
}

impl<'a> Routine<'a> {
    /// The routine that function `func_idx` of `module` is, or `None` when it is
    /// an ordinary function.
    ///
    /// A name with any character no identifier has does not qualify, whatever it
    /// starts with. Code generation refuses the prefix only at the start of a
    /// function's own name, so `__inf_S.new` is a method someone wrote, and a
    /// `::` marks a body an earlier link merged.
    pub(crate) fn of(module: &'a ParsedModule, func_idx: u32) -> Option<Self> {
        let name = module.func_name(func_idx)?;
        let is_identifier = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !name.starts_with(RESERVED_ROUTINE_PREFIX) || !is_identifier {
            return None;
        }
        let position = func_idx.checked_sub(module.local_func_base())?;
        let body = &module.local_funcs.get(position as usize)?.body;
        let sig = module.func_sig(func_idx)?;
        is_self_contained(body).then_some(Routine { name, sig, body })
    }
}

/// The routines the output has so far, and the names they may not take.
pub(crate) struct RoutineCopies<'a> {
    /// Each routine against the output index of its one copy.
    copies: BTreeMap<Routine<'a>, u32>,
    /// The names of the program's functions, whatever their bodies, those the
    /// program's obligations apply, and those of the routines appended under
    /// their own.
    names: BTreeSet<&'a str>,
}

impl<'a> RoutineCopies<'a> {
    /// The copies in the program's own functions, which the output holds in
    /// order from `main_local_base`.
    ///
    /// A specification function is never one: the proof translation leaves those
    /// out, and the bodies that call the routine would name nothing.
    ///
    /// `applied` holds the symbols the program's own obligations apply. No
    /// library's copy may take one of those names: an obligation about a function
    /// the program lacks would then be about the library's.
    pub(crate) fn of_program(
        main: &'a ParsedModule,
        main_local_base: u32,
        applied: &'a BTreeSet<String>,
    ) -> Self {
        let spec_funcs: BTreeSet<u32> = main
            .spec_funcs
            .iter()
            .flatten()
            .flat_map(|(_, indices)| indices.iter().copied())
            .collect();
        let mut copies = BTreeMap::new();
        let mut names: BTreeSet<&str> = applied.iter().map(String::as_str).collect();
        let source_indices = main.local_func_base()..;
        for ((source_idx, _), out_idx) in
            source_indices.zip(&main.local_funcs).zip(main_local_base..)
        {
            names.extend(main.func_name(source_idx));
            if spec_funcs.contains(&source_idx) {
                continue;
            }
            if let Some(routine) = Routine::of(main, source_idx) {
                copies.entry(routine).or_insert(out_idx);
            }
        }
        RoutineCopies { copies, names }
    }

    /// The output index of the copy of `routine` the output already has.
    pub(crate) fn get(&self, routine: &Routine<'a>) -> Option<u32> {
        self.copies.get(routine).copied()
    }

    /// Records that `logical_module`'s copy of `routine` is appended at
    /// `out_idx`, and returns its name there: its own when that is free, and the
    /// one an inner callee gets otherwise.
    #[must_use = "the name is what the output's `name` section records for the copy"]
    pub(crate) fn append(
        &mut self,
        routine: Routine<'a>,
        out_idx: u32,
        logical_module: &str,
    ) -> String {
        let name = routine.name;
        self.copies.insert(routine, out_idx);
        if self.names.insert(name) {
            name.to_string()
        } else {
            merged_name::callee(logical_module, name)
        }
    }
}

/// Whether `body` names nothing of its module but the shared memory. A body the
/// merge would refuse is not self-contained; the merge reports it.
fn is_self_contained(body: &[u8]) -> bool {
    let body = FunctionBody::new(BinaryReader::new(body, 0));
    let Ok(locals) = body.get_locals_reader() else {
        return false;
    };
    let Ok(operators) = body.get_operators_reader() else {
        return false;
    };
    locals
        .into_iter()
        .all(|local| local.is_ok_and(|(_, ty)| is_integer(ty)))
        && operators
            .into_iter()
            .all(|op| op.is_ok_and(|op| names_only_memory(&op)))
}

fn names_only_memory(op: &Operator) -> bool {
    let Ok(effect) = check_operator(op) else {
        return false;
    };
    if effect.uses_globals || effect.uses_tables || effect.uses_data_segments {
        return false;
    }
    match op {
        Operator::Call { .. }
        | Operator::ReturnCall { .. }
        | Operator::RefFunc { .. }
        | Operator::CallIndirect { .. }
        | Operator::ReturnCallIndirect { .. } => false,
        Operator::Block { blockty } | Operator::Loop { blockty } | Operator::If { blockty } => {
            match blockty {
                BlockType::Empty => true,
                BlockType::Type(ty) => is_integer(*ty),
                BlockType::FuncType(_) => false,
            }
        }
        _ => true,
    }
}

/// Whether `ty` is an integer type, and so names no type of its module, as a
/// reference type can.
fn is_integer(ty: ValType) -> bool {
    matches!(ty, ValType::I32 | ValType::I64)
}

#[cfg(test)]
mod tests;
