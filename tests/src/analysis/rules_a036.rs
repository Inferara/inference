/// Integration tests for analysis rule A036.
///
/// - A036: StackDepthExceeded — the cumulative shadow-stack usage along a
///   root-to-leaf call chain must not exceed the stack budget carried by
///   stack `AnalysisOptions::layout` leaves once static data is placed (65_536 by default). Only
///   array/struct frames consume the shadow stack; scalars live in WASM locals.
///   Because A035 forbids recursion the call graph is a DAG, so A036 reports the
///   maximum-weight call chain.
///
/// These tests are the cross-crate guard for four properties that the rule's
/// in-crate unit tests cannot exercise: (1) the rule fires through a real
/// parse -> type-check -> analyze pipeline on Inference source, (2) the
/// rule closes a gap that codegen alone leaves open — codegen bounds each
/// *individual* frame but not the *cumulative* depth across a chain, (3) the
/// budget is a setting the verdict follows in both directions rather than a
/// constant of the rule's own, and (4) the default budget is the stack codegen
/// actually emits — see [`budget_matches_emitted_stack`] at the end of this
/// file.
#[cfg(test)]
mod analysis_rules_tests {
    use crate::utils::{
        build_ast, codegen_output_multi_file_no_analysis, codegen_output_no_analysis,
        try_type_check_multi_file,
    };
    use inference_analysis::errors::{AnalysisDiagnostic, AnalysisErrors, AnalysisResult};
    use inference_type_checker::typed_context::TypedContext;

    fn type_check(source: &str) -> TypedContext {
        let arena = build_ast(source.to_string());
        inference_type_checker::TypeCheckerBuilder::build_typed_context(arena)
            .expect("type checking should succeed for analysis test input")
            .typed_context()
    }

    fn analyze(source: &str) -> Result<AnalysisResult, AnalysisErrors> {
        let ctx = type_check(source);
        inference_analysis::analyze(&ctx)
    }

    /// The budget A036 measures against is the one it is given, not a constant
    /// of its own. A single ~40 KB frame fits the default 64 KB shadow stack and
    /// does not fit a 32 KB one, so the same program must be accepted under one
    /// budget and rejected under the other. A rule that ignored its options
    /// could not satisfy both halves at once, and the reported `budget_bytes`
    /// pins that the configured number reached the diagnostic rather than only
    /// the comparison.
    #[test]
    fn the_verdict_follows_the_configured_budget() {
        const SOURCE: &str = r#"
            spec S {
                fn heavy() -> i32 {
                    forall {
                        let arr: [i64; 5000] = @;
                        let x: i64 = arr[0];
                    }
                    return 0;
                }
            }
        "#;
        let ctx = type_check(SOURCE);

        let under = inference_analysis::analyze_with_options(
            &ctx,
            inference_analysis::AnalysisOptions::default(),
        );
        assert!(
            stack_depth_errors(&under).next().is_none(),
            "a 40 KB frame fits the default 64 KB shadow stack"
        );

        let over = inference_analysis::analyze_with_options(
            &ctx,
            inference_analysis::AnalysisOptions {
                layout: stack_layout(32_768, 1),
                ..inference_analysis::AnalysisOptions::default()
            },
        );
        let reported = stack_depth_errors(&over)
            .next()
            .expect("a 40 KB frame must not fit a 32 KB shadow stack");
        assert_eq!(
            reported, 32_768,
            "the diagnostic must report the configured budget"
        );
    }

