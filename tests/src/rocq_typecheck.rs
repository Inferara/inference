//! `coqc` round-trip gate for proof-mode `wasm-to-v` output (issue #231).
//!
//! Every other `wasm-to-v` test string-matches the emitted `.v`; none ever
//! type-checks it. That is how the #230 `BI_forall`/`BI_exists` arity bug
//! shipped green — a 1-ary library constructor was applied to two arguments and
//! every substring assertion still passed. This suite closes that gap: it drives
//! the real pipeline (parse → type-check → proof-mode codegen → `wasm_to_v`) for
//! a corpus of fixtures spanning the proof surface, then compiles each generated
//! module with `coqc` against the vendored signature stub in
//! `core/wasm-to-v/rocq-stub/`. A mis-aritied or renamed constructor becomes a
//! `coqc` type error instead of a silent pass that only fails on the paid prover
//! worker.
//!
//! The stub encodes the contract *as the emitter writes it* (see the stub
//! README). It provides signatures only — no semantics, no proofs — so this gate
//! asserts **type-checking**, not that proofs close. The emitted per-spec
//! theorems carry an unfilled `(* TODO *)` proof terminated by `Admitted.`, so
//! `coqc` still fully elaborates every `Definition` (the module record and all
//! instruction terms, where arity bugs live) and every theorem *statement*
//! (where a `ValidModule` drift would surface) without demanding a closed proof.
//!
//! `coqc` gating: the compile step runs only when `coqc` is available (via the
//! `COQC` environment variable, else `coqc` on `PATH`). When it is absent the
//! suite prints a clear "skipped" line and returns `Ok` — CI installs `coqc`, so
//! the gate is real there. The corpus generation and proof-surface coverage
//! assertions always run, so even without `coqc` this suite still guards that
//! codegen keeps emitting the arity-critical constructors.

#[cfg(test)]
pub(crate) mod gate {
    use crate::rocq_decls::{
        Tok, declared_names, ident_at, is_punct, strip_rocq_comments, tokenize,
        upstream_declared_names,
    };
    use crate::rocq_test_support::{ExternalBytes, LinkedExternal, generate_linked_v, generate_v};
    use crate::utils::get_test_data_path;
    use inference::{ExternalSpecPolicy, LinkOptions};
    use inference_wasm_codegen::CompilationMode;
    use inference_wasm_to_v_translator::rocq_names::ROCQ_CONTRACT_NAMES;
    use rustc_hash::{FxHashMap, FxHashSet};
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// Corpus fixtures under `tests/test_data/inf/`, paired with the module name
    /// each is translated under. Together they exercise the proof-mode surface
    /// the issue calls out: inline and function-body-modifier `forall`/`exists`/
    /// `assume`, cross-function calls (`BI_call`), comparisons, `assert`,
    /// structured control flow (`if`/`loop`), and negative integer constants at
    /// every width. The reachability kinds are covered by the last three
    /// entries: `rocq_exists_spec.inf` and `rocq_unique_spec.inf` are the
    /// corpus producers of the `ValidExistsSpec` and `ValidUniqueSpec`
    /// grammars respectively (each kind needs its own producer — the two
    /// select different predicates), and `spec_mixed_kinds.inf` puts all
    /// three kinds plus a spec method behind one module so the partitioned
    /// emission — the explicitly typed empty `(@nil hassert)` universal list
    /// next to non-empty `__ex_specs`/`__uq_specs` partitions — elaborates
    /// under `coqc`. A nested `unique` *block* adds no grammar of its own: in
    /// a `forall`/plain function it is an `HA_ex` over a `Hall`, and inside an
    /// `exists`/`unique`-quantified body it is a `Hall` in the reachability
    /// payload — `spec_unique_blocks.inf` and `spec_unique_reach.inf` produce
    /// the two.
    ///
    /// The `Hall` universal-binder sugar is reached only by a `forall` block
    /// nested inside an existential context, so the compile below elaborates
    /// that stub declaration only because some fixture writes one.
    /// `spec_quantifier_alternation.inf` is where the shape itself is
    /// exercised, at every nesting the language admits; the two narrow
    /// fixtures reach it incidentally, for the guard a narrow logical variable
    /// carries.
    ///
    /// The operator-matrix entries exist for operator coverage rather than for
    /// a proof shape: between them they put every arithmetic, bitwise, shift
    /// and comparison operator the obligation printer can spell into a fixture
    /// `coqc` elaborates. They are split by theme rather than merged because a
    /// gate failure should name the operator family it is about (#401).
    ///
    /// `spec_bounds_realization.inf` is the only entry whose *executable*
    /// bodies carry a bounds guard. Proof mode emits the same
    /// `index >=u length -> unreachable` guard a deployed build does, so the
    /// trap is present in the body the emitted `.v` describes, and a bare
    /// statement call in a `spec` body claims that application is *realized* —
    /// a total-correctness claim, hence a claim that the body does not trap.
    /// The two halves only mean anything together: an assertion on the atom
    /// alone holds just as well with the guard absent, which is the state the
    /// emission change exists to leave behind. Both are checked by
    /// [`spec_bounds_realization_matches_committed_v_golden`], which also holds
    /// this entry to staying in this list.
    ///
    /// `spec_overflow_realization.inf` is the same argument one trap kind over,
    /// and the entry whose executable bodies carry the *overflow* guard the
    /// obligations here are about: a multiply at `i64`, whose guard divides the
    /// product back by an operand, and an increment at `i8`, whose guard
    /// re-narrows the promoted result and compares. Together they are the only
    /// producers in this list of the nested `BI_if` shape a division round-trip
    /// needs.
    /// It is checked by
    /// [`spec_overflow_realization_matches_committed_v_golden`].
    ///
    /// Those two entries are the only ones here producing the `HA_app_ok` atom
    /// that makes a trap a proof obligation (`spec_linked_app_ok.inf` in
    /// [`LINKED_CORPUS`] states the same atom over a merged body, which is a
    /// different claim — see
    /// [`the_realization_entry_claims_a_merged_body_is_realized`]).
    ///
    /// `rocq_name_collisions.inf` is the one entry whose module name is not just
    /// a label: it names functions after the emitted preamble's helpers, after
    /// the module record, and after the module's validity theorem. Every other
    /// entry pairs a fixture with a name matching its own file stem while its
    /// entry function is `main`, so a module name and a function name never
    /// coincide and this gate could not see a name collision at all — an emitted
    /// `.v` naming one `Definition` twice is refused by `coqc` outright, with
    /// nothing in the file elaborating.
    ///
    /// The same fixture carries that collision class on the spec axis too. Its
    /// `ReachEx`/`ReachEx_ex` and `ReachUq`/`ReachUq_uq` pairs each name one spec
    /// after another spec plus the tag the emitter appends to a reachability
    /// list, so the reachability list of the first and the universal
    /// `list hassert` of the second are emitted under names that differ only by
    /// the width of one underscore run. No other entry names two specs that way,
    /// so this is the only place the gate can observe the two list families
    /// staying apart.
    ///
    /// A different class, not a duplicate at all: the same fixture names
    /// functions after names the proof contract declares (`BI_call`,
    /// `module_func`, `module`, `hassert`, `reachability_spec`, `host`,
    /// `ValidModule`). Each is defined once, which Rocq accepts, but a
    /// verbatim definition would shadow the imported name for the rest of the
    /// file, and each one sits before something later in the file that spells
    /// its name: a caller's body, the next function's type, the module record's
    /// type, the obligations, the host section or the validity theorem. No
    /// other entry names a function that way. The hand-assembled
    /// [`HandbuiltModule::ContractNamedFunctions`] names one after every
    /// contract name, but its one obligation is assembled by hand too. So this
    /// entry is the only place where `coqc` checks, through codegen, that
    /// obligations later in the file still reach a contract name a function
    /// was named for.
    pub(crate) const CORPUS: &[(&str, &str)] = &[
        ("with_spec.inf", "with_spec"),
        ("spec_nondet_blocks.inf", "spec_nondet_blocks"),
        ("three_specs.inf", "three_specs"),
        ("spec_calls_top.inf", "spec_calls_top"),
        ("spec_method.inf", "spec_method"),
        ("mixed_compile_proof.inf", "mixed_compile_proof"),
        ("rocq_control_flow.inf", "rocq_control_flow"),
        ("rocq_false_certificate.inf", "rocq_false_certificate"),
        ("rocq_spec_shapes.inf", "rocq_spec_shapes"),
        ("rocq_prime_example.inf", "rocq_prime_example"),
        (
            "rocq_prime_bounded_example.inf",
            "rocq_prime_bounded_example",
        ),
        ("spec_narrow_uzumaki.inf", "spec_narrow_uzumaki"),
        ("spec_short_circuit.inf", "spec_short_circuit"),
        ("spec_narrow_abi.inf", "spec_narrow_abi"),
        ("spec_narrow_discharge.inf", "spec_narrow_discharge"),
        ("spec_literal_ctx.inf", "spec_literal_ctx"),
        ("spec_negative_consts.inf", "spec_negative_consts"),
        ("spec_bitwise_arith.inf", "spec_bitwise_arith"),
        ("spec_operator_matrix.inf", "spec_operator_matrix"),
        ("rocq_exists_spec.inf", "rocq_exists_spec"),
        ("rocq_unique_spec.inf", "rocq_unique_spec"),
        ("spec_mixed_kinds.inf", "spec_mixed_kinds"),
        ("spec_aggregate_values.inf", "spec_aggregate_values"),
        ("spec_aggregate_arguments.inf", "spec_aggregate_arguments"),
        ("spec_aggregate_results.inf", "spec_aggregate_results"),
        ("spec_wide_results.inf", "spec_wide_results"),
        ("spec_adapter_discharge.inf", "spec_adapter_discharge"),
        ("spec_array_repeat.inf", "spec_array_repeat"),
        ("spec_module_consts.inf", "spec_module_consts"),
        ("spec_bounded_iteration.inf", "spec_bounded_iteration"),
        ("spec_bounds_realization.inf", "spec_bounds_realization"),
        (
            "spec_overflow_realization.inf",
            "spec_overflow_realization",
        ),
        (
            "spec_quantifier_alternation.inf",
            "spec_quantifier_alternation",
        ),
        ("spec_unique_blocks.inf", "spec_unique_blocks"),
        ("spec_unique_reach.inf", "spec_unique_reach"),
        (
            "spec_unique_reach_discharge.inf",
            "spec_unique_reach_discharge",
        ),
        ("rocq_name_collisions.inf", "rocq_name_collisions"),
        ("spec_cast_conversions.inf", "spec_cast_conversions"),
        ("spec_wide_routines.inf", "spec_wide_routines"),
        ("spec_wide_integers.inf", "spec_wide_integers"),
        ("spec_wide_fast_path.inf", "spec_wide_fast_path"),
    ];

    /// Corpus fixtures that only type-check once their externals are merged in,
    /// paired with the module name, the externals to link, and the policy the
    /// link runs under.
    ///
    /// They are kept apart from [`CORPUS`] because they are a different
    /// pipeline, not a different fixture: a linked entry runs codegen twice and
    /// the linker once, and the module the gate compiles is the merged one.
    /// Between them these entries are the only producers of a `T_app` whose
    /// target is a body the compiler never emitted, and each covers a different
    /// part of what that means.
    ///
    /// `spec_linked_extern.inf` is the minimal shape: one linked `.wasm`, one
    /// `spec` naming it, one obligation applying it. Stated honestly so it is
    /// not read as broader coverage than it is, no new *constructor* reaches
    /// `coqc` through it — an Inference-compiled external goes through the same
    /// emitter as everything else. What is new is that the module record `coqc`
    /// elaborates contains a body the linker produced, under a `Definition`
    /// name that came out of `sanitize_rocq_identifier` over a symbol
    /// containing `::`, with an obligation applying it at that body's own index.
    ///
    /// `spec_linked_toolchain.inf` is the acceptance criterion the envelope was
    /// built for (#363): its external is a committed `wasm32-unknown-unknown`
    /// artifact, so the bodies `coqc` elaborates through it were selected by
    /// LLVM rather than by this compiler. That is the one entry whose
    /// instruction *shapes* nothing else in the corpus can reach — a branchless
    /// clamp and a `BI_loop` carrying a result type, neither of which the
    /// Inference emitter has a way to produce.
    ///
    /// `spec_adopted_both.inf` is the only entry whose external is compiled in
    /// proof mode and whose link carries that library's own obligations across.
    /// It is the one place `coqc` elaborates a specification the compiler never
    /// generated from source: its `inference.spec_funcs` entry has an *empty*
    /// index list, because an adopted specification has no specification
    /// function in the merged module — the list is what makes the translator
    /// omit a function from the module record, and the merged body the adopted
    /// obligation applies has to stay in it. An empty index list on its own is
    /// not the rare part: a method-free `spec S { }` produces one too, and
    /// `three_specs.inf` in [`CORPUS`] already does. What only a linked entry
    /// produces is an empty list under a specification that *states*
    /// obligations, applying a body the compiler never emitted. Its whole point
    /// is that both it and the program's own specification elaborate side by
    /// side.
    ///
    /// The last three entries share `spec_linked_extern.inf`'s external and
    /// differ only in the channel the obligation reaches the merged body
    /// through, which is the axis nothing else in the corpus varies.
    /// `spec_linked_exists.inf` and `spec_linked_unique.inf` put the merged
    /// ordinal inside a `reach_payload`, so the module `coqc` elaborates is a
    /// merged one carrying a reachability obligation — the combination the
    /// `ValidExistsSpec`/`ValidUniqueSpec` runtime constraint applies to, since
    /// those predicates need an import-free module and the merge is what empties
    /// the import list. The two are not interchangeable: the kinds are gathered
    /// into different partitions and consumed by different predicates.
    /// `spec_linked_app_ok.inf` states `HA_app_ok` over a merged body, which is
    /// a claim of a different order from applying one — an application says what
    /// the body computes, realization says that it computes at all, so a body
    /// that trapped would falsify the second and not the first.
    ///
    /// [`linked_corpus_carries_a_merged_body`] is the floor that keeps this
    /// block from being deleted unnoticed — `REQUIRED_CONSTRUCTS` cannot serve
    /// as one, because every needle it lists is already produced by a
    /// single-file fixture.
    ///
    /// Three constraints an entry here inherits, all of which would otherwise
    /// surface far from their cause. The corpus-wide checks apply to linked
    /// modules too, and one of them rejects a data segment in any corpus module
    /// — so an external fixture that used a string or array literal would trip
    /// it, reported against the *main* fixture's name. A main declares its
    /// linear memory with a fixed maximum while the merge keeps the larger
    /// minimum, so a main fixture that needs a frame cannot take an external
    /// declaring more pages than the corpus compiles with. And every obligation
    /// either module states must be non-vacuous and, when it is a reachability
    /// obligation, true at every entry value — the same rules a single-file
    /// corpus fixture is held to, now applying to the library as well, since its
    /// obligations can reach the gated module too.
    pub(crate) const LINKED_CORPUS: &[(&str, &str, &[LinkedExternal], LinkOptions)] = &[
        (
            "spec_linked_extern.inf",
            "spec_linked_extern",
            &[LinkedExternal {
                logical_module: "mathlib",
                bytes: ExternalBytes::Fixture {
                    source: "spec_linked_extern_mathlib.inf",
                    module_name: "mathlib_impl",
                    mode: CompilationMode::Compile,
                },
            }],
            LinkOptions {
                external_specs: ExternalSpecPolicy::Warn,
                entry_stack_reserves: BTreeMap::new(),
            },
        ),
        (
            "spec_linked_toolchain.inf",
            "spec_linked_toolchain",
            &[LinkedExternal {
                logical_module: "rustlib",
                bytes: ExternalBytes::Artifact {
                    file: "rustlib.wasm",
                },
            }],
            LinkOptions {
                external_specs: ExternalSpecPolicy::Warn,
                entry_stack_reserves: BTreeMap::new(),
            },
        ),
        (
            "spec_adopted_both.inf",
            "spec_adopted_both",
            &[LinkedExternal {
                logical_module: "mathlib",
                bytes: ExternalBytes::Fixture {
                    source: "spec_adopted_extern_mathlib.inf",
                    module_name: "mathlib_impl",
                    mode: CompilationMode::Proof,
                },
            }],
            LinkOptions {
                external_specs: ExternalSpecPolicy::Adopt,
                entry_stack_reserves: BTreeMap::new(),
            },
        ),
        (
            "spec_linked_exists.inf",
            "spec_linked_exists",
            &[LinkedExternal {
                logical_module: "mathlib",
                bytes: ExternalBytes::Fixture {
                    source: "spec_linked_extern_mathlib.inf",
                    module_name: "mathlib_impl",
                    mode: CompilationMode::Compile,
                },
            }],
            LinkOptions {
                external_specs: ExternalSpecPolicy::Warn,
                entry_stack_reserves: BTreeMap::new(),
            },
        ),
        (
            "spec_linked_unique.inf",
            "spec_linked_unique",
            &[LinkedExternal {
                logical_module: "mathlib",
                bytes: ExternalBytes::Fixture {
                    source: "spec_linked_extern_mathlib.inf",
                    module_name: "mathlib_impl",
                    mode: CompilationMode::Compile,
                },
            }],
            LinkOptions {
                external_specs: ExternalSpecPolicy::Warn,
                entry_stack_reserves: BTreeMap::new(),
            },
        ),
        (
            "spec_linked_app_ok.inf",
            "spec_linked_app_ok",
            &[LinkedExternal {
                logical_module: "mathlib",
                bytes: ExternalBytes::Fixture {
                    source: "spec_linked_extern_mathlib.inf",
                    module_name: "mathlib_impl",
                    mode: CompilationMode::Compile,
                },
            }],
            LinkOptions {
                external_specs: ExternalSpecPolicy::Warn,
                entry_stack_reserves: BTreeMap::new(),
            },
        ),
    ];

    /// Constructs the corpus must keep exercising, in the emitted `.v`. Two
    /// families: WASM instructions that survive in the module record's
    /// *executable* function bodies (`BI_*`), and the `hassert` obligation shapes
    /// (`ValidSpec`, `term_eq`, `Himpl`, `T_app`, `T_local`, `HA_ex`, …). The
    /// fork-only non-deterministic constructors (`BI_forall`/`BI_exists`/
    /// `BI_assume`/`BI_unique`/`BI_uzumaki_num`) are deliberately ABSENT —
    /// forall/plain spec functions are omitted from the module record, retained
    /// exists/unique bodies are reachability-lowered to vanilla WASM, and
    /// non-det is rejected in any body the record keeps, so a regression that
    /// reintroduced one would fail the stub compile, not this needle set.
    /// Asserting these keeps the `coqc` gate meaningful even if a future change
    /// stops emitting one of them.
    ///
    /// [`every_stub_declaration_has_a_producer`] now audits constructor
    /// coverage mechanically, which makes this list narrower than it used to be
    /// but not redundant, because the two ask different questions. The audit
    /// asks whether *some* gated module names a constructor, counting the
    /// hand-assembled WAT modules; this list asks whether the *corpus* still
    /// emits one, and the corpus is the only place the real `.inf` → type-check
    /// → codegen → translate chain runs. A lowering change that stopped
    /// emitting `BI_loop` from a source `while` would leave the audit green on
    /// the strength of a hand-written module and fail here. The needles are
    /// also applied *forms* rather than bare names — `BI_if (`,
    /// `BT_valtype (Some`, `list hassert` — where the audit is name-level by
    /// construction. What the audit catches and this list cannot is everything
    /// nobody thought to write down: a hand-maintained needle list only ever
    /// guards what somebody remembered to add, which is the #401 hole itself.
    const REQUIRED_CONSTRUCTS: &[&str] = &[
        "BI_if (",
        "BI_loop (",
        "BI_block (",
        "BI_br ",
        "BI_br_if ",
        "BI_call ",
        "BI_relop ",
        "BI_binop ",
        "BI_testop ",
        "ValidModule ",
        "ValidSpec ",
        ": hassert",
        "list hassert",
        "term_eq",
        "Himpl",
        // `Hor` reached the corpus only with the short-circuit witness. Until
        // then no fixture emitted one, so the `coqc` compile below never
        // elaborated the constructor at all and a drift in its arity or
        // spelling would have passed unnoticed — the same class of hole the
        // `BI_forall` arity bug shipped through.
        "Hor ",
        "T_app ",
        "T_local ",
        "HA_ex",
        // The universal binder, reached only by a `forall` block nested inside
        // an existential context — `spec_quantifier_alternation.inf` and the
        // two narrow fixtures are its only producers, so without them `coqc`
        // would never elaborate the `Hall` Definition and a drift in it would
        // pass unnoticed — the hole this needle list exists to keep closed.
        "Hall ",
        "HA_has_type ",
        // The declared value domain a narrow slot is quantified over, which
        // rides in the same conjunct as the width guard above. `HA_has_type`
        // alone cannot stand in for it: a slot whose declaration admits every
        // value of its class states only its width, so deleting the domain
        // emission outright leaves every needle before this point satisfied
        // while the obligations it protects go back to ranging a `u8` over all
        // of `i32`.
        //
        // Each needle is a contiguous form that names no slot, so it holds
        // wherever in a specification the narrow introduction sits. The first
        // is the grouped guard of a narrow universal *binder*, entire — the
        // variable a binder introduces is relative index 0 inside its own
        // guard at every nesting depth, which is what makes the whole
        // width-and-domain pair spellable as one substring. The other two are
        // the halves of a signed pair: the sign-extending widths take a lower
        // bound as well as an upper one, and the lower one is the only
        // comparison the corpus emits with a constant *left* operand.
        //
        // What these pin is the shape, not its provenance — a source
        // comparison written to the same spelling would satisfy them. The
        // fixtures that produce them are `spec_narrow_uzumaki.inf` and
        // `spec_narrow_abi.inf`, whose own comments record which position each
        // obligation covers.
        //
        // `spec_narrow_discharge.inf` is the third, and is here for a reason
        // this gate cannot itself deliver: generated proof skeletons already
        // end in `Admitted.`, so it establishes type-checking but can no more
        // tell a correct bound from a false one than establish a proof's truth
        // or closure. That fixture's two obligations are discharged for real
        // against wasm-verifier
        // (`theories/examples/Issue357NarrowDomainExample.v`), where the proof
        // stops closing if either bound is dropped or loosened by one. Its
        // presence here keeps the emitted text and the discharged text from
        // drifting apart silently.
        "HA_and (HA_has_type (T_lvar 0) T_i32) (HA_not (term_eq (T_relop T_i32 \
         (Relop_i (ROI_lt SX_U)) (T_lvar 0)",
        "(Relop_i (ROI_le SX_S)) (T_const (Vi32 (-128)))",
        "(Relop_i (ROI_lt SX_S)) (T_lvar 0) (T_const (Vi32 128))",
        "BT_valtype (Some",
        // The reachability grammar, in its applied forms: the kind-selected
        // theorems, the partition list's type ascription, and a record field
        // (one stands in for all four — a record literal spells them
        // together). Absent needles here would let the kind branch in the
        // emitter rot while every forall-only fixture stayed green.
        "ValidExistsSpec ",
        "ValidUniqueSpec ",
        "list reachability_spec",
        "reach_payload",
        // The 128-bit layer, in applied forms: a pinned operator result, each
        // division form with its witness pairs, a comparison under either
        // polarity, and the three leaf operands that are not pairs. A witness
        // pair is typed under its own binders, so the pair's guard is pinned
        // as one form too. `spec_wide_integers.inf` and
        // `spec_wide_fast_path.inf` are the producers.
        "W_def WB_",
        "W_div_u (",
        "W_rem_u (",
        "W_div_s (",
        "W_rem_s (",
        "W_true (W_rel WR_",
        "W_false (W_rel WR_",
        "(W_const ",
        "(W_ext SX_",
        "(W_ext32 SX_",
        "HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) \
         T_i64) (HA_and (W_",
    ];

    /// Every `Binop_i` spelling the obligation printer can write, in the order
    /// `core/wasm-to-v/src/hassert_print.rs` matches them.
    ///
    /// The obligation printer and the instruction translator are two separate
    /// emitters with two separate per-operator match arms, and this list is the
    /// first one's. It is deliberately not derived from [`INTEGER_BINOPS`]: the
    /// `hassert` term language has no rotate, because the source language has no
    /// rotate operator to build one from, so the two lists differ by exactly the
    /// two rotates and saying so explicitly is clearer than a filter.
    ///
    /// A spelling absent from every emitted `.v` is a spelling `coqc` never
    /// elaborates, which is the hole this list exists to keep closed (#401): the
    /// arm could be renamed or given the wrong arity and the gate would still
    /// pass. Adding an arm to the printer means adding a fixture that produces
    /// it, not just a row here.
    const OBLIGATION_BINOPS: &[&str] = &[
        "BOI_add",
        "BOI_sub",
        "BOI_mul",
        "(BOI_div SX_S)",
        "(BOI_div SX_U)",
        "(BOI_rem SX_S)",
        "(BOI_rem SX_U)",
        "BOI_and",
        "BOI_or",
        "BOI_xor",
        "BOI_shl",
        "(BOI_shr SX_S)",
        "(BOI_shr SX_U)",
    ];

    /// Every `Relop_i` spelling the obligation printer can write. Unlike the
    /// binops this is the same set the instruction translator carries — see
    /// [`OBLIGATION_BINOPS`] for why the two are still listed separately.
    const OBLIGATION_RELOPS: &[&str] = &[
        "ROI_eq",
        "ROI_ne",
        "(ROI_lt SX_S)",
        "(ROI_lt SX_U)",
        "(ROI_gt SX_S)",
        "(ROI_gt SX_U)",
        "(ROI_le SX_S)",
        "(ROI_le SX_U)",
        "(ROI_ge SX_S)",
        "(ROI_ge SX_U)",
    ];

    /// The two integer widths every operator arm is duplicated across, in both
    /// emitters. `T_i32` and `T_i64` select different arms, so a spelling is
    /// only covered once it has been elaborated at both.
    const NUMBER_TYPES: &[&str] = &["T_i32", "T_i64"];

    /// WASM integer binary operators, each paired with the `Binop_i` spelling
    /// the *instruction* translator must print for it.
    ///
    /// This drives both halves of
    /// [`instruction_surface_type_checks_against_vendored_stub`]: the mnemonic
    /// builds the WAT that produces the instruction, the spelling is the needle
    /// that must come back. Deriving the fixture and the expectation from one
    /// table is what makes the coverage claim total — a new arm in the
    /// translator that nobody adds here produces no instruction and matches no
    /// needle, so it cannot quietly appear covered.
    ///
    /// `rotl`/`rotr` are the reason this list is not reachable from `.inf` at
    /// all: Inference has no rotate operator, so the only producer for those two
    /// arms is a hand-assembled module.
    const INTEGER_BINOPS: &[(&str, &str)] = &[
        ("add", "BOI_add"),
        ("sub", "BOI_sub"),
        ("mul", "BOI_mul"),
        ("div_s", "(BOI_div SX_S)"),
        ("div_u", "(BOI_div SX_U)"),
        ("rem_s", "(BOI_rem SX_S)"),
        ("rem_u", "(BOI_rem SX_U)"),
        ("and", "BOI_and"),
        ("or", "BOI_or"),
        ("xor", "BOI_xor"),
        ("shl", "BOI_shl"),
        ("shr_s", "(BOI_shr SX_S)"),
        ("shr_u", "(BOI_shr SX_U)"),
        ("rotl", "BOI_rotl"),
        ("rotr", "BOI_rotr"),
    ];

    /// WASM integer comparisons, paired with the `Relop_i` spelling the
    /// instruction translator must print. Used exactly like [`INTEGER_BINOPS`].
    const INTEGER_RELOPS: &[(&str, &str)] = &[
        ("eq", "ROI_eq"),
        ("ne", "ROI_ne"),
        ("lt_s", "(ROI_lt SX_S)"),
        ("lt_u", "(ROI_lt SX_U)"),
        ("gt_s", "(ROI_gt SX_S)"),
        ("gt_u", "(ROI_gt SX_U)"),
        ("le_s", "(ROI_le SX_S)"),
        ("le_u", "(ROI_le SX_U)"),
        ("ge_s", "(ROI_ge SX_S)"),
        ("ge_u", "(ROI_ge SX_U)"),
    ];

    #[test]
    fn shared_generator_preserves_existing_output() {
        let golden_path = exists_spec_golden_path();
        let existing = std::fs::read_to_string(&golden_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", golden_path.display()));
        let shared = generate_v("rocq_exists_spec.inf", "rocq_exists_spec");

        assert_eq!(
            shared,
            existing,
            "shared generator output drifted from the pre-extraction golden {}",
            golden_path.display(),
        );
    }

    /// One generated module this suite hands to `coqc`.
    struct GatedModule {
        /// The fixture file for a corpus entry, the module name for a
        /// hand-assembled one. Only a failure message reads it.
        source: &'static str,
        /// The name the translator was given; also the `.v` basename written
        /// into the work directory.
        module: &'static str,
        /// Exactly the translator output handed to `coqc`, including direct
        /// admissions for unfinished generated proofs.
        v: String,
    }

    /// The hand-assembled gated modules. Each is a WASM module written directly
    /// rather than compiled from `.inf`, reaching contract shapes Inference
    /// codegen cannot produce. [`Self::ContractNamedFunctions`] is the
    /// exception: Inference could name a function after each of its names but
    /// `i32` and `i64`, its type keywords, but it names one after every name
    /// the stub declares, a set read from the stub at test time that no
    /// fixture could keep in step with.
    ///
    /// A closed enum rather than a list of names: the match in
    /// [`HandbuiltModule::build`] is exhaustive, so a member cannot be added
    /// without a builder and a gate cannot ask for a module that does not
    /// exist. [`Self::ALL`] is the one part still written twice, and forgetting
    /// a member there is caught downstream rather than by the compiler — an
    /// unlisted member is a member [`gated_modules`] does not compile, so
    /// whichever declarations it was written to produce come back unproduced
    /// from [`every_stub_declaration_has_a_producer`].
    ///
    /// That net only catches a member that is the sole producer of some
    /// declaration. [`Self::HostileNames`] and [`Self::ContractNamedFunctions`]
    /// exist for the names they carry, not the constructors they use, so their
    /// gates check their membership directly.
    #[derive(Clone, Copy)]
    enum HandbuiltModule {
        ForeignSegments,
        ModuleSurface,
        InstructionSurface,
        Obligations,
        Reachability,
        HostileNames,
        ContractNamedFunctions,
    }

    impl HandbuiltModule {
        /// Every member, in gate order.
        const ALL: &'static [Self] = &[
            Self::ForeignSegments,
            Self::ModuleSurface,
            Self::InstructionSurface,
            Self::Obligations,
            Self::Reachability,
            Self::HostileNames,
            Self::ContractNamedFunctions,
        ];

        /// The name the translator is given; also the `.v` basename and the
        /// work-directory label.
        fn module_name(self) -> &'static str {
            match self {
                Self::ForeignSegments => "foreign_segments",
                Self::ModuleSurface => "module_surface",
                Self::InstructionSurface => "instruction_surface",
                Self::Obligations => "handbuilt_obligations",
                Self::Reachability => "handbuilt_reachability",
                Self::HostileNames => "hostile_names",
                Self::ContractNamedFunctions => "contract_named_functions",
            }
        }

