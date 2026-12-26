//! No program the front end accepts may abort code generation.
//!
//! Where a construct the parser and type checker admitted had no lowering, the
//! only tool at the code generation arm was `todo!()` — a process abort on a
//! program the user had just been told was valid. `return;` in a function that
//! returns nothing was one of them. The repair gives every such construct either
//! a real lowering or a diagnostic, and this sweep is what keeps the next one
//! from shipping: it runs the whole pipeline over every fixture in the
//! repository inside `catch_unwind` and reports an abort as a named failure.
//!
//! ## Why a per-fixture table rather than a count
//!
//! The same reason [`crate::stock_validity`] carries one. A pass count stays
//! green when one fixture starts compiling and another stops, and it stays green
//! when a fixture reaches no code generation at all. So the shape fixtures below
//! declare the stage each stops at, and
//! [`gate::the_corpus_reaches_code_generation`] refuses a corpus fixture that
//! quietly regressed to an earlier stage — a sweep asserting only "did not
//! panic" over a program the type checker now rejects is looking at nothing.
//!
//! ## Why both compilation modes
//!
//! Compile mode never runs choice lowering or the obligation translation, and
//! those hold their own accounting of what a declared parameter costs. An
//! unnamed parameter spends a frame slot the choice suffix has to begin after,
//! and the compiler asserts the two agree; a compile-only sweep would ship a
//! disagreement green, because the assertion sits on a path compile mode does
//! not walk. Every fixture is therefore run twice.
//!
//! ## Why the fixtures are enumerated from disk
//!
//! Two of the three sources are directory walks rather than lists, so a fixture
//! added anywhere in the repository joins this sweep without anyone remembering
//! to add it. The third source is a hand-written table, because its fixtures
//! exist to name specific constructs and a table is what says which construct is
//! missing; [`gate::every_panic_free_fixture_is_listed`] closes it in both
//! directions so a file cannot escape the table by being added beside it.
//!
//! The three sources, 273 fixtures and 546 compilations between them:
//!
//! - `tests/test_data/inf/` — the language corpus, every `.inf` in the
//!   directory: 58.
//! - `tests/test_data/codegen/wasm/` — the canonical paired golden fixtures,
//!   selected by the rule that a fixture's file stem equals its parent directory
//!   name: 156. That rule admits both paired layouts, the one with a module
//!   directory above the fixture directory and the flat one without, and the 22
//!   files it excludes are exactly the multi-file project trees under `src/`,
//!   whose `use` clauses need a project driver this in-process pipeline does not
//!   have.
//! - `tests/test_data/panic_free/` — one minimal program per construct whose
//!   verdict this sweep is written to pin, 59 of them; nine are stopped by
//!   the type checker and one by code generation, which refuses a function
//!   named with the prefix reserved for the routines it synthesizes. Each is
//!   a single offence, so that the stage it stops at is attributable to the
//!   construct it is named for.
//!
//! ## The single-offence constraint
//!
//! An analysis row declares a *set* of rule ids and both directions are checked:
//! every reported id must be declared, and every declared id must have been
//! reported. That makes a fixture tripping a second, unrelated rule a failure
//! rather than a silent pass, which is why the two constant fixtures declare
//! their `const` inside a function body — a module-scope constant is separately
//! rejected for being top level, and the row would be reporting two rules while
//! naming one.

#[cfg(test)]
mod gate {
    use crate::utils::{get_test_data_path, panic_message, try_build_ast};
    use inference_type_checker::TypeCheckerBuilder;
    use inference_wasm_codegen::{BoundsChecks, CodegenOptions, CompilationMode, Target};
    use std::path::{Path, PathBuf};

    /// How far one compilation got.
    ///
    /// [`Outcome::Panicked`] is the verdict no row may declare and no fixture
    /// may reach. It is what a `todo!()`, an `unreachable!`, a failed `expect`
    /// or a tripped `assert!` anywhere in the pipeline looks like from outside,
    /// and collapsing all four into one observable is the point: the sweep does
    /// not care which of them it was, only that the process would have died on
    /// a program a user was told is valid.
    enum Outcome {
        ParseFailed,
        TypeCheckFailed,
        /// The rule ids of every reported analysis error.
        AnalysisFailed(Vec<&'static str>),
        /// The rendered code generation diagnostic.
        CodegenFailed(String),
        /// A module was produced. The bytes are not kept: this sweep is about
        /// reaching the end of the pipeline, and the goldens gate what comes out
        /// of it.
        Module,
        /// Some phase aborted, carrying the panic payload.
        Panicked(String),
    }

