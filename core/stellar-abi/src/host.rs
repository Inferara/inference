//! The host functions a wrapper calls, and the import section that names them.
//!
//! A 128-bit integer too large for the `Val` word lives in the host, and only
//! host functions read or make one. A contract imports them from the module `i`
//! under one-character field names; the host resolves every import at upload,
//! against its own name and signature, so a wrong one cannot ship.
//!
//! Provenance: `env.json` in `soroban-env-common` 28.0.2 publishes the names and
//! signatures, and `tests/tests/stellar/MEASURED_ABI.md` records them as
//! uploaded and called on `soroban-env-host` 28.0.2.

use wasm_encoder::{EntityType, ImportSection};

/// The host module holding the integer conversions.
const INT_MODULE: &str = "i";

/// One host function. Every parameter and every result is an `i64`.
///
/// The declaration order is the order a contract imports them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum HostFunction {
    /// `(hi, lo) -> U128Object`. The high word comes first.
    U128FromPieces,
    U128ToLo64,
    U128ToHi64,
    /// `(hi, lo) -> I128Object`. The high word comes first.
    I128FromPieces,
    I128ToLo64,
    I128ToHi64,
}

impl HostFunction {
    /// The field name a contract imports it under.
    fn field(self) -> &'static str {
        match self {
            Self::U128FromPieces => "3",
            Self::U128ToLo64 => "4",
            Self::U128ToHi64 => "5",
            Self::I128FromPieces => "6",
            Self::I128ToLo64 => "7",
            Self::I128ToHi64 => "8",
        }
    }

    /// The name the environment's documentation gives it, which the name section
    /// carries so a disassembly says more than a digit.
    pub(crate) fn documented_name(self) -> &'static str {
        match self {
            Self::U128FromPieces => "obj_from_u128_pieces",
            Self::U128ToLo64 => "obj_to_u128_lo64",
            Self::U128ToHi64 => "obj_to_u128_hi64",
            Self::I128FromPieces => "obj_from_i128_pieces",
            Self::I128ToLo64 => "obj_to_i128_lo64",
            Self::I128ToHi64 => "obj_to_i128_hi64",
        }
    }

    /// How many `i64` parameters it takes.
    pub(crate) fn arity(self) -> usize {
        match self {
            Self::U128FromPieces | Self::I128FromPieces => 2,
            Self::U128ToLo64 | Self::U128ToHi64 | Self::I128ToLo64 | Self::I128ToHi64 => 1,
        }
    }
}

/// The host functions one contract imports, in import order.
///
/// WebAssembly numbers imported functions before defined ones, so a function's
/// position here is its index in the contract, and the length is how far every
/// function the input defines moves up. Empty for a contract with no 128-bit
/// integer in a signature, which therefore imports nothing and moves nothing.
#[derive(Debug, Default)]
pub(crate) struct HostImports(Vec<HostFunction>);

impl HostImports {
    /// The imports for `needed`, which may repeat a function and be in any order.
    pub(crate) fn new(needed: impl IntoIterator<Item = HostFunction>) -> Self {
        let mut functions: Vec<HostFunction> = needed.into_iter().collect();
        functions.sort_unstable();
        functions.dedup();
        Self(functions)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = HostFunction> + '_ {
        self.0.iter().copied()
    }

    /// How many functions are imported.
    pub(crate) fn count(&self) -> u32 {
        // There are six host functions in all.
        u32::try_from(self.0.len()).unwrap_or(u32::MAX)
    }

    /// The index `function` has in the contract.
    ///
    /// # Panics
    ///
    /// When the function is not imported. The set is collected from the same
    /// signatures the wrapper bodies are written from, so that is a defect in
    /// this crate, and no index would be the right one to call instead.
    pub(crate) fn index_of(&self, function: HostFunction) -> u32 {
        (0..)
            .zip(&self.0)
            .find_map(|(index, imported)| (*imported == function).then_some(index))
            .unwrap_or_else(|| panic!("{function:?} is called and not imported"))
    }

    /// The import section, given the type index of each function in order.
    pub(crate) fn section(&self, type_indices: &[u32]) -> ImportSection {
        let mut section = ImportSection::new();
        for (function, type_index) in self.iter().zip(type_indices) {
            section.import(
                INT_MODULE,
                function.field(),
                EntityType::Function(*type_index),
            );
        }
        section
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_imports_are_sorted_and_named_once() {
        let imports = HostImports::new([
            HostFunction::I128ToHi64,
            HostFunction::U128ToLo64,
            HostFunction::I128ToHi64,
            HostFunction::U128FromPieces,
        ]);
        assert_eq!(imports.count(), 3);
        assert_eq!(imports.index_of(HostFunction::U128FromPieces), 0);
        assert_eq!(imports.index_of(HostFunction::U128ToLo64), 1);
        assert_eq!(imports.index_of(HostFunction::I128ToHi64), 2);
    }

    #[test]
    #[should_panic(expected = "U128ToHi64 is called and not imported")]
    fn a_function_that_is_not_imported_has_no_index() {
        let _ = HostImports::new([HostFunction::U128ToLo64]).index_of(HostFunction::U128ToHi64);
    }
}