    /// The other direction of the same claim: a budget can also *clear* a
    /// finding, not only produce one.
    ///
    /// A chain of three ~24 KB frames overflows the default 64 KB shadow stack
    /// and fits a 128 KB one — the stack a two-page all-stack layout emits, so
    /// the larger budget is one a real build can actually be configured with.
    /// Without this half, a rule that ignored its options and always reported
    /// the default would still satisfy the firing direction, because firing more
    /// readily than configured is indistinguishable from a hard-coded budget
    /// that happens to be smaller.
    #[test]
    fn a_larger_budget_clears_a_chain_the_default_rejects() {
        const SOURCE: &str = r#"
            fn a() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return b();
            }
            fn b() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return c();
            }
            fn c() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return 0;
            }
        "#;
        let ctx = type_check(SOURCE);

        let under = inference_analysis::analyze_with_options(
            &ctx,
            inference_analysis::AnalysisOptions::default(),
        );
        assert_eq!(
            stack_depth_errors(&under).next(),
            Some(65_536),
            "a ~72 KB chain must not fit the default 64 KB shadow stack"
        );

        let over = inference_analysis::analyze_with_options(
            &ctx,
            inference_analysis::AnalysisOptions {
                layout: stack_layout(131_072, 2),
                ..inference_analysis::AnalysisOptions::default()
            },
        );
        assert!(
            stack_depth_errors(&over).next().is_none(),
            "a ~72 KB chain fits a 128 KB shadow stack"
        );
    }

    /// The stack every A036 error in `result` measured against.
    fn stack_depth_errors(
        result: &Result<AnalysisResult, AnalysisErrors>,
    ) -> impl Iterator<Item = u32> + '_ {
        result
            .as_ref()
            .err()
            .into_iter()
            .flat_map(|errors| errors.errors().iter())
            .filter_map(|e| match e {
                AnalysisDiagnostic::StackDepthExceeded { layout, .. } => Some(layout.stack_size()),
                _ => None,
            })
    }

    /// A requested `stack_size` in a memory of `pages` pages, as a build would
    /// ask for it.
    fn stack_layout(stack_size: u32, pages: u32) -> inference_analysis::MemoryLayout {
        inference_analysis::MemoryLayout::resolve(
            inference_analysis::MemoryRequest {
                pages: Some(pages),
                max_pages: None,
                stack_size: Some(stack_size),
                import: false,
            },
            inference_wasm_codegen::MemoryLayoutSource::Flag,
        )
        .expect("a layout a build can request")
    }

    /// Returns true if any analysis error is a `StackDepthExceeded` (A036).
    /// Filters by variant rather than asserting a total error count, since the
    /// surface may also trip unrelated rules.
    fn has_stack_depth_exceeded(source: &str) -> bool {
        match analyze(source) {
            Ok(_) => false,
            Err(errors) => errors
                .errors()
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::StackDepthExceeded { .. })),
        }
    }

    fn stack_depth_diag(source: &str) -> AnalysisDiagnostic {
        analyze(source)
            .expect_err("expected analysis errors but got Ok")
            .errors()
            .iter()
            .find(|e| matches!(e, AnalysisDiagnostic::StackDepthExceeded { .. }))
            .expect("expected a StackDepthExceeded diagnostic")
            .clone()
    }

    /// A chain `a -> b -> c` where each frame (~24 KB for `[i32; 6000]`) is well
    /// under the 64 KB budget but their sum (~72 KB) exceeds it. The arrays are
    /// initialized via uzumaki inside a `forall` block so they count as compound
    /// locals without needing a 6000-element literal (which would also trip A025
    /// if left uninitialized).
    #[test]
    fn a036_over_budget_chain_rejected() {
        let source = r#"
            fn a() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return b();
            }
            fn b() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return c();
            }
            fn c() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return 0;
            }
        "#;
        assert!(
            has_stack_depth_exceeded(source),
            "expected StackDepthExceeded for the cumulative chain a -> b -> c"
        );
    }

    /// A call written as a conversion's operand is a call like any other: the
    /// chain `a -> b -> c` reaches `b` only through `b() as i32`.
    #[test]
    fn a036_call_under_a_conversion_is_on_the_chain() {
        let source = r#"
            fn a() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return b() as i32;
            }
            fn b() -> i64 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return c() as i64;
            }
            fn c() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return 0;
            }
        "#;
        assert!(
            has_stack_depth_exceeded(source),
            "expected StackDepthExceeded for the chain a -> b -> c through conversions"
        );
    }

    #[test]
    fn a036_over_budget_chain_names_the_chain() {
        let source = r#"
            fn a() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return b();
            }
            fn b() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return c();
            }
            fn c() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return 0;
            }
        "#;
        let diag = stack_depth_diag(source);
        let msg = diag.to_string();
        assert!(
            msg.contains("a -> b -> c"),
            "diagnostic should name the chain `a -> b -> c`, got: {msg}"
        );
        assert_eq!(diag.rule_id(), "A036");
    }

    /// Same call shape as the over-budget chain but with tiny arrays
    /// (`[i32; 16]` ~ 64 bytes/frame), so the cumulative depth stays far below
    /// the budget and A036 must not fire.
    #[test]
    fn a036_under_budget_chain_accepted() {
        let source = r#"
            fn a() -> i32 {
                forall {
                    let arr: [i32; 16] = @;
                    let x: i32 = arr[0];
                }
                return b();
            }
            fn b() -> i32 {
                forall {
                    let arr: [i32; 16] = @;
                    let x: i32 = arr[0];
                }
                return c();
            }
            fn c() -> i32 {
                forall {
                    let arr: [i32; 16] = @;
                    let x: i32 = arr[0];
                }
                return 0;
            }
        "#;
        assert!(
            !has_stack_depth_exceeded(source),
            "small-array call chain must not trip A036"
        );
    }

    /// A single function whose lone array local (`[i32; 20000]` ~ 80 KB) exceeds
    /// the budget on its own. The point is that A036 catches this at analysis
    /// time rather than letting codegen emit a frame that traps at runtime.
    #[test]
    fn a036_single_oversized_frame_rejected() {
        let source = r#"
            fn big() -> i32 {
                forall {
                    let arr: [i32; 20000] = @;
                    let x: i32 = arr[0];
                }
                return 0;
            }
        "#;
        assert!(
            has_stack_depth_exceeded(source),
            "single oversized frame must trip A036 at analysis time"
        );
    }

    /// A recursive (cyclic) program with array frames. A036's traversal must be
    /// cycle-safe: it must terminate (no hang) and not panic, while A035 owns the
    /// recursion diagnostic. Arrays are kept small — the point is cycle safety,
    /// not budget overflow.
    #[test]
    fn a036_recursive_program_is_cycle_safe_and_a035_owns_recursion() {
        let source = r#"
            fn a() -> i32 {
                forall {
                    let arr: [i32; 8] = @;
                    let x: i32 = arr[0];
                }
                return b();
            }
            fn b() -> i32 {
                forall {
                    let arr: [i32; 8] = @;
                    let x: i32 = arr[0];
                }
                return a();
            }
        "#;
        let result = analyze(source);
        let errors = result.expect_err("expected analysis errors for the recursive program");
        let has_recursion = errors
            .errors()
            .iter()
            .any(|e| matches!(e, AnalysisDiagnostic::RecursionDetected { .. }));
        assert!(
            has_recursion,
            "recursion must be reported by A035 (RecursionDetected)"
        );
    }

    /// Behavioral parity test — the gap A036 closes.
    ///
    /// Each individual frame here (~24 KB for `[i32; 6000]`) is under the 64 KB
    /// budget, so codegen's per-frame bound is satisfied and `codegen` (run with
    /// analysis SKIPPED) succeeds — proving codegen alone does NOT catch the
    /// cumulative overflow. Running the analysis pass on the same source yields
    /// an A036 error, proving the rule closes that gap.
    ///
    /// The `estimate >= codegen` direction is not this test's job, and it is not
    /// left to the estimator's soundness argument either: it is asserted
    /// per-function over a corpus by
    /// [`a036_estimate_is_sound_upper_bound_of_codegen_frame`] below, which reads
    /// codegen's real layout through `CodegenOutput::frame_sizes()`. What this
    /// test adds is the opposite direction — that the over-approximation stays
    /// tight enough to still flag a real cumulative overflow, rather than being
    /// merely safe by being enormous.
    #[test]
    fn a036_closes_gap_codegen_leaves_open() {
        let source = r#"
            fn a() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return b();
            }
            fn b() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return c();
            }
            fn c() -> i32 {
                forall {
                    let arr: [i32; 6000] = @;
                    let x: i32 = arr[0];
                }
                return 0;
            }
        "#;
        let _output = codegen_output_no_analysis(source);

        assert!(
            has_stack_depth_exceeded(source),
            "A036 must reject the cumulative overflow that codegen alone accepts"
        );
    }

    // Part A: compound-type frame coverage
    //
    // The tests above exercise only flat `[i32; N]` arrays. A036's per-function
    // frame estimate must also be sound for structs, mixed-alignment fields,
    // nested structs, arrays of structs, and a mutable `self` slot — the shapes
    // where the estimate's padding/alignment model could diverge from codegen's
    // real `FrameLayout`. The fixtures below drive each shape over (or, where a
    // property is the point, deliberately under) the 64 KB budget. Sizes are
    // chosen with comfortable margin from the budget; the exact estimate/real
    // numbers are pinned by the cross-crate parity test in Part B.

    /// A struct with two large scalar-array fields, one struct local per
    /// function, chained `p -> q`. Each frame (~56 KB) is under budget alone but
    /// their sum (~112 KB) exceeds it. Guards that a struct binding contributes a
    /// frame slot sized by the sum of its fields.
    #[test]
    fn a036_struct_local_over_budget_chain_rejected() {
        let source = r#"
            struct Blk { a: [i32; 7000]; b: [i32; 7000]; }
            fn p() -> i32 {
                forall { let x: Blk = @; }
                return q();
            }
            fn q() -> i32 {
                forall { let x: Blk = @; }
                return 0;
            }
        "#;
        assert!(
            has_stack_depth_exceeded(source),
            "struct-local chain p -> q must trip A036"
        );
    }

    /// A struct with interleaved small/large fields (`i8, i64, i8, i16` ahead of
    /// a large array). The per-field padding model must charge enough that the
    /// estimate stays >= codegen's aligned layout; a chain `p -> q` pushes the
    /// cumulative depth over budget. Guards the mixed-alignment field path.
    #[test]
    fn a036_mixed_alignment_struct_over_budget_chain_rejected() {
        let source = r#"
            struct M { a: i8; b: i64; c: i8; d: i16; pad: [i32; 9000]; }
            fn p() -> i32 {
                forall { let x: M = @; }
                return q();
            }
            fn q() -> i32 {
                forall { let x: M = @; }
                return 0;
            }
        "#;
        assert!(
            has_stack_depth_exceeded(source),
            "mixed-alignment struct chain p -> q must trip A036"
        );
    }

    /// One level of struct nesting (A026's limit): `Outer { inner: Inner; .. }`
    /// where `Inner` holds a large scalar array. `Inner` is built via uzumaki (a
    /// scalar-array struct, allowed by A027), then wrapped in an `Outer` literal
    /// in the same block; both the `Inner` and `Outer` bindings get frame slots.
    /// The chain `p -> q` exceeds budget. Guards the nested-struct size walk.
    #[test]
    fn a036_nested_struct_over_budget_chain_rejected() {
        let source = r#"
            struct Inner { big: [i32; 4500]; }
            struct Outer { inner: Inner; tag: i32; }
            fn p() -> i32 {
                forall {
                    let i: Inner = @;
                    let o: Outer = Outer { inner: i, tag: 1 };
                    let t: i32 = o.tag;
                }
                return q();
            }
            fn q() -> i32 {
                forall {
                    let i: Inner = @;
                    let o: Outer = Outer { inner: i, tag: 1 };
                    let t: i32 = o.tag;
                }
                return 0;
            }
        "#;
        assert!(
            has_stack_depth_exceeded(source),
            "nested-struct chain p -> q must trip A036"
        );
    }

    /// Array-of-structs frame slot. The over-budget direction is unreachable
    /// through a valid program: a `[S; N]` local can only be initialized by a
    /// struct-element array *literal* (uzumaki on an array of structs is rejected
    /// by A028, and codegen's `element_size` panics on a struct element via the
    /// uzumaki fill path), and a literal large enough to cross 64 KB is not
    /// practical. This test therefore covers the *sizing* of an array-of-structs
    /// slot with a small literal and asserts A036 stays silent under budget; the
    /// estimate >= real soundness for this shape is pinned by Part B's corpus.
    #[test]
    fn a036_array_of_structs_local_under_budget_accepted() {
        let source = r#"
            struct Pt { x: i32; y: i32; }
            fn aos() -> i32 {
                let a: [Pt; 3] = [Pt { x: 1, y: 2 }, Pt { x: 3, y: 4 }, Pt { x: 5, y: 6 }];
                return a[0].x;
            }
        "#;
        assert!(
            !has_stack_depth_exceeded(source),
            "small array-of-structs literal must not trip A036"
        );
    }

    /// Builds a `[Pt; n]` array literal of `Pt { x: i, y: i }` elements as a
    /// single source line. Array-of-structs locals have no repeat syntax and
    /// uzumaki on an array of structs is rejected by A028, so a large
    /// array-of-structs frame must be written as an explicit literal of `n`
    /// struct literals (mirroring how `stack_overflow_traps_at_runtime` in
    /// `codegen::wasm::base` generates large literals via `format!`).
    fn array_of_pt_literal(n: usize) -> String {
        let elems = (0..n)
            .map(|i| format!("Pt {{ x: {i}, y: {i} }}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!("[{elems}]")
    }

    /// An `n`-element array literal of `i32` zeros, e.g. `[0, 0, 0]`.
    fn repeat_zeros(n: usize) -> String {
        let elems = std::iter::repeat_n("0", n).collect::<Vec<_>>().join(", ");
        format!("[{elems}]")
    }

    /// An `n`-element array literal whose first element reads `a[0]` (making the
    /// literal self-referential) and whose remaining elements are zeros.
    fn array_selfref_literal(n: usize) -> String {
        array_selfref_reading("a", n)
    }

    /// An `n`-element array literal whose first element reads `{var}[0]` (making
    /// the literal self-referential in `var`) and whose remaining elements are
    /// zeros. Lets a test place two self-referential reassignments of distinct
    /// destinations in one function.
    fn array_selfref_reading(var: &str, n: usize) -> String {
        let mut elems = vec![format!("{var}[0]")];
        elems.extend(std::iter::repeat_n("0".to_string(), n.saturating_sub(1)));
        format!("[{}]", elems.join(", "))
    }

    /// Genuine over-budget array-of-structs call chain. Each function holds a
    /// `[Pt; 5000]` literal local: `Pt { x: i32; y: i32; }` is 8 bytes, so the
    /// real frame is `8 * 5000 = 40000` bytes (< 64 KB, so codegen accepts each
    /// frame), and the estimate is `align_to(40000 + 7, 16) = 40016`. `p` calls
    /// `q`, so the chain estimate `40016 + 40016 = 80032` exceeds the 64 KB
    /// budget and A036 must fire and name `p -> q`. This is the AoS analogue of
    /// `a036_struct_local_over_budget_chain_rejected`.
    #[test]
    fn a036_array_of_structs_over_budget_chain_rejected() {
        let lit = array_of_pt_literal(5000);
        let source = format!(
            r#"
            struct Pt {{ x: i32; y: i32; }}
            fn p() -> i32 {{
                let a: [Pt; 5000] = {lit};
                return q() + a[0].x;
            }}
            fn q() -> i32 {{
                let b: [Pt; 5000] = {lit};
                return b[0].y;
            }}
            "#
        );
        let diag = stack_depth_diag(&source);
        let msg = diag.to_string();
        assert!(
            has_stack_depth_exceeded(&source),
            "array-of-structs chain p -> q (~40 KB each) must trip A036"
        );
        assert_eq!(diag.rule_id(), "A036");
        assert!(
            msg.contains("p -> q"),
            "diagnostic should name the chain `p -> q`, got: {msg}"
        );
    }

    /// Regression guard — before the estimator fix, A036 over-approximated
    /// array-of-structs ~3x and would have falsely rejected this valid ~24 KB
    /// frame. A single function holds a `[Pt; 3000]` literal local:
    /// `Pt { x: i32; y: i32; }` is 8 bytes, so the real frame is
    /// `8 * 3000 = 24000` bytes and the (fixed) estimate is
    /// `align_to(24000 + 7, 16) = 24016` — both comfortably under the 64 KB
    /// budget, and the function is not chained, so A036 must stay silent. The
    /// old estimator inflated each element by `+7` per field before multiplying
    /// by the length (`(4 + 7) + (4 + 7) = 22` bytes/element, `22 * 3000 =
    /// 66000`, or ~3x the real 24000 = ~72000), either of which crosses 65536
    /// and would have falsely fired here.
    #[test]
    fn a036_large_array_of_structs_that_fits_is_accepted() {
        let lit = array_of_pt_literal(3000);
        let source = format!(
            r#"
            struct Pt {{ x: i32; y: i32; }}
            fn fits() -> i32 {{
                let a: [Pt; 3000] = {lit};
                return a[1].x + a[2999].y;
            }}
            "#
        );
        assert!(
            !has_stack_depth_exceeded(&source),
            "a valid ~24 KB array-of-structs frame must not trip A036 (regression guard)"
        );
    }

    /// A `mut self` method allocates a frame slot for the (by-value) `self` copy.
    /// `caller` (a large array frame) calls `C.bump` (a large array frame); the
    /// chain `caller -> C.bump` exceeds budget. This is the only path that
    /// exercises the mutable-self frame slot, and the diagnostic must name the
    /// method by its canonical key `C.bump`.
    #[test]
    fn a036_mutable_self_method_over_budget_chain_rejected() {
        let source = r#"
            struct C { a: i32;
                fn bump(mut self) -> i32 {
                    forall { let b: [i32; 10000] = @; let t: i32 = b[0]; }
                    return 0;
                }
            }
            fn caller() -> i32 {
                forall { let d: [i32; 10000] = @; let t: i32 = d[0]; }
                let c: C = C { a: 1 };
                return c.bump();
            }
        "#;
        let diag = stack_depth_diag(source);
        let msg = diag.to_string();
        assert!(
            msg.contains("caller -> C.bump"),
            "diagnostic should name the chain `caller -> C.bump`, got: {msg}"
        );
        assert_eq!(diag.rule_id(), "A036");
    }

    /// `if`/`else` branches must be *maxed*, not *summed*. Each branch declares a
    /// `[i32; 9000]` array (~36 KB). Summing the two branches (~72 KB) would
    /// exceed the 64 KB budget; taking the per-branch maximum (~36 KB) stays
    /// under it. The function has no callees, so its whole frame is the branch
    /// contribution. A036 must therefore stay silent — proving the estimator
    /// (and codegen) reuse the offset across arms rather than summing them.
    #[test]
    fn a036_if_else_branches_are_maxed_not_summed_accepted() {
        let source = r#"
            fn branchy(n: i32) -> i32 {
                if n > 0 {
                    forall { let x: [i32; 9000] = @; let tx: i32 = x[0]; }
                } else {
                    forall { let y: [i32; 9000] = @; let ty: i32 = y[0]; }
                }
                return 0;
            }
        "#;
        assert!(
            !has_stack_depth_exceeded(source),
            "if/else branches must be maxed not summed: max(branch) is under budget"
        );
    }

    // Part B: cross-crate frame-size parity

    /// Enforced cross-crate soundness guard for A036.
    ///
    /// A036 may *over*-approximate codegen's real per-function frame (it charges
    /// worst-case 7-byte padding per slot and rounds up to 16), but it must never
    /// *under*-approximate: if the analysis estimate were below codegen's real
    /// `FrameLayout.total_size` for any function, A036 could accept a program
    /// that codegen lays out larger and overflows the shadow stack at runtime.
    ///
    /// This test replaces the prior "sound by construction" prose claim with a
    /// machine-checked invariant. For a corpus spanning every frame-bearing
    /// shape — flat arrays, a plain struct, a mixed-alignment struct, a nested
    /// struct, an array of structs (literal init), and a `mut self` method — it
    /// asserts `estimate[key] >= real[key]` for every function codegen emits a
    /// frame for. The corpus is built with analysis skipped so over-budget
    /// sources still produce a `CodegenOutput` whose real frame sizes are
    /// readable. A non-vacuity check asserts the corpus exercises at least one
    /// non-zero real frame.
    ///
    /// If this test ever fails with `est < real`, that is a real A036 soundness
    /// bug — fix the estimator, do not weaken the assertion.
    #[test]
    fn a036_estimate_is_sound_upper_bound_of_codegen_frame() {
        let corpus: &[&str] = &[
            // Flat scalar arrays across a chain.
            r#"
                fn a() -> i32 { forall { let arr: [i32; 6000] = @; let x: i32 = arr[0]; } return b(); }
                fn b() -> i32 { forall { let arr: [i32; 6000] = @; let x: i32 = arr[0]; } return 0; }
            "#,
            // Mixed scalar widths in one array-bearing struct.
            r#"
                struct Blk { a: [i32; 1000]; b: [i64; 500]; }
                fn s() -> i32 { forall { let x: Blk = @; } return 0; }
            "#,
            // Mixed-alignment struct (small fields ahead of a large array).
            r#"
                struct M { a: i8; b: i64; c: i8; d: i16; pad: [i32; 2000]; }
                fn s() -> i32 { forall { let x: M = @; } return 0; }
            "#,
            // One level of struct nesting.
            r#"
                struct Inner { big: [i32; 1500]; }
                struct Outer { inner: Inner; tag: i32; }
                fn s() -> i32 {
                    forall {
                        let i: Inner = @;
                        let o: Outer = Outer { inner: i, tag: 1 };
                        let t: i32 = o.tag;
                    }
                    return 0;
                }
            "#,
            // Array of structs via literal init.
            r#"
                struct Pt { x: i32; y: i32; }
                fn s() -> i32 {
                    let a: [Pt; 4] = [Pt { x: 1, y: 2 }, Pt { x: 3, y: 4 }, Pt { x: 5, y: 6 }, Pt { x: 7, y: 8 }];
                    return a[2].y;
                }
            "#,
            // Mutable-self method plus its caller.
            r#"
                struct C { a: i32;
                    fn bump(mut self) -> i32 {
                        forall { let b: [i32; 2000] = @; let t: i32 = b[0]; }
                        return 0;
                    }
                }
                fn caller() -> i32 {
                    forall { let d: [i32; 2000] = @; let t: i32 = d[0]; }
                    let c: C = C { a: 1 };
                    return c.bump();
                }
            "#,
            // A call returning a 128-bit integer stages its result in the
            // caller's frame, alone and after slots of awkward alignment.
            r#"
                fn g(x: u128) -> u128 { return ~x; }
                fn h(x: i128) -> i128 { return x; }
                struct Odd { a: u8; b: u16; c: u8; }
                fn only(x: u128) -> bool { return g(x) == g(g(x)); }
                fn after(x: i128) -> bool {
                    let o: Odd = Odd { a: 1, b: 2, c: 3 };
                    let t: [u8; 5] = [1, 2, 3, 4, 5];
                    if t[0] == o.a { return h(x) == x; }
                    return false;
                }
            "#,
            // A 128-bit `*` stages its 16-byte product, and a `/` or `%` its
            // 32 bytes of quotient and remainder, in the caller's frame: alone,
            // mixed with each other and with a 128-bit-returning call, inside a
            // loop and a method, and after slots of awkward alignment.
            r#"
                fn g(x: u128) -> u128 { return x * x; }
                struct Odd { a: u8; b: u16; c: u8; }
                struct Acc { w: i128;
                    fn split(self, d: i128) -> i128 { return self.w % d; }
                }
                fn mul_only(a: u128, b: u128) -> bool { return a * b == a; }
                fn div_only(a: i128, b: i128) -> bool { return a / b == a; }
                fn rem_only(a: u128, b: u128) -> bool { return a % b == a; }
                fn both(a: u128, b: u128) -> bool { return a * b == a / b; }
                fn with_call(a: u128, b: u128) -> bool { return g(a) % b == a * g(b); }
                fn looped(a: i128, n: i32) -> i128 {
                    let mut r: i128 = 1;
                    let mut k: i32 = 0;
                    loop k < n { r = r * a; k = k + 1; }
                    return r / a;
                }
                fn after(a: i128, b: i128) -> bool {
                    let o: Odd = Odd { a: 1, b: 2, c: 3 };
                    let t: [u8; 5] = [1, 2, 3, 4, 5];
                    if t[0] == o.a { return a % b == a * b; }
                    return false;
                }
                fn method(a: i128, b: i128) -> i128 { let x: Acc = Acc { w: a }; return x.split(b); }
            "#,
            // if/else branches (codegen and estimate both max the arms).
            r#"
                fn branchy(n: i32) -> i32 {
                    if n > 0 {
                        forall { let x: [i32; 1000] = @; let tx: i32 = x[0]; }
                    } else {
                        forall { let y: [i32; 1200] = @; let ty: i32 = y[0]; }
                    }
                    return 0;
                }
            "#,
        ];

        // A non-trivial array-of-structs frame (`[Pt; 3000]` ~ 24 KB, built as
        // an explicit literal since AoS has no repeat syntax and uzumaki on it
        // is rejected by A028), so the estimate >= real invariant is exercised
        // on a meaningful AoS frame rather than only the tiny 3/4-element
        // literals above.
        let aos_lit = array_of_pt_literal(3000);
        let aos_src = format!(
            r#"
                struct Pt {{ x: i32; y: i32; }}
                fn aos() -> i32 {{
                    let a: [Pt; 3000] = {aos_lit};
                    return a[2999].x;
                }}
            "#
        );

        // Self-referential compound reassignments: codegen reserves a scratch
        // frame region the size of the destination so the literal can be built
        // against the pre-assignment state and copied over. The estimator must
        // charge that scratch or `est < real` here. A large array-bearing struct
        // and a large array analogue exercise the invariant on real ~24/20 KB
        // scratch regions.
        let big_zeros = repeat_zeros(6000);
        let big_selfref_src = format!(
            r#"
                struct Big {{ data: [i32; 6000]; tag: i32; }}
                fn bigs() -> i32 {{
                    let mut b: Big = Big {{ data: {big_zeros}, tag: 0 }};
                    b = Big {{ data: b.data, tag: b.tag }};
                    return b.tag;
                }}
            "#
        );
        let arr_zeros = repeat_zeros(5000);
        let arr_selfref = array_selfref_literal(5000);
        let arr_selfref_src = format!(
            r#"
                fn arrs() -> i32 {{
                    let mut a: [i32; 5000] = {arr_zeros};
                    a = {arr_selfref};
                    return a[0];
                }}
            "#
        );

        let sources: Vec<&str> = corpus
            .iter()
            .copied()
            .chain(std::iter::once(aos_src.as_str()))
            .chain(std::iter::once(big_selfref_src.as_str()))
            .chain(std::iter::once(arr_selfref_src.as_str()))
            .collect();

        let mut saw_nonzero_real_frame = false;
        for src in sources {
            let ctx = type_check(src);
            let estimate = inference_analysis::estimate_frame_sizes(&ctx);
            let output = codegen_output_no_analysis(src);
            let real = output.frame_sizes();
            // Both maps are keyed by the structured `FnKey`, so two functions whose
            // keys render to the same `Display` string stay distinct here; the test
            // therefore compares each function's estimate against its own real frame.
            for (key, &real_bytes) in real {
                if real_bytes > 0 {
                    saw_nonzero_real_frame = true;
                }
                assert!(
                    !key.to_string().starts_with("__inf_"),
                    "a synthesized 128-bit routine has no frame and no entry, found `{key}` in:\n{src}"
                );
                assert!(
                    estimate.contains_key(key),
                    "analysis estimate is missing a frame entry for fn `{key}` that codegen emitted in source:\n{src}"
                );
                let est = estimate.get(key).copied().unwrap_or(0);
                assert!(
                    est >= real_bytes,
                    "A036 estimate {est} < codegen real frame {real_bytes} for fn `{key}` in source:\n{src}"
                );
            }
        }
        assert!(
            saw_nonzero_real_frame,
            "parity corpus must exercise at least one non-zero real frame (non-vacuity)"
        );
    }

    /// A single function whose destination struct (~40 KB) fits under the 64 KB
    /// budget on its own, but the *self-referential* reassignment forces codegen
    /// to stage the literal in a scratch region of the same size before copying it
    /// to the destination. Charging that scratch pushes the estimate (~80 KB) over
    /// budget, so A036 must reject. Paired with
    /// `a036_non_self_ref_reassign_of_same_dest_accepted`, this proves the estimator
    /// counts the scratch — the only difference between the two is the self-reference.
    #[test]
    fn a036_self_ref_reassign_scratch_pushes_over_budget_rejected() {
        let zeros = repeat_zeros(10000);
        let source = format!(
            r#"
                struct Big {{ data: [i32; 10000]; }}
                fn s() -> i32 {{
                    let mut b: Big = Big {{ data: {zeros} }};
                    b = Big {{ data: b.data }};
                    return 0;
                }}
            "#
        );
        assert!(
            has_stack_depth_exceeded(&source),
            "self-referential reassign must charge scratch: dest (~40 KB) + scratch (~40 KB) \
             exceeds the 64 KB budget"
        );
    }

    /// The control for `a036_self_ref_reassign_scratch_pushes_over_budget_rejected`:
    /// the identical ~40 KB destination reassigned from a *non*-self-referential
    /// literal needs no scratch, so the estimate stays under budget and A036
    /// accepts. This isolates the self-reference as the cause of the rejection.
    #[test]
    fn a036_non_self_ref_reassign_of_same_dest_accepted() {
        let zeros = repeat_zeros(10000);
        let source = format!(
            r#"
                struct Big {{ data: [i32; 10000]; }}
                fn s() -> i32 {{
                    let mut b: Big = Big {{ data: {zeros} }};
                    b = Big {{ data: {zeros} }};
                    return 0;
                }}
            "#
        );
        assert!(
            !has_stack_depth_exceeded(&source),
            "a non-self-referential reassign reserves no scratch, so the ~40 KB frame fits"
        );
    }

    /// Two sequential self-referential reassignments of distinct large arrays in
    /// one function. Codegen reserves a single shared scratch region sized to the
    /// *larger* destination (~18 KB), reused for both build-then-copy sequences,
    /// so the real frame is the two destination slots plus that one region.
    ///
    /// The estimator must mirror that shared region with a single MAX charge, not
    /// a per-assignment SUM. With the two ~18 KB / ~17.6 KB destinations plus a
    /// single ~18 KB scratch charge the estimate (~53.6 KB) fits under the 64 KB
    /// budget, so A036 must accept. A sum-based scratch charge (two ~18 KB / ~17.6
    /// KB regions on top of the destinations, ~71 KB) would cross the budget and
    /// falsely reject this valid frame. Guards against re-introducing the
    /// sum-based scratch over-counting.
    #[test]
    fn a036_two_self_ref_reassigns_share_one_scratch_accepted() {
        let zeros_a = repeat_zeros(4500);
        let zeros_b = repeat_zeros(4400);
        let selfref_a = array_selfref_reading("a", 4500);
        let selfref_b = array_selfref_reading("b", 4400);
        let source = format!(
            r#"
                fn s() -> i32 {{
                    let mut a: [i32; 4500] = {zeros_a};
                    let mut b: [i32; 4400] = {zeros_b};
                    a = {selfref_a};
                    b = {selfref_b};
                    return a[0] + b[0];
                }}
            "#
        );
        assert!(
            !has_stack_depth_exceeded(&source),
            "two self-referential reassigns share one scratch region (max, not sum), \
             so the frame fits and A036 must accept"
        );
    }

    /// The slot a Stellar contract's wrapper lends a method returning a 128-bit
    /// integer is stack no function of the program uses. The frame of `f` fills
    /// a 16-byte stack, so the build holds at every target but Stellar, where the
    /// deployed contract would trap:
    /// `a_128_bit_result_needs_sixteen_bytes_of_stack_beyond_the_methods_frame`
    /// in the Soroban tier runs it.
    #[test]
    fn the_wrapper_of_a_128_bit_result_is_charged_at_stellar() {
        use inference_analysis::TargetName;
        const BODY: &str = "{ let table: [u8; 9] = [1, 2, 3, 4, 5, 6, 7, 8, 9]; \
                            if index < 0 || index >= 9 { return 0; } \
                            return table[index] as TYPE; }";
        let excess = |signature: &str, ty: &str, stack: u32, target: TargetName| {
            let ctx = type_check(&format!("{signature} {}", BODY.replace("TYPE", ty)));
            let result = inference_analysis::analyze_with_options(
                &ctx,
                inference_analysis::AnalysisOptions {
                    layout: stack_layout(stack, 1),
                    target,
                    ..inference_analysis::AnalysisOptions::default()
                },
            );
            result.err().map(|errors| {
                let [error] = errors.errors() else { panic!("one finding, not {errors}") };
                assert_eq!(error.rule_id(), "A036");
                error.to_string()
            })
        };

        for ty in ["u128", "i128"] {
            let public = format!("pub fn f(index: i32) -> {ty}");
            let refusal = excess(&public, ty, 16, TargetName::Stellar)
                .expect("the wrapper's slot does not fit under the frame");
            assert!(
                refusal.contains(
                    "maximum stack depth contract wrapper of f -> f uses 32 bytes, exceeding the \
                     16-byte stack by 16 bytes"
                ),
                "{refusal}"
            );
            assert!(
                refusal.contains("16 bytes for `contract wrapper of f` and 16 bytes for `f`"),
                "{refusal}"
            );
            assert_eq!(excess(&public, ty, 32, TargetName::Stellar), None, "32 bytes hold both");
            for target in [TargetName::Wasm32, TargetName::SpaceWasm] {
                assert_eq!(excess(&public, ty, 16, target), None, "{target:?} adds no wrapper");
            }
            // Nothing outside the contract calls a private function.
            let private = format!("fn f(index: i32) -> {ty}");
            assert_eq!(excess(&private, ty, 16, TargetName::Stellar), None);
        }
        // A narrow result comes back on the operand stack.
        assert_eq!(
            excess("pub fn f(index: i32) -> u32", "u32", 16, TargetName::Stellar),
            None
        );
    }

    /// The one A036 finding of `source` at a stack of `stack` bytes, or `None`.
    /// Any other finding is a mistake of the test.
    fn excess_at(ctx: &TypedContext, stack: u32) -> Option<AnalysisDiagnostic> {
        let options = inference_analysis::AnalysisOptions {
            layout: stack_layout(stack, 1),
            ..inference_analysis::AnalysisOptions::default()
        };
        let errors = inference_analysis::analyze_with_options(ctx, options).err()?;
        let [error] = errors.errors() else { panic!("one finding, not {errors}") };
        assert_eq!(error.rule_id(), "A036");
        Some(error.clone())
    }

    /// Asserts that `source` needs exactly `needed` bytes of stack, and returns
    /// the finding that says so at sixteen bytes less.
    #[track_caller]
    fn assert_stack_needed(source: &str, needed: u32) -> AnalysisDiagnostic {
        let ctx = type_check(source);
        assert_eq!(excess_at(&ctx, needed), None, "{needed} bytes hold it:\n{source}");
        excess_at(&ctx, needed - 16)
            .unwrap_or_else(|| panic!("{} bytes do not hold it:\n{source}", needed - 16))
    }

    /// A module constant takes no stack in the specification function that passes
    /// it, and the obligation's adapter still copies it into a frame of its own.
    #[test]
    fn a_constant_argument_is_charged_as_the_adapters_frame() {
        const SOURCE: &str = "\
const TABLE: [u8; 20] = [1; 20];
fn first(t: [u8; 20]) -> u8 { return t[0]; }
spec S {
  fn holds() forall { assert(first(TABLE) == 1); }
}";
        let finding = assert_stack_needed(SOURCE, 64);
        assert!(
            finding.to_string().contains(
                "maximum stack depth scalar adapter of first for S.holds -> first uses 64 bytes, \
                 exceeding the 48-byte stack by 16 bytes"
            ),
            "{finding}"
        );
        assert!(
            finding.to_string().contains(
                "32 bytes for `scalar adapter of first for S.holds` and 32 bytes for `first`"
            ),
            "{finding}"
        );
        // The specification function is where the call that needs it is written.
        assert_eq!(finding.location().start_line, 4, "{finding}");
    }

    /// One struct passed twice takes one slot in the specification function and two
    /// in the adapter.
    #[test]
    fn an_aggregate_passed_twice_is_charged_twice() {
        const SOURCE: &str = "\
struct Three { a: i64; b: i64; c: i64; }
fn same(p: Three, q: Three) -> bool { return p.a == q.a && p.b == q.b && p.c == q.c; }
spec S { fn holds() forall { let p: Three = @; assert(same(p, p)); } }";
        // The specification function's own frame is 32 bytes, the adapter's 48, and
        // the estimate of `same`, two slots of 24 padded by 7 each, is 64.
        let finding = assert_stack_needed(SOURCE, 112);
        assert!(
            finding.to_string().contains("scalar adapter of same for S.holds -> same uses 112 bytes"),
            "{finding}"
        );
    }

    /// The specification function and the adapter are never on the stack together,
    /// so the larger of the two is charged. Here it is the function's own frame.
    #[test]
    fn the_adapter_is_not_added_to_the_specification_functions_frame() {
        const SOURCE: &str = "\
fn first(a: [i64; 2]) -> i64 { return a[0]; }
spec S { fn holds() forall { let a: [i64; 2] = @; let b: [i64; 2] = a; let c: [i64; 2] = b; \
  assert(first(c) == a[0]); } }";
        // 3 * 23 bytes round up to 80, and `first` is 32.
        let finding = assert_stack_needed(SOURCE, 112);
        assert!(finding.to_string().contains("depth S.holds -> first uses 112"), "{finding}");
    }

    /// What an obligation applies directly has no adapter, and neither has a
    /// function only the program calls, nor one called from a body that is run
    /// itself.
    #[test]
    fn no_adapter_is_charged_where_none_is_built() {
        for source in [
            "fn f(x: i32) -> i32 { return x; }\n\
             spec S { fn holds() forall { assert(f(1) == 1); } }",
            "const T: [u8; 20] = [1; 20];\n\
             fn first(t: [u8; 20]) -> u8 { return t[0]; }\n\
             pub fn main() -> i32 { if first(T) == 1 { return 1; } return 0; }",
            "const T: [u8; 20] = [1; 20];\n\
             fn first(t: [u8; 20]) -> u8 { return t[0]; }\n\
             spec S { fn holds() exists { let x: u8 = @; assert(first(T) == x); } }",
        ] {
            assert_eq!(excess_at(&type_check(source), 32), None, "{source}");
        }
    }

    /// The program the documentation of `FrameExceedsStack` speaks of: every frame
    /// of the program's own fits the stack with room to spare — nothing reads the
    /// unnamed parameters, so they take none — the adapter's does not, and this rule
    /// says so before code generation finds out.
    #[test]
    fn an_adapter_larger_than_the_stack_is_refused_before_code_generation() {
        let source = format!(
            "fn f({}) -> u64 {{ return 1; }}\n\
             spec S {{ fn holds() forall {{ let t: [u64; 16] = @; assert(f({}) == 1); }} }}",
            ["_: [u64; 16]"; 9].join(", "),
            ["t"; 9].join(", ")
        );
        let layout = stack_layout(1136, 1);
        let refused = crate::utils::codegen_with_options_no_analysis(
            &source,
            inference_wasm_codegen::CodegenOptions {
                mode: inference_wasm_codegen::CompilationMode::Proof,
                layout,
                ..inference_wasm_codegen::CodegenOptions::default()
            },
        )
        .expect_err("a frame of 1152 bytes does not fit a stack of 1136");
        assert!(
            refused.to_string().contains("frame needs 1152 bytes")
                && refused.to_string().contains("A036 rejects it"),
            "{refused}"
        );
        let finding = excess_at(&type_check(&source), 1136).expect("A036 rejects it first");
        assert!(finding.to_string().contains("depth scalar adapter of f for S.holds -> f uses 1152"), "{finding}");
    }

    /// The charge is the frame code generation emits, not a bound on it: every
    /// shape an adapter's frame can take, compared with the subtraction its body
    /// starts with.
    #[test]
    fn the_charge_is_the_frame_the_adapter_allocates() {
        const SOURCE: &str = "\
enum Side { Left, Right }
struct Head { whole: u64; rem: u32; }
struct Row { tag: u8; cells: [i16; 3]; ok: bool; side: Side; }
struct Wide { flag: bool; w: u128; }
struct Tool { id: i32;
  fn pick(k: u8, r: Row, t: Tool) -> i32 { return t.id; } }
const HEAD: Head = Head { whole: 1, rem: 2 };
fn small(a: [u8; 3]) -> u8 { return a[0]; }
fn full(a: [u8; 16]) -> u8 { return a[0]; }
fn over(a: [u8; 17]) -> u8 { return a[0]; }
fn mixed(a: [u8; 3], b: [u16; 2], c: [u64; 1]) -> u8 { return a[0]; }
fn padded(a: [u8; 1], w: Wide, n: i64, h: Head) -> bool { return w.flag; }
fn blind(_: [i32; 5], h: Head) -> u32 { return h.rem; }
fn grid(g: [[i64; 2]; 3], r: Row) -> i64 { return g[0][0]; }
fn quiet(h: Head) { if h.rem == 0 { return; } }
fn scalar(n: i32) -> i32 { return n; }
spec S {
  fn bytes() forall {
    let a: [u8; 3] = @; let b: [u8; 16] = @; let c: [u8; 17] = @;
    assert(small(a) == a[0]); assert(full(b) == b[0]); assert(over(c) == c[0]);
    assert(scalar(3) == 3);
  }
  fn structs() forall {
    let a: [u8; 3] = @; let b: [u16; 2] = @; let c: [u64; 1] = @; let w: Wide = @;
    let d: [u8; 1] = @;
    assert(mixed(a, b, c) == a[0]); assert(padded(d, w, 1, HEAD) == w.flag);
  }
  fn rest() forall {
    let e: [i32; 5] = @; let r: Row = @; let g: [[i64; 2]; 3] = @; let t: Tool = @;
    quiet(HEAD);
    assert(blind(e, HEAD) == 2); assert(grid(g, r) == g[0][0]);
    assert(Tool::pick(1, r, t) == t.id);
  }
}";
        let charged = charged_adapter_frames(SOURCE);
        let output = crate::utils::codegen_output_with_mode(
            SOURCE,
            inference_wasm_codegen::CompilationMode::Proof,
        );
        let mut emitted = emitted_adapter_frames(output.wasm());
        emitted.sort();
        assert_eq!(charged, emitted);
        assert_eq!(emitted.len(), 9, "every function above but `scalar`: {emitted:?}");
    }

    /// The adapter of a function that returns through a pointer has the result at
    /// the start of its frame and the arguments after it. The sizes are the ones
    /// the adapter builder's own test measures on the same signatures.
    #[test]
    fn a_result_returned_through_a_pointer_is_charged() {
        const SOURCE: &str = "\
struct Head { whole: u64; rem: u32; }
struct Byte { b: u8; }
const HEAD: Head = Head { whole: 1, rem: 2 };
const BYTE: Byte = Byte { b: 1 };
fn shrink(h: Head) -> Byte { let r: Byte = Byte { b: 1 }; return r; }
fn grow(b: Byte) -> Head { let r: Head = Head { whole: 1, rem: 2 }; return r; }
fn sum(a: [u8; 3]) -> u128 { return 1; }
fn head(n: u64) -> Head { let r: Head = Head { whole: n, rem: 2 }; return r; }
fn double(n: u128) -> u128 { return n; }
spec S {
  fn results() forall {
    let a: [u8; 3] = @;
    let b: Byte = shrink(HEAD); let h: Head = grow(BYTE); let s: u128 = sum(a);
    let i: Head = head(1); let d: u128 = double(2);
    assert(a[0] < 5);
  }
}";
        let charged = charged_adapter_frames(SOURCE);
        let expected = [("double", 16), ("grow", 32), ("head", 16), ("shrink", 32), ("sum", 32)];
        assert_eq!(charged, expected.map(|(name, bytes)| (name.to_string(), bytes)));
    }

    /// A callee has one adapter for every component read of its result, and each
    /// allocates the frame that is charged once for the callee.
    #[test]
    fn the_charge_is_the_frame_every_adapter_of_a_result_allocates() {
        const SOURCE: &str = "\
enum Side { Left, Right }
struct Head { whole: u64; rem: u32; }
struct Byte { b: u8; }
struct Row { tag: u8; cells: [i16; 3]; ok: bool; side: Side; }
struct Wide { flag: bool; w: u128; }
const HEAD: Head = Head { whole: 1, rem: 2 };
const BYTE: Byte = Byte { b: 1 };
const TABLE: [[i64; 2]; 3] = [[1, 2], [3, 4], [5, 6]];
fn head(n: u64) -> Head { return Head { whole: n, rem: 2 }; }
fn shrink(h: Head) -> Byte { return Byte { b: 1 }; }
fn grow(b: Byte) -> Head { return HEAD; }
fn next(h: Head, x: u64) -> Head { return h; }
fn row(w: u128, a: [u8; 17]) -> Row {
  let c: [i16; 3] = [1, 2, 3]; return Row { tag: a[0], cells: c, ok: true, side: Side::Left }; }
fn full(k: i32) -> [i32; 4] { return [k; 4]; }
fn over(w: Wide) -> [i32; 5] { return [1; 5]; }
fn grid(a: [u8; 1], b: [u8; 1]) -> [[i64; 2]; 3] { return TABLE; }
fn odd(k: u8) -> [u8; 3] { return [k, k, k]; }
spec S {
  fn structs() forall {
    let n: u64 = @; let a: [u8; 17] = @;
    let h: Head = head(n); let b: Byte = shrink(h); let g: Head = grow(b);
    let x: Head = next(g, 1); let r: Row = row(1, a); let s: Row = row(2, a);
    assert(x == h); assert(r == s);
  }
  fn arrays() forall {
    let w: Wide = @; let b: [u8; 1] = @;
    let f: [i32; 4] = full(1); let o: [i32; 5] = over(w); let g: [[i64; 2]; 3] = grid(b, b);
    let d: [u8; 3] = odd(1); let e: [u8; 3] = odd(2);
    assert(f[0] == o[4] && f[3] == o[0]); assert(g[0][0] == g[2][1]); assert(d == e);
  }
}";
        let output = crate::utils::codegen_output_with_mode(
            SOURCE,
            inference_wasm_codegen::CompilationMode::Proof,
        );
        let mut emitted = emitted_adapter_frames(output.wasm());
        emitted.sort();
        // `full` and `over` are read at two elements each, `grid` too, and
        // `shrink`, `grow` and `head` at every component of theirs.
        assert_eq!(emitted.len(), 2 + 1 + 2 + 2 + 6 + 2 + 2 + 2 + 3, "{emitted:?}");
        emitted.dedup();
        assert_eq!(charged_adapter_frames(SOURCE), emitted);
    }

    /// The adapters of a 128-bit result reserve its sixteen bytes and nothing more
    /// when every argument is a scalar, and lay every struct or array argument out
    /// after them otherwise. A statement call allocates what a value does.
    #[test]
    fn the_charge_is_the_frame_every_adapter_of_a_128_bit_result_allocates() {
        const SOURCE: &str = "\
struct Byte { b: u8; }
struct Entry { seq: u16; amount: i128; }
fn plain(n: u64) -> u128 { return n as u128; }
fn mirror(n: i128, m: u128) -> i128 { return ~n; }
fn tail(b: Byte) -> u128 { return b.b as u128; }
fn sum(a: [u8; 3], e: Entry, k: i32) -> i128 { return e.amount; }
fn rows(g: [u128; 2], f: [u8; 17]) -> u128 { return g[1]; }
fn renumber(e: Entry, seq: u16) -> Entry { return Entry { seq: seq, amount: e.amount }; }
fn quiet(a: [i64; 3]) -> u128 { return 0; }
spec S {
  fn scalars(n: u64, m: i128) forall {
    assert(plain(n) == n as u128); assert(mirror(m, 1) == mirror(m, 2));
  }
  fn aggregates() forall {
    let b: Byte = @; let a: [u8; 3] = @; let e: Entry = @; let g: [u128; 2] = @;
    let f: [u8; 17] = @; let q: [i64; 3] = @;
    assert(tail(b) as u8 == b.b); assert(sum(a, e, 1) == e.amount); assert(rows(g, f) == g[1]);
    let r: Entry = renumber(e, 2); assert(r.seq == 2 && r.amount == e.amount);
    quiet(q);
  }
}";
        let output = crate::utils::codegen_output_with_mode(
            SOURCE,
            inference_wasm_codegen::CompilationMode::Proof,
        );
        let mut emitted = emitted_adapter_frames(output.wasm());
        emitted.sort();
        // `tail` is read through its low half only, `quiet` runs one adapter, and
        // `renumber` has three.
        assert_eq!(emitted.len(), 2 + 2 + 1 + 2 + 2 + 3 + 1, "{emitted:?}");
        emitted.dedup();
        assert_eq!(charged_adapter_frames(SOURCE), emitted);
        for (callee, bytes) in [("plain", 16), ("mirror", 16), ("tail", 32)] {
            assert!(emitted.contains(&(callee.to_string(), bytes)), "{callee}: {emitted:?}");
        }
    }

    /// The callee and the charged frame of every adapter an obligation of `source`
    /// may need.
    fn charged_adapter_frames(source: &str) -> Vec<(String, u32)> {
        let mut charged: Vec<(String, u32)> =
            inference_analysis::adapter_frame_sizes(&type_check(source))
                .into_iter()
                .map(|(key, bytes)| (key.to_string(), bytes))
                .collect();
        charged.sort();
        charged
    }

    /// The rule decides which functions have an adapter with code of its own, and
    /// the specification translator decides which calls it accepts with other
    /// code. This holds the two to one answer: `f` is charged a frame exactly when
    /// a proof build of the same program emits `f`'s adapter, and where the build
    /// refuses the call, with the code named here, nothing is charged.
    #[test]
    fn a036_charges_an_adapter_exactly_where_a_proof_build_emits_one() {
        const TYPES: &str = "\
enum Side { Left, Right }
struct Cell { v: i64; w: i64; }
struct Head { whole: u64; rem: u32; }
struct Row { tag: u8; cells: [i16; 3]; ok: bool; side: Side; }
struct Wide { flag: bool; w: u128; ws: [u128; 2]; }
struct Grid { rows: [Cell; 16]; }
struct Outer { inner: Cell; }
struct Deep { m: [[i32; 2]; 2]; }
const CELL: Cell = Cell { v: 1, w: 2 };
";
        // The constants, the parameters of `f`, its arguments, and the code a
        // proof build refuses the call with.
        let cases: &[(&str, &str, &str, Option<&str>)] = &[
            ("const C: [u8; 3] = [1; 3];", "a: [u8; 3]", "C", None),
            ("const C: [[i64; 2]; 3] = [[1; 2]; 3];", "a: [[i64; 2]; 3]", "C", None),
            ("const C: [[[u8; 2]; 2]; 2] = [[[1; 2]; 2]; 2];", "a: [[[u8; 2]; 2]; 2]", "C", None),
            ("const C: [Side; 2] = [Side::Left; 2];", "a: [Side; 2]", "C", None),
            ("const C: Head = Head { whole: 1, rem: 2 };", "h: Head, n: u64", "C, 3", None),
            (
                "const C: Row = Row { tag: 1, cells: [1; 3], ok: true, side: Side::Left };",
                "k: u8, r: Row",
                "1, C",
                None,
            ),
            ("const C: Wide = Wide { flag: true, w: 1, ws: [2; 2] };", "w: Wide", "C", None),
            // Exactly as many scalars as a function takes.
            ("const C: [i32; 1000] = [1; 1000];", "a: [i32; 1000]", "C", None),
            ("const C: [u128; 500] = [1; 500];", "a: [u128; 500]", "C", None),
            ("const C: [i32; 500] = [1; 500];", "a: [i32; 500], b: [i32; 500]", "C, C", None),
            ("const C: [i32; 997] = [1; 997];", "a: [i32; 997], w: u128, n: i32", "C, 5, 1", None),
            // One more.
            ("const C: [i32; 1001] = [1; 1001];", "a: [i32; 1001]", "C", Some("P005")),
            ("const C: [u128; 501] = [1; 501];", "a: [u128; 501]", "C", Some("P005")),
            ("const C: [i32; 1000] = [1; 1000];", "a: [i32; 1000], n: i32", "C, 1", Some("P005")),
            ("const C: [i32; 998] = [1; 998];", "a: [i32; 998], w: u128, n: i32", "C, 5, 1", Some("P005")),
            (
                "const C: [u8; 14000] = [1; 14000];",
                "a: [u8; 14000], b: [u8; 14000]",
                "C, C",
                Some("P005"),
            ),
            // A shape with no scalar leaves to name.
            ("const C: Grid = Grid { rows: [CELL; 16] };", "g: Grid", "C", Some("P004")),
            ("const C: [Cell; 2] = [CELL; 2];", "a: [Cell; 2]", "C", Some("P004")),
            ("const C: Outer = Outer { inner: CELL };", "o: Outer", "C", Some("P004")),
            ("const C: Deep = Deep { m: [[1; 2]; 2] };", "d: Deep", "C", Some("P004")),
            // One such parameter is enough, wherever it stands.
            (
                "const C: Outer = Outer { inner: CELL };\nconst A: [u8; 3] = [1; 3];",
                "a: [u8; 3], o: Outer",
                "A, C",
                Some("P004"),
            ),
            (
                "const C: Outer = Outer { inner: CELL };\nconst A: [u8; 3] = [1; 3];",
                "o: Outer, a: [u8; 3]",
                "C, A",
                Some("P004"),
            ),
        ];
        for &(items, params, args, refusal) in cases {
            let source = format!(
                "{TYPES}{items}\nfn f({params}) -> i32 {{ return 1; }}\n\
                 spec S {{ fn holds() forall {{ assert(f({args}) == 1); }} }}"
            );
            let charged: Vec<(String, u32)> =
                inference_analysis::adapter_frame_sizes(&type_check(&source))
                    .into_iter()
                    .map(|(key, bytes)| (key.to_string(), bytes))
                    .collect();
            let built = crate::utils::codegen_with_options_no_analysis(
                &source,
                inference_wasm_codegen::CodegenOptions {
                    mode: inference_wasm_codegen::CompilationMode::Proof,
                    ..inference_wasm_codegen::CodegenOptions::default()
                },
            );
            match (refusal, built) {
                (None, Ok(output)) => {
                    let emitted = emitted_adapter_frames(output.wasm());
                    assert_eq!(emitted.len(), 1, "f({params}): {emitted:?}");
                    assert_eq!(charged, emitted, "f({params})");
                }
                (Some(code), Err(refused)) => {
                    assert!(refused.to_string().contains(code), "f({params}): {refused}");
                    assert_eq!(charged, [], "f({params}) has no adapter to charge");
                }
                (None, Err(refused)) => panic!("f({params}) should build: {refused}"),
                (Some(code), Ok(_)) => panic!("f({params}) should be refused with {code}"),
            }
        }

        // The same for what `f` returns: the constant, its type, the component
        // the specification reads, and the code.
        let results: &[(&str, &str, &str, Option<&str>)] = &[
            ("const C: Head = Head { whole: 1, rem: 2 };", "Head", ".rem", None),
            ("const C: [[i64; 2]; 3] = [[1; 2]; 3];", "[[i64; 2]; 3]", "[0][0]", None),
            (
                "const C: Row = Row { tag: 1, cells: [1; 3], ok: true, side: Side::Left };",
                "Row",
                ".tag",
                None,
            ),
            ("const C: Grid = Grid { rows: [CELL; 16] };", "Grid", ".rows[0].v", Some("P004")),
            ("const C: [Cell; 2] = [CELL; 2];", "[Cell; 2]", "[0].v", Some("P004")),
            ("const C: Outer = Outer { inner: CELL };", "Outer", ".inner.v", Some("P004")),
            ("const C: Deep = Deep { m: [[1; 2]; 2] };", "Deep", ".m[0][0]", Some("P004")),
        ];
        for &(items, ty, read, refusal) in results {
            let source = format!(
                "{TYPES}{items}\nfn f(n: i32) -> {ty} {{ return C; }}\n\
                 spec S {{ fn holds() forall {{ assert(f(1){read} == 1); }} }}"
            );
            let charged: Vec<(String, u32)> =
                inference_analysis::adapter_frame_sizes(&type_check(&source))
                    .into_iter()
                    .map(|(key, bytes)| (key.to_string(), bytes))
                    .collect();
            let built = crate::utils::codegen_with_options_no_analysis(
                &source,
                inference_wasm_codegen::CodegenOptions {
                    mode: inference_wasm_codegen::CompilationMode::Proof,
                    ..inference_wasm_codegen::CodegenOptions::default()
                },
            );
            match (refusal, built) {
                (None, Ok(output)) => {
                    let emitted = emitted_adapter_frames(output.wasm());
                    assert_eq!(emitted.len(), 1, "f returns {ty}: {emitted:?}");
                    assert_eq!(charged, emitted, "f returns {ty}");
                }
                (Some(code), Err(refused)) => {
                    assert!(refused.to_string().contains(code), "f returns {ty}: {refused}");
                    assert_eq!(charged, [], "f returns {ty} and has no adapter to charge");
                }
                (None, Err(refused)) => panic!("f returning {ty} should build: {refused}"),
                (Some(code), Ok(_)) => panic!("f returning {ty} should be refused with {code}"),
            }
        }
    }

    /// A function no obligation can apply costs a compile-mode build nothing. Each
    /// program here fits its stack, and the adapter the rule would otherwise
    /// charge is one a proof build never emits.
    #[test]
    fn a_function_no_obligation_can_apply_is_charged_no_adapter() {
        const DEEP: &str = "\
struct Cell { v: i64; w: i64; }
struct Grid { rows: [Cell; 16]; }
const G: Grid = Grid { rows: [Cell { v: 1, w: 2 }; 16] };
fn head(g: Grid) -> i64 { return g.rows[0].v; }
pub fn main() -> i32 { if head(G) == 1 { return 1; } return 0; }
spec Sp { fn holds() forall { assert(head(G) == 1); } }";
        assert_eq!(excess_at(&type_check(DEEP), 512), None);

        // The same bytes in a shape a specification can take apart are charged, so
        // the program above is let through for its shape and not for its size.
        const FLAT: &str = "\
struct Grid { rows: [i64; 32]; }
const G: Grid = Grid { rows: [1; 32] };
fn head(g: Grid) -> i64 { return g.rows[0]; }
pub fn main() -> i32 { if head(G) == 1 { return 1; } return 0; }
spec Sp { fn holds() forall { assert(head(G) == 1); } }";
        let finding = excess_at(&type_check(FLAT), 512).expect("the adapter's frame is too deep");
        assert!(
            finding.to_string().contains("scalar adapter of head for Sp.holds -> head uses 528"),
            "{finding}"
        );

        // More scalars than a function takes, at the default layout.
        const MANY: &str = "\
const T: [u8; 14000] = [1; 14000];
fn same(p: [u8; 14000], q: [u8; 14000]) -> bool { return p[0] == q[0]; }
pub fn main() -> i32 { if same(T, T) { return 1; } return 0; }
spec Sp { fn holds() forall { assert(same(T, T)); } }";
        let analysed = inference_analysis::analyze(&type_check(MANY));
        assert!(analysed.is_ok(), "{}", analysed.err().map(|e| e.to_string()).unwrap_or_default());
    }

    /// The callee and the frame of every scalar adapter in `wasm`: the constant its
    /// body subtracts from the stack pointer.
    fn emitted_adapter_frames(wasm: &[u8]) -> Vec<(String, u32)> {
        let wat = wasmprinter::print_bytes(wasm).expect("the module prints");
        let mut lines = wat.lines().map(str::trim);
        let mut frames = Vec::new();
        while let Some(line) = lines.next() {
            let Some(rest) = line.strip_prefix("(func $") else { continue };
            let name = rest.split(' ').next().unwrap_or(rest);
            let Some((callee, _)) = name.split_once('$') else { continue };
            let bytes = lines
                .find_map(|line| line.strip_prefix("i32.const "))
                .and_then(|bytes| bytes.parse().ok())
                .expect("an adapter starts by taking its frame");
            frames.push((callee.to_string(), bytes));
        }
        frames
    }

    /// A chain through an adapter is judged and reported across files: the callee's
    /// frame is sized in the callee's file, and the finding belongs to the file of
    /// the specification.
    #[test]
    fn an_adapter_of_an_imported_function_is_reported_at_the_specification() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                "use lib;\nuse lib::{first};\n\
                 pub fn main() -> i32 { return 0; }\n\
                 spec S { fn holds() forall { assert(first(lib::BIG) == 1); } }",
            ),
            (
                vec!["lib"],
                "pub struct Big { data: [u8; 20]; }\n\
                 pub const BIG: Big = Big { data: [1; 20] };\n\
                 pub fn first(b: Big) -> u8 { return b.data[0]; }",
            ),
        ];
        let ctx = try_type_check_multi_file(files).expect("the program type-checks");
        assert_eq!(excess_at(&ctx, 64), None);
        let finding = excess_at(&ctx, 48).expect("48 bytes do not hold it");
        assert!(
            finding.to_string().contains("scalar adapter of lib.first for S.holds -> lib.first"),
            "{finding}"
        );
        assert_eq!(finding.location().start_line, 4, "{finding}");
    }

    // Part C: cross-file frames
    //
    // A036's soundness assumes the call graph is whole-program: a cross-file
    // chain's cumulative depth must be summed, and an imported struct's frame
    // must be sized from its defining file (not looked up by bare name, which
    // misses the canonical-key index and would size the frame 0). These tests
    // guard both — a regression let cross-file frames under-count and overflow
    // the shadow stack at runtime with no diagnostic.

    /// Type-checks a multi-file program (entry first, empty module path) and runs
    /// the analysis pass.
    fn analyze_multi(files: &[(Vec<&str>, &str)]) -> Result<AnalysisResult, AnalysisErrors> {
        let ctx = try_type_check_multi_file(files)
            .expect("multi-file type checking should succeed for analysis test input");
        inference_analysis::analyze(&ctx)
    }

    fn has_stack_depth_exceeded_multi(files: &[(Vec<&str>, &str)]) -> bool {
        match analyze_multi(files) {
            Ok(_) => false,
            Err(errors) => errors
                .errors()
                .iter()
                .any(|e| matches!(e, AnalysisDiagnostic::StackDepthExceeded { .. })),
        }
    }

    fn stack_depth_diag_multi(files: &[(Vec<&str>, &str)]) -> AnalysisDiagnostic {
        analyze_multi(files)
            .expect_err("expected analysis errors but got Ok")
            .errors()
            .iter()
            .find(|e| matches!(e, AnalysisDiagnostic::StackDepthExceeded { .. }))
            .expect("expected a StackDepthExceeded diagnostic")
            .clone()
    }

    /// A cross-file chain `main -> lib::b::big` where each frame (~40 KB for an
    /// `[i64; 5000]` array) is under budget alone but their sum (~80 KB) exceeds
    /// it. The qualified call edge must be recorded for the cumulative depth to be
    /// summed, and the diagnostic must name the chain across files.
    #[test]
    fn a036_cross_file_over_budget_chain_rejected_and_names_chain() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::b;
                    pub fn main() -> i32 {
                        forall {
                            let arr: [i64; 5000] = @;
                            let x: i64 = arr[0];
                        }
                        return lib::b::big();
                    }
                "#,
            ),
            (
                vec!["lib", "b"],
                r#"
                    pub fn big() -> i32 {
                        forall {
                            let arr: [i64; 5000] = @;
                            let x: i64 = arr[0];
                        }
                        return 0;
                    }
                "#,
            ),
        ];
        let diag = stack_depth_diag_multi(files);
        let msg = diag.to_string();
        assert!(
            msg.contains("main -> lib.b.big"),
            "diagnostic should name the cross-file chain `main -> lib.b.big`, got: {msg}"
        );
        assert_eq!(diag.rule_id(), "A036");
    }

    /// The same cross-file call shape with tiny arrays stays far under budget, so
    /// A036 must not fire — the qualified edge is recorded but the cumulative
    /// depth is small.
    #[test]
    fn a036_cross_file_under_budget_chain_accepted() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::b;
                    pub fn main() -> i32 {
                        forall {
                            let arr: [i32; 16] = @;
                            let x: i32 = arr[0];
                        }
                        return lib::b::small();
                    }
                "#,
            ),
            (
                vec!["lib", "b"],
                r#"
                    pub fn small() -> i32 {
                        forall {
                            let arr: [i32; 16] = @;
                            let x: i32 = arr[0];
                        }
                        return 0;
                    }
                "#,
            ),
        ];
        assert!(
            !has_stack_depth_exceeded_multi(files),
            "a small cross-file call chain must not trip A036"
        );
    }

    /// An imported struct used by value as a local must be sized from its defining
    /// file. A single `lib::big::Big` local (`[i64; 9000]` field ~ 72 KB) exceeds
    /// the budget on its own; before the fix the bare-name lookup missed the
    /// canonical-key index, sized the frame 0, and A036 stayed silent.
    #[test]
    fn a036_imported_struct_frame_sized_from_defining_file_rejected() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::big;
                    pub fn main() -> i32 {
                        forall {
                            let b: lib::big::Big = @;
                            let x: i32 = b.tag;
                        }
                        return 0;
                    }
                "#,
            ),
            (
                vec!["lib", "big"],
                r#"
                    pub struct Big { data: [i64; 9000]; tag: i32; }
                "#,
            ),
        ];
        assert!(
            has_stack_depth_exceeded_multi(files),
            "an imported over-budget struct frame must be sized (not 0) and trip A036"
        );
    }

    // Part D: qualified-typed by-value parameter frames
    //
    // A by-value parameter whose type is written as a `::`-qualified path
    // (`fn consume(big: lib::big::Big)`) reaches the frame estimator as an
    // unresolved `Qualified` carrier — the estimator derives a parameter type from
    // the raw AST, bypassing the canonicalization the type checker applies to a
    // stored signature. The carrier must be resolved to its struct and sized; a
    // regression sized it 0, so an oversized cross-file struct passed by value
    // slipped past the budget and overflowed the shadow stack at runtime.
    //
    // The chain uses two consumers (`consume -> consume2`), each taking the struct
    // by value, so the two qualified-parameter frames sum over the budget while the
    // *constructor* (`mk`) and each individual frame stay under it — isolating the
    // parameter-sizing fix from the (already-sound) constructor/local paths.

    /// `Big { data: [i32; 10000]; tag: i32; }` is ~40 KB. Two chained consumers
    /// each take it by value via a qualified parameter type, so the chain
    /// `make_one -> consume -> consume2` sums two ~40 KB parameter frames over the
    /// 64 KB budget. Without sizing the qualified parameter, those frames count 0
    /// and A036 stays silent.
    #[test]
    fn a036_qualified_param_by_value_over_budget_chain_rejected() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::big;
                    pub fn consume2(big: lib::big::Big) -> i32 { return big.tag; }
                    pub fn consume(big: lib::big::Big) -> i32 {
                        return consume2(big) + big.tag;
                    }
                    pub fn make_one() -> i32 {
                        let b: lib::big::Big = lib::big::mk();
                        return consume(b);
                    }
                    pub fn main() -> i32 { return make_one(); }
                "#,
            ),
            (
                vec!["lib", "big"],
                r#"
                    pub struct Big { data: [i32; 10000]; tag: i32; }
                    pub fn mk() -> Big {
                        forall {
                            let d: Big = @;
                            return d;
                        }
                    }
                "#,
            ),
        ];
        let diag = stack_depth_diag_multi(files);
        let msg = diag.to_string();
        assert!(
            msg.contains("consume") && msg.contains("consume2"),
            "qualified-parameter chain should name the consumer chain, got: {msg}"
        );
        assert_eq!(diag.rule_id(), "A036");
    }

    /// A method whose receiver-equivalent is reached by value through a qualified
    /// parameter type must be sized identically to the free-function form: the
    /// `mut self` slot path already resolves through the defining file, so this
    /// guards that a qualified *parameter* on a method (in addition to its `self`)
    /// is counted. The method `take` holds an over-budget qualified parameter and
    /// must trip A036 on its own.
    #[test]
    fn a036_qualified_param_on_method_over_budget_rejected() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::big;
                    pub struct Holder {
                        v: i32;
                        pub fn take(self, big: lib::big::Big) -> i32 { return big.tag + self.v; }
                    }
                    pub fn main() -> i32 { return 0; }
                "#,
            ),
            (
                vec!["lib", "big"],
                r#"
                    pub struct Big { data: [i32; 20000]; tag: i32; }
                "#,
            ),
        ];
        let diag = stack_depth_diag_multi(files);
        let msg = diag.to_string();
        assert!(
            msg.contains("Holder.take"),
            "an over-budget qualified parameter on a method must trip A036 naming `Holder.take`, got: {msg}"
        );
        assert_eq!(diag.rule_id(), "A036");
    }

    /// Parity: the item-imported / bare form of the same by-value parameter behaves
    /// identically to the qualified form. `consume(big: Big)` (with `Big`
    /// item-imported) takes the struct by value; two chained consumers exceed
    /// budget exactly as the qualified-path version does, proving the fix did not
    /// special-case the qualified spelling but resolves it to the same struct.
    #[test]
    fn a036_item_imported_param_by_value_over_budget_chain_rejected() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::big::{Big, mk};
                    pub fn consume2(big: Big) -> i32 { return big.tag; }
                    pub fn consume(big: Big) -> i32 { return consume2(big) + big.tag; }
                    pub fn make_one() -> i32 {
                        let b: Big = mk();
                        return consume(b);
                    }
                    pub fn main() -> i32 { return make_one(); }
                "#,
            ),
            (
                vec!["lib", "big"],
                r#"
                    pub struct Big { data: [i32; 10000]; tag: i32; }
                    pub fn mk() -> Big {
                        forall {
                            let d: Big = @;
                            return d;
                        }
                    }
                "#,
            ),
        ];
        assert!(
            has_stack_depth_exceeded_multi(files),
            "the item-imported by-value parameter form must trip A036 identically to the qualified form"
        );
    }

    /// An under-budget qualified-typed by-value parameter must compile: a single
    /// `consume(small: lib::small::Small)` whose `Small` is well under the budget,
    /// with no chain, must not trip A036. Guards that sizing the qualified
    /// parameter does not over-reject a legitimately small one.
    #[test]
    fn a036_qualified_param_under_budget_accepted() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::small;
                    pub fn consume(s: lib::small::Small) -> i32 { return s.tag; }
                    pub fn main() -> i32 {
                        let s: lib::small::Small = lib::small::mk();
                        return consume(s);
                    }
                "#,
            ),
            (
                vec!["lib", "small"],
                r#"
                    pub struct Small { data: [i32; 16]; tag: i32; }
                    pub fn mk() -> Small {
                        forall {
                            let d: Small = @;
                            return d;
                        }
                    }
                "#,
            ),
        ];
        assert!(
            !has_stack_depth_exceeded_multi(files),
            "a small qualified-typed by-value parameter must not trip A036"
        );
    }

    /// Cross-file frame-size parity for qualified-typed by-value parameters.
    ///
    /// A036's soundness rests on its estimate never *under*-counting codegen's
    /// real frame. The single-file parity corpus in Part B cannot exercise a
    /// qualified parameter type, which only arises across files. This asserts the
    /// analysis estimate remains an upper bound of that real frame on a
    /// cross-file program.
    ///
    /// `consume` assigns its parameter, which is what keeps the parity check
    /// non-vacuous: a compound parameter the callee never writes is passed by
    /// reference and gets no frame copy at all, so a read-only `consume` would
    /// have a real frame of zero and compare an estimate against nothing.
    #[test]
    fn a036_estimate_is_sound_upper_bound_for_qualified_param_frame() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::big;
                    pub fn consume(mut p: lib::big::Big) -> i32 { p.tag = p.tag + 1; return p.tag; }
                    pub fn main() -> i32 { return 0; }
                "#,
            ),
            (
                vec!["lib", "big"],
                r#"
                    pub struct Big { data: [i32; 4000]; tag: i32; }
                "#,
            ),
        ];
        let ctx = try_type_check_multi_file(files)
            .expect("multi-file type checking should succeed for parity test input");
        let estimate = inference_analysis::estimate_frame_sizes(&ctx);

        let output = codegen_output_multi_file_no_analysis(files);
        let real = output.frame_sizes();

        // `real` is keyed by the structured `FnKey`; the entry-file free function
        // `consume` has an empty module path, so it renders to the bare `consume`.
        // Find it by its rendered name to avoid naming `FnKey` in the test crate.
        let consume_real = real
            .iter()
            .find(|(key, _)| key.to_string() == "consume")
            .map(|(_, &bytes)| bytes)
            .expect("codegen must emit a frame size for `consume`");
        assert!(
            consume_real > 0,
            "the qualified-typed by-value parameter must give `consume` a real frame copy"
        );
        for (key, &real_bytes) in real {
            let est = estimate.get(key).copied().unwrap_or(0);
            assert!(
                est >= real_bytes,
                "A036 estimate {est} < codegen real frame {real_bytes} for fn `{key}`"
            );
        }
    }

    // Part E (#63): cross-file struct-associated-function chains
    //
    // The structured `FnKey` that fixed the A035 sibling-file collision also keys
    // A036's frame map. A cross-file chain through struct associated functions
    // (rather than free functions) must have its cumulative depth summed: each
    // assoc-fn node is keyed `Method`, distinct from any same-named sibling-file
    // free fn, so the chain's edges resolve to the right nodes and the budget is
    // checked across files.

    /// A cross-file chain through struct associated functions
    /// `main -> A::make -> lib::b::B::make`, each holding a ~40 KB frame, summing
    /// past the budget. Must be rejected and name the chain across files.
    #[test]
    fn a036_cross_file_assoc_fn_over_budget_chain_rejected() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::a;
                    pub fn main() -> i32 { return lib::a::A::make(); }
                "#,
            ),
            (
                vec!["lib", "a"],
                r#"
                    use lib::b;
                    pub struct A {
                        v: i32;
                        pub fn make() -> i32 {
                            forall {
                                let arr: [i64; 5000] = @;
                                let x: i64 = arr[0];
                            }
                            return lib::b::B::make();
                        }
                    }
                "#,
            ),
            (
                vec!["lib", "b"],
                r#"
                    pub struct B {
                        v: i32;
                        pub fn make() -> i32 {
                            forall {
                                let arr: [i64; 5000] = @;
                                let x: i64 = arr[0];
                            }
                            return 0;
                        }
                    }
                "#,
            ),
        ];
        let diag = stack_depth_diag_multi(files);
        let msg = diag.to_string();
        assert!(
            msg.contains("lib.a.A.make") && msg.contains("lib.b.B.make"),
            "diagnostic should name the cross-file assoc-fn chain, got: {msg}"
        );
        assert_eq!(diag.rule_id(), "A036");
    }

    /// The same cross-file assoc-fn call shape with small frames stays under
    /// budget, so A036 must not fire — the chain is recorded but bounded.
    #[test]
    fn a036_cross_file_assoc_fn_under_budget_chain_accepted() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::a;
                    pub fn main() -> i32 { return lib::a::A::make(); }
                "#,
            ),
            (
                vec!["lib", "a"],
                r#"
                    use lib::b;
                    pub struct A {
                        v: i32;
                        pub fn make() -> i32 {
                            forall {
                                let arr: [i32; 16] = @;
                                let x: i32 = arr[0];
                            }
                            return lib::b::B::make();
                        }
                    }
                "#,
            ),
            (
                vec!["lib", "b"],
                r#"
                    pub struct B {
                        v: i32;
                        pub fn make() -> i32 {
                            forall {
                                let arr: [i32; 16] = @;
                                let x: i32 = arr[0];
                            }
                            return 0;
                        }
                    }
                "#,
            ),
        ];
        assert!(
            !has_stack_depth_exceeded_multi(files),
            "a small cross-file assoc-fn chain must not trip A036"
        );
    }

    // Part F (#63): injective spec key keeps a heavy spec node visible
    //
    // A036 keys its frame map by `FnKey` through the shared call graph. Before the
    // spec key became injective, a heavy spec function in `lib/checks::S` and a
    // tiny same-folded sibling in `lib_checks::S` shared one key; the last-wins
    // index could keep the tiny node, under-counting the heavy chain so it slipped
    // under budget. The injective key keeps both nodes, so the heavy over-budget
    // chain is still detected.

    /// A heavy spec chain `S::heavy -> S::tail` (~80 KB summed) in `lib/checks`,
    /// shadowed by a tiny same-folded sibling `lib_checks::S`. The over-budget
    /// chain must still be rejected.
    #[test]
    fn a036_spec_over_budget_chain_with_folding_collision_sibling_rejected() {
        let files: &[(Vec<&str>, &str)] = &[
            (
                vec![],
                r#"
                    use lib::checks;
                    use lib_checks;
                    pub fn main() -> i32 { return 0; }
                "#,
            ),
            (
                vec!["lib", "checks"],
                r#"
                    spec S {
                        fn heavy() -> i32 {
                            forall {
                                let arr: [i64; 5000] = @;
                                let x: i64 = arr[0];
                            }
                            return tail();
                        }
                        fn tail() -> i32 {
                            forall {
                                let arr: [i64; 5000] = @;
                                let x: i64 = arr[0];
                            }
                            return 0;
                        }
                    }
                "#,
            ),
            (
                vec!["lib_checks"],
                r#"
                    spec S {
                        fn heavy() -> i32 { return 0; }
                        fn tail() -> i32 { return 0; }
                    }
                "#,
            ),
        ];
        let diag = stack_depth_diag_multi(files);
        let msg = diag.to_string();
        assert!(
            msg.contains("lib_checks_S.heavy") && msg.contains("lib_checks_S.tail"),
            "the heavy spec chain must be detected despite the same-folded sibling, got: {msg}"
        );
        assert_eq!(diag.rule_id(), "A036");
    }

    /// The analysis's frame estimate for the free function `f` in `source`.
    fn estimated_frame_of_f(source: &str) -> u32 {
        let ctx = type_check(source);
        inference_analysis::estimate_frame_sizes(&ctx)
            .iter()
            .find(|(key, _)| key.to_string() == "f")
            .map(|(_, &bytes)| bytes)
            .expect("the estimate has a frame for `f`")
    }

    /// The frame code generation emits for the free function `f` in `source`.
    fn real_frame_of_f(source: &str) -> u32 {
        codegen_output_no_analysis(source)
            .frame_sizes()
            .iter()
            .find(|(key, _)| key.to_string() == "f")
            .map(|(_, &bytes)| bytes)
            .expect("code generation emits a frame for `f`")
    }

    /// A 128-bit element is 16 bytes in the frame estimate and in the frame
    /// code generation emits, twice an `i64`, and a struct field of one aligns
    /// like an `i64` does, at 8 (#559). The estimate is an upper bound on the
    /// emitted frame, and a 128-bit array's frame is exactly its bytes.
    #[test]
    fn a036_a_128_bit_slot_is_sixteen_bytes_aligned_at_eight() {
        let array = |ty: &str| {
            format!("fn f() {{ forall {{ let arr: [{ty}; 1000] = @; }} }}")
        };
        for (wide, narrow) in [("u128", "u64"), ("i128", "i64")] {
            let (estimate, real) = (estimated_frame_of_f(&array(wide)), real_frame_of_f(&array(wide)));
            assert!(estimate >= real, "`{wide}`: estimate {estimate} under the emitted {real}");
            assert_eq!(real, 16_000, "1000 `{wide}` elements are 16000 emitted bytes");
            assert_eq!(
                real - real_frame_of_f(&array(narrow)),
                8000,
                "1000 `{wide}` elements take 8000 bytes more than 1000 `{narrow}`"
            );
        }
        let wide = "struct S { a: u8; b: u128; }\n\
                    pub fn f(x: u128) -> bool { let s: S = S { a: 1, b: x }; return s.b == x; }";
        let split = "struct S { a: u8; b: u64; c: u64; }\n\
                     pub fn f(x: u64) -> bool { let s: S = S { a: 1, b: x, c: 3 }; return s.b == x; }";
        assert_eq!(
            real_frame_of_f(wide),
            real_frame_of_f(split),
            "a `u128` after a `u8` lays out as two `u64`s do: aligned at 8, not 16"
        );
        assert!(estimated_frame_of_f(wide) >= real_frame_of_f(wide));
    }

    /// The programs whose `f` calls a function returning a 128-bit integer, as
    /// `(with the call, the same body without it)`: one call, many calls,
    /// calls nested in `if`, `loop` and `assert` conditions and in literals,
    /// and slots of awkward alignment ahead of the staging region. Without
    /// the call, each `g(..)` is its argument.
    fn wide_result_programs() -> Vec<(String, String)> {
        let mut programs = Vec::new();
        for ty in ["u128", "i128"] {
            let prelude = format!(
                "fn g(x: {ty}) -> {ty} {{ return ~x; }}\n\
                 struct Odd {{ a: u8; b: u16; c: u8; }}\n\
                 struct Wide {{ t: u8; w: {ty}; }}\n"
            );
            for body in [
                "fn f(x: T) -> bool { return g(x) == x; }",
                "fn f(x: T) -> bool { return (g(x) & g(~x)) == g(g(x)); }",
                "fn f(x: T, n: i32) -> i32 { let mut k: i32 = 0; loop k < n { if g(x) == x { k = k + 2; } k = k + 1; } return k; }",
                "fn f(x: T) -> i32 { assert(g(x) != x); return 1; }",
                "fn f(x: T) -> bool { let a: [T; 2] = [g(x), x]; let s: Wide = Wide { t: 1, w: g(x) }; return a[0] == s.w; }",
                "fn f(x: T) -> bool { let o: Odd = Odd { a: 1, b: 2, c: 3 }; let t: [u8; 5] = [1, 2, 3, 4, 5]; return g(x) == x; }",
                "fn f(x: T) -> bool { let t: [u8; 3] = [1, 2, 3]; if t[0] == 1 { let o: Odd = Odd { a: 1, b: 2, c: 3 }; return g(x) == x; } return false; }",
                "fn f(x: T) -> bool { let v: [T; 3] = [x, x, x]; let o: Odd = Odd { a: 1, b: 2, c: 3 }; return g(v[1]) == x; }",
            ] {
                let with = format!("{prelude}{}", body.replace('T', ty));
                let without = with
                    .replace("g(g(x))", "x")
                    .replace("g(~x)", "~x")
                    .replace("g(x)", "x")
                    .replace("g(v[1])", "v[1]");
                assert_eq!(
                    without.matches("g(").count(),
                    1,
                    "only the definition is left: {without}"
                );
                programs.push((with, without));
            }
        }
        programs
    }

    /// A call to a function returning a 128-bit integer gives its caller a
    /// 16-byte staging region, which the estimate charges: wherever the call
    /// sits and however many calls there are, the estimate is at least the
    /// emitted frame, the emitted frame is at least 16 bytes larger than the
    /// same body's without the call, and the estimate grew with it. A
    /// function whose only frame demand is the call has a frame on both sides,
    /// so an estimate that ignored the call would read 0 against 16.
    #[test]
    fn a036_charges_the_128_bit_result_staging_region() {
        for (with, without) in wide_result_programs() {
            let (estimate, real) = (estimated_frame_of_f(&with), real_frame_of_f(&with));
            let (estimate_before, real_before) =
                (estimated_frame_of_f(&without), real_frame_of_f(&without));
            assert!(estimate >= real, "estimate {estimate} under the emitted {real}:\n{with}");
            assert!(
                real >= real_before + 16,
                "the region is 16 bytes: {real_before} without the call, {real} with it:\n{with}"
            );
            assert!(
                estimate >= estimate_before + 16,
                "the estimate charges the region: {estimate_before} without the call, \
                 {estimate} with it:\n{with}"
            );
            if real_before == 0 {
                assert_eq!(real, 16, "the region alone is the frame:\n{with}");
                assert_eq!(estimate_before, 0, "no frame without the call:\n{without}");
                assert!(estimate >= 16, "the region alone is charged:\n{with}");
            }
        }
        let only = "fn g(x: u128) -> u128 { return x; }\nfn f(x: u128) -> bool { return g(x) == x; }";
        assert_eq!(real_frame_of_f(only), 16);
        assert_eq!(estimated_frame_of_f(only), 32, "16 bytes and 7 of padding, rounded to 16");
    }

    /// A 128-bit `*` gives its function the same 16-byte staging region a
    /// 128-bit-returning call does, and a `/` or `%` a 32-byte one, which holds
    /// the quotient and the remainder the division routine stores together.
    /// The region is one per function, sized to its largest user, not one per
    /// operator: a body with both kinds has 32 bytes, as does a body with many
    /// divisions. The estimate charges each region with its padding, so it is
    /// an upper bound wherever the region sits, and grows with the region.
    #[test]
    fn a036_charges_the_128_bit_operator_staging_region() {
        for ty in ["u128", "i128"] {
            let prelude = format!(
                "fn g(x: {ty}) -> {ty} {{ return ~x; }}\n\
                 struct Odd {{ a: u8; b: u16; c: u8; }}\n"
            );
            for (body, region) in [
                ("fn f(a: T, b: T) -> bool { return a * b == a; }", 16),
                ("fn f(a: T, b: T) -> bool { return a / b == a; }", 32),
                ("fn f(a: T, b: T) -> bool { return a % b == a; }", 32),
                ("fn f(a: T, b: T) -> bool { return (a * b) * (a * b) == a; }", 16),
                ("fn f(a: T, b: T) -> bool { return (a / b) % (b / a) == a; }", 32),
                ("fn f(a: T, b: T) -> bool { return a * b == a % b; }", 32),
                ("fn f(a: T, b: T) -> bool { return g(a) == a * b; }", 16),
                ("fn f(a: T, b: T) -> bool { return g(a) == a / b; }", 32),
                ("fn f(a: T, n: i32) -> T { let mut r: T = a; let mut k: i32 = 0; loop k < n { r = r % a; k = k + 1; } return r; }", 32),
                ("fn f(a: T, b: T) -> bool { let o: Odd = Odd { a: 1, b: 2, c: 3 }; let t: [u8; 5] = [1, 2, 3, 4, 5]; return a * b == a; }", 16),
                ("fn f(a: T, b: T) -> bool { let o: Odd = Odd { a: 1, b: 2, c: 3 }; let t: [u8; 5] = [1, 2, 3, 4, 5]; return a / b == a; }", 32),
            ] {
                let with = format!("{prelude}{}", body.replace('T', ty));
                let without = with
                    .replace("(a * b) * (a * b)", "((a ^ b) ^ (a ^ b))")
                    .replace("(a / b) % (b / a)", "((a ^ b) ^ (b ^ a))")
                    .replace("a * b", "(a ^ b)")
                    .replace("a / b", "(a ^ b)")
                    .replace("a % b", "(a ^ b)")
                    .replace("g(a)", "a")
                    .replace("r % a", "(r ^ a)");
                assert!(
                    !without.contains(" * ") && !without.contains(" / ") && !without.contains(" % "),
                    "the control applies no 128-bit `*`, `/` or `%`: {without}"
                );
                let (estimate, real) = (estimated_frame_of_f(&with), real_frame_of_f(&with));
                let (estimate_before, real_before) =
                    (estimated_frame_of_f(&without), real_frame_of_f(&without));
                assert!(estimate >= real, "estimate {estimate} under the emitted {real}:\n{with}");
                assert!(
                    real >= real_before + region,
                    "the region is {region} bytes: {real_before} without it, {real} with it:\n{with}"
                );
                assert!(
                    estimate >= estimate_before + region,
                    "the estimate charges the region: {estimate_before} without it, {estimate} \
                     with it:\n{with}"
                );
                if real_before == 0 {
                    assert_eq!(real, region, "the region alone is the frame:\n{with}");
                }
            }
        }
        for (source, real, estimate) in [
            ("fn f(a: u128, b: u128) -> bool { return a * b == a; }", 16, 32),
            ("fn f(a: u128, b: u128) -> bool { return a / b == a; }", 32, 48),
            ("fn f(a: i128, b: i128) -> bool { return a % b == a * b; }", 32, 48),
        ] {
            assert_eq!(real_frame_of_f(source), real, "{source}");
            assert_eq!(
                estimated_frame_of_f(source),
                estimate,
                "the region and 7 bytes of padding, rounded to 16: {source}"
            );
        }
    }

    /// A function that returns a 128-bit integer stores it through its
    /// caller's pointer and has no frame of its own for it, and a function
    /// that only holds 128-bit locals has none either: both sides say 0.
    #[test]
    fn a036_charges_nothing_for_a_128_bit_result_or_local_alone() {
        for source in [
            "fn f(x: u128) -> u128 { return ~x; }",
            "fn f(x: i128) -> bool { let y: i128 = ~x; return y == x; }",
            "fn g(x: u128) -> u128 { return x; }\nfn f(x: u128) -> u128 { return x; }",
        ] {
            assert_eq!(real_frame_of_f(source), 0, "{source}");
            assert_eq!(estimated_frame_of_f(source), 0, "{source}");
        }
    }

    /// The staging region counts against the budget along a chain: each
    /// function holding an array just under half the stack and calling a
    /// 128-bit-returning function on the way is over the budget, the same
    /// chain without the calls is not.
    #[test]
    fn a036_the_staging_region_counts_against_the_budget() {
        let chain = |call: &str| {
            format!(
                "fn g(x: u128) -> u128 {{ return x; }}\n\
                 fn a(x: u128) -> bool {{ forall {{ let p: [u8; 32744] = @; }} return {call} == x; }}\n\
                 fn b(x: u128) -> bool {{ forall {{ let q: [u8; 32744] = @; }} if a(x) {{ return {call} == x; }} return false; }}"
            )
        };
        assert!(!has_stack_depth_exceeded(&chain("x")), "two frames of 32744 bytes fit");
        assert!(has_stack_depth_exceeded(&chain("g(x)")), "two staging regions more do not");
    }

    /// A chain whose frames hold 128-bit arrays is measured at 16 bytes an
    /// element: 2 * 2100 `u128` (67,200 bytes) is over the default 64 KB
    /// budget where the same count of `u64` (33,600 bytes) is not.
    #[test]
    fn a036_a_128_bit_array_counts_its_full_width_against_the_budget() {
        let chain = |ty: &str| {
            format!(
                "fn a() -> i32 {{ forall {{ let x: [{ty}; 2100] = @; }} return b(); }}\n\
                 fn b() -> i32 {{ forall {{ let y: [{ty}; 2100] = @; }} return 0; }}"
            )
        };
        assert!(has_stack_depth_exceeded(&chain("u128")), "u128");
        assert!(has_stack_depth_exceeded(&chain("i128")), "i128");
        assert!(!has_stack_depth_exceeded(&chain("u64")), "u64");
    }
}

/// The cross-crate guard the two hand-synced constants behind A036 used to ask
/// for in prose and could not express.
///
/// A036's budget and the shadow stack codegen emits are two values in two crates
/// that neither depends on the other, so nothing brings them together at the
/// point of use: the rule compares call-chain depth against its own number and
/// codegen sizes the stack from its own. Changing one alone leaves the rule
/// policing a stack the artifact does not have — rejecting programs a larger
/// stack accommodates, or, in the dangerous direction, accepting programs that
/// overflow a smaller one. This test crate depends on both, which makes it the
/// only place the equality can be stated.
#[cfg(test)]
mod budget_matches_emitted_stack {
    #[test]
    fn default_stack_budget_equals_default_emitted_stack_size() {
        assert_eq!(
            inference_analysis::AnalysisOptions::default().layout,
            inference_wasm_codegen::MemoryLayout::default(),
            "A036's default layout must be the one a default build emits"
        );
    }
}
