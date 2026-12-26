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

use inference_ast::ids::DefId;
use inference_fn_key::FnKey;
use inference_hassert::{HNumType, HSpecMap};
use rustc_hash::FxHashMap;

use super::HassertDiagnostic;

/// What the translation of a module's specification functions produced.
pub(crate) struct SpecTranslation {
    /// The obligations, grouped by folded specification name in source order.
    pub(crate) hspecs: HSpecMap,
    /// Every `P0xx` diagnostic raised; code generation fails when there is one.
    pub(crate) diagnostics: Vec<HassertDiagnostic>,
    /// The adapters the obligations apply.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "no obligation applies a function through an adapter yet")
    )]
    pub(crate) adapters: AdapterDemand,
}

/// Which word of its callee's result an adapter returns.
///
/// The order is the order one callee's adapters are carried in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "no obligation applies a function through an adapter yet")
)]
pub(crate) enum AdapterWord {
    /// None: the callee returns nothing.
    Call,
    /// The callee's one-word result itself.
    Result,
    /// The word with this ordinal, among the leaves of a result the callee stores
    /// through a pointer. A 128-bit leaf is two words, the low one first.
    ResultWord(u32),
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
    /// The class the obligation reads the application at, or `None` when it
    /// claims only that the call returns.
    pub(crate) result: Option<HNumType>,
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
    /// Whether every obligation applies its callees directly.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "no obligation applies a function through an adapter yet")
    )]
    #[must_use = "the answer decides whether the module carries any adapter"]
    pub(crate) fn is_empty(&self) -> bool {
        self.requests.is_empty()
    }
}