    /// The verdict a shape fixture must reach in compile mode.
    ///
    /// There is one code-generation verdict, and it is narrow on purpose. Every
    /// other construct in [`SHAPES`] that cannot be lowered is owned by an
    /// analysis rule, and analysis runs first, so no such fixture can reach a
    /// code generation refusal — the backstop behind each rule is pinned by the
    /// negative codegen tests, which skip analysis in order to get to it. A
    /// function named with the `__inf_` prefix is the exception: the program
    /// is well-typed and passes analysis, and code generation is the stage
    /// that refuses it, because the prefix is reserved for the routines it
    /// synthesizes and only it knows what they are called.
    #[derive(Debug, Clone, Copy)]
    enum Declared {
        /// The construct has a lowering: the pipeline runs to a module.
        Module,
        /// The type checker refuses it.
        TypeCheck,
        /// Analysis refuses it, reporting exactly these rule ids and no others.
        Analysis(&'static [&'static str]),
        /// Code generation refuses the construct at this `line:column` with a
        /// message opening with `refusal`.
        CodegenRefused {
            refusal: &'static str,
            at: &'static str,
        },
    }

    /// One hand-listed shape fixture: the `.inf` stem under
    /// `tests/test_data/panic_free/`, the verdict it must reach, and the
    /// sentence that says why that verdict is the right one for the construct
    /// it is named for.
    struct Shape {
        stem: &'static str,
        declared: Declared,
        why: &'static str,
    }

    use Declared::{Analysis, CodegenRefused, Module, TypeCheck};

