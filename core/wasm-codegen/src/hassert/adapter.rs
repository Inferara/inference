//! What the translation asks of code generation besides the obligations: the
//! scalar adapters those obligations apply (#560).
//!
//! An obligation's terms are scalars, so it can apply a function only when that
//! function takes and returns scalars. A callee that takes a struct or an array,
//! or hands its result back through a pointer, is applied through *adapters*
//! instead: functions code generation adds to a proof build that take the callee's
//! arguments leaf by leaf, call it, and return one word of its result.
//!
//! The types here say which adapters are needed and what the obligations assume
//! about them. They hold no offset and no size: laying an adapter out is
//! [`crate::spec_adapter`]'s part.

use std::collections::hash_map::Entry;

use inference_ast::ids::DefId;
use inference_fn_key::FnKey;
use inference_hassert::{HNumType, HSpecMap};
use rustc_hash::{FxHashMap, FxHashSet};
use wasm_encoder::ValType;

use crate::compiler::ResultClass;

use super::HassertDiagnostic;

/// What the translation of a module's specification functions produced.
pub(crate) struct SpecTranslation {
    /// The obligations, grouped by folded specification name in source order.
    pub(crate) hspecs: HSpecMap,
    /// Every `P0xx` diagnostic raised; code generation fails when there is one.
    pub(crate) diagnostics: Vec<HassertDiagnostic>,
    /// The adapters the obligations asked for while they were being built. One
    /// whose application was dropped again, as an unread `let`'s is, is listed
    /// here and applied by no obligation.
    pub(crate) adapters: AdapterDemand,
}

/// Which word of its callee's result an adapter returns.
///
/// The order is the order one callee's adapters are carried in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum AdapterWord {
    /// None: the callee returns nothing.
    Call,
    /// The callee's one-word result itself.
    Result,
    /// The word with this ordinal, among the leaves of a result the callee stores
    /// through a pointer. A 128-bit leaf is two words, the low one first.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "a call whose result is stored through a pointer is refused")
    )]
    ResultWord(u32),
}

impl AdapterWord {
    /// Whether a result handed back as `class` has this word, the ordinal aside.
    pub(crate) fn is_of(self, class: ResultClass) -> bool {
        match self {
            AdapterWord::Call => class == ResultClass::None,
            AdapterWord::Result => matches!(class, ResultClass::One(_)),
            AdapterWord::ResultWord(_) => class.has_result_pointer(),
        }
    }
}

/// One adapter an obligation applies, as the obligation's terms see it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct AdapterRequest {
    /// The function the adapter calls.
    pub(crate) callee_def: DefId,
    /// The symbol the obligation applies.
    pub(crate) symbol: String,
    /// The classes of the arguments the obligation applies the adapter to.
    pub(crate) params: Vec<HNumType>,
    /// The class of the word an application of the adapter denotes, or `None`
    /// when the callee returns nothing.
    pub(crate) result: Option<HNumType>,
}

impl AdapterRequest {
    /// Whether a function from `params` to `results` has the signature the
    /// obligation applies it at.
    pub(crate) fn describes(&self, params: &[ValType], results: &[ValType]) -> bool {
        self.params.iter().copied().map(val_type).eq(params.iter().copied())
            && self.result.into_iter().map(val_type).eq(results.iter().copied())
    }
}

/// The WebAssembly type a term of class `class` denotes a value of.
fn val_type(class: HNumType) -> ValType {
    match class {
        HNumType::I32 => ValType::I32,
        HNumType::I64 => ValType::I64,
    }
}

/// The adapters a module's obligations need, one per callee and word however many
/// obligations apply it.
///
/// Keyed by the callee's identity and not by the symbol, so two callees whose
/// symbols are spelled alike stay two requests.
#[derive(Debug, Default)]
pub(crate) struct AdapterDemand {
    requests: FxHashMap<(FnKey, AdapterWord), AdapterRequest>,
}

impl AdapterDemand {
    /// Asks for the adapter of `callee` that returns `word`. Every application of
    /// one adapter asks for it, and they must agree about its signature.
    pub(crate) fn request(&mut self, callee: FnKey, word: AdapterWord, request: AdapterRequest) {
        match self.requests.entry((callee, word)) {
            Entry::Occupied(earlier) => assert_eq!(
                *earlier.get(),
                request,
                "two applications of one adapter disagree about its signature"
            ),
            Entry::Vacant(slot) => {
                slot.insert(request);
            }
        }
    }

    /// Adds every request of `other`.
    pub(crate) fn merge(&mut self, other: AdapterDemand) {
        for ((callee, word), request) in other.requests {
            self.request(callee, word, request);
        }
    }

    /// The requests for the adapters whose symbols are in `applied`, in no
    /// particular order.
    pub(crate) fn applied<'a>(
        &'a self,
        applied: &'a FxHashSet<String>,
    ) -> impl Iterator<Item = (&'a FnKey, AdapterWord, &'a AdapterRequest)> {
        self.requests
            .iter()
            .filter(|(_, request)| applied.contains(&request.symbol))
            .map(|((callee, word), request)| (callee, *word, request))
    }
}