        /// Builds this member. The only place a hand-assembled [`GatedModule`]
        /// is constructed, so the per-shape gate below and [`gated_modules`]
        /// cannot be looking at different text for the same member.
        fn build(self) -> GatedModule {
            let module = self.module_name();
            let v = match self {
                Self::ForeignSegments => translate_wat(module, FOREIGN_SEGMENTS_WAT),
                Self::ModuleSurface => translate_wat(module, MODULE_SURFACE_WAT),
                Self::InstructionSurface => translate_wat(module, &instruction_surface_wat()),
                Self::Obligations => handbuilt_obligations_v(module),
                Self::Reachability => handbuilt_reachability_v(module),
                Self::HostileNames => translate_wat(module, &HostileNames::FULL.wat()),
                Self::ContractNamedFunctions => contract_named_functions_v(module),
            };
            GatedModule {
                source: module,
                module,
                v,
            }
        }
    }

    /// Proof-mode `.v` for every corpus fixture: [`CORPUS`] in order, then
    /// [`LINKED_CORPUS`].
    fn corpus_modules() -> Vec<GatedModule> {
        CORPUS
            .iter()
            .map(|&(source, module)| GatedModule {
                source,
                module,
                v: generate_v(source, module),
            })
            .chain(
                LINKED_CORPUS
                    .iter()
                    .map(|&(source, module, externals, ref options)| GatedModule {
                        source,
                        module,
                        v: generate_linked_v(source, module, externals, options),
                    }),
            )
            .collect()
    }

    #[test]
    fn selected_producer_sources_occur_exactly_once_in_corpus() {
        for source in [
            "rocq_prime_bounded_example.inf",
            "rocq_false_certificate.inf",
            "spec_narrow_discharge.inf",
        ] {
            assert_eq!(
                CORPUS
                    .iter()
                    .filter(|(candidate, _)| *candidate == source)
                    .count(),
                1,
                "selected producer `{source}` must occur exactly once in CORPUS"
            );
        }
    }

    /// The stub gate must hand `coqc` the translator's raw proof skeleton, not
    /// a test-side rewrite. `with_spec.inf` is the first corpus producer and
    /// has both the unconditional module theorem and its per-spec theorem, so
    /// one direct comparison covers each ordinary generated proof family.
    #[test]
    fn corpus_gate_hands_coqc_raw_direct_admission_output() {
        let gated = corpus_modules()
            .into_iter()
            .find(|module| module.source == "with_spec.inf")
            .expect("with_spec.inf is a Rocq corpus fixture");
        let raw = generate_v("with_spec.inf", "with_spec");

        assert_eq!(
            gated.v, raw,
            "the coqc gate must receive raw translator output, without a test-side proof rewrite",
        );
        const OPEN_PROOF_SKELETON: &str = "Proof.\n  (* TODO: fill the proof *)\nAdmitted.\n";
        assert!(
            raw.contains(OPEN_PROOF_SKELETON),
            "the raw translator output must carry a direct-admission skeleton:\n{raw}",
        );
        assert!(
            !raw.lines().any(|line| line.trim() == "Qed."),
            "the raw translator output must not close an unfinished proof with `Qed.`:\n{raw}",
        );
    }

    /// Every module this suite compiles with `coqc`: the whole corpus plus every
    /// hand-assembled module.
    ///
    /// This is the producer set [`every_stub_declaration_has_a_producer`]
    /// measures the vendored stub against, and "produced" is only worth
    /// anything if the producing module is one `coqc` elaborates. That audit
    /// therefore compiles this whole list itself, rather than trusting the
    /// per-shape gates below to have compiled it — a gate that is deleted,
    /// `#[ignore]`d or short-circuited can no longer leave the audit certifying
    /// coverage nobody checked.
    ///
    /// What the list still relies on the gates for is *membership*: a future
    /// gate that builds its own module instead of taking one from here would be
    /// compiled by nobody but itself. That drift fails the audit rather than
    /// passing it — the module's declarations look unproduced — so the unsafe
    /// direction is closed and the remaining one is merely noisy.
    fn gated_modules() -> Vec<GatedModule> {
        let mut modules = corpus_modules();
        modules.extend(HandbuiltModule::ALL.iter().map(|&m| m.build()));
        modules
    }

    /// The vendored stub's `.v` files, as (namespace directory, module name),
    /// in the dependency order `_CoqProject` fixes: the stub is a two-namespace
    /// tree, `wasm/` (`Wasm.*`, the WASM datatypes) and `wasm_verifier/`
    /// (`WasmVerifier.*`, the assertion language and the proof obligations),
    /// and the second imports the first.
    ///
    /// [`compile_stub`] compiles exactly these files, and
    /// [`stub_declarations`] and [`stub_vocabulary`] parse exactly these files,
    /// so the coverage audit can never measure itself against a contract the
    /// gate does not compile.
    const STUB_MODULES: &[(&str, &str)] = &[
        ("wasm", "bytes"),
        ("wasm", "numerics"),
        ("wasm", "datatypes"),
        ("wasm", "host"),
        ("wasm_verifier", "Assertions"),
        ("wasm_verifier", "Verifier"),
        ("wasm_verifier", "Exists"),
        ("wasm_verifier", "Wide"),
    ];

    /// Physical path of the vendored stub directory, relative to this crate.
    fn stub_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("tests crate has a parent directory")
            .join("core")
            .join("wasm-to-v")
            .join("rocq-stub")
    }

    /// Resolves the `coqc` binary: `COQC` override first, else `coqc` on `PATH`.
    /// Returns `None` when no working `coqc` is reachable.
    fn find_coqc() -> Option<String> {
        let candidate = std::env::var("COQC").unwrap_or_else(|_| "coqc".to_string());
        let ok = Command::new(&candidate)
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        ok.then_some(candidate)
    }

    /// Runs `coqc -Q <work>/wasm Wasm -Q <work>/wasm_verifier WasmVerifier
    /// <file>` and returns combined stdout/stderr on failure. Both logical roots
    /// are mapped so the emitted `From Wasm …` / `From WasmVerifier …` imports
    /// resolve.
    fn coqc_compile(coqc: &str, work: &Path, file: &Path) -> Result<(), String> {
        let output = Command::new(coqc)
            .arg("-Q")
            .arg(work.join("wasm"))
            .arg("Wasm")
            .arg("-Q")
            .arg(work.join("wasm_verifier"))
            .arg("WasmVerifier")
            .arg(file)
            .output()
            .unwrap_or_else(|e| panic!("failed to spawn {coqc}: {e}"));
        if output.status.success() {
            return Ok(());
        }
        let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
        log.push_str(&String::from_utf8_lossy(&output.stderr));
        Err(log)
    }

    /// Copies the vendored stub into a private work directory and compiles both
    /// namespaces in `_CoqProject` dependency order, returning that directory.
    ///
    /// `coqc` writes `.vo` files next to their sources, so the read-only repo
    /// tree cannot be compiled in place; `label` additionally keeps two gates
    /// running concurrently in this binary out of each other's directory. On a
    /// failure the directory is deliberately kept so the rejected `.v` and the
    /// compiled stub are available for a manual `coqc` repro; a successful gate
    /// removes it, and the pre-clean below handles a stale leftover.
    fn compile_stub(coqc: &str, label: &str) -> PathBuf {
        let work = std::env::temp_dir().join(format!(
            "inference_rocq_typecheck_{}_{label}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(work.join("wasm")).expect("create work/wasm dir");
        std::fs::create_dir_all(work.join("wasm_verifier")).expect("create work/wasm_verifier dir");
        let src_stub = stub_dir();
        for (dir, module) in STUB_MODULES {
            let rel = format!("{dir}/{module}.v");
            std::fs::copy(
                src_stub.join(dir).join(format!("{module}.v")),
                work.join(&rel),
            )
            .unwrap_or_else(|e| panic!("copy stub {rel}: {e}"));
        }
        for (dir, module) in STUB_MODULES {
            let file = work.join(dir).join(format!("{module}.v"));
            if let Err(log) = coqc_compile(coqc, &work, &file) {
                panic!(
                    "vendored stub failed to compile ({dir}/{module}.v):\n{log}\n\
                     work dir kept for inspection: {}",
                    work.display()
                );
            }
        }
        work
    }

    /// The `module_func` definitions of an emitted `.v`, in the order the
    /// module record lists them — which is the order that fixes every `T_app`
    /// index, so a function's position here *is* the ordinal an obligation
    /// applying it must carry.
    fn module_func_names(v: &str) -> Vec<&str> {
        v.lines()
            .filter_map(|line| {
                line.strip_prefix("Definition ")?
                    .strip_suffix(" : module_func := {|")
            })
            .collect()
    }

    /// The obligation term of every `hassert` definition in an emitted `.v`, in
    /// order.
    ///
    /// The emitter prints one obligation per `Definition … : hassert :=`, and
    /// its whole term is the single line following that header. Reading the
    /// terms back this way lets an assertion be about an obligation's *root* —
    /// whether the claim is stated under an envelope or made bare — which a
    /// needle matched against the whole file cannot distinguish. The partition
    /// list is `: list hassert :=` and so is not one of these.
    fn obligation_terms(v: &str) -> Vec<&str> {
        let lines: Vec<&str> = v.lines().collect();
        lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.ends_with(" : hassert :="))
            .filter_map(|(at, _)| lines.get(at + 1).map(|term| term.trim()))
            .collect()
    }

    /// One `module_func` definition of an emitted `.v`, from its `Definition`
    /// line to the `|}.` closing it.
    ///
    /// A needle matched against a whole module says only that *something* in it
    /// has that shape, which is the wrong question whenever the claim is about
    /// one function — and a module large enough to be interesting usually has a
    /// second producer of any given constructor.
    fn module_func_body<'v>(v: &'v str, name: &str) -> &'v str {
        let opening = format!("Definition {name} : module_func := {{|");
        let start = v
            .find(&opening)
            .unwrap_or_else(|| panic!("no `module_func` named `{name}` in:\n{v}"));
        let body = &v[start..];
        let end = body
            .find("|}.")
            .unwrap_or_else(|| panic!("the definition of `{name}` is unterminated in:\n{v}"));
        &body[..end]
    }

    /// A stretch of emitted `.v` as a single line, every run of whitespace
    /// collapsed to one space.
    ///
    /// An instruction list prints one instruction per line, indented by nesting
    /// depth, so a needle spanning more than one instruction cannot be written
    /// as a literal — and baking the indentation into it would pin the
    /// printer's layout rather than the instruction sequence the needle is
    /// about.
    fn one_line(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The theorem names in an emitted `.v`, in declaration order.
    fn theorem_names(v: &str) -> Vec<&str> {
        v.lines()
            .filter_map(|line| {
                line.strip_prefix("Theorem ")?
                    .split_once(" :")
                    .map(|(name, _)| name)
            })
            .collect()
    }

    fn validate_producer_contract(
        v: &str,
        expected_payloads: &[&str],
        expected_theorems: &[&str],
    ) -> Result<(), String> {
        let actual_payloads = obligation_terms(v);
        if actual_payloads != expected_payloads {
            return Err(format!(
                "payloads differ:\nexpected: {expected_payloads:#?}\nactual: {actual_payloads:#?}"
            ));
        }

        let actual_theorems = theorem_names(v);
        if actual_theorems != expected_theorems {
            return Err(format!(
                "theorems differ:\nexpected: {expected_theorems:#?}\nactual: {actual_theorems:#?}"
            ));
        }
        Ok(())
    }

    const BOUNDED_PRIME_PAYLOADS: [&str; 1] = [
        "Himpl (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_local 0%N) (T_const (Vi32 2000000000))) (T_const (Vi32 0))))) (Himpl (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_gt SX_S)) (T_local 0%N) (T_const (Vi32 1))) (T_const (Vi32 0)))) (HA_and (Himpl (HA_not (term_eq (T_app 0 ((T_local 0%N) :: nil)) (T_const (Vi32 0)))) (Himpl (HA_and (HA_has_type (T_local 1%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_gt SX_S)) (T_local 1%N) (T_const (Vi32 1))) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 1%N) (T_local 0%N)) (T_const (Vi32 0)))))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_gt SX_S)) (T_binop T_i32 (Binop_i (BOI_rem SX_S)) (T_local 0%N) (T_local 1%N)) (T_const (Vi32 0))) (T_const (Vi32 0)))))) (Himpl (term_eq (T_app 0 ((T_local 0%N) :: nil)) (T_const (Vi32 0))) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i32) (HA_and (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_gt SX_S)) (T_lvar 0) (T_const (Vi32 1))) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_lvar 0) (T_local 0%N)) (T_const (Vi32 0))))) (term_eq (T_binop T_i32 (Binop_i (BOI_rem SX_S)) (T_local 0%N) (T_lvar 0)) (T_const (Vi32 0))))))))).",
    ];

    const BOUNDED_PRIME_THEOREMS: [&str; 2] = [
        "valid_rocq_prime_bounded_example",
        "valid_rocq_prime_bounded_example__prime_properties_bounded",
    ];

    const FALSE_CERTIFICATE_PAYLOADS: [&str; 1] =
        ["HA_not (term_eq (T_const (Vi32 0)) (T_const (Vi32 0)))."];

    const FALSE_CERTIFICATE_THEOREMS: [&str; 2] = [
        "valid_rocq_false_certificate",
        "valid_rocq_false_certificate__FalseCertificate",
    ];

    const NARROW_DISCHARGE_PAYLOADS: [&str; 2] = [
        "Himpl (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 0%N) (T_const (Vi32 256))) (T_const (Vi32 0))))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_U)) (T_local 0%N) (T_const (Vi32 255))) (T_const (Vi32 0)))).",
        "Himpl (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-128))) (T_local 0%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 128))) (T_const (Vi32 0)))))) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_ge SX_S)) (T_local 0%N) (T_const (Vi32 (-128)))) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_local 0%N) (T_const (Vi32 127))) (T_const (Vi32 0))))).",
    ];

    const NARROW_DISCHARGE_THEOREMS: [&str; 2] = [
        "valid_spec_narrow_discharge",
        "valid_spec_narrow_discharge__NarrowDischarge",
    ];

    #[test]
    fn producer_contract_validator_rejects_narrow_domain_guard_mutations() {
        let golden = std::fs::read_to_string(narrow_discharge_golden_path())
            .expect("read narrow-discharge golden");
        assert!(
            validate_producer_contract(
                &golden,
                &NARROW_DISCHARGE_PAYLOADS,
                &NARROW_DISCHARGE_THEOREMS,
            )
            .is_ok(),
            "the unmodified narrow golden must satisfy its independently derived contract"
        );

        let mutations = [
            (
                "remove the u8 domain guard",
                golden.replacen(
                    "(HA_and (HA_has_type (T_local 0%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 0%N) (T_const (Vi32 256))) (T_const (Vi32 0)))))",
                    "(HA_has_type (T_local 0%N) T_i32)",
                    1,
                ),
            ),
            (
                "change the u8 domain guard into the consequent",
                golden.replacen(
                    "(ROI_lt SX_U)) (T_local 0%N) (T_const (Vi32 256))",
                    "(ROI_le SX_U)) (T_local 0%N) (T_const (Vi32 255))",
                    1,
                ),
            ),
            (
                "misnest the u8 domain guard outside the root implication antecedent",
                golden.replacen(
                    NARROW_DISCHARGE_PAYLOADS[0],
                    "HA_and (HA_has_type (T_local 0%N) T_i32) (Himpl (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 0%N) (T_const (Vi32 256))) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_U)) (T_local 0%N) (T_const (Vi32 255))) (T_const (Vi32 0))))).",
                    1,
                ),
            ),
            (
                "remove the i8 lower domain guard",
                golden.replacen(
                    "(HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-128))) (T_local 0%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 128))) (T_const (Vi32 0))))))",
                    "(HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 128))) (T_const (Vi32 0))))",
                    1,
                ),
            ),
            (
                "change the i8 upper domain guard into the consequent",
                golden.replacen(
                    "(ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 128))",
                    "(ROI_le SX_S)) (T_local 0%N) (T_const (Vi32 127))",
                    1,
                ),
            ),
            (
                "misnest the i8 domain pair outside the root implication antecedent",
                golden.replacen(
                    NARROW_DISCHARGE_PAYLOADS[1],
                    "HA_and (HA_has_type (T_local 0%N) T_i32) (Himpl (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-128))) (T_local 0%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 128))) (T_const (Vi32 0))))) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_ge SX_S)) (T_local 0%N) (T_const (Vi32 (-128)))) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_local 0%N) (T_const (Vi32 127))) (T_const (Vi32 0))))).",
                    1,
                ),
            ),
        ];

        for (description, mutation) in mutations {
            assert_ne!(
                mutation, golden,
                "mutation did not alter the golden: {description}"
            );
            assert!(
                validate_producer_contract(
                    &mutation,
                    &NARROW_DISCHARGE_PAYLOADS,
                    &NARROW_DISCHARGE_THEOREMS,
                )
                .is_err(),
                "validator accepted mutation: {description}"
            );
        }
    }

    /// The floor under [`LINKED_CORPUS`]: every entry must actually reach the
    /// linker and come back with a merged body its obligation applies.
    ///
    /// Without this, deleting the whole block leaves every other gate green —
    /// `REQUIRED_CONSTRUCTS` is measured over the corpus concatenated, and each
    /// needle it lists is already produced by a single-file fixture, so the one
    /// thing these entries exist to cover is the one thing nothing measures.
    ///
    /// The application is checked by *index*, because neither half of the
    /// obvious pair of substrings ties one to the other. A `Definition` named
    /// after the logical module appears as soon as the merge runs at all, which
    /// the fixture's own executable `pub fn` forces regardless of what the
    /// obligation names; and a bare `T_app ` matches any application, which is
    /// exactly why `REQUIRED_CONSTRUCTS` cannot serve as this floor. A fixture
    /// whose spec applies a *local* helper satisfies both and carries zero
    /// linked coverage. The merged body's own ordinal is the one thing only a
    /// linked obligation produces.
    ///
    /// An entry that links under an adopting policy is held to a second claim:
    /// the library's own specification has to arrive in the gated module, under
    /// a key namespaced by the logical module. Nothing else here would notice a
    /// policy that quietly stopped adopting — the entry would keep linking, keep
    /// carrying a merged body, and keep passing, while the one shape it was
    /// added for stopped reaching `coqc`.
    #[test]
    fn linked_corpus_carries_a_merged_body() {
        assert!(
            !LINKED_CORPUS.is_empty(),
            "the linked corpus is the only place an obligation names a body the \
             compiler did not emit; an empty list silently drops that coverage"
        );
        for &(source, module, externals, ref options) in LINKED_CORPUS {
            let v = generate_linked_v(source, module, externals, options);
            let defined = module_func_names(&v);
            for external in externals {
                // The linker names a merged body `<logical module>::<field>`,
                // which `wasm-to-v` sanitizes into the `Definition` name; every
                // body spliced in from this external shares that prefix.
                let prefix = format!("{}_", external.logical_module.replace(['.', ':'], "_"));
                let merged: Vec<usize> = defined
                    .iter()
                    .enumerate()
                    .filter(|(_, name)| name.starts_with(&prefix))
                    .map(|(idx, _)| idx)
                    .collect();
                assert!(
                    !merged.is_empty(),
                    "{source}: no definition came from merging `{}`; the fixture is \
                     not exercising the link. Defined functions: {defined:?}",
                    external.logical_module
                );
                assert!(
                    merged
                        .iter()
                        .any(|idx| v.contains(&format!("T_app {idx} "))),
                    "{source}: merging `{}` produced bodies at record indices {merged:?}, \
                     and no obligation applies any of them — the entry claims linked \
                     coverage it does not have. Defined functions: {defined:?}",
                    external.logical_module
                );
                if options.external_specs == ExternalSpecPolicy::Adopt {
                    // An adopted specification's key is the logical module
                    // folded onto the library's own name for it, and the
                    // translator joins the module name onto that with `__`.
                    let adopted = format!("Definition {module}__{prefix}");
                    assert!(
                        v.lines().any(|line| line.starts_with(&adopted)
                            && line.contains("_specs : list hassert :=")),
                        "{source}: the link adopts the specifications of `{}`, and none arrived \
                         — no `{adopted}…_specs` in the gated module, so the entry is compiling \
                         a proof that states nothing the library claimed",
                        external.logical_module
                    );
                }
            }
        }
    }

    /// The toolchain entry's own floor: the forms it is credited with elaborating
    /// are the forms it is still emitting.
    ///
    /// [`linked_corpus_carries_a_merged_body`] holds every linked entry to
    /// carrying *a* merged body some obligation applies, which the
    /// Inference-built entry satisfies equally well. What only this entry can
    /// claim is that a foreign compiler chose the instructions, and nothing else
    /// measures that: `REQUIRED_CONSTRUCTS` is a needle list over the corpus
    /// concatenated, so it cannot distinguish a construct this fixture uniquely
    /// produces from the same construct emitted anywhere else.
    ///
    /// Without this, a `rustc` that lowered the clamp with a branch or unrolled
    /// the loop would leave the whole gate green while the entry's stated
    /// coverage quietly became false — and the artifact is regenerated by hand,
    /// so that day arrives with no code change to notice it by.
    ///
    /// The needles are applied *forms* rather than bare constructor names for the
    /// same reason. `BI_loop` alone is produced by any `while`; it is the result
    /// type on it that no Inference lowering emits.
    ///
    /// Two of the four forms are unproducible here and two are not, and the
    /// difference is worth keeping straight rather than letting the stronger
    /// claim cover them all. `BI_select` in any form and a `BI_loop` carrying a
    /// result type have no emitter arm at all — this compiler never selects, and
    /// its `while` lowering always writes `BT_valtype None`. `BI_cvtop` does now
    /// have one, an `as` conversion, and `spec_cast_conversions.inf` reaches it
    /// from source; what the needle pins here is the merged body, whose
    /// conversions another compiler chose.
    /// `BI_load T_i32 None (Ma 0%N 2%N)` is
    /// merely *absent from the corpus*: an ordinary `values[i]` emits exactly that
    /// form, so what that needle pins is the merged body's lowering staying put,
    /// not a shape only a foreign compiler can reach.
    ///
    /// The `BI_cvtop` pair is the reason this entry answers the question the
    /// numeric envelope was widened for. The conversions were admitted across the
    /// stub, translator, allow-list and feature gate, and until `mulhi` existed
    /// every module elaborating one was hand-assembled — the corpus could show
    /// the constructors were accepted, never that a real artifact containing them
    /// links and translates.
    ///
    /// Each needle is matched against the body it is about rather than the whole
    /// module, because module-wide the select needle is vacuous: the artifact
    /// carries *two* selects, the clamp's and the `n > 0 ? n : 0` guard opening
    /// the loop. A `rustc` that lowered the clamp with a branch — the drift this
    /// test names first — would leave the guard's select behind and keep a
    /// module-wide needle green.
    ///
    /// The application check is separate from and stricter than the shared floor:
    /// it demands an obligation about **each** merged body rather than any one of
    /// them, because a body nothing applies is elaborated without anything being
    /// claimed about it. Indices are read off the record rather than written down,
    /// so a reordering fails as a missing definition instead of a missing `T_app`.
    #[test]
    fn the_toolchain_entry_keeps_emitting_the_forms_it_is_credited_with() {
        const FIXTURE: &str = "spec_linked_toolchain.inf";

        let (source, module, externals, options) = LINKED_CORPUS
            .iter()
            .find(|(source, _, _, _)| *source == FIXTURE)
            .unwrap_or_else(|| {
                panic!(
                    "{FIXTURE} must stay a LINKED_CORPUS entry: it is the only module this \
                     gate compiles whose bodies a compiler other than this one selected"
                )
            });
        let v = generate_linked_v(source, module, externals, options);

        for (function, needle, what) in [
            (
                "rustlib_clamp_add",
                "BI_select None",
                "the clamp's branches were folded into a select, which this compiler's \
                 lowering never emits",
            ),
            (
                "rustlib_sum_n",
                "BI_loop (BT_valtype (Some (T_num T_i32)))",
                "a loop carrying a result type, where a `while` lowered here always \
                 emits `BT_valtype None`",
            ),
            (
                "rustlib_mulhi",
                "BI_cvtop T_i64 CVO_extend T_i32 (Some SX_S)",
                "the widening half of the 64-bit intermediate, which the foreign compiler \
                 chose rather than any `as` in this corpus",
            ),
            (
                "rustlib_mulhi",
                "BI_cvtop T_i32 CVO_wrap T_i64 None",
                "the narrowing half; the two travel together, and a lowering that dropped \
                 either would be computing something else",
            ),
            (
                "rustlib_sum_n",
                "BI_load T_i32 None (Ma 0%N 2%N)",
                "the Tier-B load off the caller's pointer; this form is elaborated by a \
                 hand-built module too, and what it pins here is that the merged body \
                 still reaches memory the way the fixture describes",
            ),
        ] {
            let body = module_func_body(&v, function);
            assert!(
                body.contains(needle),
                "`{function}` in {FIXTURE} no longer emits `{needle}` — {what}. The \
                 artifact was most likely regenerated with a toolchain that lowers it \
                 differently: either update this needle or record that the entry's \
                 coverage changed. That body was:\n{body}"
            );
        }

        let defined = module_func_names(&v);
        for name in ["rustlib_clamp_add", "rustlib_mulhi", "rustlib_sum_n"] {
            let index = defined
                .iter()
                .position(|candidate| *candidate == name)
                .unwrap_or_else(|| panic!("{FIXTURE} must merge `{name}`; it defines {defined:?}"));
            assert!(
                v.contains(&format!("T_app {index} ")),
                "{FIXTURE} merges `{name}` at record index {index} and no obligation \
                 applies it, so its instructions are elaborated while nothing is claimed \
                 about them:\n{v}"
            );
        }
    }

    /// The `.v` for one [`LINKED_CORPUS`] entry, looked up by fixture name.
    ///
    /// The lookup is what holds a per-entry gate to the entry still being in the
    /// list: a test that generated the fixture itself would keep passing after
    /// the entry was deleted, having stopped measuring anything the gate
    /// compiles.
    fn linked_corpus_entry_v(fixture: &str) -> String {
        let (source, module, externals, options) = LINKED_CORPUS
            .iter()
            .find(|(source, _, _, _)| *source == fixture)
            .unwrap_or_else(|| {
                panic!("{fixture} must stay a LINKED_CORPUS entry for this gate to measure it")
            });
        generate_linked_v(source, module, externals, options)
    }

    /// The one `reach_payload` in a single-obligation reachability module.
    ///
    /// The payload is emitted on one line, and requiring exactly one is what
    /// makes a needle over it an assertion about *this* fixture's obligation
    /// rather than about whichever obligation happened to carry the shape.
    fn sole_reach_payload<'v>(v: &'v str, fixture: &str) -> &'v str {
        let payloads: Vec<&str> = v
            .lines()
            .filter(|line| line.contains("reach_payload := "))
            .collect();
        assert_eq!(
            payloads.len(),
            1,
            "{fixture} must state exactly one reachability obligation; found {}:\n{v}",
            payloads.len()
        );
        payloads[0]
    }

    /// The `mod_funcs` ordinal of the body merged in from `mathlib`.
    ///
    /// Read off the record rather than written down, so a reordering fails as a
    /// missing definition instead of quietly moving what an index means.
    fn merged_mathlib_index(v: &str, fixture: &str) -> usize {
        let defined = module_func_names(v);
        defined
            .iter()
            .position(|name| *name == "mathlib_double")
            .unwrap_or_else(|| {
                panic!("{fixture} must merge `mathlib::double`; it defines {defined:?}\n{v}")
            })
    }

    /// The `exists` entry's own floor: its reachability payload applies a body
    /// the compiler never emitted.
    ///
    /// [`linked_corpus_carries_a_merged_body`] holds every linked entry to
    /// carrying *a* merged body some obligation applies, which this entry would
    /// satisfy through its executable `twice` alone. What only this entry can
    /// claim is that the merged ordinal reaches a *reachability* payload —
    /// `rocq_exists_spec.inf` produces the same `ValidExistsSpec` grammar with
    /// every application naming a function from its own translation unit, so
    /// neither `ValidExistsSpec` nor a bare `T_app` distinguishes the two.
    ///
    /// The pairing is the content: a reachability predicate quantifies a module
    /// runtime, whose construction needs an empty import list, and a module that
    /// calls an external has one only after the merge. A regression that stopped
    /// merging would leave an unsatisfiable import; one that stopped resolving
    /// the applied symbol onto the merged body would leave the payload naming
    /// something else.
    #[test]
    fn the_exists_entry_applies_a_merged_body_in_its_reachability_payload() {
        const FIXTURE: &str = "spec_linked_exists.inf";

        let v = linked_corpus_entry_v(FIXTURE);
        let index = merged_mathlib_index(&v, FIXTURE);
        let payload = sole_reach_payload(&v, FIXTURE);

        assert!(
            payload.contains(&format!("T_app {index} ")),
            "{FIXTURE} merges `mathlib::double` at record index {index}, and its \
             reachability payload applies something else — the entry claims linked \
             coverage of the `exists` kind that it does not have. That payload \
             was:\n{payload}"
        );
        assert!(
            v.contains(
                "Theorem valid_exists_spec_linked_exists__ReachableExtern : \
                 ValidExistsSpec spec_linked_exists \
                 spec_linked_exists__ReachableExtern__ex_specs."
            ),
            "the payload must be consumed by a `ValidExistsSpec` theorem; the two \
             reachability kinds select different predicates, so a payload landing \
             in the other partition is not this entry's coverage:\n{v}"
        );
    }

    /// The `unique` entry's own floor, and not a copy of the `exists` one: the
    /// two kinds are gathered into different partitions and consumed by
    /// different predicates, so a merged ordinal reaching an `__ex_specs`
    /// payload says nothing about one reaching a `__uq_specs` payload.
    #[test]
    fn the_unique_entry_applies_a_merged_body_in_its_reachability_payload() {
        const FIXTURE: &str = "spec_linked_unique.inf";

        let v = linked_corpus_entry_v(FIXTURE);
        let index = merged_mathlib_index(&v, FIXTURE);
        let payload = sole_reach_payload(&v, FIXTURE);

        assert!(
            payload.contains(&format!("T_app {index} ")),
            "{FIXTURE} merges `mathlib::double` at record index {index}, and its \
             reachability payload applies something else — the entry claims linked \
             coverage of the `unique` kind that it does not have. That payload \
             was:\n{payload}"
        );
        assert!(
            v.contains(
                "Theorem valid_unique_spec_linked_unique__UniqueExtern : \
                 ValidUniqueSpec spec_linked_unique \
                 spec_linked_unique__UniqueExtern__uq_specs."
            ),
            "the payload must be consumed by a `ValidUniqueSpec` theorem; the two \
             reachability kinds select different predicates, so a payload landing \
             in the other partition is not this entry's coverage:\n{v}"
        );
    }

    /// The realization entry's own floor: `HA_app_ok` names a merged body.
    ///
    /// `spec_bounds_realization.inf` in [`CORPUS`] already emits `HA_app_ok`, so
    /// the bare atom is not coverage of anything linked, and the shared floor
    /// reads `T_app` rather than `HA_app_ok` — an entry whose obligation only
    /// *applied* the merged body would satisfy it while claiming nothing about
    /// that body terminating. The ordinal is the whole assertion: realization is
    /// a total-correctness judgment, and this is the only place the corpus makes
    /// one about foreign code. Both needles are read off the fixture's single
    /// obligation term rather than the whole file, which is what makes the
    /// second one a claim that realization and application travel together: a
    /// module stating them in two separate obligations satisfies a whole-file
    /// needle for each while claiming neither about the other.
    #[test]
    fn the_realization_entry_claims_a_merged_body_is_realized() {
        const FIXTURE: &str = "spec_linked_app_ok.inf";

        let v = linked_corpus_entry_v(FIXTURE);
        let index = merged_mathlib_index(&v, FIXTURE);
        let terms = obligation_terms(&v);
        assert_eq!(
            terms.len(),
            1,
            "{FIXTURE} must state exactly one obligation for the needles below to \
             be about it rather than about whichever obligation carried the \
             shape; found {}:\n{v}",
            terms.len()
        );
        let term = terms[0];

        assert!(
            term.contains(&format!("HA_app_ok {index} ")),
            "{FIXTURE} merges `mathlib::double` at record index {index} and no \
             obligation claims that application is realized, so the merged body is \
             elaborated with nothing said about it terminating:\n{term}"
        );
        assert!(
            term.contains(&format!("T_app {index} ")),
            "the realization atom and the application travel together in this \
             fixture; without the second the obligation would claim the call \
             completes while claiming nothing about what it computes. Both are \
             read off the one obligation term, so a fixture that split them \
             across two obligations fails here:\n{term}"
        );
    }

    /// Each obligation of `spec_cast_conversions.inf`, as printed, states the
    /// conversion its executable function performs: a wrap, a sign and a zero
    /// extension, a mask, a sign-extending shift pair over a wrap, and the
    /// operand itself for a change of signedness at one width — each compared
    /// at the target's class with the call whose result it claims.
    ///
    /// The whole term is pinned, not a needle, so a conversion that drifted to
    /// the other extension, lost its re-narrowing or moved to the other side of
    /// the equality fails here even though `coqc` would still elaborate it.
    #[test]
    fn the_cast_fixture_prints_one_conversion_per_obligation() {
        const FIXTURE: &str = "spec_cast_conversions.inf";
        let v = generate_v(FIXTURE, "spec_cast_conversions");
        let functions = module_func_names(&v);
        let call = |name: &str| {
            let index = functions
                .iter()
                .position(|f| *f == name)
                .unwrap_or_else(|| panic!("no `module_func` named `{name}` in:\n{v}"));
            format!("(T_app {index} ((T_local 0%N) :: nil))")
        };
        let guard = |class: &str| format!("HA_has_type (T_local 0%N) {class}");
        let claim = |guard_class: &str, class: &str, function: &str, converted: &str| {
            format!(
                "Himpl ({}) (HA_not (term_eq (T_relop {class} (Relop_i ROI_eq) {} ({converted})) \
                 (T_const (Vi32 0)))).",
                guard(guard_class),
                call(function)
            )
        };
        let expected = [
            claim(
                "T_i64",
                "T_i32",
                "low_word",
                "T_cvtop T_i32 CVO_wrap T_i64 None (T_local 0%N)",
            ),
            claim(
                "T_i32",
                "T_i64",
                "widen_signed",
                "T_cvtop T_i64 CVO_extend T_i32 (Some SX_S) (T_local 0%N)",
            ),
            claim(
                "T_i32",
                "T_i64",
                "widen_unsigned",
                "T_cvtop T_i64 CVO_extend T_i32 (Some SX_U) (T_local 0%N)",
            ),
            claim(
                "T_i32",
                "T_i32",
                "low_byte",
                "T_binop T_i32 (Binop_i BOI_and) (T_local 0%N) (T_const (Vi32 255))",
            ),
            claim(
                "T_i64",
                "T_i32",
                "low_signed_byte",
                "T_binop T_i32 (Binop_i (BOI_shr SX_S)) (T_binop T_i32 (Binop_i BOI_shl) \
                 (T_cvtop T_i32 CVO_wrap T_i64 None (T_local 0%N)) (T_const (Vi32 24))) \
                 (T_const (Vi32 24))",
            ),
            claim("T_i32", "T_i32", "reinterpret", "T_local 0%N"),
        ];
        assert_eq!(
            obligation_terms(&v),
            expected,
            "{FIXTURE}'s obligations drifted from the conversions its functions perform"
        );
    }

    #[test]
    fn corpus_type_checks_against_vendored_stub() {
        // 1. Generate every corpus module in-process.
        let generated = corpus_modules();

        // 2. Always-on guard: the corpus must keep exercising the proof surface,
        //    independent of whether `coqc` is present on this machine.
        let all: String = generated.iter().map(|m| m.v.as_str()).collect();
        for needle in REQUIRED_CONSTRUCTS {
            assert!(
                all.contains(needle),
                "corpus no longer emits `{needle}`; the coqc gate would stop \
                 covering it — add or fix a fixture in tests/test_data/inf/"
            );
        }

        // 3. The obligation printer's operator arms, each at both widths. This
        //    is the corpus's half of the #401 coverage: `T_binop`/`T_relop` come
        //    from a spec body and nothing else, so a hand-assembled WASM module
        //    cannot stand in for a fixture here the way it can for instructions.
        for (term, family, spellings) in [
            ("T_binop", "Binop_i", OBLIGATION_BINOPS),
            ("T_relop", "Relop_i", OBLIGATION_RELOPS),
        ] {
            for spelling in spellings {
                for width in NUMBER_TYPES {
                    let needle = format!("{term} {width} ({family} {spelling})");
                    assert!(
                        all.contains(&needle),
                        "no corpus fixture puts `{needle}` in an obligation, so `coqc` \
                         never elaborates that arm of the obligation printer and a \
                         rename or arity change in it would ship green — add a `spec` \
                         that produces it to tests/test_data/inf/"
                    );
                }
            }
        }

        // The obligation printer's conversion arm, all three instances. Like
        // the operators above, `T_cvtop` comes from a spec body and nothing
        // else.
        for needle in [
            "T_cvtop T_i32 CVO_wrap T_i64 None (",
            "T_cvtop T_i64 CVO_extend T_i32 (Some SX_S) (",
            "T_cvtop T_i64 CVO_extend T_i32 (Some SX_U) (",
        ] {
            assert!(
                all.contains(needle),
                "no corpus fixture puts `{needle}` in an obligation, so `coqc` never \
                 elaborates that arm of the obligation printer — add an `as` conversion to \
                 a `spec` in tests/test_data/inf/"
            );
        }

        // 4. The data-segment preamble line is conditional on a data segment:
        //    a module carries it exactly when its translation initializes
        //    memory, which for Inference codegen means a program whose bodies
        //    read an array or struct module constant. Pinning the equivalence
        //    keeps the preamble free of anything a module does not use, and
        //    keeps every data-free `.v` byte-identical to the output it had
        //    before byte literals gained a private delimiting key. At least one
        //    corpus module must carry a segment, so `coqc` elaborates the
        //    data path of the translation and not only its empty case.
        let line = "Local Delimit Scope Z_scope with Zst.";
        for m in &generated {
            let has_data = m.v.contains("moddata_init");
            assert_eq!(
                m.v.contains(line),
                has_data,
                "`{}`'s preamble must carry `{line}` exactly when the module has a data \
                 segment; got:\n{}",
                m.source,
                m.v
            );
        }
        assert!(
            generated.iter().any(|m| m.v.contains("MD_active 0%N")),
            "no corpus module carries a data segment, so `coqc` never elaborates one — \
             keep a fixture whose bodies read an array or struct module constant in \
             tests/test_data/inf/"
        );

        // 5. Always-on guard: Rocq definitions are not overloadable, so a module
        //    spelling one top-level name twice is refused outright and nothing in
        //    it elaborates. `Definition` and `Theorem` are the only binders the
        //    emitter writes. Checked here rather than left to the compile below,
        //    which is skipped wherever `coqc` is absent — a collision must not be
        //    invisible on those machines. `rocq_name_collisions.inf` is what gives
        //    this something to catch.
        for m in &generated {
            let mut seen = FxHashSet::default();
            for line in m.v.lines() {
                let Some(rest) = line
                    .strip_prefix("Definition ")
                    .or_else(|| line.strip_prefix("Theorem "))
                else {
                    continue;
                };
                let name = rest.split_whitespace().next().unwrap_or_default();
                assert!(
                    seen.insert(name),
                    "`{}` emits the top-level name `{name}` twice, so Rocq refuses \
                     the whole file with `already exists` and nothing in it \
                     elaborates:\n{}",
                    m.source,
                    m.v
                );
            }
        }

        // 6. The coqc compile is gated: real in CI, skipped locally when absent.
        let Some(coqc) = find_coqc() else {
            eprintln!(
                "skipped: coqc not found (set COQC or put coqc on PATH). \
                 Corpus generated and proof-surface coverage verified; \
                 type-checking against the vendored stub was not run."
            );
            return;
        };

        // 7. Compile the vendored stub once into a private temp dir.
        let work = compile_stub(&coqc, "corpus");

        // 8. Type-check every generated module against the compiled stub.
        for m in &generated {
            let v_path = work.join(format!("{}.v", m.module));
            std::fs::write(&v_path, &m.v).unwrap_or_else(|e| panic!("write {}: {e}", m.source));
            if let Err(log) = coqc_compile(&coqc, &work, &v_path) {
                panic!(
                    "coqc rejected proof-mode output for `{}` against the \
                     vendored Wasm stub:\n{log}\n\
                     work dir kept for inspection: {}",
                    m.source,
                    work.display()
                );
            }
        }

        let _ = std::fs::remove_dir_all(&work);
    }

    /// The WAT for [`foreign_segments_type_check_against_vendored_stub`]: two
    /// `br_table`s (explicit targets with a distinct default, and a default-only
    /// table), all three element modes across both item forms (bare function
    /// indexes and `ref.func` initializer expressions), and active and passive
    /// data segments.
    ///
    /// The passive segment spans the whole byte range and both halves of the
    /// contract's own hex notation block: the two extremes, so a spelling that
    /// only works for the printable middle fails here, and `0x12`/`0x1f`, which
    /// straddle the twelve-value gap that block leaves — `0x12` inside it,
    /// `0x1f` outside. The bytes are all written the same way, and the fixture
    /// is what proves that split makes no difference to the spelling.
    const FOREIGN_SEGMENTS_WAT: &str = r#"
        (module
          (type (;0;) (func (param i32) (result i32)))
          (table (;0;) 4 4 funcref)
          (memory (;0;) 1)
          (elem (;0;) (i32.const 0) func 0 1)
          (elem (;1;) declare func 1)
          (elem (;2;) funcref (item ref.func 0))
          (data (;0;) (i32.const 0) "hi")
          (data (;1;) "\00\12\1f\ff")
          (func (;0;) (type 0) (param i32) (result i32)
            block
              block
                local.get 0
                br_table 0 1 1
              end
              block
                local.get 0
                br_table 0
              end
            end
            local.get 0)
          (func (;1;) (type 0) (param i32) (result i32)
            local.get 0))
        "#;

    /// A handcrafted foreign module carrying the element, data, and `br_table`
    /// shapes Inference codegen never produces.
    ///
    /// Element segments (in all three modes and both item forms), data segments,
    /// and `br_table` reach the translator only from foreign or statically-linked
    /// `.wasm`, so no `.inf` fixture can drive them into the corpus gate above.
    /// That is how three terms the proof contract has no constructor for stayed
    /// emitted, and how data-byte spelling stayed unmodelled on the *stub* side
    /// (#346). A byte is now written one way for every value, as the `encode`
    /// application the contract's hex notations abbreviate, because those
    /// notations expand to arithmetic over bare numerals that read as `nat`
    /// wherever `Z_scope` is closed. This fixture's data bytes cover the range
    /// extremes and both halves of that notation block, so a spelling that
    /// varied with either would fail here. This gate assembles the constructs
    /// directly as WASM and runs the same public `wasm_to_v` entry the corpus
    /// uses.
    ///
    /// `br_table`'s default label deserves its own arm: it is a separate
    /// immediate that the explicit-target list never contains, and a table whose
    /// list is empty (`br_table 0`) is valid WASM carrying nothing else.
    #[test]
    fn foreign_segments_type_check_against_vendored_stub() {
        let module = HandbuiltModule::ForeignSegments.build();
        let v = &module.v;

        // Teeth without `coqc`: the exact terms the contract accepts.
        for needle in [
            "BI_br_table (0%N :: 1%N :: nil) 1%N",
            "BI_br_table nil 0%N",
            "ME_active 0%N",
            "ME_declarative",
            "ME_passive",
            "(BI_ref_func 0%N :: nil)",
            "(BI_ref_func 1%N :: nil)",
            "moddata_init := (encode 104%Zst) :: (encode 105%Zst) :: nil",
            "moddata_init := (encode 0%Zst) :: (encode 18%Zst) :: (encode 31%Zst) \
             :: (encode 255%Zst) :: nil",
            "MD_active 0%N",
            "MD_passive",
            // The `encode` applications above spell their argument with a
            // private key, because mathcomp's algebra library delimits its own
            // `int_scope` with `Z`. `coqc` below proves the claim and the
            // spelling elaborate under vanilla Rocq; surviving the mathcomp
            // rebinding is what the key exists for.
            "Local Delimit Scope Z_scope with Zst.\n",
        ] {
            assert!(
                v.contains(needle),
                "the foreign module must emit `{needle}`; got:\n{v}"
            );
        }

        // Spellings the contract cannot elaborate: an element mode written into
        // the field that holds initializer expressions, and `BI_br_table`
        // applied to fewer arguments than it takes.
        for retired in ["ME_functions", "ME_declared", "BI_br_table ::"] {
            assert!(
                !v.contains(retired),
                "`{retired}` is not a term the proof contract accepts; got:\n{v}"
            );
        }

        // No byte reaches the `.v` in a hex notation, and no preamble opens the
        // scope those notations live in. The contract declares 244 of them, and
        // every one whose spelling carries a digit `A` .. `F` expands to
        // arithmetic that reads as `nat` from a module leaving `Z_scope`
        // closed, so the backend refuses it while this stub — whose own
        // `encode` is opaque — would not. Ruling out all 256 spellings rather
        // than the ones this fixture's bytes happen to have keeps the gate
        // independent of which bytes the segments carry.
        for value in 0..=u8::MAX {
            let notation = format!("#{value:02X}");
            assert!(
                !v.contains(&notation),
                "`{notation}` is a hex byte notation, and none of them \
                 elaborate against the contract's `encode`; got:\n{v}"
            );
        }
        assert!(
            !v.contains("Open Scope byte_scope."),
            "no emitted term is written in `byte_scope`, so the preamble must \
             not open it; got:\n{v}"
        );

        type_check_with_coqc(
            &module,
            "Foreign module generated and its element, data and `br_table` \
             shapes verified",
        );
    }

    /// Assembles a hand-written WAT module and drives it through the same public
    /// `wasm_to_v` entry the corpus uses, with no explicit spec or obligation
    /// maps.
    ///
    /// Building the module from text rather than from codegen is what makes the
    /// hand-assembled gates possible at all: it reaches constructs Inference
    /// never emits, and it produces a `.wasm` with no embedded
    /// `inference.hspecs` section for an explicit map to contradict.
    fn translate_wat(module_name: &str, wat: &str) -> String {
        let bytes = wat::parse_str(wat)
            .unwrap_or_else(|e| panic!("`{module_name}` fixture assembles: {e}"));
        let empty: FxHashMap<String, Vec<u32>> = FxHashMap::default();
        let empty_hspecs = inference::HSpecMap::default();
        inference::wasm_to_v(module_name, &bytes, &empty, &empty_hspecs)
            .unwrap_or_else(|e| panic!("wasm_to_v failed for `{module_name}`: {e}"))
    }

    /// Compiles one gated module against a freshly built copy of the vendored
    /// stub, or skips with a message when `coqc` is unavailable.
    ///
    /// Taking a whole [`GatedModule`] rather than a loose name and string keeps
    /// a gate pointed at the same text [`gated_modules`] collects: the only
    /// hand-assembled `GatedModule` builder is [`HandbuiltModule::build`], so a
    /// gate reaches its module through a variant rather than by assembling one
    /// of its own. The module name doubles as the private work directory's
    /// label, so concurrently running gates in this binary never share one, and
    /// `covered` completes the skip line so a local run says exactly which half
    /// of the gate did and did not happen.
    fn type_check_with_coqc(module: &GatedModule, covered: &str) {
        type_check_with_coqc_suffix(module, "", covered);
    }

    /// [`type_check_with_coqc`], with `suffix` appended to the file `coqc`
    /// compiles. `module.v` itself stays the raw translator output that
    /// [`gated_modules`] hands the audit and the real-library lane; only this
    /// compile sees the suffix, which opens with [`ORACLE_MARKER`].
    fn type_check_with_coqc_suffix(module: &GatedModule, suffix: &str, covered: &str) {
        let Some(coqc) = find_coqc() else {
            eprintln!(
                "skipped: coqc not found (set COQC or put coqc on PATH). \
                 {covered}; type-checking against the vendored stub was not run."
            );
            return;
        };
        let work = compile_stub(&coqc, module.module);
        let v_path = work.join(format!("{}.v", module.module));
        std::fs::write(&v_path, format!("{}{suffix}", module.v))
            .unwrap_or_else(|e| panic!("write {}.v: {e}", module.module));
        if let Err(log) = coqc_compile(&coqc, &work, &v_path) {
            panic!(
                "coqc rejected `{}`'s `.v` against the vendored Wasm stub:\n{log}\n\
                 work dir kept for inspection: {}",
                module.module,
                work.display()
            );
        }
        let _ = std::fs::remove_dir_all(&work);
    }

    // ------------------------------------------------- large data segments (#557)

    /// A module whose one active data segment holds `len` bytes of a pattern
    /// that visits every byte value.
    fn data_segment_wat(len: usize) -> String {
        let mut data = String::with_capacity(len * 3);
        for i in 0..len {
            data.push_str(&format!("\\{:02x}", (i * 37) % 256));
        }
        format!(
            "(module\n  (memory 2)\n  (data (i32.const 0) \"{data}\")\n  \
             (func (export \"f\") (result i32) i32.const 1))"
        )
    }

    /// The stack `coqc` gets by default on Linux and macOS, in KiB. A proof
    /// artifact has to load under it: a downstream prover does not raise it.
    const DEFAULT_STACK_KIB: u32 = 8192;

    /// The most bytes one `::` chain of a `moddata_init` may hold, restated
    /// from the translator's crate-private `DATA_CHUNK_BYTES`.
    const DATA_CHUNK_BYTES: usize = 4096;

    /// A 64 KiB data segment is split into short chains, and the split form
    /// type-checks under the default stack.
    ///
    /// `moddata_init` used to be one right-nested chain, a `(encode k%Zst) ::`
    /// per byte on a single line. A `coqc` built on OCaml 4 recurses once per
    /// element of such a chain on the system stack, so a segment of 32 KiB or
    /// more ended in `Error: Stack overflow.` under the default 8 MB stack,
    /// and the `.v` could be loaded by nobody who had not raised the limit.
    ///
    /// The chain-length assertion is the part that fails without the fix on
    /// every machine. A `coqc` built on OCaml 5 keeps its own stack and
    /// accepts the long chain, so on such a machine the compile below checks
    /// that the split form elaborates to a `list byte`, not the overflow.
    #[cfg(unix)]
    #[test]
    fn a_large_data_segment_type_checks_under_the_default_stack() {
        let module_name = "large_data_segment";
        let v = translate_wat(module_name, &data_segment_wat(65_536));
        // For measuring the artifact under another `coqc`: keeps the `.v`.
        if let Ok(dir) = std::env::var("INFERENCE_KEEP_LARGE_DATA_V") {
            std::fs::write(Path::new(&dir).join(format!("{module_name}.v")), &v)
                .expect("write the kept .v");
        }
        let longest = v
            .lines()
            .map(|line| line.matches("(encode ").count())
            .max()
            .unwrap_or(0);
        assert!(
            longest <= DATA_CHUNK_BYTES,
            "the longest `::` chain holds {longest} bytes; more than {DATA_CHUNK_BYTES} is \
             not known to fit a default `coqc` stack"
        );
        assert_eq!(
            v.matches("(encode ").count(),
            65_536,
            "every byte of the segment is emitted once"
        );

        let Some(coqc) = find_coqc() else {
            eprintln!(
                "skipped: coqc not found (set COQC or put coqc on PATH). \
                 A 64 KiB data segment was translated; type-checking it under \
                 the default stack was not run."
            );
            return;
        };
        let work = compile_stub(&coqc, module_name);
        let v_path = work.join(format!("{module_name}.v"));
        std::fs::write(&v_path, &v).expect("write the .v");
        let output = Command::new("sh")
            .arg("-c")
            .arg(format!(
                "ulimit -s {DEFAULT_STACK_KIB} && exec \"$0\" -Q \"$1/wasm\" Wasm \
                 -Q \"$1/wasm_verifier\" WasmVerifier \"$2\""
            ))
            .arg(&coqc)
            .arg(&work)
            .arg(&v_path)
            .output()
            .unwrap_or_else(|e| panic!("failed to spawn sh for {coqc}: {e}"));
        assert!(
            output.status.success(),
            "coqc rejected a 64 KiB data segment under a {DEFAULT_STACK_KIB} KiB stack:\n{}{}\n\
             work dir kept for inspection: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
            work.display()
        );
        let _ = std::fs::remove_dir_all(&work);
    }

    /// A module named `List` with a function named `app` keeps its long data
    /// segment readable.
    ///
    /// Inside `List.v` the emitted `Definition app : module_func` is itself
    /// `List.app`, and it comes before the module record. Joining the chains
    /// with `List.app` therefore applied a `module_func` to two lists, and
    /// `coqc` refused the file. The chains are joined by a name no emitted
    /// definition can take.
    #[test]
    fn a_split_data_segment_is_not_captured_by_a_function_named_app() {
        let module_name = "List";
        let wat = data_segment_wat(2 * DATA_CHUNK_BYTES)
            .replace("(func (export \"f\")", "(func $app (export \"app\")");
        let v = translate_wat(module_name, &wat);
        assert!(
            v.contains("Definition app : module_func"),
            "the fixture's function is emitted as `app`"
        );
        assert!(
            v.contains("Init.Datatypes.app (") && !v.contains("List.app"),
            "the chains are joined by a name this file's own `app` cannot capture"
        );
        let Some(coqc) = find_coqc() else {
            eprintln!(
                "skipped: coqc not found (set COQC or put coqc on PATH). \
                 A module `List` with a function `app` and a split data segment was \
                 translated; type-checking it was not run."
            );
            return;
        };
        let work = compile_stub(&coqc, module_name);
        let v_path = work.join(format!("{module_name}.v"));
        std::fs::write(&v_path, &v).expect("write the .v");
        let output = Command::new(&coqc)
            .arg("-Q")
            .arg(work.join("wasm"))
            .arg("Wasm")
            .arg("-Q")
            .arg(work.join("wasm_verifier"))
            .arg("WasmVerifier")
            .arg(&v_path)
            .output()
            .unwrap_or_else(|e| panic!("failed to spawn {coqc}: {e}"));
        assert!(
            output.status.success(),
            "coqc rejected module `List` with a function `app` and a split data segment:\n{}{}\n\
             work dir kept for inspection: {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
            work.display()
        );
        let _ = std::fs::remove_dir_all(&work);
    }

    // -------------------------------------------------- the real-library lane

    /// Names an executable invoked as `<exe> <file.v>`, exiting zero when that
    /// file type-checks against the REAL coq-wasm and wasm-verifier libraries.
    ///
    /// The indirection is deliberate. Where those libraries are checked out, how
    /// they were built, which Coq built them and whether a container hop is
    /// involved all stay outside this repository, so none of it is recorded here
    /// or in a log this repository could publish. `ci/real-library-coqc.sh` is a
    /// reference implementation of the contract.
    const REAL_LIBRARY_ORACLE: &str = "INFERENCE_WASM_VERIFIER_COQC";

    /// How much of an oracle failure reaches the log.
    ///
    /// A real `coqc` rejection quotes the library it checked against: the term it
    /// refused, and that term's type read out of the private library's own
    /// source. The whole output is written to a file beside the rejected `.v`;
    /// one bounded line reaches the log, which says which module broke and
    /// roughly how without republishing the library that rejected it.
    const ORACLE_ERROR_WIDTH: usize = 160;

    fn real_library_oracle() -> Option<String> {
        std::env::var(REAL_LIBRARY_ORACLE)
            .ok()
            .filter(|oracle| !oracle.is_empty())
    }

    /// Runs the oracle on one file, returning its combined output on rejection.
    fn run_oracle(oracle: &str, file: &Path) -> Result<(), String> {
        let output = Command::new(oracle)
            .arg(file)
            .output()
            .unwrap_or_else(|e| panic!("failed to spawn {REAL_LIBRARY_ORACLE}=`{oracle}`: {e}"));
        if output.status.success() {
            return Ok(());
        }
        let mut log = String::from_utf8_lossy(&output.stdout).into_owned();
        log.push_str(&String::from_utf8_lossy(&output.stderr));
        Err(log)
    }

    /// Files a rejection: the whole output to `<work>/<label>.log`, and a bounded
    /// one-line summary back to the caller.
    fn file_rejection(log: &str, work: &Path, label: &str) -> String {
        let path = work.join(format!("{label}.log"));
        let written = std::fs::write(&path, log).is_ok();
        let first_error = log
            .lines()
            .find(|line| line.trim_start().starts_with("Error:"))
            .unwrap_or("(the oracle failed without an `Error:` line)")
            .trim();
        let clipped: String = first_error.chars().take(ORACLE_ERROR_WIDTH).collect();
        let ellipsis = if first_error.chars().count() > ORACLE_ERROR_WIDTH {
            " ..."
        } else {
            ""
        };
        let where_full = if written {
            path.display().to_string()
        } else {
            "(the full output could not be written)".to_string()
        };
        format!("{label}: {clipped}{ellipsis} [full output: {where_full}]")
    }

    /// Establishes that the oracle is the real library, before a single verdict
    /// from it is believed.
    ///
    /// Without this, `INFERENCE_WASM_VERIFIER_COQC=/usr/bin/true` reports every
    /// module green and the lane certifies nothing at all. The positive control
    /// names `HA_pto` and `ktrue`: both exist in the real
    /// `WasmVerifier.Assertions`, and neither is declared by the vendored stub,
    /// so an oracle that accepts it is not quietly the stub either. The negative
    /// control names a constructor no library declares, so an oracle that accepts
    /// everything fails here.
    fn probe_real_library_oracle(oracle: &str, work: &Path) {
        const POSITIVE: &str = "From WasmVerifier Require Import Assertions.\n\
                                Check HA_pto.\n\
                                Check ktrue.\n";
        const NEGATIVE: &str = "From WasmVerifier Require Import Assertions.\n\
                                Check HA_definitely_not_a_real_constructor.\n";
        let positive = work.join("provenance_positive.v");
        std::fs::write(&positive, POSITIVE).expect("write the positive provenance control");
        if let Err(log) = run_oracle(oracle, &positive) {
            panic!(
                "{REAL_LIBRARY_ORACLE}=`{oracle}` rejected the positive provenance control, \
                 so it is not the real wasm-verifier library and this lane would have \
                 certified nothing. {}",
                file_rejection(&log, work, "provenance_positive")
            );
        }
        let negative = work.join("provenance_negative.v");
        std::fs::write(&negative, NEGATIVE).expect("write the negative provenance control");
        assert!(
            run_oracle(oracle, &negative).is_err(),
            "{REAL_LIBRARY_ORACLE}=`{oracle}` accepted a module naming a constructor no \
             library declares, so it is a stand-in that passes everything rather than an \
             oracle; every verdict it gave would be meaningless"
        );
    }

    /// Type-checks every gated module against the real libraries.
    ///
    /// This is the lane the vendored stub stands in for. The stub encodes the
    /// contract as the emitter writes it, and `rocq_stub_drift` holds that
    /// encoding to the real declarations, but only compiling the emitted `.v`
    /// against the libraries themselves closes the gap between "the stub accepts
    /// this" and "the prover will".
    ///
    /// It compiles the same [`gated_modules`] list the stub lane does, and
    /// asserts element-wise that it compiled every one: a lane that quietly
    /// filtered the list would report a green run over a smaller set, which is
    /// the shape of false green this suite exists to remove.
    #[test]
    fn the_real_libraries_type_check_every_gated_module() {
        let Some(oracle) = real_library_oracle() else {
            eprintln!(
                "skipped: {REAL_LIBRARY_ORACLE} is unset. NOT established by this run: that \
                 any emitted module type-checks against the real coq-wasm and wasm-verifier \
                 libraries. Every other gate in this suite consulted only the vendored \
                 signature stub in core/wasm-to-v/rocq-stub/."
            );
            return;
        };
        let work =
            std::env::temp_dir().join(format!("inference_real_library_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).expect("create the real-library work directory");
        probe_real_library_oracle(&oracle, &work);

        let modules = gated_modules();
        let expected: Vec<&str> = modules.iter().map(|module| module.module).collect();
        let mut compiled: Vec<&str> = Vec::new();
        let mut rejected: Vec<String> = Vec::new();
        for module in &modules {
            let path = work.join(format!("{}.v", module.module));
            std::fs::write(&path, &module.v)
                .unwrap_or_else(|e| panic!("write {}.v: {e}", module.module));
            if let Err(log) = run_oracle(&oracle, &path) {
                rejected.push(file_rejection(&log, &work, module.module));
            }
            compiled.push(module.module);
        }

        assert_eq!(
            compiled, expected,
            "the real-library lane compiled a different set of modules than it was given"
        );
        assert!(
            rejected.is_empty(),
            "the real libraries rejected {} of {} gated module(s):\n  - {}\n\
             work dir kept for inspection: {}",
            rejected.len(),
            expected.len(),
            rejected.join("\n  - "),
            work.display()
        );
        eprintln!(
            "real libraries: pass={} fail=0 ({} module(s) type-checked at the pin)",
            compiled.len(),
            expected.len()
        );
        let _ = std::fs::remove_dir_all(&work);
    }

    /// A handcrafted module carrying the import, export, global and `start`
    /// surface Inference codegen never produces.
    ///
    /// Inference emits no `start` section and no exported table, memory or
    /// global. It does emit an import section — one entry per bound `extern
    /// fn`, `wasm_codegen_emit_import_section` in
    /// `core/wasm-codegen/src/compiler.rs` — but none of those survive to the
    /// translator: the static-merge linker is fail-closed on imports
    /// (`LinkError::UnsatisfiedImport` in `core/wasm-linker/src/lib.rs`), and
    /// `infc` links before it translates and aborts on a link failure, so `-v`
    /// is only ever handed a module whose imports are already merged away. That
    /// left `MID_func`/`MID_table`/`MID_mem`/`MID_global`, `MED_table`/
    /// `MED_mem`/`MED_global`, `MUT_const` and `modstart_func` with no producer
    /// anywhere in the gate and `coqc` never elaborated one (#401).
    /// `MID_table` is what that costs: it takes a whole `table_type` while its
    /// neighbour `MID_mem` takes a bare `limits`, the emitter applied it to a
    /// bare `limits` too, and nothing type-checked the result.
    ///
    /// Both mutabilities appear at both an import and a definition, because
    /// `MUT_const`/`MUT_var` are chosen in two unrelated places — the global
    /// section and the import descriptor.
    ///
    /// The index arithmetic is the other half. An imported function occupies
    /// index 0, so the module's one defined function is index 1 everywhere it is
    /// named: the `start` section and the function export both carry the shifted
    /// value, while `T_app` obligations use the unshifted `mod_funcs` position.
    /// Confusing the two numbering schemes is a live hazard the corpus cannot
    /// expose, since every corpus module has zero imports and the two coincide.
    /// Table, memory and global export indices are not remapped at all — they
    /// arrive already counting the imports — which is why the exported *defined*
    /// const global is `MED_global 2%N` and not `0%N`.
    #[test]
    fn module_surface_type_checks_against_vendored_stub() {
        let module = HandbuiltModule::ModuleSurface.build();
        let v = &module.v;

        for needle in [
            // Every import descriptor. `MID_func` carries a *type* index, the
            // other three carry the described type itself.
            r#"Mi "env" "imported_fn" (MID_func 1%N)"#,
            "MID_table {|tt_limits := {|lim_min := 1%N; lim_max := None|}; \
             tt_elem_type := T_funcref|}",
            "MID_mem {|lim_min := 1%N; lim_max := Some(2%N)|}",
            "MID_global {|tg_mut := MUT_const; tg_t := T_num T_i32|}",
            "MID_global {|tg_mut := MUT_var; tg_t := T_num T_i64|}",
            // Every export descriptor, at the indices described above.
            r#"Me "exported_table" (MED_table 0%N)"#,
            r#"Me "exported_mem" (MED_mem 0%N)"#,
            r#"Me "exported_const_global" (MED_global 2%N)"#,
            r#"Me "exported_mut_global" (MED_global 3%N)"#,
            r#"Me "exported_fn" (MED_func 1%N)"#,
            "mod_start := Some {|modstart_func := 1%N|}",
            // Defined globals, both mutabilities. The initializer list is
            // formatted raggedly, so only the constructor prefix is pinned.
            "Mg MUT_const (T_num T_i32) (",
            "Mg MUT_var (T_num T_i64) (",
            // A call whose callee is an import, the operand form the corpus's
            // import-free modules cannot produce.
            "BI_call 0%N ::",
        ] {
            assert!(
                v.contains(needle),
                "the module-surface fixture must emit `{needle}`; got:\n{v}"
            );
        }

        for wrong in [
            // The two descriptors' payloads swapped. `MID_table` applied to a
            // bare `limits` is the defect this fixture was written for; the
            // mirror is what a mechanical "fix" in the other direction looks
            // like.
            "MID_table {|lim_min",
            "MID_mem {|tt_limits",
            // A defined global renumbered from zero, as if the export index
            // shared the function remap. Both exported globals are defined, so
            // neither may name an imported slot.
            "MED_global 0%N",
            "MED_global 1%N",
            // `start` and the function export renumbered into `mod_funcs`
            // space, which is the numbering `T_app` uses and these must not.
            "modstart_func := 0%N",
            "MED_func 0%N",
        ] {
            assert!(
                !v.contains(wrong),
                "`{wrong}` is not a term the proof contract accepts; got:\n{v}"
            );
        }

        type_check_with_coqc(
            &module,
            "Module-surface fixture generated and its import, export, global \
             and start shapes verified",
        );
    }

    /// The WAT for [`module_surface_type_checks_against_vendored_stub`]: every
    /// import and export descriptor, both global mutabilities at both an import
    /// and a definition, and a `start` section.
    const MODULE_SURFACE_WAT: &str = r#"
        (module
          (type $void (func))
          (type $i2i (func (param i32) (result i32)))
          (import "env" "imported_fn" (func $imported_fn (type $i2i)))
          (import "env" "imported_table" (table $imported_table 1 funcref))
          (import "env" "imported_mem" (memory $imported_mem 1 2))
          (import "env" "imported_const_global" (global $imported_const_global i32))
          (import "env" "imported_mut_global" (global $imported_mut_global (mut i64)))
          (global $const_global i32 (i32.const 7))
          (global $mut_global (mut i64) (i64.const 8))
          (export "exported_table" (table $imported_table))
          (export "exported_mem" (memory $imported_mem))
          (export "exported_const_global" (global $const_global))
          (export "exported_mut_global" (global $mut_global))
          (export "exported_fn" (func $entry))
          (start $entry)
          (func $entry (type $void)
            i32.const 1
            call $imported_fn
            drop
            nop))
        "#;

    /// A handcrafted module carrying the instruction surface Inference codegen
    /// never reaches, plus the complete integer operator matrix.
    ///
    /// Inference has no rotate operator, no reference types, no `select`, no
    /// table, no `unreachable`, and its memory access is confined to the shapes
    /// its own lowering emits — so roughly half of the translator's per-operator
    /// match arms had no producer and were never elaborated (#401). A WAT module
    /// reaches all of them, and reaches them through the same public entry the
    /// corpus uses.
    ///
    /// The operator matrix is generated from [`INTEGER_BINOPS`] and
    /// [`INTEGER_RELOPS`] rather than written out: the same table supplies the
    /// mnemonic that produces each instruction and the spelling that must come
    /// back, so no arm can be listed as covered without a producer behind it.
    /// Both widths are emitted because the translator matches `i32` and `i64`
    /// in separate arms with separately-written strings.
    ///
    /// The load and store forms are the other bulk of it. Twelve loads and seven
    /// stores each pair a storage width with — on the loads — a sign extension,
    /// and every one is a distinct arm printing a distinct `Tp_i8`/`Tp_i16`/
    /// `Tp_i32` and `SX_S`/`SX_U` combination that only a hand-written module
    /// can request.
    ///
    /// The eight width-changing operators are here for the same reason and are
    /// the corpus's only producer of `Unop_extend`: Inference codegen narrows
    /// sub-i32 values with shifts and masks and never emits a sign-extension
    /// operator. An `as` conversion emits the three width conversions, and
    /// `spec_cast_conversions.inf` holds each, but only this module puts all
    /// eight beside one another. They also
    /// split across two constructors along a line the WASM mnemonics obscure —
    /// the five `extendN_s` are unops, the three `wrap`/`extend_i32` are cvtops —
    /// which is exactly the kind of shape only elaboration settles.
    #[test]
    fn instruction_surface_type_checks_against_vendored_stub() {
        let module = HandbuiltModule::InstructionSurface.build();
        let v = &module.v;

        // The complete operator matrix, both emitters' widths.
        for (instruction, family, spellings) in [
            ("BI_binop", "Binop_i", INTEGER_BINOPS),
            ("BI_relop", "Relop_i", INTEGER_RELOPS),
        ] {
            for (mnemonic, spelling) in spellings {
                for width in NUMBER_TYPES {
                    let needle = format!("{instruction} {width} ({family} {spelling})");
                    assert!(
                        v.contains(&needle),
                        "the generated `{mnemonic}` at {width} must translate to \
                         `{needle}`; got:\n{v}"
                    );
                }
            }
        }

        for needle in [
            // Instructions with no Inference source form at all.
            "BI_unreachable ::",
            "BI_select None ::",
            "BI_ref_is_null ::",
            "BI_ref_func 0%N ::",
            // A block whose type is a type-section index rather than a single
            // value type. Only a multi-value or parameterized signature forces
            // it; anything spellable as a valtype is collapsed to `BT_valtype`.
            "BI_block (BT_id 1%N)",
            "BI_nop ::",
            "BI_drop ::",
            "BI_return ::",
            // Locals carry a name-section annotation when the module names
            // them, so the comment is part of the emitted text.
            "BI_local_get 0%N (*narrow*) ::",
            "BI_local_set 2%N (*spill*) ::",
            "BI_local_tee 2%N (*spill*) ::",
            "BI_global_get 0%N ::",
            "BI_global_set 0%N ::",
            // All twelve integer loads: the two full-width forms, then every
            // narrow width at both sign extensions.
            "BI_load T_i32 None (Ma 0%N 2%N)",
            "BI_load T_i64 None (Ma 0%N 3%N)",
            "BI_load T_i32 (Some (Tp_i8, SX_S)) (Ma 0%N 0%N)",
            "BI_load T_i32 (Some (Tp_i8, SX_U)) (Ma 0%N 0%N)",
            "BI_load T_i32 (Some (Tp_i16, SX_S)) (Ma 0%N 1%N)",
            "BI_load T_i32 (Some (Tp_i16, SX_U)) (Ma 0%N 1%N)",
            "BI_load T_i64 (Some (Tp_i8, SX_S)) (Ma 0%N 0%N)",
            "BI_load T_i64 (Some (Tp_i8, SX_U)) (Ma 0%N 0%N)",
            "BI_load T_i64 (Some (Tp_i16, SX_S)) (Ma 0%N 1%N)",
            "BI_load T_i64 (Some (Tp_i16, SX_U)) (Ma 0%N 1%N)",
            "BI_load T_i64 (Some (Tp_i32, SX_S)) (Ma 0%N 2%N)",
            "BI_load T_i64 (Some (Tp_i32, SX_U)) (Ma 0%N 2%N)",
            // All seven stores. A store has no sign extension, so its narrow
            // forms carry a bare `Tp_*` where the load carries a pair — two
            // shapes one arm could easily be written into.
            "BI_store T_i32 None (Ma 0%N 2%N)",
            "BI_store T_i64 None (Ma 0%N 3%N)",
            "BI_store T_i32 (Some Tp_i8) (Ma 0%N 0%N)",
            "BI_store T_i32 (Some Tp_i16) (Ma 0%N 1%N)",
            "BI_store T_i64 (Some Tp_i8) (Ma 0%N 0%N)",
            "BI_store T_i64 (Some Tp_i16) (Ma 0%N 1%N)",
            "BI_store T_i64 (Some Tp_i32) (Ma 0%N 2%N)",
            // Unary and test operators at both widths.
            "BI_unop T_i32 (Unop_i UOI_clz)",
            "BI_unop T_i32 (Unop_i UOI_ctz)",
            "BI_unop T_i32 (Unop_i UOI_popcnt)",
            "BI_unop T_i64 (Unop_i UOI_clz)",
            "BI_unop T_i64 (Unop_i UOI_ctz)",
            "BI_unop T_i64 (Unop_i UOI_popcnt)",
            "BI_testop T_i32 TO_eqz",
            "BI_testop T_i64 TO_eqz",
            // Sign extension. The contract spells it as a unop carrying a bare
            // `N`, not as a conversion — the same `BI_unop` constructor as
            // `clz`/`ctz`/`popcnt` above, with a different operator family. The
            // argument is the source width in BITS; see
            // `sign_extension_widths_are_bit_counts_not_byte_counts`.
            "BI_unop T_i32 (Unop_extend 8%N)",
            "BI_unop T_i32 (Unop_extend 16%N)",
            "BI_unop T_i64 (Unop_extend 8%N)",
            "BI_unop T_i64 (Unop_extend 16%N)",
            "BI_unop T_i64 (Unop_extend 32%N)",
            // The three integer-to-integer conversions, and the only three
            // well-typed `BI_cvtop` instances the contract has: `cvtop_valid`
            // admits `CVO_wrap` at `(i32, i64, None)` and `CVO_extend` at
            // `(i64, i32, Some sx)` and nothing else.
            "BI_cvtop T_i32 CVO_wrap T_i64 None",
            "BI_cvtop T_i64 CVO_extend T_i32 (Some SX_S)",
            "BI_cvtop T_i64 CVO_extend T_i32 (Some SX_U)",
            // Memory operators, including the bulk forms and the passive
            // segment they read from.
            "BI_memory_size ::",
            "BI_memory_grow ::",
            "BI_memory_copy ::",
            "BI_memory_fill ::",
            "BI_memory_init 1%N ::",
            "BI_data_drop 1%N ::",
            "MD_active 0%N",
            "MD_passive",
            // Table operators against both element types.
            "BI_table_get 0%N ::",
            "BI_table_set 0%N ::",
            "BI_table_fill 0%N ::",
            "BI_table_grow 0%N ::",
            "BI_table_size 0%N ::",
            "BI_table_size 1%N ::",
            // `call_indirect` takes two immediates, the type and the table.
            "BI_call_indirect 1%N 0%N ::",
            // Reference types in a signature, a table type and a global type —
            // the three places `T_ref` is written, by three different arms.
            "Tf (T_ref T_funcref :: T_ref T_externref :: nil) (nil)",
            "Mt {|lim_min := 2%N; lim_max := Some(2%N)|} T_funcref",
            "Mt {|lim_min := 1%N; lim_max := None|} T_externref",
            "Mg MUT_const (T_ref T_funcref) (",
        ] {
            assert!(
                v.contains(needle),
                "the instruction-surface fixture must emit `{needle}`; got:\n{v}"
            );
        }

        for wrong in [
            // `BI_select` takes an `option (list value_type)`; dropping the
            // immediate is exactly the #230 arity class.
            "BI_select ::",
            // The test operator is `TO_eqz`, alone among the operator families
            // in not carrying an `I`. Its three siblings are `BOI_`/`ROI_`/
            // `UOI_`-prefixed, which is what makes the typo plausible.
            "TOI_eqz",
            // Width dropped from the operators that take one.
            "BI_testop TO_eqz",
            "BI_unop (Unop_i",
            // `call_indirect` reduced to a single immediate.
            "BI_call_indirect 1%N ::",
            // A load's storage width and sign extension written as separate
            // arguments instead of the pair the contract takes.
            "BI_load T_i32 (Tp_i8",
            "BI_load T_i64 (Tp_i32",
            // A store given the load's pair shape.
            "BI_store T_i32 (Some (Tp_i8",
            // Sign extension written as a conversion — the misclassification
            // that grouped these five with `BI_cvtop` in the first place. Both
            // spellings below are what that mistake produces: the whole
            // instruction as a cvtop, and the operator wrapped in `Unop_i`
            // (which takes a `unop_i`, not an `N`).
            "BI_cvtop T_i32 CVO_extend T_i32",
            "Unop_i (Unop_extend",
            // `BI_cvtop` with its two number types collapsed to one, the arity
            // slip a four-argument constructor invites. `cvtop_valid` rejects
            // both, and the source type is what distinguishes wrap from extend.
            "BI_cvtop T_i32 CVO_wrap None",
            "BI_cvtop T_i64 CVO_extend (Some",
            // `CVO_extend` without its sign, and `CVO_wrap` with one. The
            // contract requires `sx` on exactly one of the two.
            "CVO_extend T_i32 None",
            "CVO_wrap T_i64 (Some",
        ] {
            assert!(
                !v.contains(wrong),
                "`{wrong}` is not a term the proof contract accepts; got:\n{v}"
            );
        }

        type_check_with_coqc(
            &module,
            "Instruction-surface fixture generated and its operator, memory, \
             table and reference shapes verified",
        );
    }

    /// `Unop_extend`'s argument is the source width in **bits**, and this is the
    /// only test that can say so.
    ///
    /// **Do not delete this as redundant with the gate above.** That was checked,
    /// not assumed: emitting `Unop_extend 1%N` was measured against this repo's
    /// `coqc`, and the resulting `.v` **compiled clean**. Only the byte
    /// comparison below caught it. The gate is structurally incapable of
    /// catching an argument-*value* error in this constructor — it proves a term
    /// elaborates, never that the term means what the instruction means —
    /// so these two literal comparisons (here and
    /// `sign_extension_operators_translate_with_bit_widths` in
    /// `core/wasm-to-v/src/lib.rs`) are the entire guard.
    ///
    /// `Unop_extend 1` type-checks just as
    /// well as `Unop_extend 8` — the model's `unop_type_agree` ignores the
    /// argument entirely — while its `app_unop` divides the argument by eight
    /// before extending, so a byte count denotes a zero-bit extension: the
    /// constant zero, for every input, at every one of the five opcodes. Every
    /// obligation written over such a body is provable and false.
    ///
    /// So the convention is pinned by byte comparison, in both directions: the
    /// bit spellings must be present, and the byte spellings they would collapse
    /// to must be absent. Absence is the load-bearing half — a wrong constant is
    /// a well-formed term no amount of elaboration objects to.
    #[test]
    fn sign_extension_widths_are_bit_counts_not_byte_counts() {
        let v = HandbuiltModule::InstructionSurface.build().v;

        for bits in ["Unop_extend 8%N", "Unop_extend 16%N", "Unop_extend 32%N"] {
            assert!(
                v.contains(bits),
                "the instruction-surface fixture must emit `{bits}`; got:\n{v}"
            );
        }
        for bytes in ["Unop_extend 1%N", "Unop_extend 2%N", "Unop_extend 4%N"] {
            assert!(
                !v.contains(bytes),
                "`{bytes}` is a byte count where the proof contract takes a bit \
                 width. It elaborates, satisfies the model's typing side \
                 condition, and denotes a constant-zero extension — so no `coqc` \
                 gate can catch it and this assertion is the only guard:\n{v}"
            );
        }
    }

    /// The WAT for [`instruction_surface_type_checks_against_vendored_stub`].
    ///
    /// `$ops` collects the instructions that need surrounding module state — a
    /// memory, two tables of different element types, a mutable global, an
    /// active and a passive data segment. `$arith` is generated from the
    /// operator tables. `$identity` exists to be the target of `ref.func`,
    /// `call` and `call_indirect`, and the element segment declares it so
    /// `ref.func` validates.
    fn instruction_surface_wat() -> String {
        let mut arith = String::new();
        for (width, operand) in [("i32", "local.get $narrow"), ("i64", "local.get $wide")] {
            for (mnemonic, _) in INTEGER_BINOPS.iter().chain(INTEGER_RELOPS.iter()) {
                arith.push_str(&format!("{operand}\n{operand}\n{width}.{mnemonic}\ndrop\n"));
            }
        }
        format!(
            r#"
            (module
              (type $void (func))
              (type $i2i (func (param i32) (result i32)))
              (type $refs (func (param funcref externref)))
              (table $funcs 2 2 funcref)
              (table $externs 1 externref)
              (memory 1 4)
              (global $counter (mut i32) (i32.const 0))
              (global $fnref funcref (ref.func $identity))
              (data $active (i32.const 0) "hi")
              (data $passive "\00\ff")
              (elem (i32.const 0) func $identity)

              (func $identity (type $i2i)
                local.get 0)

              (func $ref_params (type $refs)
                local.get 0
                ref.is_null
                drop)

              (func $arith (param $narrow i32) (param $wide i64)
                {arith})

              (func $ops (param $narrow i32) (result i32) (local $wide i64) (local $spill i32)
                nop
                i32.const 1
                drop
                local.get $narrow
                i32.const 2
                local.get $narrow
                select
                local.set $spill
                local.get $narrow
                local.tee $spill
                drop

                local.get $narrow
                block (type $i2i)
                end
                drop

                global.get $counter
                global.set $counter

                i32.const 0
                i32.load
                drop
                i32.const 0
                i64.load
                drop
                i32.const 0
                i32.load8_s
                drop
                i32.const 0
                i32.load8_u
                drop
                i32.const 0
                i32.load16_s
                drop
                i32.const 0
                i32.load16_u
                drop
                i32.const 0
                i64.load8_s
                drop
                i32.const 0
                i64.load8_u
                drop
                i32.const 0
                i64.load16_s
                drop
                i32.const 0
                i64.load16_u
                drop
                i32.const 0
                i64.load32_s
                drop
                i32.const 0
                i64.load32_u
                drop

                i32.const 0
                i32.const 1
                i32.store
                i32.const 0
                i64.const 1
                i64.store
                i32.const 0
                i32.const 1
                i32.store8
                i32.const 0
                i32.const 1
                i32.store16
                i32.const 0
                i64.const 1
                i64.store8
                i32.const 0
                i64.const 1
                i64.store16
                i32.const 0
                i64.const 1
                i64.store32

                local.get $narrow
                i32.clz
                drop
                local.get $narrow
                i32.ctz
                drop
                local.get $narrow
                i32.popcnt
                drop
                local.get $wide
                i64.clz
                drop
                local.get $wide
                i64.ctz
                drop
                local.get $wide
                i64.popcnt
                drop
                local.get $narrow
                i32.eqz
                drop
                local.get $wide
                i64.eqz
                drop

                local.get $narrow
                i32.extend8_s
                drop
                local.get $narrow
                i32.extend16_s
                drop
                local.get $wide
                i64.extend8_s
                drop
                local.get $wide
                i64.extend16_s
                drop
                local.get $wide
                i64.extend32_s
                drop

                local.get $wide
                i32.wrap_i64
                drop
                local.get $narrow
                i64.extend_i32_s
                drop
                local.get $narrow
                i64.extend_i32_u
                drop

                memory.size
                drop
                i32.const 1
                memory.grow
                drop
                i32.const 0
                i32.const 0
                i32.const 1
                memory.copy
                i32.const 0
                i32.const 0
                i32.const 1
                memory.fill
                i32.const 0
                i32.const 0
                i32.const 1
                memory.init $passive
                data.drop $passive

                i32.const 0
                table.get $funcs
                drop
                i32.const 0
                ref.func $identity
                table.set $funcs
                i32.const 0
                ref.func $identity
                i32.const 0
                table.fill $funcs
                ref.func $identity
                i32.const 0
                table.grow $funcs
                drop
                table.size $funcs
                drop
                table.size $externs
                drop

                local.get $narrow
                i32.const 0
                call_indirect $funcs (type $i2i)
                drop
                local.get $narrow
                call $identity
                drop

                local.get $narrow
                if
                  local.get $narrow
                  return
                end
                block
                  unreachable
                end
                local.get $narrow))
            "#
        )
    }

    /// Translates a bare one-function module under an explicit obligation map
    /// carrying the three `hassert` arms the corpus cannot put in front of
    /// `coqc`, plus `HA_app_ok` — which it now can, and which stays here for the
    /// shapes around it that a fixture cannot reach.
    ///
    /// The applied symbol resolves through the WASM name section against the raw
    /// unsanitized function name, which is why the fixture names its function
    /// with a `$` and why the module itself must stay anonymous — a name-section
    /// module name would override the module name passed in.
    fn handbuilt_obligations_v(module_name: &str) -> String {
        use inference_hassert::{HAssert, HFnRef, HSpecEntry, HTerm, SpecKind};

        let bytes = wat::parse_str("(module (func $probe (param i32) (result i32) local.get 0))")
            .expect("obligation-probe fixture assembles");

        let probe = || HFnRef("probe".to_string());
        // The raw variants, not the `HAssert::and`/`or`/`ex` smart
        // constructors: those absorb `HA_true` and would collapse the tree
        // before it reached the printer. That absorption is exactly why the
        // `HA_true` conjunct has to be assembled here at all — a translated
        // obligation reaches ⊤ only by collapsing entirely, and one that does is
        // rejected as vacuous rather than emitted.
        //
        // `HA_not (HA_false)` rather than a bare `HA_false` keeps the assembled
        // obligation a tautology instead of a contradiction, and the `HA_ex`
        // binds the de Bruijn index the two applications read.
        let body = HAssert::Ex(Box::new(HAssert::And(
            Box::new(HAssert::And(
                Box::new(HAssert::True),
                Box::new(HAssert::Not(Box::new(HAssert::False))),
            )),
            Box::new(HAssert::And(
                Box::new(HAssert::Defined(HTerm::App(probe(), vec![HTerm::LVar(0)]))),
                Box::new(HAssert::AppOk(probe(), vec![HTerm::LVar(0)])),
            )),
        )));

        let mut spec_funcs: FxHashMap<String, Vec<u32>> = FxHashMap::default();
        spec_funcs.insert("Probe".to_string(), Vec::new());
        let mut hspecs = inference::HSpecMap::default();
        hspecs.insert(
            "Probe".to_string(),
            vec![HSpecEntry::new(probe(), body, SpecKind::Forall)],
        );

        inference::wasm_to_v(module_name, &bytes, &spec_funcs, &hspecs)
            .unwrap_or_else(|e| panic!("wasm_to_v failed for the obligation probe: {e}"))
    }

    /// A hand-built obligation map carrying the `hassert` arms the corpus
    /// cannot put in front of `coqc`, and the shape discipline around one it
    /// now can.
    ///
    /// `HA_true`, `HA_false` and `HA_defined` are live arms of
    /// `core/wasm-to-v/src/hassert_print.rs` that no corpus fixture elaborates,
    /// for two different reasons. `HA_false` and `HA_defined` have no upstream
    /// producer at all: the codegen pass that lowers a `spec` body into the
    /// `hassert` IR has no path that builds either. And `HA_true` is
    /// unreachable by construction now that a specification function whose
    /// obligation collapses to ⊤ is rejected instead of emitted: the
    /// ⊤-absorbing smart constructors keep ⊤ out of every proper subterm, and
    /// the vacuity check keeps it out of the root. Handing `wasm_to_v` an
    /// explicit [`inference::HSpecMap`] reaches the printer directly, without a
    /// source program.
    ///
    /// `HA_app_ok` is the fourth arm this probe was built for, and the one that
    /// no longer needs it for coverage: `spec_bounds_realization.inf` writes the
    /// bare statement call that lowers to it, so the corpus elaborates the arm
    /// through the real pipeline. It stays here for what a fixture cannot state.
    /// Its argument is a binder's `T_lvar` rather than a function-local slot,
    /// and the negative needles below pin the two ways the printer could confuse
    /// this arm with `HA_defined` — emitting the unresolved symbol in place of
    /// the index it resolves to, and swapping which of the pair takes an index
    /// and which takes a term. All four arms were unelaborated (#401).
    ///
    /// Two constraints make that possible. The module must come from WAT rather
    /// than codegen, because a `.wasm` carrying its own `inference.hspecs`
    /// section is compared against the explicit map and a disagreement is an
    /// error — with no section present the map wins outright. And every key of
    /// the obligation map must also be a key of the spec-index map, or the
    /// translator rejects a spec that carries obligations while being absent
    /// from `inference.spec_funcs`; an empty index list satisfies that.
    #[test]
    fn handbuilt_obligations_type_check_against_vendored_stub() {
        let module = HandbuiltModule::Obligations.build();
        let v = &module.v;

        for needle in [
            // The applied form, not a bare `HA_true`: it is what proves the raw
            // variant survived to the printer rather than being absorbed away
            // by a smart constructor slipped into the fixture.
            "HA_and (HA_true)",
            "HA_not (HA_false)",
            // Both applications resolve the symbol to the function's `mod_funcs`
            // index. `HA_defined` takes a term, `HA_app_ok` takes the index and
            // the argument list directly — two different shapes around the same
            // application, which is what makes writing one into the other's arm
            // easy and worth type-checking.
            "HA_defined (T_app 0 ((T_lvar 0) :: nil))",
            "HA_app_ok 0 ((T_lvar 0) :: nil)",
            "Definition handbuilt_obligations__Probe_specs : list hassert",
            "ValidSpec handbuilt_obligations handbuilt_obligations__Probe_specs",
        ] {
            assert!(
                v.contains(needle),
                "the obligation probe must emit `{needle}`; got:\n{v}"
            );
        }

        for wrong in [
            // The unresolved symbol leaking into the emitted term instead of the
            // index it resolves to.
            "HA_app_ok probe",
            "T_app probe",
            // The two arms' shapes swapped: `HA_defined` given an index, or
            // `HA_app_ok` given a term.
            "HA_defined 0",
            "HA_app_ok (T_app",
        ] {
            assert!(
                !v.contains(wrong),
                "`{wrong}` is not a term the proof contract accepts; got:\n{v}"
            );
        }

        type_check_with_coqc(
            &module,
            "Obligation probe generated and its `HA_true`, `HA_false`, \
             `HA_defined` and `HA_app_ok` shapes verified",
        );
    }

    /// A hand-built reachability obligation map carrying both kinds at once,
    /// with explicitly chosen indices, arities and visible-locs lists.
    ///
    /// The corpus's `exists`/`unique` fixtures reach the same grammar through
    /// the real pipeline; this map exists to pin the *translator's* half in
    /// isolation — the record literal's `%N`/`%nat` scoping, the partition
    /// lists, the kind-selected theorems, and the conditional `Exists`
    /// preamble import — against inputs no codegen accident can drift.
    ///
    /// The obligation symbols are spelled in the producer's spec-folded form
    /// (`Probe.ex_probe`): the name section carries the bare function name and
    /// spec membership travels in `inference.spec_funcs`, so this also pins
    /// the translator's qualifier-stripping resolution against exactly the
    /// symbols codegen writes.
    fn handbuilt_reachability_v(module_name: &str) -> String {
        use inference_hassert::{HAssert, HFnRef, HSpecEntry, HTerm, ReachMeta, SpecKind};

        let bytes = wat::parse_str(
            "(module (func $ex_probe (param i32 i32)) (func $uq_probe (param i32) (local i32)))",
        )
        .expect("reachability-probe fixture assembles");

        let mut spec_funcs: FxHashMap<String, Vec<u32>> = FxHashMap::default();
        spec_funcs.insert("Probe".to_string(), vec![0, 1]);
        let mut hspecs = inference::HSpecMap::default();
        hspecs.insert(
            "Probe".to_string(),
            vec![
                HSpecEntry::new(
                    HFnRef("Probe.ex_probe".to_string()),
                    HAssert::TermEq(HTerm::Local(1), HTerm::Local(0)),
                    SpecKind::Exists(ReachMeta {
                        entry_arity: 1,
                        visible_locs: vec![0, 1],
                    }),
                ),
                HSpecEntry::new(
                    HFnRef("Probe.uq_probe".to_string()),
                    HAssert::Defined(HTerm::Local(0)),
                    SpecKind::Unique(ReachMeta {
                        entry_arity: 0,
                        visible_locs: vec![0],
                    }),
                ),
            ],
        );

        inference::wasm_to_v(module_name, &bytes, &spec_funcs, &hspecs)
            .unwrap_or_else(|e| panic!("wasm_to_v failed for the reachability probe: {e}"))
    }

    /// The hand-built reachability map pins the kind-selected emission
    /// grammar: the `reachability_spec` record literal (with its `%N`/`%nat`
    /// scopes), the per-partition gathering lists, the `ValidExistsSpec`/
    /// `ValidUniqueSpec` theorems, the conditional `Exists` preamble import,
    /// and the retained bodies in the module record.
    #[test]
    fn handbuilt_reachability_obligations_pin_the_kind_selected_grammar() {
        let module = HandbuiltModule::Reachability.build();
        let v = &module.v;

        for needle in [
            "From WasmVerifier Require Import Assertions Verifier Exists.\n",
            "Definition handbuilt_reachability__Probe_exspec1 : reachability_spec :=",
            "reach_func := 0%N; reach_entry_arity := 1%nat",
            "reach_visible_locs := (0%N :: 1%N :: nil); \
             reach_payload := term_eq (T_local 1%N) (T_local 0%N)",
            "Definition handbuilt_reachability__Probe__ex_specs : list reachability_spec := \
             (handbuilt_reachability__Probe_exspec1 :: nil).",
            "Theorem valid_exists_handbuilt_reachability__Probe : ValidExistsSpec \
             handbuilt_reachability handbuilt_reachability__Probe__ex_specs.",
            "Definition handbuilt_reachability__Probe_uqspec1 : reachability_spec :=",
            "reach_func := 1%N; reach_entry_arity := 0%nat",
            "reach_visible_locs := (0%N :: nil); reach_payload := HA_defined (T_local 0%N)",
            "Definition handbuilt_reachability__Probe__uq_specs : list reachability_spec := \
             (handbuilt_reachability__Probe_uqspec1 :: nil).",
            "Theorem valid_unique_handbuilt_reachability__Probe : ValidUniqueSpec \
             handbuilt_reachability handbuilt_reachability__Probe__uq_specs.",
            // The universal grammar stays, with the explicitly-typed empty
            // list: no entry here is universal.
            "Definition handbuilt_reachability__Probe_specs : list hassert := (@nil hassert).",
            "Theorem valid_handbuilt_reachability__Probe : ValidSpec handbuilt_reachability \
             handbuilt_reachability__Probe_specs.",
            // Both retained bodies are ordinary `module_func` definitions.
            "Definition ex_probe : module_func :=",
            "Definition uq_probe : module_func :=",
        ] {
            assert!(
                v.contains(needle),
                "the reachability probe must emit `{needle}`; got:\n{v}"
            );
        }

        type_check_with_coqc(
            &module,
            "Reachability probe generated and its record-literal, partition \
             and kind-selected theorem shapes verified",
        );
    }

    /// The import module name in [`HostileNames::FULL`]: a quote, a comment
    /// opener, two- and three-byte UTF-8, and a trailing backslash, which would
    /// escape the closing quote in a language whose literals have backslash
    /// escapes. Gallina's literals have one escape, `""`.
    const HOSTILE_IMPORT_MODULE: &str = "m\"(*é日\\";
    /// The import field name: TAB, a CR with no LF beside it, a separate LF and
    /// NUL, all raw bytes in a literal, then a comment closer and a backslash
    /// whose following quote must still double.
    const HOSTILE_IMPORT_FIELD: &str = "f\tc\rl\nn\0*)\\\"q";
    /// The #438 payload: unescaped, it closes the export literal and adds a
    /// second export to the module record.
    const HOSTILE_EXPORT: &str = "\" (MED_func 0%N) :: Me \"b";
    /// One local per comment hazard, in body order: `a"` and `b"` are lone
    /// quotes that would pair up across the `unreachable` between their reads,
    /// `x(` meets the comment's closer, `"*)` hides a closer behind a quote,
    /// and `(*` is an opener with no closer.
    const HOSTILE_LOCALS: &[&str] = &["a\"", "b\"", "x(", "\"*)", "(*"];

    /// The first line of every oracle suffix, so a kept work directory shows
    /// where the translator's output ends.
    const ORACLE_MARKER: &str = "(* ---- test oracle, not translator output ---- *)\n";

    /// Names a foreign `.wasm` can carry into Gallina syntax: an import's
    /// module and field and an export name into string literals, local names
    /// into `(*name*)` comments.
    ///
    /// One value builds both the module and the oracle that checks it, so a
    /// reduced instance changes the two together and the instructions the
    /// oracle expects are derived rather than stated. Inference source cannot
    /// produce any of these names: its export names are ASCII identifiers and
    /// its imports are merged away before translation. The only route is the
    /// public `wasm_to_v` API on a foreign binary, which is the route this
    /// fixture takes.
    ///
    /// No name carries `0x1A` or a CR-LF pair, which a text-mode read on
    /// Windows may not deliver unchanged; `coqc` gates run on Linux.
    struct HostileNames<'a> {
        import: Option<(&'a str, &'a str)>,
        export: Option<&'a str>,
        locals: &'a [&'a str],
    }

    impl HostileNames<'static> {
        /// Every hostile name at once: the instance the gate compiles.
        const FULL: Self = Self {
            import: Some((HOSTILE_IMPORT_MODULE, HOSTILE_IMPORT_FIELD)),
            export: Some(HOSTILE_EXPORT),
            locals: HOSTILE_LOCALS,
        };
    }

    impl HostileNames<'_> {
        /// The function body, one entry per instruction: its WAT spelling and
        /// the term the translator emits for it, less the name comment. One
        /// `local.get`/`drop` pair per local, with one `unreachable` after
        /// the first pair, between the first two locals' names, or alone when
        /// there are no locals.
        fn body(&self) -> Vec<(String, String)> {
            let mut body = Vec::new();
            for index in 0..self.locals.len() {
                body.push((format!("local.get {index}"), format!("BI_local_get {index}%N")));
                body.push(("drop".to_string(), "BI_drop".to_string()));
                if index == 0 {
                    body.push(("unreachable".to_string(), "BI_unreachable".to_string()));
                }
            }
            if body.is_empty() {
                body.push(("unreachable".to_string(), "BI_unreachable".to_string()));
            }
            body
        }

        /// The fixture module. Its one defined function is `$hostile_body`, so
        /// the `.v` names its definition `hostile_body`.
        fn wat(&self) -> String {
            let mut fields = String::new();
            if let Some((module, field)) = self.import {
                fields.push_str(&format!(
                    "(import \"{}\" \"{}\" (func))\n",
                    wat_escaped(module),
                    wat_escaped(field)
                ));
            }
            let locals: String = self
                .locals
                .iter()
                .map(|name| format!(" (local $\"{}\" i32)", wat_escaped(name)))
                .collect();
            let body: Vec<String> = self.body().into_iter().map(|(wat, _)| wat).collect();
            fields.push_str(&format!(
                "(func $hostile_body{locals}\n  {})\n",
                body.join("\n  ")
            ));
            if let Some(export) = self.export {
                fields.push_str(&format!(
                    "(export \"{}\" (func $hostile_body))\n",
                    wat_escaped(export)
                ));
            }
            format!("(module\n{fields})")
        }

        /// `Example`s about the module record `module` that `eq_refl` closes
        /// only if the body is exactly the instructions the fixture was
        /// assembled from, in order, and each literal denotes exactly its
        /// name. Comparing the whole list rather than its length also catches
        /// a name that swaps an instruction for another.
        ///
        /// The stub's `byte` and `list_byte_of_string` are opaque, so bytes
        /// cannot be compared directly. Both sides go through
        /// `list_byte_of_string` instead, which `eq_refl` closes only when the
        /// two strings are convertible: the emitted literal on the left, and
        /// on the right a string rebuilt from the expected bytes by the
        /// standard library's `string_of_list_byte`. That pins what the
        /// translator is responsible for, the string each literal denotes.
        fn oracle(&self, module: &str) -> String {
            let mut out = String::from(ORACLE_MARKER);
            let body: String = self
                .body()
                .into_iter()
                .map(|(_, term)| format!("{term} :: "))
                .collect();
            out.push_str(&format!(
                "Example hostile_body_intact : \
                 modfunc_body hostile_body = ({body}nil) := eq_refl.\n"
            ));
            if let Some(export) = self.export {
                out.push_str(&format!(
                    "Example hostile_export_bytes : \
                     List.map modexp_name (mod_exports {module}) = {} :: nil := eq_refl.\n",
                    rebuilt_string(export)
                ));
            }
            if let Some((import_module, field)) = self.import {
                out.push_str(&format!(
                    "Example hostile_import_bytes : \
                     List.map (fun i => (imp_module i, imp_name i)) (mod_imports {module}) \
                     = ({}, {}) :: nil := eq_refl.\n",
                    rebuilt_string(import_module),
                    rebuilt_string(field)
                ));
            }
            out
        }
    }

    /// Spells `text` inside a WAT string or quoted identifier: printable ASCII
    /// other than `"` and `\` as itself, every other byte as a `\hh` escape.
    fn wat_escaped(text: &str) -> String {
        text.bytes()
            .map(|byte| match byte {
                0x20..=0x7e if byte != b'"' && byte != b'\\' => char::from(byte).to_string(),
                _ => format!("\\{byte:02x}"),
            })
            .collect()
    }

    /// `list_byte_of_string` of `text` rebuilt from its bytes, spelled without a
    /// string literal so the oracle does not share the escape it checks.
    fn rebuilt_string(text: &str) -> String {
        let bytes: String = text
            .bytes()
            .map(|byte| format!("Byte.x{byte:02x} :: "))
            .collect();
        format!("list_byte_of_string (string_of_list_byte ({bytes}nil))")
    }

    /// A WASM name may carry any character, including the delimiters that end
    /// a Gallina literal or comment (#406). The text rows in `core/wasm-to-v`
    /// show the escapes leave the emitted code intact; this gate has `coqc`
    /// confirm it. The module elaborates, the function body is exactly the
    /// instructions it was assembled from, and every literal denotes exactly
    /// its name's bytes, backslash, control bytes and UTF-8 included.
    #[test]
    fn hostile_names_elaborate_and_round_trip_under_coqc() {
        // The audit's safety net cannot notice this member missing from
        // `ALL` (see `HandbuiltModule`), so the gate checks membership itself.
        assert!(
            HandbuiltModule::ALL
                .iter()
                .any(|member| matches!(member, HandbuiltModule::HostileNames)),
            "`HostileNames` must be in `HandbuiltModule::ALL`, or neither the \
             audit nor the real-library lane compiles it"
        );
        let module = HandbuiltModule::HostileNames.build();
        let v = &module.v;

        // Teeth without `coqc`: every delimiter reaches the `.v` escaped.
        for needle in [
            "Me \"\"\" (MED_func 0%N) :: Me \"\"b\" (MED_func 1%N)",
            "Mi \"m\"\"(*é日\\\" \"f\tc\rl\nn\0*)\\\"\"q\" (MID_func 0%N)",
            "(*a\"\"*)",
            "(*b\"\"*)",
            "(*x( *)",
            "(*\"\"* )*)",
            "(*( **)",
        ] {
            assert!(
                v.contains(needle),
                "the hostile names must be emitted as `{needle}`; got:\n{v}"
            );
        }

        type_check_with_coqc_suffix(
            &module,
            &HostileNames::FULL.oracle(module.module),
            "Hostile-name module generated and its escaped spellings verified",
        );
    }

    /// The `.v` for [`HandbuiltModule::ContractNamedFunctions`].
    ///
    /// The module has one `i32 -> i32` function per name in
    /// [`stub_vocabulary`], in stub order, then one per name in
    /// [`READER_OVER_COLLECTION`]. Each is named by a quoted identifier and
    /// returns its argument. No function calls another: the translator emits
    /// a call by function index, so a call would spell no name. The one export
    /// is the last function, so the module record spells `Me` and `MED_func`.
    ///
    /// The first function carries the module's one obligation, an `exists`
    /// obligation over a 128-bit comparison, for the imports it causes: the
    /// translator imports `WasmVerifier.Exists` only into a `.v` with a
    /// reachability obligation and `WasmVerifier.Wide` only into one whose
    /// obligation uses a 128-bit integer, and the oracle can check a library's
    /// names only where it is in scope. The obligation and the export sit on
    /// different functions because the translator refuses an exported spec
    /// function.
    fn contract_named_functions_v(module_name: &str) -> String {
        use inference_hassert::{
            HAssert, HFnRef, HSpecEntry, HTerm, HWideOperand, HWideRel, ReachMeta, SpecKind,
        };

        let vocabulary = stub_vocabulary();
        assert!(
            !vocabulary.is_empty(),
            "the vendored stub parsed to no names, so `{module_name}` would check nothing"
        );
        let names: Vec<&str> = vocabulary
            .iter()
            .map(|(name, _)| name.as_str())
            .chain(READER_OVER_COLLECTION.iter().map(|&(_, name)| name))
            .collect();
        let functions: String = names
            .iter()
            .map(|name| {
                let name = wat_escaped(name);
                format!("(func $\"{name}\" (param i32) (result i32) local.get 0)\n")
            })
            .collect();
        let exported = names.len() - 1;
        let wat = format!("(module\n{functions}(export \"main\" (func {exported})))");
        let bytes = wat::parse_str(&wat)
            .unwrap_or_else(|e| panic!("`{module_name}` fixture assembles: {e}"));

        let spec = "Reachable";
        let (target, _) = &vocabulary[0];
        let mut spec_funcs: FxHashMap<String, Vec<u32>> = FxHashMap::default();
        spec_funcs.insert(spec.to_string(), vec![0]);
        let mut hspecs = inference::HSpecMap::default();
        hspecs.insert(
            spec.to_string(),
            vec![HSpecEntry::new(
                HFnRef(format!("{spec}.{target}")),
                HAssert::and(
                    HAssert::Defined(HTerm::Local(0)),
                    HAssert::wide_holds(
                        HWideRel::Eq,
                        HWideOperand::constant(0),
                        HWideOperand::constant(0),
                    ),
                ),
                SpecKind::Exists(ReachMeta {
                    entry_arity: 1,
                    visible_locs: vec![0],
                }),
            )],
        );

        inference::wasm_to_v(module_name, &bytes, &spec_funcs, &hspecs)
            .unwrap_or_else(|e| panic!("wasm_to_v failed for `{module_name}`: {e}"))
    }

    /// The logical libraries `v` imports through its `From <root> Require
    /// Import …` lines, each as `<root>.<file>`.
    fn imported_libraries(v: &str) -> BTreeSet<String> {
        v.lines()
            .filter_map(|line| line.strip_prefix("From ")?.strip_suffix('.'))
            .filter_map(|line| line.split_once(" Require Import "))
            .flat_map(|(root, files)| {
                files
                    .split_whitespace()
                    .map(move |file| format!("{root}.{file}"))
            })
            .collect()
    }

    /// `Example`s, appended after every definition in `v`, that each contract
    /// name still denotes the contract's declaration.
    ///
    /// Each one states that the name spelled bare, as a later line of the file
    /// or a proof importing it would spell it, is the declaration reached
    /// through its library's full path, which no definition in `v` can
    /// capture, and `eq_refl` closes it. A function left spelled like the name
    /// turns the bare side into that function, a `module_func`, and the
    /// statement no longer type-checks.
    ///
    /// The bare side names the contract's declaration only where `v` imports
    /// its library, so every library of the vocabulary must be among the
    /// imports read from `v`. Under `coqc` a dropped import would fail anyway,
    /// since its bare names would not resolve; the assertion makes it fail
    /// without `coqc` too, and names the library.
    ///
    /// A name of [`READER_OVER_COLLECTION`] is declared inside a module, and
    /// stays unescaped because the translator spells it only qualified. The
    /// preamble, everything before the first function, is where it spells it,
    /// so every spelling there must be qualified, and there must be at least
    /// one, or the oracle would check nothing for the name. Each qualified
    /// spelling gets its own `Example`: those are the spellings a top-level
    /// definition of the bare name must leave alone.
    fn contract_names_oracle(v: &str) -> String {
        let imported = imported_libraries(v);
        let vocabulary = stub_vocabulary();
        let unimported: BTreeSet<&str> = vocabulary
            .iter()
            .map(|(_, library)| library.as_str())
            .filter(|library| !imported.contains(*library))
            .collect();
        assert!(
            unimported.is_empty(),
            "no `From … Require Import` line of this `.v` was read as importing \
             {unimported:?} (read: {imported:?}), so the oracle could not check \
             their names"
        );
        let mut out = String::from(ORACLE_MARKER);
        for (name, library) in &vocabulary {
            out.push_str(&format!(
                "Example contract_name_{name} : @{name} = @{library}.{name} := eq_refl.\n"
            ));
        }

        let preamble = v
            .split_once(" : module_func :=")
            .map_or(v, |(preamble, _)| preamble);
        let stripped = strip_rocq_comments(preamble);
        let tokens = tokenize(&stripped);
        for &(library, name) in READER_OVER_COLLECTION {
            let spellings: Vec<Option<&str>> = (0..tokens.len())
                .filter(|&at| ident_at(&tokens, at) == Some(name))
                .map(|at| match at.checked_sub(2) {
                    Some(qualifier) if is_punct(&tokens, at - 1, '.') => {
                        ident_at(&tokens, qualifier)
                    }
                    _ => None,
                })
                .collect();
            assert!(
                !spellings.is_empty(),
                "the preamble no longer spells `{name}`, so the oracle would check \
                 nothing for it; re-examine its READER_OVER_COLLECTION allowance:\n\
                 {preamble}"
            );
            assert!(
                spellings.iter().all(Option::is_some),
                "the preamble spells `{name}` bare, which a function named after it \
                 would capture, so READER_OVER_COLLECTION may no longer leave it \
                 unescaped:\n{preamble}"
            );
            let qualifiers: BTreeSet<&str> = spellings.into_iter().flatten().collect();
            for qualifier in qualifiers {
                out.push_str(&format!(
                    "Example contract_name_{qualifier}_{name} : @{qualifier}.{name} = \
                     @{library}.{qualifier}.{name} := eq_refl.\n"
                ));
            }
        }
        out
    }

    /// A function named after any name the proof contract declares is escaped
    /// off it, and the `.v` elaborates with each of those names still
    /// denoting the contract's declaration.
    ///
    /// [`HandbuiltModule::ContractNamedFunctions`] names one function after
    /// each name [`stub_vocabulary`] parses out of the vendored stub, not after
    /// each entry of `ROCQ_CONTRACT_NAMES`, the translator's copy: the module
    /// grows with the stub, so a name the stub gains is a function here before
    /// anybody lists it. The gate checks:
    /// - membership in [`HandbuiltModule::ALL`], which the audit's net cannot
    ///   check for a member like this one;
    /// - without `coqc`, that each name `X` is bound exactly once, as
    ///   `Definition X_ : module_func`. The audit's collision check already
    ///   fails on a bare `X`, so this is the positive half: the escape is the
    ///   trailing `_`, not a disambiguating index or a dropped function. A
    ///   name of [`READER_OVER_COLLECTION`] is the exception and must stay
    ///   bare, because the stub declares it inside a module and the
    ///   translator leaves it out of its list;
    /// - with `coqc`, that the module elaborates against the stub with
    ///   [`contract_names_oracle`] appended.
    ///
    /// The oracle is what gives `coqc` teeth across the vocabulary. A
    /// definition that shadows a contract name fails `coqc` only where the
    /// file spells that name again later, and the module on its own spells
    /// few of them: what follows a definition spells only the function record,
    /// the module record with its fields and types, `MED_func`, the
    /// obligation's definitions and theorems, `host` and `ValidModule`. The
    /// oracle spells every name of the vocabulary after the last definition,
    /// and the module's obligation, a reachability one over a 128-bit
    /// comparison, is what puts the `WasmVerifier.Exists` and
    /// `WasmVerifier.Wide` names in scope for it. The real-library lane
    /// compiles this module without the oracle, so there it shows only that
    /// the escaped module and its obligation elaborate.
    #[test]
    fn contract_named_functions_elaborate_under_coqc() {
        // The audit's safety net cannot notice this member missing from
        // `ALL` (see `HandbuiltModule`), so the gate checks membership itself.
        assert!(
            HandbuiltModule::ALL
                .iter()
                .any(|member| matches!(member, HandbuiltModule::ContractNamedFunctions)),
            "`ContractNamedFunctions` must be in `HandbuiltModule::ALL`, or neither \
             the audit nor the real-library lane compiles it"
        );
        let module = HandbuiltModule::ContractNamedFunctions.build();
        let v = &module.v;

        // Teeth without `coqc`: every name is bound under its escaped
        // spelling, exactly once.
        let misbound: Vec<String> = stub_vocabulary()
            .into_iter()
            .filter(|(name, _)| {
                let binding = format!("\nDefinition {name}_ : module_func := ");
                v.matches(&binding).count() != 1
            })
            .map(|(name, library)| format!("  {name}  (declared in {library})"))
            .collect();
        assert!(
            misbound.is_empty(),
            "each function named after a contract name must be bound once, as \
             `Definition <name>_ : module_func`; these are not:\n{}\n\
             `sanitize_rocq_identifier` escapes a name through \
             `ROCQ_CONTRACT_NAMES`, so its escape has regressed or the list has \
             drifted from the stub. The emitted module:\n{v}",
            misbound.join("\n")
        );
        for &(library, name) in READER_OVER_COLLECTION {
            assert!(
                v.contains(&format!("\nDefinition {name} : module_func := ")),
                "`{name}` is declared inside a module of {library}, so the \
                 translator must leave a function named after it unescaped, as \
                 `Definition {name} : module_func`; got:\n{v}"
            );
        }

        type_check_with_coqc_suffix(
            &module,
            &contract_names_oracle(v),
            "Contract-named module generated, every contract name verified bound \
             under its escaped name and `int_of_Z` bare",
        );
    }

    /// A stub declaration that no gated module can name, with the reason why.
    ///
    /// Each entry claims a producer is *impossible*, never merely absent: "no
    /// fixture happens to emit it" is the hole this audit exists to close, so
    /// the remedy for such a name is a fixture, not a row here. Every resident
    /// below is a name the stub's own files spell while no emitted module can,
    /// which means [`compile_stub`] elaborates it before every gate runs and a
    /// drift in it fails the stub compile rather than shipping green.
    const DECLARATIONS_WITHOUT_A_PRODUCER: &[(&str, &str)] = &[
        (
            "byte",
            "an opaque type Parameter. An emitted module names byte *values*, \
             through `encode`, never the type they inhabit, and elaborating \
             one forces it. The stub's own `moddata_init`/`imp_name` field \
             types spell it.",
        ),
        (
            "i32",
            "an opaque machine-integer type Parameter. Emitted output reaches it \
             only through the witness `i32m` and the constructor `VAL_int32`, \
             both of which are produced; the type name itself has no emitted \
             spelling.",
        ),
        (
            "i64",
            "an opaque machine-integer type Parameter, unreachable by name for \
             the same reason as `i32`.",
        ),
        (
            "HA_pred",
            "the emitter prints `term_eq`, which is a Definition *of* \
             `HA_pred pred_eq`. Every emitted `term_eq` therefore elaborates it, \
             and an arity drift in it stops `Assertions.v` from compiling at \
             all.",
        ),
        (
            "pred_eq",
            "the distinguished predicate index `term_eq` is defined from; \
             reached exactly as `HA_pred` is, and never printed by name.",
        ),
        (
            "wterm",
            "a transparent type Definition, `(term * term)`, never printed by \
             name: the emitter writes a 128-bit value as a `(lo, hi)` pair, and \
             every operand position that takes one is typed `wterm` by a \
             `Wide.v` Parameter, so elaborating any `W_*` application \
             elaborates it.",
        ),
    ];

    /// Every name the vendored stub declares must be named by a module this
    /// test compiles with `coqc`, or carry a reason in
    /// [`DECLARATIONS_WITHOUT_A_PRODUCER`].
    ///
    /// A declaration with no producer is a declaration `coqc` never elaborates:
    /// its arity and spelling can drift freely and every gate above still
    /// passes. That is precisely how the #230 `BI_forall` arity bug shipped, and
    /// roughly sixty declarations sat in that state before #401. The needle
    /// lists in the gates above only guard what somebody remembered to write
    /// down, so this test derives both sides mechanically instead: the declared
    /// side is parsed out of the stub `.v` files [`compile_stub`] compiles, and
    /// the produced side is tokenised out of every module in [`gated_modules`].
    ///
    /// Tokenising counts every mention of a name, and a mention is a
    /// *reference* to the stub's declaration only while nothing in the emitted
    /// text *binds* that name. A fixture function, module or spec whose emitted
    /// name happened to equal a stub constructor or record field would
    /// otherwise mark that declaration covered by defining something unrelated
    /// under its spelling — the constructor-shape drift this audit exists to
    /// catch, wearing a producer's badge. [`emitted_bindings`] therefore
    /// collects what each module binds, and the audit asserts that none of it
    /// is a name the stub binds; that assertion is what makes the tokenised set
    /// mean what it claims. It asserts rather than subtracts because
    /// subtracting is unsound in the other direction: a name that is both bound
    /// and genuinely referenced would come back unproduced and fail a producer
    /// that is really there. A collision is worth failing on for its own sake
    /// anyway, because the binding shadows the stub's declaration for the rest
    /// of the file: a module that also *references* that name gets the local
    /// definition instead, and `coqc` rejects a `.v` the translator reported as
    /// written. The two halves are complementary rather than redundant — a
    /// module carrying no such reference compiles clean, and is exactly the
    /// module whose collision coverage cannot see — so the audit fails on the
    /// binding itself and names the module that binds it.
    ///
    /// The collision check looks bindings up in the whole [`stub_vocabulary`],
    /// type names included, not only in the declarations the coverage half
    /// counts. A type name needs no producer of its own, but a binding spelled
    /// like one shadows it all the same, and the emitter spells several after
    /// the functions are defined: `module_func` on every function, `module` on
    /// the record, `hassert` and `reachability_spec` on the obligations, `host`
    /// on the section binder. `rocq_name_collisions.inf` names a function after
    /// each of those, and where `coqc` is absent this check is what sees one of
    /// them reach that fixture's `.v` verbatim.
    ///
    /// The audit then compiles that same set itself. Measuring coverage against
    /// generated *text* while leaving the elaboration to other tests would make
    /// the claim only as strong as their health: `#[ignore]` the two gates
    /// covering `ME_active` and a live arity drift in it ships with the audit
    /// green, which is the #230 failure mode wearing the audit's badge. Handing
    /// every counted module to `coqc` here makes "produced" mean "elaborated"
    /// by construction, and no other test's state can launder it.
    ///
    /// Three further ways to fail, on the coverage side proper, so the audit
    /// cannot rot into a rubber stamp: a declaration that is neither produced
    /// nor exempt (the hole reopening), an exemption for something that *is*
    /// produced (a stale reason, to be deleted rather than left to accumulate),
    /// and an exemption naming nothing the stub declares (a typo, which would
    /// silently exempt nothing). Those three and the collision check all run
    /// whether or not `coqc` is installed, and the skip message says which half
    /// of the claim the run actually established.
    ///
    /// This does not make the per-shape gates above redundant, for two reasons
    /// worth keeping straight. Their negative needles pin terms that type-check
    /// perfectly well and are still wrong — `MED_global 0%N` for a defined
    /// global, `modstart_func := 0%N` in `mod_funcs` numbering — and no amount
    /// of elaboration distinguishes those from the right index. And when they
    /// do overlap with this audit they fail *better*: a gate names the shape it
    /// is about, where a failure here is a raw `coqc` log or a list of
    /// uncovered names. What this audit adds is the floor underneath them —
    /// coverage of everything nobody thought to write a needle for.
    ///
    /// Two deliberate limits, both on the coverage half. Inductive and record
    /// *type* names (`hassert`, `module_func`, `sx`, …) are left out of the set
    /// that must have a producer: the emitter spells few of them, while `coqc`
    /// elaborates a type whenever it elaborates one of its constructors, so
    /// demanding a producer for the type would only grow the exemption list
    /// without covering anything new. The collision check is not limited this
    /// way; it reads the type names too, for the reason given above. And
    /// coverage here is name-level — it proves each constructor is elaborated
    /// somewhere, not that every *argument shape* of it is, nor that any
    /// particular module is what elaborates it. `BI_select` is the standing
    /// example of the first: its `None` form is produced, while its `Some` form
    /// needs a typed `select` the translator rejects outright. Deleting
    /// `spec_bitwise_arith.inf` from [`CORPUS`] is the standing example of the
    /// second — `BOI_sub` stays produced by the hand-assembled instruction
    /// module, and it is the corpus operator matrix in
    /// [`corpus_type_checks_against_vendored_stub`], not this audit, that
    /// notices.
    #[test]
    fn every_stub_declaration_has_a_producer() {
        let modules = gated_modules();
        // Comments are stripped from the emitted text for the same reason they
        // are stripped from the stub: `coqc` elaborates neither, so a name that
        // appears only inside an emitted name-section annotation such as
        // `(*narrow*)` is neither a producer nor a binding.
        let stripped: Vec<String> = modules.iter().map(|m| strip_rocq_comments(&m.v)).collect();
        let declared = stub_declarations();
        let vocabulary = stub_vocabulary();

        // First, because every assertion below reads a producer set that means
        // "references a stub declaration" only while this holds.
        let collisions: Vec<String> = stripped
            .iter()
            .zip(&modules)
            .flat_map(|(text, m)| {
                emitted_bindings(text)
                    .into_iter()
                    .map(move |name| (m, name))
            })
            .filter_map(|(m, name)| {
                let (_, library) = vocabulary.iter().find(|(bound, _)| bound == name)?;
                Some(format!(
                    "  {name}  bound by `{}`, declared in {library}",
                    m.source
                ))
            })
            .collect();
        assert!(
            collisions.is_empty(),
            "these gated modules bind a name the vendored stub declares. The \
             binding shadows that declaration for the rest of the file, which \
             leaves the coverage measurement below meaningless — the \
             declaration counts as produced because something unrelated was \
             defined under its spelling, not because anything referenced it — \
             and turns any later mention of it in the same module, a \
             constructor applied or a type annotated, into a `coqc` type \
             error:\n{}\n\
             A function name is escaped off every such name by \
             `sanitize_rocq_identifier`, through `ROCQ_CONTRACT_NAMES`, so a \
             function here means the escape in `sanitize_rocq_identifier` has \
             regressed, or `ROCQ_CONTRACT_NAMES` has drifted from the stub. \
             Rename the offending module instead (its `CORPUS` entry's module \
             name, by convention the source file's stem); the stub's \
             names are the contract's and cannot move.",
            collisions.join("\n")
        );

        let produced: FxHashSet<&str> = stripped
            .iter()
            .flat_map(|text| tokenize(text))
            .filter_map(|token| match token {
                Tok::Ident(name) => Some(name),
                _ => None,
            })
            .collect();

        let unknown: Vec<&str> = DECLARATIONS_WITHOUT_A_PRODUCER
            .iter()
            .map(|&(exempt, _)| exempt)
            .filter(|exempt| !declared.iter().any(|(name, _)| name == exempt))
            .collect();
        assert!(
            unknown.is_empty(),
            "these entries of DECLARATIONS_WITHOUT_A_PRODUCER name nothing the \
             vendored stub declares, so they exempt nothing and hide a real \
             hole behind a typo: {}",
            unknown.join(", ")
        );

        let stale: Vec<String> = DECLARATIONS_WITHOUT_A_PRODUCER
            .iter()
            .filter(|&&(exempt, _)| produced.contains(exempt))
            .map(|(exempt, reason)| format!("  {exempt}  — claimed: {reason}"))
            .collect();
        assert!(
            stale.is_empty(),
            "these entries of DECLARATIONS_WITHOUT_A_PRODUCER now have a \
             producer among the gated modules, so their stated reasons are \
             false; delete the entries rather than leaving a stale exemption \
             that would cover a future regression:\n{}",
            stale.join("\n")
        );

        let missing: Vec<String> = declared
            .iter()
            .filter(|(name, _)| !produced.contains(name.as_str()))
            .filter(|(name, _)| {
                !DECLARATIONS_WITHOUT_A_PRODUCER
                    .iter()
                    .any(|&(exempt, _)| exempt == name)
            })
            .map(|(name, library)| format!("  {name}  (declared in {library})"))
            .collect();
        assert!(
            missing.is_empty(),
            "no module the coqc gate compiles names these stub declarations, so \
             `coqc` never elaborates them and a rename or arity change in one \
             would ship green (#401):\n{}\n\
             Add a fixture or hand-assembled module that produces each — a \
             CORPUS entry under tests/test_data/inf/ for anything an Inference \
             program can express, a HandbuiltModule variant otherwise. If a \
             producer is genuinely impossible, add the name to \
             DECLARATIONS_WITHOUT_A_PRODUCER with the reason why; \"no fixture \
             emits it\" is the bug, not a reason.",
            missing.join("\n")
        );

        // Everything above compares names in generated text. What turns
        // "produced" into "elaborated" is this: the audit hands `coqc` the very
        // modules it just counted, under its own work-directory label, so the
        // strong claim rests on nothing but this test.
        let Some(coqc) = find_coqc() else {
            eprintln!(
                "skipped: coqc not found (set COQC or put coqc on PATH). \
                 Stub declarations parsed and partitioned into produced, exempt \
                 and missing — but coverage was measured against generated text \
                 only: nothing was elaborated, so a constructor's arity or shape \
                 is unverified on this run."
            );
            return;
        };
        let work = compile_stub(&coqc, "audit");
        for m in &modules {
            let v_path = work.join(format!("{}.v", m.module));
            std::fs::write(&v_path, &m.v).unwrap_or_else(|e| panic!("write {}: {e}", m.source));
            if let Err(log) = coqc_compile(&coqc, &work, &v_path) {
                panic!(
                    "coqc rejected `{}`, which this audit counts as a producer; \
                     until it elaborates, every declaration it is the only \
                     producer of is uncovered:\n{log}\n\
                     work dir kept for inspection: {}",
                    m.source,
                    work.display()
                );
            }
        }
        let _ = std::fs::remove_dir_all(&work);
    }

    /// Every name the vendored stub declares except its type names, paired
    /// with the logical library that declares it (`Wasm.datatypes`). Parses
    /// exactly the files [`compile_stub`] compiles.
    fn stub_declarations() -> Vec<(String, String)> {
        STUB_MODULES
            .iter()
            .flat_map(|&(dir, module)| {
                let library = stub_library(dir, module);
                declared_names(&read_stub(dir, module))
                    .into_iter()
                    .map(move |name| (name, library.clone()))
            })
            .collect()
    }

    /// Every name the vendored stub binds, paired with the logical library
    /// that binds it (`Wasm.datatypes`): the [`stub_declarations`], plus the
    /// inductive, record and class *type* names they leave out. This is the
    /// vocabulary a generated `.v` imports from the contract, so a binding
    /// spelled like any of it shadows an import. It is read by
    /// `upstream_declared_names`, the reader
    /// [`the_contract_deny_list_is_the_stub_vocabulary`] holds the translator's
    /// own copy of it to, less that reader's known over-collection,
    /// [`READER_OVER_COLLECTION`], which no binding can shadow; so it is the
    /// same vocabulary the translator escapes, grouped the same way.
    fn stub_vocabulary() -> Vec<(String, String)> {
        STUB_MODULES
            .iter()
            .flat_map(|&(dir, module)| {
                let library = stub_library(dir, module);
                upstream_declared_names(&read_stub(dir, module))
                    .into_iter()
                    .filter_map(move |name| {
                        let key = (library.as_str(), name.as_str());
                        if READER_OVER_COLLECTION.contains(&key) {
                            None
                        } else {
                            Some((name, library.clone()))
                        }
                    })
            })
            .collect()
    }

    /// The text of one vendored stub file, named as in [`STUB_MODULES`].
    fn read_stub(dir: &str, module: &str) -> String {
        let path = stub_dir().join(dir).join(format!("{module}.v"));
        std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read stub {}: {e}", path.display()))
    }

    /// The logical library a generated `.v` imports a stub file by: the
    /// logical root the stub's `_CoqProject` maps the file's directory to,
    /// then the file stem, so `wasm/host.v` is `Wasm.host`. Read from
    /// `_CoqProject` rather than restated, so the library a name is reported
    /// under is the one `coqc` resolves it from.
    fn stub_library(dir: &str, module: &str) -> String {
        let project = std::fs::read_to_string(stub_dir().join("_CoqProject"))
            .unwrap_or_else(|e| panic!("read the stub's _CoqProject: {e}"));
        let root = project
            .lines()
            .find_map(|line| match line.split_whitespace().collect::<Vec<_>>()[..] {
                ["-Q", physical, logical] if physical == dir => Some(logical.to_string()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("the stub's _CoqProject maps no logical root to `{dir}`"));
        format!("{root}.{module}")
    }

    /// `ROCQ_CONTRACT_NAMES` is the translator's own copy of the stub's
    /// vocabulary: every function name is escaped off it. A name missing from
    /// the copy is a name a function can still shadow, and a stale entry
    /// renames functions for nothing. This holds the copy to the stub as set
    /// equality, library by library, reading each stub file with the same
    /// `upstream_declared_names` [`stub_vocabulary`] reads it with.
    ///
    /// Libraries are compared by the logical path a generated `.v` imports
    /// them by, in [`STUB_MODULES`] order, so the library a name is filed
    /// under is the library that declares it. On a mismatch the message lists, per
    /// library, the names to add, sorted and quoted ready to paste into the
    /// group, and the names to delete.
    ///
    /// It compares text, so it needs no `coqc` and runs everywhere. On its own
    /// it is exactly as strong as `upstream_declared_names`: a declaration
    /// form that reader misses is missing from both sides alike. Two guards
    /// cover that: the reader's shape test,
    /// `upstream_declared_names_reads_every_binding_shape`, and, wherever
    /// `coqc` runs, [`the_contract_deny_list_matches_what_coqc_records`],
    /// which reads the declarations from `coqc` instead. The reader's one known
    /// over-collection, [`READER_OVER_COLLECTION`], is allowed by name, and
    /// fails here if it goes stale.
    #[test]
    fn the_contract_deny_list_is_the_stub_vocabulary() {
        let stub: Vec<(String, BTreeSet<String>)> = STUB_MODULES
            .iter()
            .map(|&(dir, module)| {
                let names = upstream_declared_names(&read_stub(dir, module));
                (stub_library(dir, module), names.into_iter().collect())
            })
            .collect();

        let mut report = Vec::new();
        for (library, declared) in &stub {
            let listed: BTreeSet<&str> = ROCQ_CONTRACT_NAMES
                .iter()
                .filter(|(listed_library, _)| listed_library == library)
                .flat_map(|(_, names)| names.iter().copied())
                .collect();
            let missing: Vec<String> = declared
                .iter()
                .filter(|name| !listed.contains(name.as_str()))
                .filter(|name| !READER_OVER_COLLECTION.contains(&(library.as_str(), name.as_str())))
                .map(|name| format!("            \"{name}\","))
                .collect();
            if !missing.is_empty() {
                report.push(format!(
                    "{library} declares {} name(s) its group lacks; add them:\n{}",
                    missing.len(),
                    missing.join("\n")
                ));
            }
            let stale: Vec<&str> = listed
                .iter()
                .filter(|name| !declared.contains(**name))
                .copied()
                .collect();
            if !stale.is_empty() {
                report.push(format!(
                    "{library} no longer declares these; delete them from its group: {}",
                    stale.join(", ")
                ));
            }
        }
        for (library, _) in ROCQ_CONTRACT_NAMES {
            if !stub.iter().any(|(stub_library, _)| stub_library == library) {
                report.push(format!(
                    "{library} is not a stub library; delete its group"
                ));
            }
        }
        for &(library, name) in READER_OVER_COLLECTION {
            let collected = stub.iter().any(|(stub_library, declared)| {
                stub_library == library && declared.contains(name)
            });
            let listed = ROCQ_CONTRACT_NAMES
                .iter()
                .any(|&(listed_library, names)| listed_library == library && names.contains(&name));
            if !collected || listed {
                report.push(format!(
                    "the allowance for `{name}` in {library} is stale (the reader collects it: \
                     {collected}; ROCQ_CONTRACT_NAMES carries it: {listed}); update \
                     READER_OVER_COLLECTION"
                ));
            }
        }
        assert!(
            report.is_empty(),
            "ROCQ_CONTRACT_NAMES in core/wasm-to-v/src/rocq_names.rs has drifted from \
             the vendored stub in core/wasm-to-v/rocq-stub/:\n\n{}",
            report.join("\n\n")
        );

        let listed_order: Vec<&str> = ROCQ_CONTRACT_NAMES
            .iter()
            .map(|&(library, _)| library)
            .collect();
        let stub_order: Vec<&str> = stub.iter().map(|(library, _)| library.as_str()).collect();
        assert_eq!(
            listed_order, stub_order,
            "ROCQ_CONTRACT_NAMES must hold one group per stub file, in STUB_MODULES order",
        );
    }

    /// The names `upstream_declared_names` collects from the stub that are no
    /// top-level declaration, as (library, name). The reader does not track
    /// `Module` scope, so `int_of_Z`, declared inside `Wasm.numerics`'s
    /// `Module Wasm_int`, comes back bare. A `.v` only ever spells it
    /// `Wasm_int.int_of_Z`, which a top-level `Definition int_of_Z` cannot
    /// capture, so `ROCQ_CONTRACT_NAMES` leaves it out, and
    /// [`the_contract_deny_list_is_the_stub_vocabulary`] allows exactly these.
    const READER_OVER_COLLECTION: &[(&str, &str)] = &[("Wasm.numerics", "int_of_Z")];

    /// The `.glob` kinds `coqc` tags a declaration with that a generated `.v`
    /// imports: axioms and parameters, constructors, definitions, inductive
    /// types, record projections, and records (a `Class` is recorded as one).
    const GLOB_DECLARATION_KINDS: &[&str] = &["ax", "constr", "def", "ind", "proj", "rec"];

    /// The `.glob` kinds that record no name a generated `.v` can capture: a
    /// local binder; an eliminator Rocq derives (`_rect`, `_ind`, …), which the
    /// emitter never spells; and a module name, which lives in the module
    /// namespace, so a `Definition` spelled like it leaves the qualified paths
    /// through the module resolving.
    const GLOB_NON_DECLARATION_KINDS: &[&str] = &["binder", "scheme", "mod"];

    /// The top-level declarations `coqc` recorded in one stub file's `.glob`.
    struct GlobDeclarations {
        /// The logical library `coqc` compiled the file as, from its `F` line.
        library: String,
        /// The declarations outside any module (a section does not change the
        /// recorded path). One inside a module (`Wasm_int.int_of_Z`) is reached
        /// only qualified, which no `Definition` captures, so it is not kept.
        top_level: BTreeSet<String>,
    }

    /// Reads the declarations a `.glob` file records. A declaration line is
    /// `<kind> <start>:<end> <module path> <name>`, with `<>` as the path of a
    /// top-level one; a reference line starts with `R` and its position, and
    /// names a declaration made elsewhere. A kind in neither
    /// [`GLOB_DECLARATION_KINDS`] nor [`GLOB_NON_DECLARATION_KINDS`] fails the
    /// read, so a declaration form the stub grows is classified by a person
    /// rather than silently dropped.
    fn glob_declarations(text: &str, file: &str) -> GlobDeclarations {
        let mut lines = text.lines();
        let library = lines
            .find_map(|line| line.strip_prefix('F'))
            .unwrap_or_else(|| panic!("{file} names no library: it has no `F` line"))
            .to_string();
        let mut declarations = GlobDeclarations {
            library,
            top_level: BTreeSet::new(),
        };
        for line in lines {
            let is_reference = line
                .strip_prefix('R')
                .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
            if line.trim().is_empty() || is_reference {
                continue;
            }
            let [kind, _span, path, name, ..] = line.split_whitespace().collect::<Vec<_>>()[..]
            else {
                panic!("{file}: unreadable glob line `{line}`");
            };
            if GLOB_NON_DECLARATION_KINDS.contains(&kind) {
                continue;
            }
            assert!(
                GLOB_DECLARATION_KINDS.contains(&kind),
                "{file}: coqc recorded `{name}` with the unclassified kind `{kind}`. Decide \
                 whether it declares a name a generated .v imports, and add the kind to \
                 GLOB_DECLARATION_KINDS or GLOB_NON_DECLARATION_KINDS",
            );
            if path == "<>" {
                declarations.top_level.insert(name.to_string());
            }
        }
        declarations
    }

    /// `ROCQ_CONTRACT_NAMES` against an oracle that shares nothing with how
    /// the list was made. The list was generated by `upstream_declared_names`,
    /// and [`the_contract_deny_list_is_the_stub_vocabulary`] checks it against
    /// that same reader, so a declaration form the reader misses (a mutual
    /// `Inductive a … with b …`, whose `with` it does not treat as binding) is
    /// missing from both sides and passes. This reads the declarations from
    /// `coqc` instead: compiling the stub writes a `.glob` file per library,
    /// recording the declarations Rocq elaborated (though not a record's
    /// constructor, which the emitter never spells), and each library's
    /// top-level declarations must equal its group as a set.
    ///
    /// No difference is allowed beyond what the translator's list documents.
    /// Module names (`Wasm_int`) and derived eliminators are excluded by kind,
    /// see [`GLOB_NON_DECLARATION_KINDS`], and a declaration `coqc` records
    /// inside a module (`int_of_Z`, inside `Module Wasm_int`) is not top-level,
    /// so the list must not carry it. The library names are `coqc`'s own too,
    /// read from each file's `F` line.
    ///
    /// Elaboration needs `coqc`, so this skips, saying so, where it is absent.
    #[test]
    fn the_contract_deny_list_matches_what_coqc_records() {
        let Some(coqc) = find_coqc() else {
            eprintln!(
                "skipped: coqc not found (set COQC or put coqc on PATH). \
                 ROCQ_CONTRACT_NAMES was held to the stub by the text reader only; \
                 the declarations coqc records were not read, so a declaration \
                 form that reader misses is unchecked on this run."
            );
            return;
        };
        let work = compile_stub(&coqc, "glob");
        let recorded: Vec<GlobDeclarations> = STUB_MODULES
            .iter()
            .map(|&(dir, module)| {
                let path = work.join(dir).join(format!("{module}.glob"));
                let text = std::fs::read_to_string(&path).unwrap_or_else(|e| {
                    panic!("coqc wrote no glob file {}: {e}", path.display())
                });
                glob_declarations(&text, &format!("{dir}/{module}.glob"))
            })
            .collect();

        let mut report = Vec::new();
        for declarations in &recorded {
            let library = declarations.library.as_str();
            let listed: BTreeSet<&str> = ROCQ_CONTRACT_NAMES
                .iter()
                .filter(|&&(listed_library, _)| listed_library == library)
                .flat_map(|&(_, names)| names.iter().copied())
                .collect();
            let missing: Vec<&str> = declarations
                .top_level
                .iter()
                .map(String::as_str)
                .filter(|name| !listed.contains(name))
                .collect();
            if !missing.is_empty() {
                report.push(format!(
                    "{library}: coqc records these declarations, which its group lacks: {}",
                    missing.join(", ")
                ));
            }
            let extra: Vec<&str> = listed
                .iter()
                .copied()
                .filter(|name| !declarations.top_level.contains(*name))
                .collect();
            if !extra.is_empty() {
                report.push(format!(
                    "{library}: its group lists these, which coqc records no top-level \
                     declaration of: {}",
                    extra.join(", ")
                ));
            }
        }
        let recorded_libraries: BTreeSet<&str> = recorded
            .iter()
            .map(|declarations| declarations.library.as_str())
            .collect();
        let listed_libraries: BTreeSet<&str> = ROCQ_CONTRACT_NAMES
            .iter()
            .map(|&(library, _)| library)
            .collect();
        if recorded_libraries != listed_libraries {
            report.push(format!(
                "coqc compiled the libraries {recorded_libraries:?}, but the list groups \
                 {listed_libraries:?}"
            ));
        }
        assert!(
            report.is_empty(),
            "ROCQ_CONTRACT_NAMES in core/wasm-to-v/src/rocq_names.rs disagrees with the \
             declarations coqc records for the vendored stub:\n{}\n\
             work dir kept for inspection: {}",
            report.join("\n"),
            work.display()
        );
        let _ = std::fs::remove_dir_all(&work);
    }

    /// The Rocq vernacular an emitted module binds a name with, and all of it.
    /// `Translator::translate` in `core/wasm-to-v/src/translator.rs` is the
    /// only writer of top-level sentences, and the only sentences it writes
    /// that introduce a name are its `Definition`s (the preamble helpers, one
    /// per surviving function, the module record, and the per-spec
    /// obligations), its `Theorem`s, and the `Context` the `Section Host` block
    /// opens with. The rest — `Require`, `From … Require`, `Open Scope`,
    /// `Section`/`End`, `Proof`/`Qed` — bind nothing an emitted term can name.
    const EMITTED_BINDING_KEYWORDS: &[&str] = &["Definition", "Theorem", "Context"];

    /// Every name an emitted module binds, in emission order.
    ///
    /// All three forms share one shape: the bound names are the identifiers
    /// between the keyword and the first `:`, whether that colon opens a type
    /// annotation (`Definition is_prime : module_func`, `Theorem valid_m :
    /// ValidModule m`, ``Context `{ho: host}``) or heads the `:=` of an
    /// annotation-free helper (`Definition Mg mut t init :=`). A helper's
    /// parameters are therefore bound names too, which is the point — a
    /// parameter shadows inside the body exactly as the definition's own name
    /// shadows outside it, and either way a token spelled like a stub
    /// declaration has stopped referring to one.
    ///
    /// Takes text whose comments are already stripped, so an identifier inside
    /// an emitted `(*name*)` name-section annotation cannot be read as a
    /// binding.
    fn emitted_bindings(stripped: &str) -> Vec<&str> {
        let tokens = tokenize(stripped);
        let mut names = Vec::new();
        let mut at = 0;
        while at < tokens.len() {
            let keyword = ident_at(&tokens, at);
            at += 1;
            if !keyword.is_some_and(|k| EMITTED_BINDING_KEYWORDS.contains(&k)) {
                continue;
            }
            while at < tokens.len() && !is_punct(&tokens, at, ':') {
                if let Some(name) = ident_at(&tokens, at) {
                    names.push(name);
                }
                at += 1;
            }
        }
        names
    }

    /// [`emitted_bindings`] is the other half of the audit's measuring
    /// instrument, and a binding form it misses is a name that can collide with
    /// a stub declaration unnoticed — which is the whole reason the audit may
    /// read a token as a reference. This pins every form the emitter writes,
    /// against a miniature module shaped like a real one.
    ///
    /// The two traps are the point of the fixture. A definition named after a
    /// constructor it also *references* in its body (`ROI_eq`) must be reported
    /// once, as a binding — the collision case a fixture rename causes. And a
    /// constructor a body only mentions (`BOI_add`) must not be reported at
    /// all, or the audit would start rejecting honest producers.
    #[test]
    fn emitted_bindings_reads_every_emitted_binding_form() {
        let source = r#"
Require Import List.
From Wasm Require Import datatypes.
Local Delimit Scope Z_scope with Zst.

Definition Mg mut t init := {|modglob_type := {|tg_mut := mut; tg_t := t|}|}.

Definition ROI_eq : module_func := {|
  modfunc_body :=
    BI_relop T_i32 (Relop_i ROI_eq) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    nil;
|}.

Definition m__S_specs : list hassert := (@nil hassert).

Section Host.
Context `{ho: host}.

Theorem valid_m : ValidModule m.
Proof.
Admitted.

End Host.
"#;
        assert_eq!(
            emitted_bindings(source),
            [
                "Mg",
                "mut",
                "t",
                "init",
                "ROI_eq",
                "m__S_specs",
                "ho",
                "valid_m",
            ]
        );
    }

    /// Gallina's `-` is an infix operator, so a negative integer constant has to
    /// reach the `.v` parenthesized: `Vi32 -1` parses as the subtraction
    /// `Vi32 - 1`, and `coqc` rejects the whole module with "The term `Vi32` has
    /// type `Z -> value_num` while it is expected to have type `nat`" — one
    /// negative constant anywhere makes proof mode unusable for the program
    /// (#314).
    ///
    /// The corpus-wide scan is the load-bearing half: it holds every emitter
    /// that renders a Rocq term to the rule, not only the arm this fixture
    /// happens to reach. The per-spelling assertions then pin that the fixture
    /// keeps *producing* a negative everywhere one is reachable — `i8`/`i16`/
    /// `i32` share `i32.const` while `i64` has its own arm, the two `MIN` values
    /// are the widest negatives each width can carry, the two unsigned cases are
    /// negatives no minus sign appears in the source for, and the two `T_const`
    /// spellings come from the separate `hassert` obligation printer.
    ///
    /// The scan runs over [`corpus_modules`] rather than [`CORPUS`] so linked
    /// modules are in it. That was a distinction without a difference while every
    /// constant in the corpus was chosen by a fixture author; a merged foreign
    /// body's constants are chosen by its own compiler, and one of them is
    /// already `i32::MIN`.
    #[test]
    fn negative_constants_are_parenthesized() {
        const FIXTURE: &str = "spec_negative_consts.inf";

        let generated = corpus_modules();
        let unparenthesized: Vec<String> = generated
            .iter()
            .flat_map(|m| {
                m.v.lines()
                    .filter(|line| line.contains("Vi32 -") || line.contains("Vi64 -"))
                    .map(move |line| format!("{}: {}", m.source, line.trim()))
            })
            .collect();
        assert!(
            unparenthesized.is_empty(),
            "a negative constant reached the `.v` unparenthesized; Gallina reads \
             it as a subtraction and `coqc` rejects the module:\n{}",
            unparenthesized.join("\n")
        );

        let v = &generated
            .iter()
            .find(|m| m.source == FIXTURE)
            .unwrap_or_else(|| panic!("{FIXTURE} must be a CORPUS entry"))
            .v;
        for needle in [
            "BI_const_num (Vi32 (-8))",                   // i8
            "BI_const_num (Vi32 (-300))",                 // i16
            "BI_const_num (Vi32 (-70000))",               // i32
            "BI_const_num (Vi32 (-2147483648))",          // i32 minimum
            "BI_const_num (Vi32 (-1))",                   // u32 all-ones
            "BI_const_num (Vi64 (-4294967296))",          // i64
            "BI_const_num (Vi64 (-9223372036854775808))", // i64 minimum
            "BI_const_num (Vi64 (-1))",                   // u64 all-ones
            "T_const (Vi32 (-70000))",                    // obligation term, i32
            "T_const (Vi64 (-4294967296))",               // obligation term, i64
        ] {
            assert!(
                v.contains(needle),
                "{FIXTURE} no longer emits `{needle}`; the coqc gate would stop \
                 covering that constant:\n{v}"
            );
        }
    }

    /// `&&`/`||` lower to a valued `if (result i32)` block, which proof-mode
    /// translation renders as a valued `BI_if`. This fixture is the first corpus
    /// producer of `BT_valtype (Some ...)` — via its *executable* functions
    /// `guard_div`/`either`, whose bodies survive in the module record.
    ///
    /// The obligations are the other half. A term-position `&&`/`||` cannot be
    /// an eager `T_binop`: the term language is strict in every operand, so an
    /// eager encoding demands the operand the compiled code branches around and
    /// turns a claim the program satisfies into a refutable one. The fixture
    /// therefore carries the witness shape in every term position — a pure
    /// `let`, an `if` condition, a comparison operand, and nested on the right —
    /// and this gate pins both directions: the two eager spellings are absent,
    /// and the witness spellings that replaced them are present.
    ///
    /// The absence half is only as strong as the fixture's reach. `&&`/`||`
    /// aside, `Binop_i BOI_and`/`BOI_or` come from bitwise `&`/`|` and from the
    /// masks that narrow a sub-word unsigned result, and the fixture has neither,
    /// so a regression to eager lowering has nowhere to hide behind an unrelated
    /// producer.
    #[test]
    fn short_circuit_emits_valued_bi_if() {
        let v = generate_v("spec_short_circuit.inf", "spec_short_circuit");
        assert!(
            v.contains("BI_if (BT_valtype (Some (T_num T_i32)))"),
            "expected a valued `BI_if` from short-circuit `&&`/`||` lowering; got:\n{v}"
        );
        for eager in ["Binop_i BOI_and", "Binop_i BOI_or"] {
            assert!(
                !v.contains(eager),
                "short-circuit lowering must not emit a term-level `{eager}`; got:\n{v}"
            );
        }
        for (needle, what) in [
            (
                "HA_ex (HA_and (Hor ",
                "a term-position operator is an `HA_ex` binder whose body leads \
                 with the two-armed constraint pinning it",
            ),
            (
                "(HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) \
                 (T_local 0%N) (T_const (Vi32 0))) (T_const (Vi32 0)))) \
                 (term_eq (T_lvar 0) (T_const (Vi32 1))))",
                "the taken arm of a `||` pins the witness to 1 without \
                 evaluating the right operand",
            ),
            (
                "(HA_and (term_eq (T_relop T_i32 (Relop_i (ROI_gt SX_S)) \
                 (T_local 0%N) (T_const (Vi32 0))) (T_const (Vi32 0))) \
                 (term_eq (T_lvar 0) (T_const (Vi32 0))))",
                "the skipped arm of an `&&` pins the witness to 0 without \
                 evaluating the right operand",
            ),
            (
                "HA_ex (HA_ex (HA_and (Hor ",
                "a right-nested pair of operators binds two witnesses",
            ),
            (
                "(term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_local 0%N) \
                 (T_const (Vi32 0))) (T_const (Vi32 0))) (HA_and (Hor ",
                "the inner operator's constraint sits inside the outer's \
                 skipped arm, the only arm that evaluates it",
            ),
        ] {
            assert!(v.contains(needle), "{what}; expected `{needle}` in:\n{v}");
        }
    }

    /// Committed `.v` golden for the PrimeExample fixture — the repository's first
    /// checked-in Rocq artifact. Regenerate with the `#[ignore]`d
    /// [`regenerate::regenerate_prime_example_v`] after an intentional emitter
    /// change.
    fn prime_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("rocq_prime_example.v")
    }

    fn bounded_prime_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("rocq_prime_bounded_example.v")
    }

    fn false_certificate_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("rocq_false_certificate.v")
    }

    fn narrow_discharge_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_narrow_discharge.v")
    }

    /// Committed `.v` golden for the linked-external fixture, a selected
    /// discharge artifact. Two comparisons hold it to its producer:
    /// [`producer_golden_linked_extern_matches_committed_v`] here, through the
    /// [`LINKED_CORPUS`] entry, and `rocq_dischargeability`'s export, which
    /// regenerates it from its own case list and refuses to publish on a
    /// mismatch. The generator is shared; the inputs are stated twice, and the
    /// discharge suite's cross-list guard pins them equal, so a divergence in
    /// either input is a red test that names the literal, not a silent split
    /// between the bytes a companion proof is written against and the bytes
    /// `coqc` elaborates. Regenerated with the `#[ignore]`d
    /// [`regenerate::regenerate_linked_extern_v`].
    fn linked_extern_golden_path() -> PathBuf {
        get_test_data_path().join("rocq").join("spec_linked_extern.v")
    }

    #[test]
    fn producer_golden_bounded_prime_matches_committed_v() {
        let generated = generate_v(
            "rocq_prime_bounded_example.inf",
            "rocq_prime_bounded_example",
        );
        let golden_path = bounded_prime_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with `cargo test -p inference-tests \
                 regenerate_bounded_prime_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for rocq_prime_bounded_example.inf drifted from {}",
            golden_path.display()
        );

        if let Err(error) =
            validate_producer_contract(&golden, &BOUNDED_PRIME_PAYLOADS, &BOUNDED_PRIME_THEOREMS)
        {
            panic!(
                "the lookup guard, signed bound, `n > 1` antecedent, primality obligations, and exact ordered theorems drifted:\n{error}\n{golden}"
            );
        }
    }

    #[test]
    fn producer_golden_false_certificate_matches_committed_v() {
        let generated = generate_v("rocq_false_certificate.inf", "rocq_false_certificate");
        let golden_path = false_certificate_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with `cargo test -p inference-tests \
                 regenerate_false_certificate_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for rocq_false_certificate.inf drifted from {}",
            golden_path.display()
        );
        if let Err(error) = validate_producer_contract(
            &golden,
            &FALSE_CERTIFICATE_PAYLOADS,
            &FALSE_CERTIFICATE_THEOREMS,
        ) {
            panic!(
                "the false certificate's singleton contradictory payload or exact ordered theorems drifted:\n{error}\n{golden}"
            );
        }
    }

    #[test]
    fn producer_golden_narrow_discharge_matches_committed_v() {
        let generated = generate_v("spec_narrow_discharge.inf", "spec_narrow_discharge");
        let golden_path = narrow_discharge_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with `cargo test -p inference-tests \
                 regenerate_narrow_discharge_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_narrow_discharge.inf drifted from {}",
            golden_path.display()
        );

        if let Err(error) = validate_producer_contract(
            &golden,
            &NARROW_DISCHARGE_PAYLOADS,
            &NARROW_DISCHARGE_THEOREMS,
        ) {
            panic!(
                "the complete narrow Himpl roots, domain antecedents, consequents, or exact ordered theorems drifted:\n{error}\n{golden}"
            );
        }
    }

    /// The linked-external golden's other comparison runs in the discharge
    /// suite under the build workflow, not under the gate this module feeds.
    /// Comparing here as well keeps the gate that elaborates the merged
    /// module's `.v` self-contained about the bytes a companion proof was
    /// written against: a producer change that moves them is red in the same
    /// job that elaborates them.
    #[test]
    fn producer_golden_linked_extern_matches_committed_v() {
        let generated = linked_corpus_entry_v("spec_linked_extern.inf");
        let golden_path = linked_extern_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with `cargo test -p inference-tests \
                 regenerate_linked_extern_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for the linked spec_linked_extern.inf drifted from {}",
            golden_path.display()
        );
    }

    /// The proof-mode `.v` for the PrimeExample fixture must match a committed
    /// golden byte-for-byte, and that golden must carry the wasm-verifier contract
    /// shape: the module record omits the spec function (only `is_prime` survives),
    /// the obligation is a first-class `hassert` whose cross-call resolves to the
    /// defined function at index 0, an existential arm introduces an `HA_ex`
    /// binder, and both the module- and spec-level theorems are present.
    #[test]
    fn prime_example_matches_committed_v_golden() {
        let generated = generate_v("rocq_prime_example.inf", "rocq_prime_example");
        let golden_path = prime_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_prime_example_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for rocq_prime_example.inf drifted from the committed \
             golden {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_prime_example_v -- --ignored`",
            golden_path.display()
        );

        // Belt-and-braces on the golden's contract shape, independent of the byte
        // compare so a future regeneration cannot silently launder a contract
        // regression into the committed file.
        assert_eq!(
            golden.matches(": module_func").count(),
            1,
            "the module record must contain exactly one function body (`is_prime`); \
             the spec function must be omitted:\n{golden}"
        );
        assert!(
            !golden.contains("Definition prime_spec"),
            "the spec function `prime_spec` must not appear as a module definition:\n{golden}"
        );
        assert!(
            golden.contains("rocq_prime_example__prime_properties_hspec1 : hassert"),
            "the obligation must be emitted as a first-class `hassert`:\n{golden}"
        );
        assert!(
            golden.contains("T_app 0 ((T_local 0%N) :: nil)"),
            "the `is_prime` cross-call must resolve to defined-fn index 0:\n{golden}"
        );
        assert!(
            golden.contains("HA_ex"),
            "the existential else arm must introduce an `HA_ex` binder:\n{golden}"
        );
        assert!(
            golden.contains("Theorem valid_rocq_prime_example : ValidModule rocq_prime_example."),
            "the 1-ary module-validity theorem must be present:\n{golden}"
        );
        assert!(
            golden.contains(
                "Theorem valid_rocq_prime_example__prime_properties : \
                 ValidSpec rocq_prime_example rocq_prime_example__prime_properties_specs."
            ),
            "the spec-validity theorem must be present:\n{golden}"
        );
    }

    /// Committed `.v` golden for the contextual-literal-typing fixture.
    /// Regenerate with the `#[ignore]`d [`regenerate::regenerate_literal_ctx_v`]
    /// after an intentional emitter change.
    fn literal_ctx_golden_path() -> PathBuf {
        get_test_data_path().join("rocq").join("spec_literal_ctx.v")
    }

    /// A specification body types its integer literals from the positions they
    /// appear in, and the emitted `.v` is where that becomes checkable end to
    /// end: an obligation is only about the program that runs if its constants
    /// are the constants the program computes.
    ///
    /// Every literal in the fixture is wider than `i32`, so each `Vi64` below is
    /// load-bearing — a literal left at the `i32` default could not carry the
    /// value at all. `4294967296` is peer-typed by the `i64` slot it is compared
    /// against, `u64::MAX` is typed by the `u64` parameter it is passed to and
    /// reaches Rocq as the bit pattern `(-1)`, `main`'s argument literal is typed
    /// by `scaled`'s parameter, and the return position is typed by `threshold`'s
    /// declared `-> i64` — which the first obligation then applies, so the width
    /// the return position chose is visible in the claim and not only in the
    /// module record.
    #[test]
    fn spec_literal_ctx_matches_committed_v_golden() {
        let generated = generate_v("spec_literal_ctx.inf", "spec_literal_ctx");
        let golden_path = literal_ctx_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_literal_ctx_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_literal_ctx.inf drifted from the committed \
             golden {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_literal_ctx_v -- --ignored`",
            golden_path.display()
        );

        // Contract shape, asserted independently of the byte compare so a future
        // regeneration cannot launder a typing regression into the golden.
        assert!(
            golden.contains("Vi64 4294967296"),
            "the comparison operand must be peer-typed `i64`:\n{golden}"
        );
        assert!(
            golden.contains("Vi64 (-1)"),
            "`u64::MAX` at a `u64` parameter must reach Rocq as the `i64` bit \
             pattern (-1):\n{golden}"
        );
        assert!(
            !golden.contains("Vi32 4294967296"),
            "no literal in this fixture fits `i32`; a `Vi32` spelling of one \
             would mean the default won over the position:\n{golden}"
        );
        assert!(
            golden.contains("BI_const_num (Vi64 4294967296)"),
            "the executable `main` must pass its argument literal at `i64` \
             width:\n{golden}"
        );
        assert!(
            golden.contains("(T_app 2 nil) (T_const (Vi64 4294967296))"),
            "the return-position literal must reach an obligation, compared \
             against `threshold`'s result at the width its `-> i64` chose:\n{golden}"
        );
        assert!(
            !golden.contains("HA_true"),
            "no obligation here may be vacuous; an `HA_true` would mean a claim \
             collapsed away and the golden was regenerated from the \
             collapse:\n{golden}"
        );
    }

    /// Committed `.v` golden for the `exists`-kind reachability fixture.
    /// Regenerate with the `#[ignore]`d [`regenerate::regenerate_exists_spec_v`]
    /// after an intentional emitter change.
    fn exists_spec_golden_path() -> PathBuf {
        get_test_data_path().join("rocq").join("rocq_exists_spec.v")
    }

    /// The proof-mode `.v` for the `exists`-kind fixture must match a committed
    /// golden byte-for-byte, and the golden must carry the reachability
    /// contract shape: the spec function is RETAINED in the module record with
    /// a vanilla body and a choice-suffixed type, the obligation is a
    /// `reachability_spec` record whose payload reads the real frame slots,
    /// the visible-locs list carries the entry parameter and both NAMED
    /// choices while excluding the anonymous one, and the kind selects
    /// `ValidExistsSpec` — never `ValidSpec` — over the payload.
    #[test]
    fn exists_spec_matches_committed_v_golden() {
        let generated = generate_v("rocq_exists_spec.inf", "rocq_exists_spec");
        let golden_path = exists_spec_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_exists_spec_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for rocq_exists_spec.inf drifted from the committed \
             golden {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_exists_spec_v -- --ignored`",
            golden_path.display()
        );

        // Contract shape, asserted independently of the byte compare so a
        // future regeneration cannot launder a reachability regression into
        // the golden.
        assert!(
            golden.contains("From WasmVerifier Require Import Assertions Verifier Exists.\n"),
            "a reachability-bearing module must import the `Exists` contract:\n{golden}"
        );
        assert!(
            golden.contains("Definition ex_double : module_func :="),
            "the exists spec function must be RETAINED in the module record — \
             the obligation's `reach_func` looks it up there:\n{golden}"
        );
        assert!(
            golden.contains(
                "Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i64 :: T_num T_i32 :: nil) (nil)"
            ),
            "the retained function's type must carry the hidden choice suffix \
             (entry i32, then the i32/i64/i32 choices), with no result:\n{golden}"
        );
        assert!(
            golden.contains("reach_func := 1%N; reach_entry_arity := 1%nat"),
            "the record must name the retained function's `mod_funcs` index and \
             the declared-parameter count ahead of the suffix:\n{golden}"
        );
        assert!(
            golden.contains("reach_visible_locs := (0%N :: 1%N :: 2%N :: nil)"),
            "visible locs must be the entry parameter plus the two NAMED \
             choices — the anonymous call-argument choice at slot 3 has no \
             source-visible face and must be excluded:\n{golden}"
        );
        assert!(
            golden.contains("(T_app 0 ((T_local 3%N) :: nil))"),
            "the payload must still READ the anonymous choice through its \
             frame slot — excluded from the observation, not from the \
             claim:\n{golden}"
        );
        assert!(
            golden.contains(
                "Definition rocq_exists_spec__ReachableDouble_specs : list hassert := \
                 (@nil hassert)."
            ),
            "the universal list must stay, explicitly typed and empty — the \
             exists payload must NOT be emitted under `ValidSpec`:\n{golden}"
        );
        assert!(
            golden.contains(
                "Theorem valid_exists_rocq_exists_spec__ReachableDouble : \
                 ValidExistsSpec rocq_exists_spec rocq_exists_spec__ReachableDouble__ex_specs."
            ),
            "the exists partition must be consumed by a `ValidExistsSpec` \
             theorem:\n{golden}"
        );
        assert!(
            !golden.contains("HA_has_type"),
            "a reachability payload denotes against the real reached frame, \
             where every slot already carries its runtime type — the universal \
             slot guards must not appear:\n{golden}"
        );
        assert!(
            !golden.contains("BI_forall") && !golden.contains("BI_exists"),
            "the retained body must be vanilla WASM — no non-det constructor \
             may survive:\n{golden}"
        );
    }

    /// Committed `.v` golden for the module-constants fixture. Regenerate with
    /// the `#[ignore]`d [`regenerate::regenerate_module_consts_v`] after an
    /// intentional emitter change.
    fn module_consts_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_module_consts.v")
    }

    /// The proof-mode `.v` for the module-constants fixture must match a
    /// committed golden byte-for-byte, and the golden must carry what a module
    /// constant means on each side of the translation: in the module, an active
    /// data segment directly above the stack holding the array and struct
    /// constants' bytes; in a specification, the computed value — a constant
    /// term where the source names `TOTAL`, `WEIGHTS[3]` or a field of
    /// `BOUNDS`.
    #[test]
    fn spec_module_consts_matches_committed_v_golden() {
        let generated = generate_v("spec_module_consts.inf", "spec_module_consts");
        let golden_path = module_consts_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_module_consts_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_module_consts.inf drifted from the committed golden {}; \
             if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_module_consts_v -- --ignored`",
            golden_path.display()
        );

        // The 16 bytes of `WEIGHTS` and the 8 of `BOUNDS` take 24 bytes, so the
        // default stack gives up 32 and the segment starts at 65504.
        assert!(
            golden.contains("moddata_mode := MD_active 0%N (    BI_const_num (Vi32 65504) ::"),
            "the data segment must sit directly above the stack:\n{golden}"
        );
        let spec = |n: u32| {
            let head = format!("Definition spec_module_consts__ModuleConsts_hspec{n} : hassert :=");
            let start = golden
                .find(&head)
                .unwrap_or_else(|| panic!("no hspec{n} in:\n{golden}"));
            let body = &golden[start + head.len()..];
            body[..body.find("\nDefinition").unwrap_or(body.len())].to_string()
        };
        assert!(
            spec(1).contains("(T_const (Vi32 15)) (T_const (Vi32 15))")
                && spec(1).contains("(T_const (Vi32 8)) (T_const (Vi32 8))"),
            "`TOTAL` and `WEIGHTS[3]` must be their computed values:\n{}",
            spec(1)
        );
        assert!(
            spec(3).contains("(T_const (Vi32 (-100)))") && spec(3).contains("(T_const (Vi32 100))"),
            "the fields of `BOUNDS` must be their computed values:\n{}",
            spec(3)
        );
    }

    /// Committed `.v` golden for the aggregate-arguments fixture. Regenerate with
    /// the `#[ignore]`d [`regenerate::regenerate_aggregate_arguments_v`] after an
    /// intentional emitter change.
    fn aggregate_arguments_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_aggregate_arguments.v")
    }

    /// The proof-mode `.v` for the aggregate-arguments fixture must match a
    /// committed golden byte-for-byte. An obligation over a call that takes a
    /// struct or an array applies the callee's scalar adapter, so the golden must
    /// define each adapter as a function of the module like any other and apply it,
    /// and must never apply the function behind it.
    #[test]
    fn spec_aggregate_arguments_matches_committed_v_golden() {
        let generated = generate_v("spec_aggregate_arguments.inf", "spec_aggregate_arguments");
        let golden_path = aggregate_arguments_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_aggregate_arguments_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_aggregate_arguments.inf drifted from the committed golden \
             {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_aggregate_arguments_v -- --ignored`",
            golden_path.display()
        );

        // An application names its function by position, and `coqc` would accept
        // any position whose function has the right arity.
        let functions = golden
            .split_once("mod_funcs :=")
            .and_then(|(_, rest)| rest.split_once("nil;"))
            .map(|(list, _)| list.split("::").map(str::trim).collect::<Vec<_>>())
            .expect("the module record lists its functions");
        let position = |name: &str| {
            functions
                .iter()
                .position(|function| *function == name)
                .unwrap_or_else(|| panic!("no `{name}` among {functions:?}"))
        };
        for (hspec, applied, arguments) in [
            ("Heads_hspec1", "older_result", "(T_local 0%N) :: (T_local 1%N) :: (T_local 0%N)"),
            (
                "Heads_hspec2",
                "Head_same_result",
                "(T_local 0%N) :: (T_local 1%N) :: (T_local 0%N) :: (T_local 1%N)",
            ),
            (
                "Heads_hspec3",
                "older_result",
                "(T_const (Vi64 10)) :: (T_const (Vi32 3)) :: (T_local 0%N)",
            ),
            (
                "Readings_hspec1",
                "usable_result",
                "(T_local 3%N) :: (T_local 0%N) :: (T_local 1%N) :: (T_local 2%N)",
            ),
            (
                "Readings_hspec2",
                "usable_result",
                "(T_const (Vi32 0)) :: (T_const (Vi32 200)) :: (T_const (Vi32 (-7))) :: \
                 (T_const (Vi32 1))",
            ),
            (
                "Readings_hspec4",
                "older_result",
                "(T_const (Vi64 1)) :: (T_const (Vi32 0)) :: (T_const (Vi64 2))",
            ),
            ("Levels_hspec1", "largest_result", "(T_local 0%N) :: (T_local 1%N) :: (T_local 2%N)"),
            ("Levels_hspec2", "largest_result", "(T_local 1%N) :: (T_local 2%N) :: (T_local 3%N)"),
            (
                "Levels_hspec3",
                "largest_result",
                "(T_const (Vi32 4)) :: (T_const (Vi32 9)) :: (T_const (Vi32 5))",
            ),
            ("Levels_hspec4", "width_result", "(T_local 0%N) :: (T_local 1%N)"),
        ] {
            let head = format!("Definition spec_aggregate_arguments__{hspec} : hassert :=");
            let (_, body) = golden.split_once(&head).unwrap_or_else(|| panic!("no {hspec}"));
            let body = body.split_once("\nDefinition").map_or(body, |(body, _)| body);
            let application = format!("(T_app {} ({arguments} :: nil))", position(applied));
            assert!(body.contains(&application), "{hspec} must hold {application}:\n{body}");
        }
        let first_adapter = position("older_result");
        for (_, rest) in golden.match_indices("T_app ").map(|(at, head)| golden.split_at(at + head.len())) {
            let index: usize = rest
                .split(' ')
                .next()
                .and_then(|index| index.parse().ok())
                .expect("an application names a position");
            assert!(index >= first_adapter, "function {index} takes an address");
        }
    }

    /// Committed `.v` golden for the aggregate-results fixture. Regenerate with
    /// the `#[ignore]`d [`regenerate::regenerate_aggregate_results_v`] after an
    /// intentional emitter change.
    fn aggregate_results_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_aggregate_results.v")
    }

    /// The proof-mode `.v` for the aggregate-results fixture must match a committed
    /// golden byte-for-byte. A result is one application per component, so the
    /// golden must apply, for each, the adapter that returns that component, and
    /// must hand a result on as the components of it.
    #[test]
    fn spec_aggregate_results_matches_committed_v_golden() {
        let generated = generate_v("spec_aggregate_results.inf", "spec_aggregate_results");
        let golden_path = aggregate_results_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_aggregate_results_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_aggregate_results.inf drifted from the committed golden \
             {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_aggregate_results_v -- --ignored`",
            golden_path.display()
        );

        // An application names its function by position, and the adapters of one
        // function take the same arguments, so `coqc` would accept either for the
        // other.
        let functions = golden
            .split_once("mod_funcs :=")
            .and_then(|(_, rest)| rest.split_once("nil;"))
            .map(|(list, _)| list.split("::").map(str::trim).collect::<Vec<_>>())
            .expect("the module record lists its functions");
        let app = |name: &str, args: &[&str]| {
            let position = functions
                .iter()
                .position(|function| *function == name)
                .unwrap_or_else(|| panic!("no `{name}` among {functions:?}"));
            format!("(T_app {position} ({} :: nil))", args.join(" :: "))
        };
        let slot = |n: u32| format!("(T_local {n}%N)");
        let head = |callee: &str, args: &[&str]| {
            [app(&format!("{callee}_result_whole"), args), app(&format!("{callee}_result_rem"), args)]
        };
        let [s0, s1, s2, s3] = [0, 1, 2, 3].map(slot);
        let equation = |l: &str, r: &str| format!("(term_eq {l} {r})");

        let [mid_whole, mid_rem] = head("advance", &[&s0, &s1, &s2]);
        let twice = head("advance", &[&mid_whole, &mid_rem, &s3]);
        let sum = format!("(T_binop T_i64 (Binop_i BOI_add) {s2} {s3})");
        let once = head("advance", &[&s0, &s1, &sum]);
        let encoded = head("encode", &[&s0, &s1]);
        let next = head("advance", &[&encoded[0], &encoded[1], "(T_const (Vi64 1))"]);
        let swapped = ["swap_result_0", "swap_result_1"].map(|name| app(name, &[&s0, &s1]));
        let restored =
            ["swap_result_0", "swap_result_1"].map(|name| app(name, &[&swapped[0], &swapped[1]]));
        let [whole, rem] = head("encode", &[&s0, "(T_const (Vi32 5))"]);
        for (hspec, expected) in [
            (
                "Heads_hspec1",
                vec![equation(&twice[0], &once[0]), equation(&twice[1], &once[1])],
            ),
            (
                "Heads_hspec2",
                vec![
                    format!("(T_relop T_i64 (Relop_i ROI_eq) {} {s0})", encoded[0]),
                    format!("(T_relop T_i32 (Relop_i ROI_eq) {} {s1})", encoded[1]),
                    format!("(T_relop T_i64 (Relop_i ROI_eq) {} ", next[0]),
                    format!("(T_relop T_i32 (Relop_i ROI_eq) {} {s1})", next[1]),
                ],
            ),
            (
                "Shapes_hspec1",
                vec![
                    format!("(T_relop T_i32 (Relop_i ROI_eq) {} {s1})", swapped[0]),
                    equation(&restored[0], &s0),
                    equation(&restored[1], &s1),
                ],
            ),
            (
                "Shapes_hspec2",
                vec![
                    app("older_result", &[&whole, &rem, "(T_const (Vi64 0))"])
                        .replacen("T_app", "HA_app_ok", 1),
                    app("older_result", &[&whole, &rem, &whole]),
                ],
            ),
        ] {
            let head = format!("Definition spec_aggregate_results__{hspec} : hassert :=");
            let (_, body) = golden.split_once(&head).unwrap_or_else(|| panic!("no {hspec}"));
            let body = body.split_once("\nDefinition").map_or(body, |(body, _)| body);
            for part in expected {
                assert!(body.contains(&part), "{hspec} must hold {part}:\n{body}");
            }
        }
    }

    /// Committed `.v` golden for the 128-bit-results fixture. Regenerate with the
    /// `#[ignore]`d [`regenerate::regenerate_wide_results_v`] after an intentional
    /// emitter change.
    fn wide_results_golden_path() -> PathBuf {
        get_test_data_path().join("rocq").join("spec_wide_results.v")
    }

    /// The proof-mode `.v` for the 128-bit-results fixture must match a committed
    /// golden byte-for-byte. A 128-bit result is the pair of the two applications
    /// that return its halves, so the golden must hold that pair, low half first,
    /// wherever the source compares, computes with or passes on what a call returns.
    #[test]
    fn spec_wide_results_matches_committed_v_golden() {
        let generated = generate_v("spec_wide_results.inf", "spec_wide_results");
        let golden_path = wide_results_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_wide_results_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_wide_results.inf drifted from the committed golden {}; \
             if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_wide_results_v -- --ignored`",
            golden_path.display()
        );

        // The two halves have one type and one argument list, so `coqc` would
        // accept them swapped.
        let functions = golden
            .split_once("mod_funcs :=")
            .and_then(|(_, rest)| rest.split_once("nil;"))
            .map(|(list, _)| list.split("::").map(str::trim).collect::<Vec<_>>())
            .expect("the module record lists its functions");
        let app = |name: &str, args: &[&str]| {
            let position = functions
                .iter()
                .position(|function| *function == name)
                .unwrap_or_else(|| panic!("no `{name}` among {functions:?}"));
            format!("(T_app {position} ({} :: nil))", args.join(" :: "))
        };
        let slot = |n: u32| format!("(T_local {n}%N)");
        let wide = |result: &str, args: &[&str]| {
            ["lo", "hi"].map(|half| app(&format!("{result}_{half}"), args))
        };
        let head = |args: &[&str]| {
            ["whole", "rem"].map(|field| app(&format!("encode_result_{field}"), args))
        };
        // The two terms of a pair are written without the parentheses they have as
        // arguments.
        let pair = |halves: &[String; 2]| {
            let [low, high] = halves.each_ref().map(|half| {
                half.strip_prefix('(').and_then(|half| half.strip_suffix(')')).expect("a term")
            });
            format!("({low}, {high})")
        };
        let equal = |l: &str, r: &str| format!("(W_true (W_rel WR_eq {l} {r}))");
        let [s0, s1, s2, s3] = [0, 1, 2, 3].map(slot);
        let first = pair(&[s0.clone(), s1.clone()]);

        let encoded = wide("decode_result", &[&s0, &s1]);
        let back = head(&[&encoded[0], &encoded[1]]);
        let split = head(&[&s0, &s1]);
        let whole = wide("decode_result", &[&split[0], &split[1]]);
        let mirrored = wide("mirror_result", &[&s0, &s1]);
        let twice = wide("mirror_result", &[&mirrored[0], &mirrored[1]]);
        let entry = [s0.as_str(), &s1, &s2, &s3];
        let amount = wide("renumber_result_amount", &entry);
        for (hspec, expected) in [
            (
                "Heads_hspec1",
                vec![
                    format!("(term_eq {} {s0})", back[0]),
                    format!("(term_eq {} {s1})", back[1]),
                ],
            ),
            (
                "Heads_hspec2",
                vec![
                    whole[0].replacen("T_app", "HA_app_ok", 1),
                    equal(&pair(&whole), &first),
                    format!("(T_relop T_i64 (Relop_i ROI_eq) {} {})", whole[0], split[1]),
                ],
            ),
            (
                "Entries_hspec1",
                vec![
                    format!("(W_rel WR_lts {} (W_const 0))", pair(&mirrored)),
                    format!("(W_def WB_add {} {first} (T_lvar 1, T_lvar 0))", pair(&mirrored)),
                    equal(&pair(&twice), &first),
                ],
            ),
            (
                "Entries_hspec2",
                vec![
                    equal(&pair(&amount), &pair(&[s1.clone(), s2.clone()])),
                    app("renumber_result_seq", &entry),
                    equal(
                        &pair(&wide("mirror_result", &[&amount[0], &amount[1]])),
                        &pair(&wide("mirror_result", &[&s1, &s2])),
                    ),
                ],
            ),
        ] {
            let head = format!("Definition spec_wide_results__{hspec} : hassert :=");
            let (_, body) = golden.split_once(&head).unwrap_or_else(|| panic!("no {hspec}"));
            let body = body.split_once("\nDefinition").map_or(body, |(body, _)| body);
            for part in expected {
                assert!(body.contains(&part), "{hspec} must hold {part}:\n{body}");
            }
        }
    }

    /// The committed golden for `spec_adapter_discharge.inf`, the small fixture
    /// whose claims about scalar adapters are discharged in full downstream.
    /// Regenerate with the `#[ignore]`d [`regenerate::regenerate_adapter_discharge_v`]
    /// after an intentional emitter change.
    fn adapter_discharge_golden_path() -> PathBuf {
        get_test_data_path().join("rocq").join("spec_adapter_discharge.v")
    }

    /// The proof-mode `.v` for the discharged adapter fixture must match its
    /// committed golden byte-for-byte: a downstream proof is about these exact
    /// bytes. The golden must apply the adapter of each result leaf where the
    /// source reads that leaf.
    #[test]
    fn spec_adapter_discharge_matches_committed_v_golden() {
        let generated = generate_v("spec_adapter_discharge.inf", "spec_adapter_discharge");
        let golden_path = adapter_discharge_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_adapter_discharge_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_adapter_discharge.inf drifted from the committed golden \
             {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_adapter_discharge_v -- --ignored`",
            golden_path.display()
        );

        // Adapters of one function take the same arguments, so `coqc` would accept
        // one leaf's for another of the same type.
        assert!(
            golden.contains(
                "  mod_funcs :=\n    revise ::\n    below ::\n    note ::\n    \
                 revise_result_amount_lo ::\n    revise_result_amount_hi ::\n    \
                 revise_result_delta ::\n    revise_result_level ::\n    \
                 revise_result_kind ::\n    below_result ::\n    note_call ::\n    nil;"
            ),
            "the obligations below apply functions by these positions:\n{golden}"
        );
        let app = |position: usize, args: &[String]| {
            format!("(T_app {position} ({} :: nil))", args.join(" :: "))
        };
        let slots = |ns: &[usize]| ns.iter().map(|n| format!("(T_local {n}%N)")).collect::<Vec<_>>();
        let equal = |l: &str, r: usize| {
            format!(
                "(HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) {l} (T_local {r}%N)) \
                 (T_const (Vi32 0))))"
            )
        };
        let entry = slots(&[0, 1, 2, 3, 4]);
        let revision = |args: &[usize]| [3, 4, 5, 6, 7].map(|leaf| app(leaf, &slots(args)));
        let revised = revision(&[0, 1, 2, 3, 4, 5, 6]);
        let bare = |term: &str| term[1..term.len() - 1].to_owned();
        let next = revision(&[5, 0, 1, 2, 3, 4, 4]);
        for (hspec, expected) in [
            (
                "hspec1",
                vec![
                    format!(
                        "(W_true (W_rel WR_eq ({}, {}) (T_local 1%N, T_local 2%N)))",
                        bare(&revised[0]),
                        bare(&revised[1])
                    ),
                    equal(&revised[2], 3),
                    equal(&revised[3], 0),
                    equal(&revised[4], 6),
                ],
            ),
            (
                "hspec2",
                vec![format!(
                    "(term_eq {} (T_const (Vi32 0)))",
                    app(8, &[&entry[..], &entry].concat())
                )],
            ),
            (
                "hspec3",
                vec![format!(
                    "(T_relop T_i32 (Relop_i ROI_eq) {} (T_relop T_i32 (Relop_i (ROI_lt SX_S)) \
                     (T_local 3%N) (T_local 5%N)))",
                    app(8, &[&entry[..], &next].concat())
                )],
            ),
            ("hspec4", vec![app(9, &entry).replacen("T_app", "HA_app_ok", 1)]),
        ] {
            let head = format!(
                "Definition spec_adapter_discharge__AdapterDischarge_{hspec} : hassert :="
            );
            let (_, body) = golden.split_once(&head).unwrap_or_else(|| panic!("no {hspec}"));
            let body = body.split_once("\nDefinition").map_or(body, |(body, _)| body);
            for part in expected {
                assert!(body.contains(&part), "{hspec} must hold {part}:\n{body}");
            }
        }
    }

    /// Committed `.v` golden for the repeated-array-literal fixture. Regenerate
    /// with the `#[ignore]`d [`regenerate::regenerate_array_repeat_v`] after an
    /// intentional emitter change.
    fn array_repeat_golden_path() -> PathBuf {
        get_test_data_path().join("rocq").join("spec_array_repeat.v")
    }

    /// The proof-mode `.v` for the repeated-array-literal fixture must match a
    /// committed golden byte-for-byte, and the golden must carry what a repeat
    /// means in a specification: the value's term at every element, so a read
    /// of either end of `[v; 4]` is `v` itself, the repeat and the list it
    /// abbreviates compare leaf by leaf as the same terms, and a nested repeat
    /// reads its constant two levels down.
    #[test]
    fn spec_array_repeat_matches_committed_v_golden() {
        let generated = generate_v("spec_array_repeat.inf", "spec_array_repeat");
        let golden_path = array_repeat_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_array_repeat_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_array_repeat.inf drifted from the committed golden {}; \
             if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_array_repeat_v -- --ignored`",
            golden_path.display()
        );

        // Contract shape, asserted independently of the byte compare so a
        // future regeneration cannot launder an encoding regression into the
        // committed file.
        let spec = |n: u32| {
            let head = format!("Definition spec_array_repeat__ArrayRepeat_hspec{n} : hassert :=");
            let start = golden
                .find(&head)
                .unwrap_or_else(|| panic!("no hspec{n} in:\n{golden}"));
            let body = &golden[start + head.len()..];
            body[..body.find("\nDefinition").unwrap_or(body.len())].to_string()
        };
        let ends_read = "T_relop T_i32 (Relop_i ROI_eq) (T_local 0%N) (T_local 0%N)";
        assert_eq!(
            spec(1).matches(ends_read).count(),
            2,
            "both ends of `[v; 4]` must read the drawn `v` itself:\n{}",
            spec(1)
        );
        assert_eq!(
            spec(2).matches("term_eq (T_local 0%N) (T_local 0%N)").count(),
            3,
            "`[v; 3] == [v, v, v]` must be three leafwise equalities of `v` with \
             itself:\n{}",
            spec(2)
        );
        assert!(
            spec(3).contains("(T_const (Vi32 7)) (T_const (Vi32 7))"),
            "a nested repeat must read its value two levels down:\n{}",
            spec(3)
        );
        assert!(
            !golden.contains("HA_pto") && !golden.contains("HA_iter"),
            "a repeat's value tree is pure — no memory atom may appear:\n{golden}"
        );
    }

    /// Committed `.v` golden for the aggregate-values fixture. Regenerate with
    /// the `#[ignore]`d [`regenerate::regenerate_aggregate_values_v`] after an
    /// intentional emitter change.
    fn aggregate_values_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_aggregate_values.v")
    }

    /// The proof-mode `.v` for the aggregate-values fixture must match a
    /// committed golden byte-for-byte, and the golden must carry the leaf
    /// encoding's contract shape: a compound `@` and a compound parameter
    /// quantify one `T_local` slot per scalar leaf, each leading its
    /// antecedent with an `HA_has_type` guard at the leaf's own width; an
    /// aggregate `==` is a leafwise `term_eq` conjunction; an aggregate `@`
    /// under an `exists` block binds nested `HA_ex` binders. No memory atom
    /// exists to be emitted — the pure fragment is the whole encoding.
    #[test]
    fn spec_aggregate_values_matches_committed_v_golden() {
        let generated = generate_v("spec_aggregate_values.inf", "spec_aggregate_values");
        let golden_path = aggregate_values_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_aggregate_values_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_aggregate_values.inf drifted from the committed \
             golden {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_aggregate_values_v -- --ignored`",
            golden_path.display()
        );

        // Contract shape, asserted independently of the byte compare so a
        // future regeneration cannot launder an encoding regression into the
        // committed file.
        assert!(
            golden.contains("HA_has_type (T_local 2%N) T_i32"),
            "a 3-leaf array `@` must guard its third leaf slot:\n{golden}"
        );
        assert!(
            golden.contains("HA_has_type (T_local 1%N) T_i64"),
            "a struct's `i64` field leaf must be guarded at its own width:\n{golden}"
        );
        assert!(
            golden.contains("term_eq (T_local 0%N) (T_local 2%N)"),
            "aggregate `==` must be the leafwise `term_eq` of matching leaves:\n{golden}"
        );
        assert!(
            golden.contains(
                "HA_ex (HA_and (HA_has_type (T_lvar 0) T_i32) (HA_ex (HA_and (HA_has_type \
                 (T_lvar 0) T_i32)"
            ),
            "an aggregate `@` in an `exists` block must bind one nested `HA_ex` \
             per leaf:\n{golden}"
        );
        assert!(
            !golden.contains("HA_pto") && !golden.contains("HA_iter"),
            "the leaf encoding is pure — no memory atom may appear:\n{golden}"
        );
    }

    /// Committed `.v` golden for the bounded-iteration fixture. Regenerate
    /// with the `#[ignore]`d [`regenerate::regenerate_bounded_iteration_v`]
    /// after an intentional emitter change.
    fn bounded_iteration_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_bounded_iteration.v")
    }

    /// The proof-mode `.v` for the bounded-iteration fixture must match a
    /// committed golden byte-for-byte, and the golden must carry the
    /// non-constant index's contract shape: the element is a fresh `HA_ex`
    /// binder whose definition leads with the *unsigned* range bound and then
    /// names one case per element. The range bound is conjoined with the claim
    /// rather than guarding it, which is what makes an out-of-range index
    /// refute the obligation instead of discharging it vacuously.
    #[test]
    fn spec_bounded_iteration_matches_committed_v_golden() {
        let generated = generate_v("spec_bounded_iteration.inf", "spec_bounded_iteration");
        let golden_path = bounded_iteration_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_bounded_iteration_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_bounded_iteration.inf drifted from the committed \
             golden {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_bounded_iteration_v -- --ignored`",
            golden_path.display()
        );

        // Contract shape, asserted independently of the byte compare so a
        // future regeneration cannot launder an encoding regression into the
        // committed file.
        assert!(
            golden.contains("T_relop T_i32 (Relop_i (ROI_lt SX_U))"),
            "the element's range bound must be the term-level *unsigned* `<`; a signed \
             comparison would leave a negative index unconstrained:\n{golden}"
        );
        assert!(
            golden.contains(
                "HA_ex (HA_and (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U))"
            ),
            "the element is a fresh binder whose definition is *conjoined* with the claim and \
             leads with the range bound — conjoined is what refutes an out-of-range index \
             instead of discharging it vacuously:\n{golden}"
        );
        assert!(
            golden.contains("Himpl (term_eq (T_local"),
            "the element must be defined by cases over its index:\n{golden}"
        );
        assert!(
            !golden.contains("HA_pto") && !golden.contains("HA_iter"),
            "the element encoding is pure — no memory atom may appear:\n{golden}"
        );
    }

    /// Committed `.v` golden for the bounds-realization fixture. Regenerate
    /// with the `#[ignore]`d [`regenerate::regenerate_bounds_realization_v`]
    /// after an intentional emitter change.
    fn bounds_realization_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_bounds_realization.v")
    }

    /// Committed `.v` golden for the overflow-realization fixture. Regenerate
    /// with the `#[ignore]`d [`regenerate::regenerate_overflow_realization_v`]
    /// after an intentional emitter change.
    fn overflow_realization_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_overflow_realization.v")
    }

    /// The proof-mode `.v` for the bounds-realization fixture must match a
    /// committed golden byte-for-byte, and the golden must carry both halves of
    /// the property this entry exists for: the bounds guard inside an
    /// executable body, and the obligation that reaches it.
    ///
    /// Neither half is worth asserting alone. `HA_app_ok` comes from any bare
    /// statement call and does not depend on the guard existing at all, so a
    /// test satisfied by the atom is satisfied just as well by an unguarded
    /// body — which is exactly the state this emission change exists to leave
    /// behind, a verified artifact weaker than the deployed one on the property
    /// the language is for. And a guard no obligation reaches is an
    /// instruction: `ValidModule` is the structural typing judgment and says
    /// nothing about which traps are reachable, so the claim that this one is
    /// not comes from the realization atom or from nowhere.
    ///
    /// The envelope is pinned as well. The guard compares *unsigned*, so the
    /// signed `0 <= i` half of the `assume` is what rules out the negative
    /// indices that reach it as huge unsigned values; drop either half and an
    /// admitted index traps, which makes the obligation false rather than
    /// merely weaker. Nothing downstream would say so — generated proof
    /// skeletons already end in `Admitted.`, so the gate establishes
    /// type-checking but accepts a false obligation as readily as a true one
    /// and cannot establish its truth or proof closure.
    ///
    /// Record indices are read off the module record rather than written down,
    /// so a reordering fails as a missing definition instead of as a needle
    /// quietly matching the wrong body.
    #[test]
    fn spec_bounds_realization_matches_committed_v_golden() {
        const FIXTURE: &str = "spec_bounds_realization.inf";
        const MODULE: &str = "spec_bounds_realization";

        // Membership is what puts the module in front of `coqc`; the byte
        // compare and the shape assertions below would all still pass with the
        // entry deleted from the corpus, and nothing else in the suite is about
        // this fixture.
        assert!(
            CORPUS.contains(&(FIXTURE, MODULE)),
            "{FIXTURE} must stay a CORPUS entry: it is the only module this gate \
             compiles whose executable bodies carry a bounds guard"
        );

        let generated = generate_v(FIXTURE, MODULE);
        let golden_path = bounds_realization_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_bounds_realization_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for {FIXTURE} drifted from the committed golden {}; if the \
             emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_bounds_realization_v -- --ignored`",
            golden_path.display()
        );

        // Contract shape, asserted independently of the byte compare so a
        // future regeneration cannot launder a regression into the committed
        // file.
        //
        // Half one: the guard, counted inside the body of each called function.
        // The needle opens at the array's own length, so it pins what the index
        // is compared against — neither array is four elements long, so a guard
        // built from the 4-byte element size the offset arithmetic multiplies by
        // would not match — and it closes at the trap, so it pins that the
        // comparison is what reaches it. Counting rather than merely finding is
        // what pins the scope boundary: a constant index stays unguarded, and a
        // rule that guarded every access would leave `lookup` with two.
        let defined = module_func_names(&golden);
        for (function, length, guards, why) in [
            (
                "lookup",
                5,
                1,
                "the parameter-derived read is guarded and the constant read beside it is \
                 not — a constant access has no trap for an obligation to be about",
            ),
            (
                "copy_slot",
                3,
                2,
                "a store and a load reach the offset computation through different \
                 lowerings, so each is a trap site of its own",
            ),
        ] {
            let guard = format!(
                "BI_const_num (Vi32 {length}) :: BI_relop T_i32 (Relop_i (ROI_ge SX_U)) :: \
                 BI_if (BT_valtype None) ( BI_unreachable :: nil) ( nil) ::"
            );
            let body = one_line(module_func_body(&golden, function));
            assert_eq!(
                body.matches(&guard).count(),
                guards,
                "`{function}` must carry exactly {guards} bounds guard(s) against length \
                 {length}: {why}. Its body was:\n{body}"
            );
        }

        // Half two: the obligation that reaches those guards. Each bare
        // statement call claims the application is realized, under the envelope
        // its `assume` declared — so the atom is the *consequent* of an
        // implication, never the whole term.
        let terms = obligation_terms(&golden);
        assert_eq!(
            terms.len(),
            2,
            "both specification functions must emit an obligation; got {terms:?}"
        );
        for (function, arguments, bounds, why) in [
            (
                "lookup",
                "(T_local 0%N) :: nil",
                &[
                    "(Relop_i (ROI_le SX_S)) (T_const (Vi32 0)) (T_local 0%N)",
                    "(Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 5))",
                ][..],
                "a scalar-returning callee in statement position is realized at its own \
                 arity; the result is discarded, and the claim is about the run",
            ),
            (
                "copy_slot",
                "(T_local 0%N) :: (T_local 1%N) :: nil",
                &[
                    "(Relop_i (ROI_le SX_S)) (T_const (Vi32 0)) (T_local 0%N)",
                    "(Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 3))",
                    "(Relop_i (ROI_le SX_S)) (T_const (Vi32 0)) (T_local 1%N)",
                    "(Relop_i (ROI_lt SX_S)) (T_local 1%N) (T_const (Vi32 3))",
                ][..],
                "a void callee carries the same atom — realization is a claim about \
                 reduction, not about a result",
            ),
        ] {
            let index = defined
                .iter()
                .position(|candidate| *candidate == function)
                .unwrap_or_else(|| {
                    panic!("{FIXTURE} must define `{function}`; it defines {defined:?}")
                });
            let atom = format!("(HA_app_ok {index} ({arguments}))");
            let term = terms
                .iter()
                .find(|term| term.contains(&atom))
                .unwrap_or_else(|| {
                    panic!(
                        "no obligation applies `{function}` at record index {index} as \
                         `{atom}` — {why}. The obligations were:\n{terms:#?}"
                    )
                });
            assert!(
                term.starts_with("Himpl ("),
                "the realization of `{function}` must be claimed under the envelope its \
                 `assume` declared; an atom at the root claims the call is total on every \
                 input, which no guarded body is:\n{term}"
            );
            // Everything after the atom closes the implications it sits inside,
            // which is what makes it the consequent rather than a subterm of
            // some antecedent — an obligation whose *hypothesis* is that the
            // call is realized claims nothing about the call at all.
            let (_, closers) = term
                .rsplit_once(&atom)
                .expect("the atom was just found in this term");
            assert!(
                closers.chars().all(|c| c == ')' || c == '.'),
                "the realization of `{function}` must be the obligation's consequent; it \
                 is nested inside `{closers}`:\n{term}"
            );

            // The envelope, bound by bound, inside the term that carries this
            // function's atom. Matched against the whole file instead, the five
            // needles say only that every bound appears *somewhere*, which two
            // obligations satisfy with each other's envelopes: swap them in the
            // fixture and each obligation then admits indices its own guard
            // traps on, while all five needles still match.
            //
            // The guard compares unsigned, so a signed lower bound is what rules
            // out a negative index — the half easiest to leave out, and the one
            // whose absence makes the obligation false rather than weaker. Each
            // upper bound is at its own array's length, which is what makes the
            // envelope dominate the guard it is paired with.
            for bound in bounds {
                assert!(
                    term.contains(bound),
                    "the envelope `{function}` is realized under must state `{bound}`:\n{term}"
                );
            }
            // One upper bound per guarded index, counted so a merged or dropped
            // `assume` fails here and not only in the byte compare — which a
            // regeneration retires.
            let uppers = bounds
                .iter()
                .filter(|bound| bound.contains("ROI_lt"))
                .count();
            assert_eq!(
                term.matches("(Relop_i (ROI_lt SX_S))").count(),
                uppers,
                "`{function}` must be realized under exactly {uppers} upper bound(s), one per \
                 guarded index in its body:\n{term}"
            );
        }
    }

    /// The proof-mode `.v` for the overflow-realization fixture must match a
    /// committed golden byte-for-byte, and the golden must carry both halves of
    /// the property this entry exists for: an overflow guard inside an
    /// executable body, and the obligation that reaches it.
    ///
    /// **What this gate establishes is elaboration, not truth.** It runs `coqc`
    /// over the emitted module and asks whether it type-checks. Generated proof
    /// skeletons end in `Admitted.`, so a false obligation compiles exactly as
    /// readily as a true one, and nothing here — nor anywhere else in the
    /// toolchain — reads the assertion and decides whether it holds. The truth
    /// of these two obligations is established downstream against the real
    /// library, in wasm-verifier's `theories/examples/Issue316OverflowExample.v`.
    ///
    /// Neither half is worth asserting alone, and here the reason is sharper
    /// than it is for a bounds guard. An obligation's own arithmetic is the
    /// wrapping machine operator and no annotation can change that, so the
    /// `hspec` emitted for these specifications over *unmarked* `fixmul` and
    /// `bump` is the identical text — and unconditionally true, because a body
    /// with no trap in it reduces to a value at every argument the envelope
    /// admits. The atom says something about overflow only because the callee
    /// carries a guard; the envelope is what keeps that guard untaken.
    ///
    /// The two specification functions are `forall`-bodied, so they are omitted
    /// from `mod_funcs`: that list holds `fixmul` and `bump` and nothing else,
    /// which is asserted rather than assumed because an `HA_app_ok` index is a
    /// position in it. `mod_types` still carries their signatures, so "omitted"
    /// is a statement about the function list and not about the record.
    ///
    /// Record indices are read off the module record rather than written down,
    /// so a reordering fails as a missing definition instead of as a needle
    /// quietly matching the wrong body.
    #[test]
    fn spec_overflow_realization_matches_committed_v_golden() {
        const FIXTURE: &str = "spec_overflow_realization.inf";
        const MODULE: &str = "spec_overflow_realization";

        // Membership is what puts the module in front of `coqc`; the byte
        // compare and the shape assertions below would all still pass with the
        // entry deleted from the corpus, and nothing else in the suite is about
        // this fixture.
        assert!(
            CORPUS.contains(&(FIXTURE, MODULE)),
            "{FIXTURE} must stay a CORPUS entry: it is the only module this gate \
             compiles whose executable bodies carry an overflow guard"
        );

        let generated = generate_v(FIXTURE, MODULE);
        let golden_path = overflow_realization_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_overflow_realization_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for {FIXTURE} drifted from the committed golden {}; if the \
             emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_overflow_realization_v -- --ignored`",
            golden_path.display()
        );

        // Contract shape, asserted independently of the byte compare so a
        // future regeneration cannot launder a regression into the committed
        // file.
        let defined = module_func_names(&golden);
        assert_eq!(
            defined,
            vec!["fixmul", "bump"],
            "a `forall`-bodied specification function is not compiled, so the record must \
             hold the two executable functions and nothing else"
        );

        // Half one, the wide guard. The division round-trip is four
        // conditionals, three of them nested, and each is load-bearing: the
        // outermost excludes the divisor zero the round-trip would divide by,
        // the next separates the `b = -1` case, and each of the remaining two
        // is a trap — one for `MIN * -1`, one for a round trip that did not
        // reproduce its operand. `(MIN, -1)` is the pair that reaches
        // WebAssembly's *own* `integer overflow` trap when the `b = -1` arm is
        // missing, which would put a trap shape in this module that the
        // contract's roles table does not enumerate.
        let fixmul = one_line(module_func_body(&golden, "fixmul"));
        assert_eq!(
            fixmul.matches("BI_if (BT_valtype None) (").count(),
            4,
            "the i64 signed-multiply guard is two case splits over two traps:\n{fixmul}"
        );
        for (needle, why) in [
            (
                "BI_const_num (Vi64 0) :: BI_relop T_i64 (Relop_i ROI_ne) :: \
                 BI_if (BT_valtype None) (",
                "the round-trip divides by an operand, so the guard runs only where that \
                 operand is non-zero",
            ),
            (
                "BI_const_num (Vi64 (-1)) :: BI_relop T_i64 (Relop_i ROI_eq) :: \
                 BI_if (BT_valtype None) (",
                "the `b = -1` arm is what keeps `MIN / -1` out of the division below it",
            ),
            (
                "BI_const_num (Vi64 (-9223372036854775808)) :: \
                 BI_relop T_i64 (Relop_i ROI_eq) :: BI_if (BT_valtype None) ( \
                 BI_unreachable :: nil) ( nil)",
                "inside that arm the one overflowing product is `MIN * -1`, and it traps \
                 through `unreachable` like every other guard in the language",
            ),
            (
                "BI_binop T_i64 (Binop_i (BOI_div SX_S)) :: BI_local_get 3%N :: \
                 BI_relop T_i64 (Relop_i ROI_ne) :: BI_if (BT_valtype None) ( \
                 BI_unreachable :: nil) ( nil)",
                "the test itself: dividing the product back by one operand must reproduce \
                 the other",
            ),
        ] {
            assert!(
                fixmul.contains(needle),
                "`fixmul` no longer emits `{needle}` — {why}. Its body was:\n{fixmul}"
            );
        }
        assert_eq!(
            fixmul.matches("Binop_i (BOI_div SX_S)").count(),
            2,
            "two signed divisions: the guard's round-trip and the source's own `/ ONE`, \
             which carries no guard because a division cannot leave its type except at \
             `MIN / -1`, and that case traps on its own -- natively at this width:\n{fixmul}"
        );

        // Half one, the narrow guard. An `i8` operator is performed at `i32`
        // and narrowed back, so the question its guard asks is whether the
        // narrowing changed the value — a different shape from the wide rows,
        // and the reason this fixture carries both.
        let bump = one_line(module_func_body(&golden, "bump"));
        assert!(
            bump.contains(
                "BI_local_tee 1%N :: BI_const_num (Vi32 24) :: BI_binop T_i32 (Binop_i BOI_shl) \
                 :: BI_const_num (Vi32 24) :: BI_binop T_i32 (Binop_i (BOI_shr SX_S)) :: \
                 BI_local_tee 2%N :: BI_local_get 1%N :: BI_relop T_i32 (Relop_i ROI_ne) :: \
                 BI_if (BT_valtype None) ( BI_unreachable :: nil) ( nil)"
            ),
            "the narrow guard must re-narrow the promoted sum and compare it against the \
             sum itself:\n{bump}"
        );
        assert_eq!(
            bump.matches("BI_if (BT_valtype None) (").count(),
            1,
            "the narrow row is one comparison, not a nest:\n{bump}"
        );

        // Half two: the obligations that reach those guards. Each bare
        // statement call claims the application is realized, under the envelope
        // its `assume` declared — so the atom is the *consequent* of an
        // implication, never the whole term.
        let terms = obligation_terms(&golden);
        assert_eq!(
            terms.len(),
            2,
            "both specification functions must emit an obligation; got {terms:?}"
        );
        for (function, arguments, bounds, why) in [
            (
                "fixmul",
                "(T_local 0%N) :: (T_local 1%N) :: nil",
                &[
                    "(Relop_i (ROI_le SX_S)) (T_const (Vi64 (-3037000499))) (T_local 0%N)",
                    "(Relop_i (ROI_le SX_S)) (T_local 0%N) (T_const (Vi64 3037000499))",
                    "(Relop_i (ROI_le SX_S)) (T_const (Vi64 (-3037000499))) (T_local 1%N)",
                    "(Relop_i (ROI_le SX_S)) (T_local 1%N) (T_const (Vi64 3037000499))",
                ][..],
                "3037000499 is the largest N with N*N inside `i64`, and an `i64` \
                 declaration states a width and no range, so all four bounds come from \
                 the envelope and each one rules out products the guard would trap on",
            ),
            (
                "bump",
                "(T_local 0%N) :: nil",
                &["(Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 127))"][..],
                "a drawn `i8` carries its declared domain into the obligation already, so \
                 the envelope has to exclude only the one value whose successor leaves \
                 the type",
            ),
        ] {
            let index = defined
                .iter()
                .position(|candidate| *candidate == function)
                .unwrap_or_else(|| {
                    panic!("{FIXTURE} must define `{function}`; it defines {defined:?}")
                });
            let atom = format!("(HA_app_ok {index} ({arguments}))");
            let term = terms
                .iter()
                .find(|term| term.contains(&atom))
                .unwrap_or_else(|| {
                    panic!(
                        "no obligation applies `{function}` at record index {index} as \
                         `{atom}` — {why}. The obligations were:\n{terms:#?}"
                    )
                });
            assert!(
                term.starts_with("Himpl ("),
                "the realization of `{function}` must be claimed under the envelope its \
                 `assume` declared; an atom at the root claims the call is total on every \
                 input, which no guarded body is:\n{term}"
            );
            // Everything after the atom closes the implications it sits inside,
            // which is what makes it the consequent rather than a subterm of
            // some antecedent — an obligation whose *hypothesis* is that the
            // call is realized claims nothing about the call at all.
            let (_, closers) = term
                .rsplit_once(&atom)
                .expect("the atom was just found in this term");
            assert!(
                closers.chars().all(|c| c == ')' || c == '.'),
                "the realization of `{function}` must be the obligation's consequent; it \
                 is nested inside `{closers}`:\n{term}"
            );
            for bound in bounds {
                assert!(
                    term.contains(bound),
                    "the envelope `{function}` is realized under must state `{bound}`:\n{term}"
                );
            }
        }

        // The narrow obligation's other two bounds come from the declaration
        // rather than from the `assume`, and they are stated at `i32` because
        // that is the width a narrow slot is compared at. Without them the
        // envelope would be a bare `x < 127` over the whole of `i32`, which
        // admits values no `i8` holds.
        let narrow = terms
            .iter()
            .find(|term| term.contains("(HA_app_ok 1 ((T_local 0%N) :: nil))"))
            .expect("the narrow obligation was just matched above");
        for bound in [
            "(Relop_i (ROI_le SX_S)) (T_const (Vi32 (-128))) (T_local 0%N)",
            "(Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 128))",
        ] {
            assert!(
                narrow.contains(bound),
                "the drawn `i8` slot must carry its declared value domain: `{bound}` is \
                 missing from:\n{narrow}"
            );
        }
    }

    /// The committed golden for `spec_unique_reach_discharge.inf`, the small
    /// fixture whose reachability obligations are discharged in full
    /// downstream. Regenerate with the `#[ignore]`d
    /// [`regenerate::regenerate_unique_reach_discharge_v`] after an intentional
    /// emitter change.
    fn unique_reach_discharge_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_unique_reach_discharge.v")
    }

    /// The proof-mode `.v` for the discharged reachability fixture must match
    /// its committed golden byte-for-byte: a downstream proof is about these
    /// exact bytes.
    #[test]
    fn spec_unique_reach_discharge_matches_committed_v_golden() {
        let generated = generate_v(
            "spec_unique_reach_discharge.inf",
            "spec_unique_reach_discharge",
        );
        let golden_path = unique_reach_discharge_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with `cargo test -p inference-tests \
                 regenerate_unique_reach_discharge_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_unique_reach_discharge.inf drifted from the committed \
             golden {}; if the emitter change was intentional, regenerate with `cargo test -p \
             inference-tests regenerate_unique_reach_discharge_v -- --ignored`",
            golden_path.display()
        );
        assert!(
            golden.contains(
                "reach_visible_locs := (0%N :: 1%N :: nil); reach_payload := HA_and (term_eq \
                 (T_local 1%N) (T_local 0%N)) (HA_and (term_eq (T_local 2%N) (T_local 1%N)) \
                 (Hall (Himpl (HA_and (HA_has_type (T_lvar 0) T_i32) (term_eq (T_lvar 0) \
                 (T_local 1%N))) (term_eq (T_lvar 0) (T_local 2%N)))))"
            ),
            "the `unique` function compares its entry parameter and its own draw, and its \
             nested block adds the rival clause about the block's slot:\n{golden}"
        );
    }

    /// The committed golden for `spec_unique_reach.inf`. Regenerate with the
    /// `#[ignore]`d [`regenerate::regenerate_unique_reach_v`] after an
    /// intentional emitter change.
    fn unique_reach_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_unique_reach.v")
    }

    /// The proof-mode `.v` for the fixture of `unique` blocks inside
    /// `exists`/`unique`-quantified functions must match a committed golden
    /// byte-for-byte, and the golden must carry the contract shape: the value
    /// is a frame slot of the retained body, never a binder; the payload adds
    /// a `Hall` over a typed rival that must equal that slot; a draw under a
    /// nested `exists` is a slot for the run and an `HA_ex` for the rival; and
    /// a `unique` function's compared slots are its entry parameters and the
    /// draws written directly in its body.
    #[test]
    fn spec_unique_reach_matches_committed_v_golden() {
        let generated = generate_v("spec_unique_reach.inf", "spec_unique_reach");
        let golden_path = unique_reach_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_unique_reach_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_unique_reach.inf drifted from the committed golden {}; \
             if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_unique_reach_v -- --ignored`",
            golden_path.display()
        );

        assert!(
            golden.contains(
                "reach_payload := HA_and (term_eq (T_local 1%N) (T_local 0%N)) (Hall (Himpl \
                 (HA_and (HA_has_type (T_lvar 0) T_i32) (term_eq (T_lvar 0) (T_local 0%N))) \
                 (term_eq (T_lvar 0) (T_local 1%N))))"
            ),
            "the run's value is a frame slot, and the payload adds that every typed rival \
             completing the block equals it:\n{golden}"
        );
        assert!(
            golden.contains(
                "(HA_ex (HA_and (HA_has_type (T_lvar 0) T_i32) (HA_and (term_eq (T_lvar 0) \
                 (T_local 0%N)) (term_eq (T_lvar 1) (T_lvar 0)))))"
            ) && golden.contains("(term_eq (T_local 2%N) (T_local 0%N))"),
            "a draw under a nested `exists` must be a slot for the run and a fresh \
             existential for the rival:\n{golden}"
        );
        assert_eq!(
            golden.matches("Hall (").count(),
            7,
            "one universal binder per nested `unique` block; the last function has \
             none:\n{golden}"
        );
        let unique_records: Vec<&str> = golden
            .lines()
            .skip_while(|line| !line.contains("_uqspec1 : reachability_spec"))
            .filter(|line| line.contains("reach_visible_locs"))
            .collect();
        assert_eq!(unique_records.len(), 2, "{golden}");
        for record in unique_records {
            assert!(
                record.contains("reach_visible_locs := (0%N :: 1%N :: nil);"),
                "a `unique` function compares its entry parameter and the one draw written \
                 directly in its body, not a nested block's value or a dismissed draw:\n{record}"
            );
        }
        assert!(
            golden.contains("ValidExistsSpec") && golden.contains("ValidUniqueSpec"),
            "{golden}"
        );
    }

    /// The committed golden for `spec_unique_blocks.inf`. Regenerate with the
    /// `#[ignore]`d [`regenerate::regenerate_unique_blocks_v`] after an
    /// intentional emitter change.
    fn unique_blocks_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_unique_blocks.v")
    }

    /// The proof-mode `.v` for the nested-`unique` fixture must match a
    /// committed golden byte-for-byte, and the golden must carry the block's
    /// contract shape: a value typed inside its own `HA_ex`, and inside that
    /// binder a `Hall` over a typed rival whose consequent equates the two.
    /// The obligations are plain `ValidSpec` ones — a nested `unique` block
    /// selects no reachability predicate.
    #[test]
    fn spec_unique_blocks_matches_committed_v_golden() {
        let generated = generate_v("spec_unique_blocks.inf", "spec_unique_blocks");
        let golden_path = unique_blocks_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_unique_blocks_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_unique_blocks.inf drifted from the committed golden {}; \
             if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_unique_blocks_v -- --ignored`",
            golden_path.display()
        );

        // Contract shape, asserted independently of the byte compare so a
        // future regeneration cannot launder an encoding regression into the
        // committed file.
        assert!(
            golden.contains(
                "HA_ex (HA_and (HA_has_type (T_lvar 0) T_i32) (HA_and (term_eq (T_lvar 0) \
                 (T_local 0%N)) (Hall (Himpl (HA_and (HA_has_type (T_lvar 0) T_i32) (term_eq \
                 (T_lvar 0) (T_local 0%N))) (term_eq (T_lvar 0) (T_lvar 1))))))"
            ),
            "a `unique` block must state a typed value and, inside its binder, that every \
             typed rival completing the block equals it:\n{golden}"
        );
        assert!(
            golden.contains(
                "(HA_and (term_eq (T_lvar 1) (T_lvar 3)) (term_eq (T_lvar 0) (T_lvar 2)))"
            ),
            "two values must be compared pairwise with their rivals:\n{golden}"
        );
        assert!(
            golden.contains(
                "HA_and (HA_has_type (T_lvar 0) T_i32) (HA_not (term_eq (T_relop T_i32 \
                 (Relop_i (ROI_lt SX_U)) (T_lvar 0) (T_const (Vi32 2))) (T_const (Vi32 0))))"
            ),
            "a narrow value must state its declared domain beside its class:\n{golden}"
        );
        assert_eq!(
            golden.matches("Hall (").count(),
            8,
            "one universal binder per value of each of the seven `unique` blocks, one of \
             which has two values:\n{golden}"
        );
        assert!(
            golden.contains(
                "Theorem valid_spec_unique_blocks__UniqueBlocks : ValidSpec spec_unique_blocks \
                 spec_unique_blocks__UniqueBlocks_specs."
            ) && !golden.contains("ValidUniqueSpec")
                && !golden.contains("reachability_spec"),
            "a nested `unique` block is a claim inside `ValidSpec`, not a reachability \
             obligation:\n{golden}"
        );
    }

    /// The committed golden for `spec_wide_fast_path.inf`, the 128-bit
    /// obligations the verifier discharges against the exact artifact.
    /// Regenerate with the `#[ignore]`d [`regenerate::regenerate_wide_fast_path_v`]
    /// after an intentional emitter change.
    fn wide_fast_path_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_wide_fast_path.v")
    }

    /// The proof-mode `.v` for the 128-bit repricing fixture must match a
    /// committed golden byte-for-byte, and the golden must carry the round
    /// trip in the shape the verifier's `wide_exists`/`hdenote_wide` open: the
    /// quotient pinned by `W_div_u` under its two typed binders, the
    /// remainder pinned with its co-witness under four, every operand a leaf,
    /// and the comparisons read through `W_true`.
    #[test]
    fn spec_wide_fast_path_matches_committed_v_golden() {
        let generated = generate_v("spec_wide_fast_path.inf", "spec_wide_fast_path");
        let golden_path = wide_fast_path_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_wide_fast_path_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_wide_fast_path.inf drifted from the committed golden {}; \
             if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_wide_fast_path_v -- --ignored`",
            golden_path.display()
        );

        // The round trip, entire: asserted independently of the byte compare
        // so a regeneration cannot launder a de Bruijn or guard-placement
        // regression into the committed file.
        let typed_pair = |inner: &str| {
            format!(
                "HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type \
                 (T_lvar 0) T_i64) {inner}"
            )
        };
        let round_trip = format!(
            "Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i64)) \
             ({})",
            typed_pair(&format!(
                "(HA_and (W_div_u (T_local 0%N, T_local 1%N) (W_const 4294967296) (T_lvar 1, \
                 T_lvar 0)) ({})",
                typed_pair(&format!(
                    "(HA_and (W_def WB_mul (W_const 4294967296) (T_lvar 3, T_lvar 2) (T_lvar 1, \
                     T_lvar 0)) ({})",
                    typed_pair(&format!(
                        "(HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and \
                         (HA_has_type (T_lvar 0) T_i64) (HA_and (W_rem_u (T_local 0%N, T_local \
                         1%N) (W_const 4294967296) (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar 0)) \
                         ({})",
                        typed_pair(
                            "(HA_and (W_def WB_add (T_lvar 7, T_lvar 6) (T_lvar 3, T_lvar 2) \
                             (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) \
                             (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and \
                             (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar \
                             0) T_i64) (HA_and (W_true (W_rel WR_eq (T_lvar 5, T_lvar 4) \
                             (T_local 0%N, T_local 1%N))) (HA_and (W_rem_u (T_local 0%N, T_local \
                             1%N) (W_const 4294967296) (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar \
                             0)) (W_true (W_rel WR_ltu (T_lvar 1, T_lvar 0) (W_const \
                             4294967296))))))))))))"
                        )
                    ))
                ))
            ))
        );
        assert!(
            golden.contains(&round_trip),
            "the head round trip must pin each operator result to a typed witness pair, in \
             source order, and compare leaves only:\n{golden}"
        );
        assert!(
            golden.contains("From WasmVerifier Require Import Assertions Verifier Wide."),
            "a `.v` whose obligations print the 128-bit vocabulary imports it:\n{golden}"
        );
    }

    /// Committed `.v` golden for the quantifier-alternation fixture.
    /// Regenerate with the `#[ignore]`d
    /// [`regenerate::regenerate_quantifier_alternation_v`] after an intentional
    /// emitter change.
    fn quantifier_alternation_golden_path() -> PathBuf {
        get_test_data_path()
            .join("rocq")
            .join("spec_quantifier_alternation.v")
    }

    /// The proof-mode `.v` for the quantifier-alternation fixture must match a
    /// committed golden byte-for-byte, and the golden must carry the
    /// alternation's contract shape: a `Hall` *inside* the enclosing `HA_ex`
    /// (the other order is the swap the encoding exists to prevent), a typing
    /// guard for the universal variable stated as an antecedent within its own
    /// binder, and one `Hall` per scalar leaf of an aggregate `@`.
    #[test]
    fn spec_quantifier_alternation_matches_committed_v_golden() {
        let generated = generate_v(
            "spec_quantifier_alternation.inf",
            "spec_quantifier_alternation",
        );
        let golden_path = quantifier_alternation_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_quantifier_alternation_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for spec_quantifier_alternation.inf drifted from the committed \
             golden {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_quantifier_alternation_v -- --ignored`",
            golden_path.display()
        );

        // Contract shape, asserted independently of the byte compare so a
        // future regeneration cannot launder an encoding regression into the
        // committed file.
        assert!(
            golden.contains(
                "HA_ex (HA_and (HA_has_type (T_lvar 0) T_i32) (HA_and (term_eq (T_lvar 0) \
                 (T_const (Vi32 0))) (Hall "
            ),
            "the universal binder must sit INSIDE the existential one; the other order is \
             the alternation swap the explicit binder exists to prevent:\n{golden}"
        );
        assert!(
            golden.contains("Hall (Himpl (HA_has_type (T_lvar 0) T_i32)"),
            "a nested-universal `@` must state its typing as an antecedent within its own \
             binder — a `T_lvar` guard outside its quantifier names nothing:\n{golden}"
        );
        assert!(
            golden.contains("Hall (Hall (Himpl (HA_and (HA_has_type (T_lvar 1) T_i32)"),
            "an aggregate `@` under the nested quantifier must bind one `Hall` per scalar \
             leaf over one shared guard antecedent:\n{golden}"
        );
        assert!(
            golden.contains("Hall (Himpl (HA_has_type (T_lvar 0) T_i32) (HA_ex (HA_and (Hor "),
            "the two binder channels must interleave inside one block: a short-circuit \
             witness allocated after a universal variable is bound within it, off the same \
             level counter:\n{golden}"
        );
    }

    /// Committed `.v` golden for the `unique`-kind reachability fixture.
    /// Regenerate with the `#[ignore]`d [`regenerate::regenerate_unique_spec_v`]
    /// after an intentional emitter change.
    fn unique_spec_golden_path() -> PathBuf {
        get_test_data_path().join("rocq").join("rocq_unique_spec.v")
    }

    /// The proof-mode `.v` for the `unique`-kind fixture must match a committed
    /// golden byte-for-byte, and the golden must carry the unique half of the
    /// reachability contract: the same retention and record grammar as
    /// `exists`, gathered into `__uq_specs` under `ValidUniqueSpec`, with the
    /// named choice in the visible-locs list — the projection `unique`
    /// compares exit states through. Nothing else in the repository
    /// distinguishes the named-choice rule from a params-only projection at
    /// the emitted-text level, so this golden is that rule's regression pin.
    #[test]
    fn unique_spec_matches_committed_v_golden() {
        let generated = generate_v("rocq_unique_spec.inf", "rocq_unique_spec");
        let golden_path = unique_spec_golden_path();
        let golden = std::fs::read_to_string(&golden_path).unwrap_or_else(|e| {
            panic!(
                "read {} ({e}); regenerate with \
                 `cargo test -p inference-tests regenerate_unique_spec_v -- --ignored`",
                golden_path.display()
            )
        });
        assert_eq!(
            generated,
            golden,
            "proof-mode `.v` for rocq_unique_spec.inf drifted from the committed \
             golden {}; if the emitter change was intentional, regenerate with \
             `cargo test -p inference-tests regenerate_unique_spec_v -- --ignored`",
            golden_path.display()
        );

        assert!(
            golden.contains("Definition uq_parity : module_func :="),
            "the unique spec function must be RETAINED in the module record:\n{golden}"
        );
        assert!(
            golden.contains("reach_visible_locs := (0%N :: 1%N :: nil)"),
            "visible locs must be the entry parameter AND the named choice — a \
             params-only projection would silently weaken `unique` to \
             `exists`:\n{golden}"
        );
        assert!(
            golden.contains(
                "Theorem valid_unique_rocq_unique_spec__UniqueParity : \
                 ValidUniqueSpec rocq_unique_spec rocq_unique_spec__UniqueParity__uq_specs."
            ),
            "the unique partition must be consumed by a `ValidUniqueSpec` \
             theorem:\n{golden}"
        );
        assert!(
            golden.contains(
                "Definition rocq_unique_spec__UniqueParity_specs : list hassert := \
                 (@nil hassert)."
            ),
            "the unique payload must NOT be emitted under `ValidSpec`:\n{golden}"
        );
        assert!(
            !golden.contains("HA_ex"),
            "the choices are quantified operationally by the predicate — no \
             `HA_ex` binder may double-quantify them in the payload:\n{golden}"
        );
    }

    /// Regeneration helpers for the committed `.v` goldens. `#[ignore]`d by
    /// design (per CONTRIBUTING.md): they are not behavioral tests but rewrite a
    /// golden from current emitter output. Run explicitly after an intentional
    /// change, e.g.
    /// `cargo test -p inference-tests regenerate_prime_example_v -- --ignored`.
    #[cfg(test)]
    mod regenerate {
        use super::{
            adapter_discharge_golden_path,
            aggregate_arguments_golden_path, aggregate_results_golden_path,
            aggregate_values_golden_path,
            array_repeat_golden_path, bounded_iteration_golden_path,
            bounded_prime_golden_path, bounds_realization_golden_path, exists_spec_golden_path,
            false_certificate_golden_path, generate_v, linked_corpus_entry_v,
            linked_extern_golden_path, literal_ctx_golden_path, module_consts_golden_path,
            narrow_discharge_golden_path, overflow_realization_golden_path, prime_golden_path,
            quantifier_alternation_golden_path, unique_blocks_golden_path,
            unique_reach_discharge_golden_path, unique_reach_golden_path,
            unique_spec_golden_path, wide_fast_path_golden_path, wide_results_golden_path,
        };
        use std::path::{Path, PathBuf};

        fn output_path(path: &Path) -> PathBuf {
            let Ok(directory) = std::env::var("INFERENCE_ROCQ_GOLDEN_DIR") else {
                return path.to_path_buf();
            };
            PathBuf::from(directory).join(path.file_name().expect("golden path has a file name"))
        }

        fn write_golden(v: &str, path: &Path) {
            let path = output_path(path);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .unwrap_or_else(|e| panic!("create {}: {e}", parent.display()));
            }
            std::fs::write(&path, v).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
            println!("Regenerated: {} ({} bytes)", path.display(), v.len());
        }

        #[test]
        #[ignore]
        fn regenerate_prime_example_v() {
            let v = generate_v("rocq_prime_example.inf", "rocq_prime_example");
            write_golden(&v, &prime_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_bounded_prime_v() {
            let v = generate_v(
                "rocq_prime_bounded_example.inf",
                "rocq_prime_bounded_example",
            );
            write_golden(&v, &bounded_prime_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_false_certificate_v() {
            let v = generate_v("rocq_false_certificate.inf", "rocq_false_certificate");
            write_golden(&v, &false_certificate_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_narrow_discharge_v() {
            let v = generate_v("spec_narrow_discharge.inf", "spec_narrow_discharge");
            write_golden(&v, &narrow_discharge_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_literal_ctx_v() {
            let v = generate_v("spec_literal_ctx.inf", "spec_literal_ctx");
            write_golden(&v, &literal_ctx_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_exists_spec_v() {
            let v = generate_v("rocq_exists_spec.inf", "rocq_exists_spec");
            write_golden(&v, &exists_spec_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_unique_spec_v() {
            let v = generate_v("rocq_unique_spec.inf", "rocq_unique_spec");
            write_golden(&v, &unique_spec_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_aggregate_arguments_v() {
            let v = generate_v("spec_aggregate_arguments.inf", "spec_aggregate_arguments");
            write_golden(&v, &aggregate_arguments_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_aggregate_results_v() {
            let v = generate_v("spec_aggregate_results.inf", "spec_aggregate_results");
            write_golden(&v, &aggregate_results_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_wide_results_v() {
            let v = generate_v("spec_wide_results.inf", "spec_wide_results");
            write_golden(&v, &wide_results_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_adapter_discharge_v() {
            let v = generate_v("spec_adapter_discharge.inf", "spec_adapter_discharge");
            write_golden(&v, &adapter_discharge_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_array_repeat_v() {
            let v = generate_v("spec_array_repeat.inf", "spec_array_repeat");
            write_golden(&v, &array_repeat_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_module_consts_v() {
            let v = generate_v("spec_module_consts.inf", "spec_module_consts");
            write_golden(&v, &module_consts_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_aggregate_values_v() {
            let v = generate_v("spec_aggregate_values.inf", "spec_aggregate_values");
            write_golden(&v, &aggregate_values_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_bounded_iteration_v() {
            let v = generate_v("spec_bounded_iteration.inf", "spec_bounded_iteration");
            write_golden(&v, &bounded_iteration_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_bounds_realization_v() {
            let v = generate_v("spec_bounds_realization.inf", "spec_bounds_realization");
            write_golden(&v, &bounds_realization_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_overflow_realization_v() {
            let v = generate_v("spec_overflow_realization.inf", "spec_overflow_realization");
            write_golden(&v, &overflow_realization_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_linked_extern_v() {
            let v = linked_corpus_entry_v("spec_linked_extern.inf");
            write_golden(&v, &linked_extern_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_quantifier_alternation_v() {
            let v = generate_v(
                "spec_quantifier_alternation.inf",
                "spec_quantifier_alternation",
            );
            write_golden(&v, &quantifier_alternation_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_unique_blocks_v() {
            let v = generate_v("spec_unique_blocks.inf", "spec_unique_blocks");
            write_golden(&v, &unique_blocks_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_wide_fast_path_v() {
            let v = generate_v("spec_wide_fast_path.inf", "spec_wide_fast_path");
            write_golden(&v, &wide_fast_path_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_unique_reach_discharge_v() {
            let v = generate_v(
                "spec_unique_reach_discharge.inf",
                "spec_unique_reach_discharge",
            );
            write_golden(&v, &unique_reach_discharge_golden_path());
        }

        #[test]
        #[ignore]
        fn regenerate_unique_reach_v() {
            let v = generate_v("spec_unique_reach.inf", "spec_unique_reach");
            write_golden(&v, &unique_reach_golden_path());
        }
    }
}