    /// Every `.inf` under `tests/test_data/panic_free/`.
    ///
    /// Most of these name a construct the compiler once had no lowering for and
    /// has since gained either a lowering or a rule that refuses it. Twenty-eight
    /// run to a module, eighteen are refused by analysis, one is refused by
    /// code generation for a name reserved to the routines it synthesizes, and
    /// nine are stopped by the type checker: one before its rule is reached, the
    /// two repeated array literal shapes the type checker owns, a module constant
    /// whose initializer is not a constant expression, the four `as`
    /// conversions the type checker refuses, and a 128-bit division by a
    /// literal zero. Each analysis row names the
    /// rule that owns the construct. A construct in that group is refused by analysis
    /// rather than by code generation because analysis runs first — the code
    /// generation backstop behind each of them is pinned separately, by the
    /// negative codegen tests that skip analysis to reach it.
    ///
    /// Three rows are here for the opposite reason. `arith_modes`,
    /// `repeated_array_literal` and `module_constants` name constructs that
    /// lower everywhere they can be written, and their value is the breadth: a lowering missing from one
    /// position out of several is a `todo!()` on a program the front end
    /// accepted, which is exactly what this sweep is for.
    const SHAPES: &[Shape] = &[
        Shape {
            stem: "bare_type_parameter",
            declared: Analysis(&["A050"]),
            why: "a parameter declared by its type alone binds no name, so the body cannot read \
                  it and a call site cannot label it",
        },
        Shape {
            stem: "generic_function",
            declared: Analysis(&["A051"]),
            why: "a type parameter reaches code generation standing for no type, and nothing \
                  carries the type checker's per-call substitution that far",
        },
        Shape {
            stem: "generic_type_application",
            declared: Analysis(&["A051"]),
            why: "no type declaration accepts type arguments, so an applied one names nothing to \
                  lay out",
        },
        Shape {
            stem: "generic_type_as_value",
            declared: Analysis(&["A051"]),
            why: "a type application written as a statement names a type where a value \
                  belongs, and produces none",
        },
        Shape {
            stem: "generic_type_in_expression",
            declared: TypeCheck,
            why: "a generic name in expression position, here as the initializer of an `i32` \
                  binding, which the type checker refuses for the mismatch before analysis \
                  runs; the value position itself belongs to A051, and `generic_type_as_value` \
                  is where that is pinned",
        },
        Shape {
            stem: "ignored_parameter",
            declared: Module,
            why: "`_: T` is a supported spelling: the parameter occupies its ABI slot and binds \
                  no name",
        },
        Shape {
            stem: "ignored_parameter_in_reachability_spec",
            declared: Module,
            why: "the unnamed parameter spends slot 0 and the reachability body's choice suffix \
                  begins after it, which is the alignment the frame plan asserts",
        },
        Shape {
            stem: "const_initializer_not_constant",
            declared: TypeCheck,
            why: "a module constant is computed by the compiler, which has no value for a \
                  call before the program runs, so the type checker refuses the initializer \
                  where the value is decided",
        },
        Shape {
            stem: "const_in_spec",
            declared: Analysis(&["A032"]),
            why: "a `const` inside a `spec` registers in the spec's scope, where no evaluation \
                  or placement reaches it, so A032 refuses it at the declaration",
        },
        Shape {
            stem: "static_data_exceeds_memory",
            declared: Analysis(&["A058"]),
            why: "constant data that fills the page leaves the stack no frame, which A058 \
                  reports against the memory the module declares, before code generation \
                  places a segment past the end of it",
        },
        Shape {
            stem: "repeat_count_not_literal",
            declared: TypeCheck,
            why: "a repeat count is held to the rule for an array type's size, so an \
                  arithmetic count is refused where the length is decided, before anything \
                  needs it",
        },
        Shape {
            stem: "repeated_uzumaki",
            declared: TypeCheck,
            why: "the value of `[value; N]` is evaluated once, so `[@; N]` would draw one value \
                  for every element; the type checker refuses it in favour of the whole-array \
                  `@`",
        },
        Shape {
            stem: "invalid_cast",
            declared: TypeCheck,
            why: "`as` converts only between the integer types, and a `bool` has no numeric \
                  value, so the type checker refuses the conversion before anything needs a \
                  lowering for it",
        },
        Shape {
            stem: "redundant_cast",
            declared: TypeCheck,
            why: "a conversion to the type its operand already has converts nothing, and the \
                  type checker refuses it rather than leave a reader to ask why it is there",
        },
        Shape {
            stem: "cast_of_literal",
            declared: TypeCheck,
            why: "a literal takes its type from where it is written and `as` is not such a \
                  place, so the type checker refuses the conversion instead of typing the \
                  literal at `i32` first",
        },
        Shape {
            stem: "cast_of_uzumaki",
            declared: TypeCheck,
            why: "`@` takes its type from where it is written and `as` is not such a place, \
                  so the type checker refuses a conversion whose operand is left with no type, \
                  instead of leaving a draw with no type",
        },
        Shape {
            stem: "conversions",
            declared: Module,
            why: "every class of conversion between the executable integer types has a \
                  lowering — a width change, a guard, a re-narrowing — and a conversion in a \
                  specification body is stripped from a compile build and translated to the \
                  wrapping conversion in a proof build",
        },
        Shape {
            stem: "conversion_always_traps",
            declared: Analysis(&["A059"]),
            why: "a checked conversion of a constant its target cannot hold traps on every run \
                  that reaches it, so A059 refuses it rather than let code generation emit a \
                  guard that can only fire",
        },
        Shape {
            stem: "conversions_in_spec_bodies",
            declared: Module,
            why: "a conversion in a specification body is stripped from a compile build, and a \
                  proof build translates every one written here — over drawn sub-word values, \
                  chained through both machine classes, as a call argument and an index, and \
                  lossless or `wrapping(...)` in a reachability body — with no diagnostic",
        },
        Shape {
            stem: "conversion_annotations_in_spec_bodies",
            declared: Module,
            why: "the conversions a proof build refuses in a specification body — an annotation \
                  over one in a `forall` body, a lossy one unmarked or `checked(...)` in a \
                  reachability body — are stripped from a compile build, and the proof build \
                  reports each instead of aborting",
        },
        Shape {
            stem: "string_array_element",
            declared: Analysis(&["A048"]),
            why: "a string has no layout in linear memory, so an array of them has no element \
                  size",
        },
        Shape {
            stem: "string_function_const",
            declared: Analysis(&["A048"]),
            why: "the constant scope where a string type is not also rejected for being top \
                  level",
        },
        Shape {
            stem: "string_literal",
            declared: Analysis(&["A048"]),
            why: "a string literal has no value representation, and the binding it initializes \
                  carries the same type",
        },
        Shape {
            stem: "string_parameter",
            declared: Analysis(&["A048"]),
            why: "there is no WebAssembly type to pass a string in",
        },
        Shape {
            stem: "string_struct_field",
            declared: Analysis(&["A048"]),
            why: "a record has to place every field, and a string field has nothing to place",
        },
        Shape {
            stem: "uninitialized_binding",
            declared: Analysis(&["A025"]),
            why: "a declaration with no initializer reaches code generation with no value to \
                  store",
        },
        Shape {
            stem: "unit_array_element",
            declared: Analysis(&["A049"]),
            why: "a unit value occupies no bytes, so an array of them has no element size",
        },
        Shape {
            stem: "unit_binding",
            declared: Analysis(&["A049"]),
            why: "a unit-typed binding has nothing to store",
        },
        Shape {
            stem: "unit_expression_statement",
            declared: Module,
            why: "a bare `();` is one of the two positions the parser really produces a unit \
                  literal in, and it emits neither a value nor a drop",
        },
        Shape {
            stem: "unit_function_const",
            declared: Analysis(&["A049"]),
            why: "the constant scope where a unit type is not also rejected for being top level",
        },
        Shape {
            stem: "unit_parameter",
            declared: Analysis(&["A049"]),
            why: "a parameter declared unit is given no argument slot",
        },
        Shape {
            stem: "unit_return_type_spelled_parens",
            declared: Module,
            why: "`-> ()` declares the empty result list an omitted return type declares",
        },
        Shape {
            stem: "unit_struct_field",
            declared: Analysis(&["A049"]),
            why: "a unit field occupies no bytes in the record",
        },
        Shape {
            stem: "void_return",
            declared: Module,
            why: "the other position the parser produces a unit literal in: the value occupies \
                  no operand stack slot, so `return;` lowers to the epilogue alone",
        },
        Shape {
            stem: "arith_modes",
            declared: Module,
            why: "`checked(...)` and `wrapping(...)` are expression forms with a lowering in \
                  every position one is written — a return expression, a method body, a \
                  comparison of sums, an annotation nested in another, and a `const` \
                  initializer — so the pipeline runs to a module through each of them",
        },
        Shape {
            stem: "module_constants",
            declared: Module,
            why: "a module constant is an immediate or an address into the data segment, read \
                  through a different path in each position — loop bound, literal and guarded \
                  index, field, copy, argument, sret return, list element, enum comparison and \
                  a specification body — so the pipeline runs to a module through each of them",
        },
        Shape {
            stem: "repeated_array_literal",
            declared: Module,
            why: "`[value; N]` stores its value once and copies it, through a different store \
                  path in each position — `let`, `const`, assignment, self-referencing \
                  assignment, sret return, struct field, list element, nested repeat and a \
                  specification body — so the pipeline runs to a module through each of them",
        },
        Shape {
            stem: "wide_integer_parameter",
            declared: Module,
            why: "a `u128` parameter is passed as two `i64` parameters, low word first",
        },
        Shape {
            stem: "wide_integer_return",
            declared: Module,
            why: "an `i128` result is two words and WebAssembly 1.0 returns at most one value, \
                  so it is stored through a hidden result pointer, low word first",
        },
        Shape {
            stem: "wide_integer_result_call",
            declared: Module,
            why: "a call to a function returning a `u128` passes a staging region in the \
                  caller's frame and loads both words back, nested or compared, and loads \
                  nothing for a discarded call; the proof build, which the sweep runs too, \
                  applies the specification's bare call through a scalar adapter",
        },
        Shape {
            stem: "wide_integer_local",
            declared: Module,
            why: "an `i128` binding lives in two `i64` locals, low word first",
        },
        Shape {
            stem: "wide_integer_literal",
            declared: Module,
            why: "a literal typed `u128` by its position is pushed as its two words",
        },
        Shape {
            stem: "wide_integer_module_constant",
            declared: Module,
            why: "a `u128` module constant is computed exactly, and its read in the body \
                  pushes its two words",
        },
        Shape {
            stem: "wide_integer_struct_field",
            declared: Module,
            why: "an `i128` field is sixteen bytes at alignment eight, stored and loaded as \
                  two words",
        },
        Shape {
            stem: "wide_integer_array_element",
            declared: Module,
            why: "an array of `u128` lays its elements out sixteen bytes apart, each stored \
                  as two words",
        },
        Shape {
            stem: "wide_integer_cast_to",
            declared: Module,
            why: "a conversion to `u128` extends its operand to two words by the operand's \
                  signedness, and the comparison reads both words",
        },
        Shape {
            stem: "wide_integer_cast_from",
            declared: Module,
            why: "a conversion from `i128` to `i64` checks the value fits and keeps the low \
                  word",
        },
        Shape {
            stem: "wide_integer_uzumaki",
            declared: Module,
            why: "`@` at `u128` is written only in a specification body, which a compile build \
                  strips; the proof build supplies it as two `i64` choice parameters and the \
                  obligation quantifies both halves, and the sweep runs that build too",
        },
        Shape {
            stem: "wide_integer_operand",
            declared: Module,
            why: "a `u128` product of two converted operands calls the multiplication routine \
                  the module synthesizes, whose overflow flag the checked site traps on",
        },
        Shape {
            stem: "wide_integer_division_by_constant_zero",
            declared: Module,
            why: "a `u128` quotient and remainder by a module constant that is zero call the \
                  division routine behind a zero-divisor test, which traps when the program \
                  runs; no stage refuses it ahead of time",
        },
        Shape {
            stem: "wide_integer_division_by_zero",
            declared: TypeCheck,
            why: "a 128-bit `/` whose divisor is the literal `0` is a division by zero the type \
                  checker sees before any later stage",
        },
        Shape {
            stem: "reserved_function_name",
            declared: CodegenRefused {
                refusal: "the function `__inf_mul128_u` is named with the prefix `__inf_`, which \
                          is reserved for the routines the compiler generates",
                at: "3:8",
            },
            why: "the prefix names the routines code generation synthesizes for 128-bit `*`, `/` \
                  and `%`, so a function of the program could share a routine's name; the \
                  refusal does not wait for the module to need the routine",
        },
        Shape {
            stem: "negated_draw",
            declared: Analysis(&["A060"]),
            why: "`-@` draws what `@` does; it is typed, so the refusal is A060's and not a panic \
                  in code generation",
        },
        Shape {
            stem: "drawn_operands",
            declared: Module,
            why: "an `@` takes its type from its position through operators and parentheses, so \
                  every one of these reaches code generation typed",
        },
        Shape {
            stem: "call_of_a_literal",
            declared: CodegenRefused {
                refusal: "a call whose callee resolves to no lowerable form",
                at: "7:13",
            },
            why: "the type checker gives a call of a literal no type and no diagnostic, so a \
                  binary operator over it reaches code generation unable to size its operand; \
                  the call's refusal is the cause and is the one reported",
        },
        Shape {
            stem: "wide_integer_negation",
            declared: Module,
            why: "an `i128` negation subtracts from zero across both words, and its checked \
                  guard traps on `i128::MIN`",
        },
        Shape {
            stem: "wide_integer_spec_shift",
            declared: Module,
            why: "a `u128` shift written only in a `forall` body, which a compile build strips; \
                  the proof build refuses it with P002, and the sweep runs that build too",
        },
        Shape {
            stem: "wide_integer_assume_division",
            declared: Module,
            why: "a `u128` remainder written only in a `forall` body's `assume`, which a compile \
                  build strips; the proof build refuses it with P002, and the sweep runs that \
                  build too",
        },
        Shape {
            stem: "wide_integer_reach_body",
            declared: Module,
            why: "`u128` values written only in an `exists` body, which a compile build strips; \
                  the proof build refuses the body with one P004, and the sweep runs that \
                  build too",
        },
        Shape {
            stem: "wide_integer_shift",
            declared: Module,
            why: "a `u128` shift picks between its two cross-word candidates with `select`, \
                  taking the count modulo 128",
        },
    ];

    /// The corpus fixtures that legitimately stop before code generation, and
    /// why.
    ///
    /// This is the anti-vacuity list. Everything not on it must reach
    /// [`Outcome::CodegenFailed`] or [`Outcome::Module`] in compile mode,
    /// because a fixture that stops at parsing or type checking exercises none
    /// of the lowering this sweep exists to protect, and would go on passing
    /// [`no_fixture_panics_the_compiler`] forever while covering nothing. The
    /// list is checked in both directions: an entry whose fixture starts
    /// reaching code generation is a stale reason, and stale reasons are how a
    /// list like this decays into a mute button.
    ///
    /// The shape fixtures are deliberately absent. Each of them declares its
    /// stage exactly in [`SHAPES`], which is a stronger statement than
    /// membership in an allowlist, and repeating them here would be two places
    /// to keep in agreement.
    ///
    /// Every golden fixture below is one whose own test compiles it with
    /// analysis skipped, which is how a lowering for a construct only a
    /// specification may contain gets a golden at all. The reason names the rule
    /// that refuses it here, so an entry stops being true the moment that rule's
    /// judgment about the fixture changes.
    const STOPS_BEFORE_CODEGEN: &[(&str, &str)] = &[
        (
            "inf::bad_syntax",
            "it is the deliberately malformed file, the parser-error fixture",
        ),
        (
            "inf::example",
            "it is a language tour rather than a program: its `use` clauses name source files, \
             which need a project context this single-file pipeline does not have, and it \
             redeclares names on purpose",
        ),
        (
            "inf::nondet_blocks",
            "it is the negative fixture for non-deterministic blocks in executable code, which \
             A042 exists to refuse",
        ),
        (
            "inf::nondet_body_modifiers",
            "it is the same negative with the construct written as a function-body modifier",
        ),
        (
            "inf::spec_bounds_realization",
            "its executable bodies index with unguarded parameters on purpose, so the Rocq \
             realization obligation has a live bounds guard to be about, and A056 refuses an \
             index no guard in the function proves",
        ),
        (
            "inf::test_parse_source_file_1",
            "it is a parser fixture written against a grammar this parser does not accept",
        ),
        (
            "inf::test_parse_source_file_2",
            "it is a parser fixture written against a grammar this parser does not accept",
        ),
        (
            "inf::test_parse_source_file_3",
            "it is a parser fixture written against a grammar this parser does not accept",
        ),
        (
            "codegen::algo_converge",
            "its convergence loop draws inside a `forall`, which A042 refuses in executable code",
        ),
        (
            "codegen::base::array_nondet",
            "it is the array half of the non-deterministic lowering goldens: A042 refuses its \
             blocks and A023 refuses the draw assigned into an existing array element",
        ),
        (
            "codegen::base::assign_nondet",
            "it draws into an already-bound name, which A023 refuses, inside a block A042 refuses",
        ),
        (
            "codegen::base::const_in_forall",
            "it declares constants inside `forall` blocks, which A042 refuses in executable code",
        ),
        (
            "codegen::base::enum_uzumaki_domain",
            "it is the enum draw-domain golden, whose blocks A042 refuses in executable code",
        ),
        (
            "codegen::base::i64_uzumaki",
            "it is a bare `return @;`, which A006 refuses outside a non-deterministic block",
        ),
        (
            "codegen::base::if_nondet",
            "it wraps `if` in non-deterministic blocks, which A042 refuses in executable code",
        ),
        (
            "codegen::base::local_variables",
            "the local-variable survey ends with two drawn bindings, which A006 refuses outside a \
             non-deterministic block",
        ),
        (
            "codegen::base::multidim_array_uzumaki",
            "it draws multi-dimensional arrays inside blocks A042 refuses in executable code",
        ),
        (
            "codegen::base::narrow_uzumaki",
            "it is the narrow-width draw survey, whose blocks A042 refuses in executable code",
        ),
        (
            "codegen::base::nondet",
            "it is the non-deterministic block survey itself, refused by A042 for the blocks and \
             A006 for a draw outside one",
        ),
        (
            "codegen::base::struct_array_field_nondet",
            "it draws into a struct's array field inside blocks A042 refuses in executable code",
        ),
        (
            "codegen::base::struct_nondet",
            "it draws whole structs inside blocks A042 refuses in executable code",
        ),
        (
            "codegen::base::u32_uzumaki",
            "it draws an unsigned value inside a block A042 refuses in executable code",
        ),
        (
            "codegen::loops::loop_in_nondet",
            "it nests loops inside non-deterministic blocks, which A042 refuses in executable code",
        ),
        (
            "codegen::loops::nondet_then_break",
            "it follows a non-deterministic block with `break`, and A042 refuses the block in \
             executable code",
        ),
    ];

    /// A fixture to run: the name failures report it under, and the file to
    /// read.
    struct Case {
        name: String,
        path: PathBuf,
    }

    /// Runs the whole pipeline over `source` and reports the stage it stopped
    /// at, or the payload it aborted with.
    ///
    /// The guard is around every phase, not around code generation alone,
    /// because the property is about the compiler and not about one crate of it:
    /// a `todo!()` newly reachable in the type checker would abort a build just
    /// as visibly.
    ///
    /// The pipeline runs on the reserved compiler stack for the same reason
    /// [`crate::robustness::deep_syntax`] does: the phases recurse once per
    /// level of a fixture's nesting, and the test harness gives a thread far
    /// less stack than they are built for, so a deep fixture would overflow on
    /// the harness rather than reach the behaviour under test. A stack overflow
    /// is not catchable, so it would abort the whole test binary rather than
    /// report a fixture. [`inference::with_compiler_stack`] re-raises a worker
    /// panic on this thread, which is what leaves the guard below still able to
    /// see one.
    fn compile(source: &str, name: &str, mode: CompilationMode, policy: BoundsChecks) -> Outcome {
        let guarded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            inference::with_compiler_stack(|| run_pipeline(source, name, mode, policy))
        }));
        match guarded {
            Ok(outcome) => outcome,
            Err(payload) => Outcome::Panicked(panic_message(&*payload)),
        }
    }

    /// Parse, type check, analyze, generate — the single-file pipeline every
    /// other in-process suite drives, reporting the stage it stopped at.
    ///
    /// Analysis measures the program against the artifact these options
    /// describe, which is the pairing a real build makes: the stack budget a
    /// rule clears a call chain against is the stack code generation is about to
    /// emit, and the bounds-check policy decides whether it proves the accesses
    /// code generation then emits without a guard.
    fn run_pipeline(
        source: &str,
        name: &str,
        mode: CompilationMode,
        policy: BoundsChecks,
    ) -> Outcome {
        let Ok(arena) = try_build_ast(source.to_string()) else {
            return Outcome::ParseFailed;
        };
        let Ok(built) = TypeCheckerBuilder::build_typed_context(arena) else {
            return Outcome::TypeCheckFailed;
        };
        let typed_context = built.typed_context();
        let target = Target::Wasm32;
        let options = CodegenOptions {
            target,
            mode,
            opt_level: target.default_opt_level(),
            bounds_checks: policy,
            ..Default::default()
        };
        let analysis = match inference_analysis::analyze_with_options(
            &typed_context,
            crate::utils::analysis_options(&options),
        ) {
            Ok(analysis) => analysis,
            Err(errors) => {
                return Outcome::AnalysisFailed(
                    errors.errors().iter().map(|d| d.rule_id()).collect(),
                );
            }
        };
        match inference_wasm_codegen::codegen_with_proven_in_bounds(
            &typed_context,
            name,
            options,
            analysis.proven_in_bounds().accesses(),
        ) {
            Ok(_) => Outcome::Module,
            Err(error) => Outcome::CodegenFailed(error.to_string()),
        }
    }

    /// The `.inf` files directly under `dir`, as `(stem, path)` pairs sorted by
    /// stem.
    fn inf_files_in(dir: &Path) -> Vec<(String, PathBuf)> {
        let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
            .map(|entry| entry.expect("directory entry").path())
            .filter(|path| path.extension().and_then(|s| s.to_str()) == Some("inf"))
            .map(|path| {
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .expect("fixture file name is UTF-8")
                    .to_string();
                (stem, path)
            })
            .collect();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    /// The language corpus: every `.inf` under `tests/test_data/inf/`.
    fn language_corpus() -> Vec<Case> {
        inf_files_in(&get_test_data_path().join("inf"))
            .into_iter()
            .map(|(stem, path)| Case {
                name: format!("inf::{stem}"),
                path,
            })
            .collect()
    }

    /// The canonical paired golden fixtures under `tests/test_data/codegen/wasm/`.
    ///
    /// Selected by the rule that the file stem equals its parent directory name,
    /// which is what the paired layout means: a fixture directory named for the
    /// test, holding the source and the artifacts it is compared against. The
    /// rule admits the flat layout too, where the fixture directory sits
    /// directly under `wasm/` because its test module carries the fixture's own
    /// name. What it excludes is the multi-file project trees, whose sources sit
    /// under a `src/` directory and whose `use` clauses need a project driver
    /// this pipeline does not have.
    fn golden_corpus() -> Vec<Case> {
        let root = get_test_data_path().join("codegen").join("wasm");
        let mut cases = Vec::new();
        collect_paired_fixtures(&root, &root, &mut cases);
        cases.sort_by(|a, b| a.name.cmp(&b.name));
        cases
    }

    /// Walks `dir` for paired fixtures, naming each by its path below `root`.
    fn collect_paired_fixtures(root: &Path, dir: &Path, cases: &mut Vec<Case>) {
        let entries = std::fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
            .map(|entry| entry.expect("directory entry").path());
        for path in entries {
            if path.is_dir() {
                collect_paired_fixtures(root, &path, cases);
                continue;
            }
            if path.extension().and_then(|s| s.to_str()) != Some("inf") {
                continue;
            }
            let stem = path.file_stem().and_then(|s| s.to_str());
            let parent = path
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str());
            if stem.is_none() || stem != parent {
                continue;
            }
            let relative = path
                .parent()
                .and_then(|p| p.strip_prefix(root).ok())
                .expect("a paired fixture sits below the golden root");
            let name: Vec<String> = relative
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            cases.push(Case {
                name: format!("codegen::{}", name.join("::")),
                path,
            });
        }
    }

    /// The hand-listed shape fixtures under `tests/test_data/panic_free/`.
    fn shape_corpus() -> Vec<Case> {
        inf_files_in(&get_test_data_path().join("panic_free"))
            .into_iter()
            .map(|(stem, path)| Case {
                name: format!("panic_free::{stem}"),
                path,
            })
            .collect()
    }

    /// Reads a fixture, failing loudly rather than reporting a stage it never
    /// reached.
    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
    }

    /// No fixture anywhere in the repository aborts the compiler, in either
    /// compilation mode.
    ///
    /// This is the gate the issue's acceptance criterion names. It asserts
    /// nothing about *which* verdict a fixture reaches — the other three gates
    /// do that — only that reaching one is what happened, rather than the
    /// process dying with a stock panic message on a program the front end had
    /// already accepted.
    ///
    /// Failures accumulate. A new abort in a shared lowering path shows up on
    /// dozens of fixtures at once, and the list of which ones is how a reader
    /// tells a shared path from a construct-specific one.
    #[test]
    fn no_fixture_panics_the_compiler() {
        let mut cases = language_corpus();
        cases.extend(golden_corpus());
        cases.extend(shape_corpus());
        assert!(
            cases.len() > 200,
            "the corpus walk found only {} fixtures, so it is looking in the wrong place",
            cases.len()
        );

        let mut failures: Vec<String> = Vec::new();
        for case in &cases {
            let source = read(&case.path);
            for mode in [CompilationMode::Compile, CompilationMode::Proof] {
                for policy in BoundsChecks::ALL {
                    if let Outcome::Panicked(payload) = compile(&source, &case.name, mode, policy) {
                        failures.push(format!(
                            "{name} in {mode:?} mode under `{policy}`: {payload}",
                            name = case.name,
                            policy = policy.as_str()
                        ));
                    }
                }
            }
        }
        assert!(
            failures.is_empty(),
            "{} of {} builds aborted the compiler instead of reaching a verdict:\n  {}",
            failures.len(),
            cases.len() * 2 * BoundsChecks::ALL.len(),
            failures.join("\n  ")
        );
    }

    /// Each shape fixture reaches exactly the verdict its row declares.
    ///
    /// Compile mode, because that is the mode the declared stages describe: a
    /// proof build adds obligation translation whose own refusals would put a
    /// second stage column in this table with nothing to say about the
    /// constructs it is written for.
    #[test]
    fn every_panic_free_shape_reaches_its_declared_verdict() {
        let mut failures: Vec<String> = Vec::new();
        for shape in SHAPES {
            let path = get_test_data_path()
                .join("panic_free")
                .join(format!("{stem}.inf", stem = shape.stem));
            let source = read(&path);
            let outcome = compile(
                &source,
                shape.stem,
                CompilationMode::Compile,
                BoundsChecks::All,
            );
            match (shape.declared, &outcome) {
                (Module, Outcome::Module) | (TypeCheck, Outcome::TypeCheckFailed) => {}
                (CodegenRefused { refusal, at }, Outcome::CodegenFailed(message)) => {
                    let expected = format!("{at}: {refusal}");
                    if !message.starts_with(&expected) {
                        failures.push(format!(
                            "{stem}: expected a refusal starting {expected:?}, got {message:?}",
                            stem = shape.stem
                        ));
                    }
                }
                (Analysis(declared), Outcome::AnalysisFailed(reported)) => {
                    let undeclared: Vec<&&str> =
                        reported.iter().filter(|id| !declared.contains(id)).collect();
                    let unreported: Vec<&&str> = declared
                        .iter()
                        .filter(|id| !reported.contains(id))
                        .collect();
                    if !undeclared.is_empty() || !unreported.is_empty() {
                        failures.push(format!(
                            "{stem}: declared {declared:?} but analysis reported {reported:?} \
                             (undeclared: {undeclared:?}, never reported: {unreported:?})",
                            stem = shape.stem
                        ));
                    }
                }
                (declared, actual) => failures.push(format!(
                    "{stem}: declared {declared:?} ({why}), but the pipeline {actual}",
                    stem = shape.stem,
                    why = shape.why
                )),
            }
        }
        assert!(
            failures.is_empty(),
            "{} of {} shape fixtures missed their declared verdict:\n  {}",
            failures.len(),
            SHAPES.len(),
            failures.join("\n  ")
        );
    }

    /// Every shape fixture on disk carries a row, and every row names a fixture
    /// that exists.
    ///
    /// Without this the table would be a subset gate. A new fixture added beside
    /// the others would run in [`no_fixture_panics_the_compiler`], where the
    /// only thing asserted is that it did not abort, and would never have to say
    /// which construct it covers or where it is supposed to stop.
    #[test]
    fn every_panic_free_fixture_is_listed() {
        let on_disk: Vec<String> = shape_corpus()
            .iter()
            .map(|case| {
                case.path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .expect("fixture file name is UTF-8")
                    .to_string()
            })
            .collect();
        let listed: Vec<&str> = SHAPES.iter().map(|shape| shape.stem).collect();

        let unlisted: Vec<&String> = on_disk
            .iter()
            .filter(|stem| !listed.contains(&stem.as_str()))
            .collect();
        let missing: Vec<&&str> = listed
            .iter()
            .filter(|stem| !on_disk.iter().any(|s| s == *stem))
            .collect();
        assert!(
            unlisted.is_empty(),
            "these shape fixtures declare no verdict, so nothing says where they stop: {unlisted:?}"
        );
        assert!(
            missing.is_empty(),
            "these rows name shape fixtures that no longer exist: {missing:?}"
        );
    }

    /// Every corpus fixture reaches code generation, except the ones
    /// [`STOPS_BEFORE_CODEGEN`] names and says why.
    ///
    /// This is what keeps [`no_fixture_panics_the_compiler`] from going quietly
    /// vacuous. A fixture that regressed to a parse or type error still passes
    /// that gate — it did not abort, because it never got near the lowering that
    /// could — and would go on doing so while covering none of the code it was
    /// written to cover. So the two disk-enumerated corpora have to say, fixture
    /// by fixture, that they still arrive.
    ///
    /// The list is checked in both directions. An entry that starts reaching
    /// code generation is reported as a stale reason rather than passed over,
    /// because a reason nobody has to keep true is a reason nobody reads.
    #[test]
    fn the_corpus_reaches_code_generation() {
        let mut cases = language_corpus();
        cases.extend(golden_corpus());

        let mut failures: Vec<String> = Vec::new();
        let mut allowed_but_arrived: Vec<String> = Vec::new();
        for case in &cases {
            let source = read(&case.path);
            let outcome = compile(
                &source,
                &case.name,
                CompilationMode::Compile,
                BoundsChecks::All,
            );
            let arrived = matches!(outcome, Outcome::Module | Outcome::CodegenFailed(_));
            let allowance = STOPS_BEFORE_CODEGEN
                .iter()
                .find(|(name, _)| *name == case.name);
            match (allowance, arrived) {
                (None, true) | (Some(_), false) => {}
                (None, false) => failures.push(format!(
                    "{name}: {outcome}, so it exercises no code generation and is not listed as \
                     a fixture that stops earlier",
                    name = case.name
                )),
                (Some((_, reason)), true) => allowed_but_arrived.push(format!(
                    "{name}: listed as stopping earlier because {reason}, but it reached code \
                     generation",
                    name = case.name
                )),
            }
        }
        let unknown: Vec<&(&str, &str)> = STOPS_BEFORE_CODEGEN
            .iter()
            .filter(|(name, _)| !cases.iter().any(|case| case.name == *name))
            .collect();

        assert!(
            failures.is_empty() && allowed_but_arrived.is_empty() && unknown.is_empty(),
            "the corpus must reach code generation, or say why not:\n  {}\n  {}\n  {}",
            failures.join("\n  "),
            allowed_but_arrived.join("\n  "),
            unknown
                .iter()
                .map(|(name, _)| format!("{name}: listed but no such fixture exists"))
                .collect::<Vec<_>>()
                .join("\n  ")
        );
    }

    impl std::fmt::Display for Outcome {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                Self::ParseFailed => f.write_str("stopped at parsing"),
                Self::TypeCheckFailed => f.write_str("stopped at type checking"),
                Self::AnalysisFailed(rules) => write!(f, "stopped at analysis with {rules:?}"),
                Self::CodegenFailed(message) => {
                    write!(f, "stopped at code generation with: {message}")
                }
                Self::Module => f.write_str("produced a module"),
                Self::Panicked(payload) => write!(f, "aborted the compiler with: {payload}"),
            }
        }
    }
}
