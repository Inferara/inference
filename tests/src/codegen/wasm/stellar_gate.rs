//! The source-level admissibility gates for the Stellar target.
//!
//! A Stellar build's artifact is a contract, and a contract's method signature
//! is narrower than an Inference function's: every parameter and every return
//! has to fit in the host's tagged word without a host object behind it, and
//! every parameter has to carry a name the contract spec can record, since a
//! caller passes each argument as `--<name>` — a name that is not another
//! parameter's, nor the second flag the CLI derives for another, its name in
//! kebab case. The gate in `codegen()` is where a program that does not fit is
//! refused, against the source the author wrote rather than against bytes. A
//! second gate, over the same source, refuses a program that binds a host
//! import; it has its own heading below.
//!
//! The rules themselves are unit-tested where they live, against hand-built
//! descriptors that can express shapes no source can — an empty export name, a
//! hyphen in one. What is tested here is the half that only real source can
//! answer: that an ordinary program reaches the gate at all, that the refusal
//! names the declaration the author would go and edit, and that an admissible
//! program is untouched by the target it is built for.
//!
//! # The identity theorem
//!
//! Emission reads no target. For any program both targets accept,
//! `codegen(Stellar)` and `codegen(Wasm32)` are the same bytes — each built at
//! its own default optimization level, which is what the two command lines
//! really produce. That is what lets a project prove the default build and
//! deploy the Stellar one: the contract wrappers are added afterwards, by the
//! Val-ABI rewriter, to a module the proof already describes.
//!
//! # The host-import gate
//!
//! The target's other source-level gate lives here too, though it reads no
//! export descriptor. `Target::supports_host_imports()` answers `false` at this
//! target and at no other, so a program binding `use { f } from host::<module>;`
//! is refused — and refused *before* `emit()`, where the export gate above runs
//! after it. That ordering is the whole of what the doubly-inadmissible row
//! pins: the corpus's own host program is inadmissible twice over, and nothing
//! but the position of the two checks decides which message its author reads.

#[cfg(test)]
mod stellar_gate_tests {
    use crate::utils::{codegen_with_target_mode, codegen_with_target_mode_no_analysis};
    use inference_wasm_codegen::{CompilationMode, Target};

    /// Compiles `source` for Stellar, expecting the gate to accept it.
    fn accepted(source: &str) -> Vec<u8> {
        codegen_with_target_mode(source, Target::Stellar, CompilationMode::Compile)
            .expect("this program is admissible at the Stellar target")
            .wasm()
            .to_vec()
    }

    /// Compiles `source` for Stellar, expecting the gate to refuse it, and
    /// returns the message.
    ///
    /// Analysis is skipped so that a fixture written to exercise one refusal is
    /// not intercepted by an unrelated rule; the gate runs inside `codegen`
    /// either way.
    fn refused(source: &str) -> String {
        codegen_with_target_mode_no_analysis(source, Target::Stellar, CompilationMode::Compile)
            .expect_err("this program must be refused at the Stellar target")
            .to_string()
    }

    // What the target accepts ---

    /// The scalar set in every position an exported function has, compiled end
    /// to end. Each of these is a contract method the ABI can encode.
    #[test]
    fn the_scalar_set_compiles_for_stellar() {
        for source in [
            "pub fn answer() -> i32 { return 42; }",
            "pub fn identity(x: u32) -> u32 { return x; }",
            "pub fn flag(b: bool) -> bool { return b; }",
            "pub fn mixed(a: u32, b: i32, c: bool) -> i32 { if c { return b; } return 0; }",
            "pub fn nothing(x: u32) { let _y: u32 = x; }",
        ] {
            let wasm = accepted(source);
            assert!(!wasm.is_empty(), "no bytes for: {source}");
            inf_wasmparser::validate(&wasm)
                .unwrap_or_else(|e| panic!("invalid module for `{source}`: {e}"));
        }
    }

    /// Only the entry file's top-level `pub fn` declarations are exported, so a
    /// private helper carrying an inadmissible type is none of the gate's
    /// business. Without this the target would refuse programs whose contract
    /// surface is perfectly fine.
    #[test]
    fn an_inadmissible_type_inside_a_private_function_is_not_the_gate_s_business() {
        let source = "fn wide(x: u64) -> u64 { return x; } \
                      pub fn narrow(x: u32) -> u32 { return x; }";
        assert!(!accepted(source).is_empty());
    }

    // What the target refuses ---

    /// The refusal a user is most likely to meet, with the three things they
    /// need: which function, which parameter, and what it was declared as.
    #[test]
    fn a_wide_parameter_names_the_function_the_parameter_and_the_type() {
        cov_mark::check!(wasm_codegen_stellar_gate_param_type);
        let message = refused("pub fn transfer(to: u32, amount: u64) -> bool { return true; }");
        assert!(message.contains("exported function 'transfer'"), "{message}");
        assert!(message.contains("parameter 2 'amount'"), "{message}");
        assert!(message.contains("declared 'u64'"), "{message}");
        assert!(message.contains("issue #324"), "{message}");
    }

    /// A 128-bit parameter on the contract surface is refused by the gate for
    /// being 128 bits, not for being wider than the target's 32-bit scalars:
    /// the gate names the function, the parameter and the declared type from
    /// the export descriptor, points at #559, and never tells the 64-bit story
    /// of issue #324. A module whose only export is such a function is not
    /// reported as exporting nothing. With analysis run, as a real build runs
    /// it, the outcome is the same.
    #[test]
    fn a_128_bit_parameter_is_refused_for_its_width() {
        cov_mark::check!(wasm_codegen_stellar_gate_param_type);
        for (source, parameter, declared) in [
            ("pub fn f(x: u128) -> u32 { return 1; }", "parameter 1 'x'", "u128"),
            ("pub fn f(x: i128) -> u32 { return 1; }", "parameter 1 'x'", "i128"),
            ("pub fn f(a: u32, x: u128) -> u32 { return a; }", "parameter 2 'x'", "u128"),
            ("pub fn f(_: i128) -> u32 { return 1; }", "parameter 1 is", "i128"),
        ] {
            let with_analysis =
                codegen_with_target_mode(source, Target::Stellar, CompilationMode::Compile)
                    .expect_err("a 128-bit export must be refused")
                    .to_string();
            for message in [refused(source), with_analysis] {
                assert!(message.contains("exported function 'f'"), "{source}: {message}");
                assert!(message.contains(parameter), "{source}: {message}");
                assert!(
                    message.contains(&format!("declared '{declared}'")),
                    "{source}: {message}"
                );
                assert!(message.contains(WIDE_INTEGER_REASON), "{source}: {message}");
                assert!(!message.contains("#324"), "{source}: {message}");
                assert!(!message.contains("exports no function"), "{source}: {message}");
            }
        }
    }

    /// Why the gate refuses a 128-bit integer on the contract surface: the
    /// words Inference passes, and the Soroban values they are not yet mapped
    /// to. Soroban has 128-bit values, so this is not a platform limit.
    const WIDE_INTEGER_REASON: &str = "Inference passes a 128-bit integer as its two raw 'i64' \
         words, and returns one through a hidden pointer; mapping it to Soroban's 'U128' and \
         'I128' values is not implemented yet — tracked under issue #559.";

    /// An array of 128-bit integers crosses the boundary by address, as every
    /// array does, so as a parameter or a result it meets the compound rule
    /// of issue #324 like any other array, not the 128-bit refusal.
    #[test]
    fn an_array_of_128_bit_integers_is_refused_as_a_compound() {
        for (source, because) in [
            (
                "pub fn f(x: [u128; 2]) -> u32 { return 1; }",
                "parameter 1 'x' is declared '[u128; 2]'",
            ),
            (
                "pub fn f() -> [u128; 2] { let a: [u128; 2] = [1, 2]; return a; }",
                "because it returns '[u128; 2]'",
            ),
            (
                "pub fn f() -> [[i128; 1]; 2] { let a: [[i128; 1]; 2] = [[1], [2]]; return a; }",
                "because it returns '[[i128; 1]; 2]'",
            ),
        ] {
            let with_analysis =
                codegen_with_target_mode(source, Target::Stellar, CompilationMode::Compile)
                    .expect_err("an array export must be refused")
                    .to_string();
            for message in [refused(source), with_analysis] {
                assert!(message.contains("exported function 'f'"), "{source}: {message}");
                assert!(message.contains(because), "{source}: {message}");
                assert!(message.contains("issue #324"), "{source}: {message}");
                assert!(!message.contains(WIDE_INTEGER_REASON), "{source}: {message}");
            }
        }
    }

    /// The descriptor names a struct without its fields, so a struct holding a
    /// 128-bit integer is described, and as a result it meets the compound
    /// rule of issue #324 like any other struct, not the 128-bit refusal.
    #[test]
    fn a_struct_result_holding_a_128_bit_integer_is_refused_as_a_compound() {
        let source = "struct P { a: u32; b: i128; }\n\
                      pub fn f() -> P { let p: P = P { a: 1, b: 2 }; return p; }";
        let with_analysis =
            codegen_with_target_mode(source, Target::Stellar, CompilationMode::Compile)
                .expect_err("a struct result must be refused")
                .to_string();
        for message in [refused(source), with_analysis] {
            assert!(
                message.contains("because it returns 'P', which the caller receives through a \
                     hidden pointer into linear memory"),
                "{message}"
            );
            assert!(message.contains("issue #324"), "{message}");
            assert!(!message.contains(WIDE_INTEGER_REASON), "{message}");
        }
    }

    /// A 128-bit result is returned through a hidden pointer, as a compound one
    /// is, but the gate refuses it for its width: the refusal names the
    /// declared type and points at #559, never at the compound rule of issue
    /// #324.
    #[test]
    fn a_128_bit_result_is_refused_by_the_gate_for_its_width() {
        cov_mark::check!(wasm_codegen_stellar_gate_wide_integer_return);
        for (source, ty) in [
            ("pub fn f() -> u128 { return 1; }", "u128"),
            ("pub fn f() -> i128 { return 1; }", "i128"),
        ] {
            let with_analysis =
                codegen_with_target_mode(source, Target::Stellar, CompilationMode::Compile)
                    .expect_err("a 128-bit result must be refused")
                    .to_string();
            for message in [refused(source), with_analysis] {
                assert!(message.contains("exported function 'f'"), "{source}: {message}");
                assert!(
                    message.contains(&format!("because it returns '{ty}'. ")),
                    "{source}: {message}"
                );
                assert!(message.contains(WIDE_INTEGER_REASON), "{source}: {message}");
                assert!(!message.contains("#324"), "{source}: {message}");
            }
        }
    }

    /// The whole refusal for a 128-bit parameter and a 128-bit result, word
    /// for word, at both types: the function, the part of the signature and
    /// its declared type, the scalar set, the 128-bit reason and the way out.
    /// A result is refused by its own mark, a parameter by the parameter one,
    /// and a 128-bit parameter is reported ahead of a 128-bit result.
    #[test]
    fn a_128_bit_refusal_reads_in_full() {
        let tail = "This target currently carries only the scalar set: an exported parameter \
                    is 'u32', 'i32' or 'bool', and an exported return is one of those or unit. \
                    Inference passes a 128-bit integer as its two raw 'i64' words, and returns \
                    one through a hidden pointer; mapping it to Soroban's 'U128' and 'I128' \
                    values is not implemented yet — tracked under issue #559. If the function \
                    is not meant to be a contract method, remove 'pub': only an entry-file \
                    top-level 'pub fn' is exported.";
        for ty in ["u128", "i128"] {
            let parameter = format!("pub fn deposit(owner: u32, amount: {ty}) -> bool {{ return true; }}");
            let message = {
                cov_mark::check!(wasm_codegen_stellar_gate_param_type);
                refused(&parameter)
            };
            assert_eq!(
                message,
                format!(
                    "Stellar target: exported function 'deposit' cannot be a contract method \
                     because parameter 2 'amount' is declared '{ty}'. {tail}"
                )
            );

            let result = format!("pub fn balance(owner: u32) -> {ty} {{ return 7; }}");
            let message = {
                cov_mark::check!(wasm_codegen_stellar_gate_wide_integer_return);
                cov_mark::check_count!(wasm_codegen_stellar_gate_compound_return, 0);
                refused(&result)
            };
            assert_eq!(
                message,
                format!(
                    "Stellar target: exported function 'balance' cannot be a contract method \
                     because it returns '{ty}'. {tail}"
                )
            );

            let both = format!("pub fn swap(x: {ty}) -> {ty} {{ return x; }}");
            assert!(
                refused(&both).contains(&format!("because parameter 1 'x' is declared '{ty}'. ")),
                "{both}"
            );
        }
    }

    /// The gate reads the contract surface only: a private function returning
    /// a 128-bit integer, called by a contract method whose signature is in
    /// the scalar set, is no refusal, and its result is staged in the
    /// method's frame like any other call's.
    #[test]
    fn a_private_128_bit_result_behind_a_scalar_method_is_accepted() {
        for ty in ["u128", "i128"] {
            let source = format!(
                "fn widen(x: u32) -> {ty} {{ return x as {ty}; }}\n\
                 pub fn round_trip(x: u32) -> bool {{ return widen(x) == (x as {ty}); }}"
            );
            let wasm = {
                cov_mark::check!(wasm_codegen_emit_wide_result_call);
                cov_mark::check_count!(wasm_codegen_stellar_gate_wide_integer_return, 0);
                accepted(&source)
            };
            assert!(!wasm.is_empty(), "{source}");
        }
    }

    /// The parameter name comes from the export descriptor, which records a
    /// parameter written `_` as having none, so the refusal has to degrade to
    /// the position alone rather than to a wrong name or a panic.
    ///
    /// The parameter is inadmissible twice over — unnamed, and of a type the
    /// target refuses — and the type is what the refusal reports: every
    /// parameter's type is checked before any parameter's name.
    #[test]
    fn an_unnamed_parameter_is_reported_by_position() {
        let message = refused("pub fn ignore(_: u64) -> u32 { return 1; }");
        assert!(message.contains("parameter 1 is declared 'u64'"), "{message}");
    }

    /// With an admissible type, a parameter written `_` reaches the name rule:
    /// a caller passes each argument by the name the contract's spec records,
    /// and this one has none to record.
    #[test]
    fn an_unnamed_parameter_of_an_admissible_type_is_refused_for_its_missing_name() {
        cov_mark::check!(wasm_codegen_stellar_gate_unnamed_param);
        let message = refused("pub fn f(a: u32, _: u32) -> u32 { return a; }");
        assert!(message.contains("exported function 'f'"), "{message}");
        assert!(
            message.contains("parameter 2 is written '_', which gives it no name"),
            "{message}"
        );
        assert!(message.contains("`--<name>`"), "{message}");
        assert!(
            message.contains("Name the parameter — `_unused` if the body does not read it"),
            "{message}"
        );
        assert!(
            message.ends_with("only an entry-file top-level 'pub fn' is exported."),
            "{message}"
        );
    }

    /// Thirty bytes is the widest parameter name the contract's
    /// `contractspecv0` section can record; thirty-one is refused, naming the
    /// parameter, its length and the limit, and saying what to do.
    #[test]
    fn a_parameter_name_over_thirty_bytes_is_refused_and_thirty_is_not() {
        let widest = "n".repeat(30);
        assert!(
            !accepted(&format!("pub fn f({widest}: u32) -> u32 {{ return {widest}; }}"))
                .is_empty(),
            "a 30-byte parameter name is admitted"
        );

        cov_mark::check!(wasm_codegen_stellar_gate_param_name_length);
        let too_long = "n".repeat(31);
        let message = refused(&format!(
            "pub fn f({too_long}: u32) -> u32 {{ return {too_long}; }}"
        ));
        assert!(message.contains("exported function 'f'"), "{message}");
        assert!(
            message.contains(&format!("parameter 1 '{too_long}' has a name of 31 bytes")),
            "{message}"
        );
        assert!(message.contains("at most 30 bytes"), "{message}");
        assert!(message.contains("Shorten the name."), "{message}");
        assert!(
            message.ends_with("only an entry-file top-level 'pub fn' is exported."),
            "{message}"
        );
    }

    /// A parameter named what another parameter's second `stellar contract
    /// invoke` flag spells — its name in kebab case — claims that flag with it,
    /// so the export is refused, naming both by position and spelling, saying
    /// whose flag it is and what to do. Whichever of the two comes first, and
    /// whether the second flag drops leading underscores, trailing ones or
    /// capitals, the pair is refused. The type checker treats every such pair
    /// as two names, so each program reaches the gate.
    #[test]
    fn a_parameter_named_as_another_parameters_flag_alias_is_refused() {
        cov_mark::check!(wasm_codegen_stellar_gate_param_name_collision);
        let message = refused("pub fn f(x: u32, _x: u32) -> u32 { return x; }");
        assert!(message.contains("exported function 'f'"), "{message}");
        assert!(
            message.contains(
                "because parameter 1 'x' and parameter 2 '_x' claim one `stellar` CLI flag: \
                 `--x` is the flag of 'x' and also the one the CLI derives for '_x'."
            ),
            "{message}"
        );
        assert!(message.contains("Rename one of them."), "{message}");
        assert!(
            message.ends_with("only an entry-file top-level 'pub fn' is exported."),
            "{message}"
        );

        for (source, pair, claim) in [
            (
                "pub fn f(_x: u32, x: u32) -> u32 { return x; }",
                "parameter 1 '_x' and parameter 2 'x'",
                "`--x` is the flag of 'x' and also the one the CLI derives for '_x'",
            ),
            (
                "pub fn f(x: u32, X: u32) -> u32 { return x; }",
                "parameter 1 'x' and parameter 2 'X'",
                "`--x` is the flag of 'x' and also the one the CLI derives for 'X'",
            ),
            (
                "pub fn f(x: u32, x_: u32) -> u32 { return x; }",
                "parameter 1 'x' and parameter 2 'x_'",
                "`--x` is the flag of 'x' and also the one the CLI derives for 'x_'",
            ),
            (
                "pub fn f(x: u32, __x: u32) -> u32 { return x; }",
                "parameter 1 'x' and parameter 2 '__x'",
                "`--x` is the flag of 'x' and also the one the CLI derives for '__x'",
            ),
            (
                "pub fn f(a: u32, amount: u32, Amount: u32) -> u32 { return a; }",
                "parameter 2 'amount' and parameter 3 'Amount'",
                "`--amount` is the flag of 'amount' and also the one the CLI derives for \
                 'Amount'",
            ),
        ] {
            let message = refused(source);
            assert!(
                message.contains(&format!("because {pair} claim one `stellar` CLI flag: {claim}.")),
                "{source}: {message}"
            );
        }
    }

    /// Names whose second flags merely agree keep a flag each, so each of these
    /// builds: `_x` beside `__x`, which share the alias `--x` but neither is
    /// named `x`; `to_addr` beside `_to_addr` or `toAddr`, whose shared alias,
    /// `to-addr`, is no identifier; a lone `_x`, whose alias is then its own;
    /// `__` beside `___`, whose aliases are empty; `amount` beside `amountX`,
    /// whose alias is `amount-x`; an underscore inside a name; and two plain
    /// names, each its own alias.
    #[test]
    fn names_whose_flag_aliases_are_no_other_parameters_name_are_admitted() {
        for source in [
            "pub fn f(x: u32, y: u32) -> u32 { return x; }",
            "pub fn f(_x: u32, __x: u32) -> u32 { return _x; }",
            "pub fn f(to_addr: u32, _to_addr: u32) -> u32 { return to_addr; }",
            "pub fn f(to_addr: u32, toAddr: u32) -> u32 { return to_addr; }",
            "pub fn f(_x: u32, y: u32) -> u32 { return y; }",
            "pub fn f(__: u32, ___: u32) -> u32 { return __; }",
            "pub fn f(amount: u32, amountX: u32) -> u32 { return amount; }",
            "pub fn f(a_b: u32, ab: u32) -> u32 { return ab; }",
        ] {
            assert!(!accepted(source).is_empty(), "{source}");
        }
    }

    /// An imported file's parameter name reaches neither kind of slot in the
    /// entry file's same-named export. Every pair imports
    /// `transfer(elsewhere: u64)`. Beside an entry `transfer(amount: u64)` the
    /// refusal names `amount`: the import's name does not replace the export's
    /// own, which any lookup that tries the entry file first also gets right.
    /// Beside an entry `transfer(_: u64)` the refusal names the position alone:
    /// the import's name does not fill a slot the export left unnamed, which a
    /// lookup falling back to a same-named declaration elsewhere would do.
    ///
    /// Beside an entry `transfer(_: u32)` the stake is higher. The type is
    /// admissible, so the name rule is the only thing refusing the export, and
    /// a borrowed `elsewhere` would not merely mislabel a refusal — it would
    /// admit the export and publish a name its author never wrote.
    ///
    /// Driven through `codegen` directly, because the multi-file helpers in the
    /// test utilities build for the default target only.
    #[test]
    fn a_same_named_import_does_not_lend_its_parameter_names() {
        let refusal_beside_import = |entry: &str| -> String {
            let typed_context = crate::utils::try_type_check_multi_file(&[
                (Vec::new(), entry),
                (
                    vec!["lib"],
                    "pub fn transfer(elsewhere: u64) -> u32 { return 2; }",
                ),
            ])
            .expect("the fixture type-checks");

            inference_wasm_codegen::codegen(
                &typed_context,
                "output",
                inference_wasm_codegen::CodegenOptions {
                    target: Target::Stellar,
                    mode: CompilationMode::Compile,
                    opt_level: Target::Stellar.default_opt_level(),
                    ..inference_wasm_codegen::CodegenOptions::default()
                },
            )
            .expect_err("the entry file's export is inadmissible")
            .to_string()
        };

        let named = refusal_beside_import("pub fn transfer(amount: u64) -> u32 { return 1; }");
        assert!(named.contains("parameter 1 'amount'"), "{named}");
        assert!(
            !named.contains("elsewhere"),
            "an imported file's parameter name replaced the export's own: {named}"
        );

        let unnamed = refusal_beside_import("pub fn transfer(_: u64) -> u32 { return 1; }");
        assert!(
            unnamed.contains("parameter 1 is declared 'u64'"),
            "{unnamed}"
        );
        assert!(
            !unnamed.contains("elsewhere"),
            "an imported file's parameter name filled a slot the export left unnamed: {unnamed}"
        );

        let admissible = refusal_beside_import("pub fn transfer(_: u32) -> u32 { return 1; }");
        assert!(
            admissible.contains("parameter 1 is written '_'"),
            "{admissible}"
        );
        assert!(
            !admissible.contains("elsewhere"),
            "an imported file's parameter name filled a slot the export left unnamed: \
             {admissible}"
        );
    }

    #[test]
    fn a_narrow_parameter_is_refused_and_says_what_to_write_instead() {
        let message = refused("pub fn clamp(x: u8) -> u32 { return 1; }");
        assert!(message.contains("parameter 1 'x' is declared 'u8'"), "{message}");
        assert!(
            message.contains("Widen the declaration to 'u32' or 'i32'."),
            "{message}"
        );
    }

    #[test]
    fn a_struct_parameter_is_refused_as_a_host_object() {
        let message = refused(
            "struct Point { x: i32; y: i32; } pub fn origin(p: Point) -> i32 { return p.x; }",
        );
        assert!(message.contains("parameter 1 'p' is declared 'Point'"), "{message}");
        assert!(message.contains("A compound value"), "{message}");
        assert!(message.contains("issue #324"), "{message}");
    }

    #[test]
    fn an_array_parameter_is_refused() {
        let message = refused("pub fn total(xs: [u32; 4]) -> u32 { return xs[0]; }");
        assert!(
            message.contains("parameter 1 'xs' is declared '[u32; 4]'"),
            "{message}"
        );
    }

    #[test]
    fn a_wide_return_is_refused() {
        cov_mark::check!(wasm_codegen_stellar_gate_return_type);
        let message = refused("pub fn total() -> u64 { return 1; }");
        assert!(message.contains("exported function 'total'"), "{message}");
        assert!(message.contains("it returns 'u64'"), "{message}");
    }

    /// A compound return is passed through a hidden pointer into linear memory,
    /// which is a different refusal from a value the host cannot encode: there
    /// is no value at all for a contract method to hand back.
    #[test]
    fn a_compound_return_is_refused_as_a_pointer_convention() {
        cov_mark::check!(wasm_codegen_stellar_gate_compound_return);
        let message = refused("pub fn corners() -> [i32; 4] { return [1, 2, 3, 4]; }");
        assert!(message.contains("it returns '[i32; 4]'"), "{message}");
        assert!(
            message.contains("hidden pointer into linear memory"),
            "{message}"
        );
    }

    /// A contract with no method uploads and can never be called, so a program
    /// with nothing public is refused rather than shipped.
    #[test]
    fn a_program_with_no_public_function_is_refused() {
        cov_mark::check!(wasm_codegen_stellar_gate_no_exports);
        let message = refused("fn helper(x: u32) -> u32 { return x; }");
        assert!(message.contains("exports no function"), "{message}");
        assert!(message.contains("'pub fn'"), "{message}");
    }

    /// `main` is exported like any other `pub fn`, so it is a contract method
    /// and is held to the same rules. Suppressing it would be silent; refusing
    /// it would be a style rule enforced as a build error.
    #[test]
    fn main_is_a_contract_method_like_any_other() {
        assert!(!accepted("pub fn main() -> i32 { return 0; }").is_empty());
        let message = refused("pub fn main(x: u64) -> i32 { return 0; }");
        assert!(message.contains("exported function 'main'"), "{message}");
    }

    /// A name of exactly 32 bytes is a symbol the host can hold; 33 is not, and
    /// the method would upload unreachable. The pair is what makes the boundary
    /// exact rather than approximately right.
    #[test]
    fn an_over_long_export_name_is_refused_at_thirty_three_bytes() {
        cov_mark::check!(wasm_codegen_stellar_gate_export_name);
        let longest = "n".repeat(32);
        assert!(
            !accepted(&format!("pub fn {longest}() -> i32 {{ return 1; }}")).is_empty(),
            "a 32-byte name is accepted"
        );

        let too_long = "n".repeat(33);
        let message = refused(&format!("pub fn {too_long}() -> i32 {{ return 1; }}"));
        assert!(message.contains("a name of 33 bytes"), "{message}");
    }

    /// The host reserves the `__` prefix: such a method uploads and then refuses
    /// every call, which is the failure a build-time refusal exists to prevent.
    #[test]
    fn a_double_underscore_export_name_is_refused() {
        let message = refused("pub fn __hidden() -> i32 { return 1; }");
        assert!(message.contains("starts with '__'"), "{message}");
        assert!(message.contains("reserves"), "{message}");
    }

    /// A single leading underscore is not the reserved prefix, and refusing it
    /// would reject an ordinary name.
    #[test]
    fn a_single_underscore_export_name_is_accepted() {
        assert!(!accepted("pub fn _internal() -> i32 { return 1; }").is_empty());
    }

    /// The host passes at most 32 arguments. 32 is a method; 33 could never be
    /// called.
    #[test]
    fn the_parameter_limit_is_exact_at_thirty_two() {
        cov_mark::check!(wasm_codegen_stellar_gate_param_count);
        let params = |count: usize| {
            (0..count)
                .map(|i| format!("p{i}: u32"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        assert!(
            !accepted(&format!(
                "pub fn wide({}) -> u32 {{ return p0; }}",
                params(32)
            ))
            .is_empty(),
            "32 parameters is a callable method"
        );

        let message = refused(&format!(
            "pub fn wider({}) -> u32 {{ return p0; }}",
            params(33)
        ));
        assert!(message.contains("takes 33 parameters"), "{message}");
        assert!(message.contains("at most 32"), "{message}");
    }

    /// The gate is the Stellar target's alone. The same program builds for the
    /// default target, which imposes no calling convention of its own — so this
    /// is a narrowing of one target, not a new restriction on the language.
    #[test]
    fn the_default_target_accepts_what_stellar_refuses() {
        let too_long = "n".repeat(31);
        for source in [
            "pub fn transfer(amount: u64) -> u32 { return 1; }",
            "pub fn corners() -> [i32; 4] { return [1, 2, 3, 4]; }",
            "fn helper(x: u32) -> u32 { return x; }",
            "pub fn __hidden() -> i32 { return 1; }",
            "pub fn f(_: u32) -> u32 { return 1; }",
            &format!("pub fn f({too_long}: u32) -> u32 {{ return {too_long}; }}"),
            "pub fn f(x: u32, _x: u32) -> u32 { return x; }",
            "pub fn f(x: u32, X: u32) -> u32 { return x; }",
        ] {
            assert!(
                codegen_with_target_mode_no_analysis(
                    source,
                    Target::Wasm32,
                    CompilationMode::Compile
                )
                .is_ok(),
                "the default target must still accept: {source}"
            );
        }
    }

    // The identity theorem ---

    /// For a program the Stellar target accepts, its module is byte-for-byte the
    /// default target's — each side built at its own default optimization level,
    /// which is what the two command lines really produce.
    ///
    /// This is the theorem the whole "prove the default build, deploy the
    /// Stellar build" story rests on. Nothing on the emission path reads a
    /// target, and the contract calling convention is added afterwards by the
    /// Val-ABI rewriter, so the module a Rocq proof describes is the module the
    /// wrappers are wrapped around. If this ever fails, the proof and the
    /// deployed contract have come apart and no downstream test would say so.
    ///
    /// The two sides are not the same build: they record different optimization
    /// levels, asserted below so this cannot pass by comparing a configuration
    /// with itself.
    #[test]
    fn a_stellar_build_is_byte_identical_to_the_default_build() {
        assert_ne!(
            Target::Stellar.default_opt_level(),
            Target::Wasm32.default_opt_level(),
            "the two sides must differ in configuration, or this compares a build with itself"
        );

        let sources = [
            "pub fn answer() -> i32 { return 42; }",
            "pub fn identity(x: u32) -> u32 { return x; }",
            "pub fn flag(b: bool) -> bool { return !b; }",
            "pub fn mixed(a: u32, b: i32, c: bool) -> i32 { if c { return b; } return 0; }",
            "pub fn arithmetic(a: u32, b: u32) -> u32 { return a + b * 2; }",
            "pub fn indexed(i: u32) -> i32 { let xs: [i32; 4] = [1, 2, 3, 4]; if i >= 4 { return 0; } return xs[i]; }",
            "struct P { x: i32; y: i32; } \
             pub fn sum(a: i32, b: i32) -> i32 { let p: P = P { x: a, y: b }; return p.x + p.y; }",
            "fn helper(x: u32) -> u32 { return x + 1; } \
             pub fn call(x: u32) -> u32 { return helper(x); }",
        ];

        for source in sources {
            let stellar =
                codegen_with_target_mode(source, Target::Stellar, CompilationMode::Compile)
                    .expect("admissible at the Stellar target");
            let wasm32 = codegen_with_target_mode(source, Target::Wasm32, CompilationMode::Compile)
                .expect("admissible at the default target");

            assert_eq!(
                stellar.opt_level(),
                Target::Stellar.default_opt_level(),
                "each side is built at its own default optimization level"
            );
            assert_eq!(wasm32.opt_level(), Target::Wasm32.default_opt_level());
            assert_ne!(
                stellar.opt_level(),
                wasm32.opt_level(),
                "the two builds must differ in configuration for the identity to say anything"
            );

            assert!(
                !stellar.wasm().is_empty(),
                "an empty module would make this vacuous: {source}"
            );
            assert_eq!(
                stellar.wasm(),
                wasm32.wasm(),
                "the Stellar build differs from the default build for: {source}"
            );
        }
    }

    /// The identity above would pass on any two builds that happen to coincide,
    /// so this is what says the comparison has teeth: two programs that differ
    /// produce different modules, at the Stellar target as much as at the
    /// default one.
    #[test]
    fn the_identity_comparison_can_tell_two_modules_apart() {
        let one = accepted("pub fn answer() -> i32 { return 42; }");
        let other = accepted("pub fn answer() -> i32 { return 43; }");
        assert_ne!(one, other, "the byte comparison must be able to fail");
    }

    // Host imports ---

    /// A program whose only inadmissible element is a host binding.
    ///
    /// Its exported signature is scalar on purpose. A host-bound program whose
    /// export this target would also refuse — the corpus fixtures return `i64` —
    /// is refused twice over, and then only the order of the two checks decides
    /// which message a user reads: a test written on one of those would still
    /// pass with the host-import refusal deleted, having fallen through to the
    /// export gate's own words. [`HOST_IMPORT_WIDE_EXPORT`] is that program, and
    /// it is here to pin the order rather than the refusal.
    const HOST_IMPORT: &str = "external fn put(k: i32, v: i32) -> i32; \
                               use { put } from host::l; \
                               pub fn store(k: i32, v: i32) -> i32 { return put(k, v); }";

    /// The same exported signature with the binding taken away, and nothing
    /// else changed.
    ///
    /// The negative control: every other row in this section asserts a refusal,
    /// so a gate that refused every Stellar build would satisfy the lot.
    const NO_HOST_IMPORT: &str = "pub fn store(k: i32, v: i32) -> i32 { \
                                  if k > 0 { return v; } return 0; }";

    /// A host binding whose declaration carries no value in either position.
    ///
    /// The refusal is written about what this toolchain does not map onto a
    /// host function rather than about what a declaration sends across the
    /// boundary, and this is the declaration that tells the two apart: there is
    /// nothing here to send. Every earlier wording described the reader's own
    /// parameters and return, and every one of them passed the rest of this
    /// section.
    const HOST_IMPORT_NO_VALUES: &str = "external fn commit(); \
                                         use { commit } from host::l; \
                                         pub fn save() { commit(); }";

    /// A program this target refuses twice over: it binds a host import *and*
    /// exports a `u64`-family return the contract boundary cannot carry.
    ///
    /// The same program as the corpus's own `extern_import/host_import` fixture,
    /// respelled on one line as the sources in this file are. That is the shape
    /// a user meets first, and it is the one that tells the two refusals apart —
    /// the host gate runs before `emit()` and the export gate after it, so
    /// moving either would silently swap the message a real program gets while
    /// every other row here stayed green.
    const HOST_IMPORT_WIDE_EXPORT: &str = "external fn clock_ms() -> i64; \
                                           use { clock_ms } from host::env; \
                                           pub fn now() -> i64 { return clock_ms(); }";

    /// Two host bindings, with the one the refusal names written second.
    ///
    /// The enumeration behind the choice is ordered by module and field name,
    /// so `host::a` is reached before `host::z` however the file is written;
    /// declaring `zulu` first is what makes source order visible as a wrong
    /// answer rather than as the same answer.
    const TWO_HOST_IMPORTS: &str = "external fn zulu() -> i32; \
                                    external fn alpha() -> i32; \
                                    use { zulu } from host::z; \
                                    use { alpha } from host::a; \
                                    pub fn both() -> i32 { return zulu() + alpha(); }";

    /// A host binding is refused at this target, pinned whole: the first
    /// sentence is the family the configuration refusals share, and everything
    /// after it is the reason and the two ways out, which are the half a reader
    /// acts on.
    ///
    /// The `external fn` is named rather than a `use` clause quoted back,
    /// because one directive may import several fields and a synthesized
    /// single-field clause would be a line the author never wrote.
    ///
    /// The order of the two ways out is pinned with the words. A reader typed
    /// `--target stellar` because they want an uploadable contract, and
    /// building for `wasm32` is the one that gives that up, so it cannot lead.
    #[test]
    fn a_host_import_is_refused_at_stellar() {
        cov_mark::check!(wasm_codegen_target_rejects_host_import);
        assert_eq!(
            refused(HOST_IMPORT),
            "The `stellar` target does not support host imports. `external fn put` is bound \
             to `host::l`, and the Soroban host-call convention is not bound by this \
             toolchain yet: a contract reaches storage, ledger access and every host object \
             through host functions the host defines, each taking and returning the host's \
             64-bit tagged word, and nothing here maps an `external fn` onto one of them. \
             Remove the host binding to build a contract, or build this program for the \
             `wasm32` target, where a host import is supported; the Stellar host binding is \
             tracked under issue #324."
        );
    }

    /// A declaration carrying no value at all earns the same message, word for
    /// word.
    ///
    /// This is the row the wording is held to. Every clause has to be true of
    /// `external fn commit();`, which declares neither a parameter nor a
    /// return, and a refusal that reached for the values the declaration sends
    /// across the boundary would be describing an empty set while reading like
    /// a fact about this program.
    #[test]
    fn a_host_binding_declaring_no_value_earns_the_same_refusal() {
        assert_eq!(
            refused(HOST_IMPORT_NO_VALUES),
            "The `stellar` target does not support host imports. `external fn commit` is \
             bound to `host::l`, and the Soroban host-call convention is not bound by this \
             toolchain yet: a contract reaches storage, ledger access and every host object \
             through host functions the host defines, each taking and returning the host's \
             64-bit tagged word, and nothing here maps an `external fn` onto one of them. \
             Remove the host binding to build a contract, or build this program for the \
             `wasm32` target, where a host import is supported; the Stellar host binding is \
             tracked under issue #324."
        );
    }

    /// A program both gates refuse is refused for the host import, and the whole
    /// message is pinned because that is the half a reader acts on.
    ///
    /// The order is what rides on this row: the host gate runs before `emit()`
    /// and the export gate after it, so a refusal moved below emission would
    /// leave every other row in this file green and quietly hand the corpus's
    /// own host fixture a message about its `i64` return instead of about the
    /// binding that has to change first.
    #[test]
    fn a_doubly_inadmissible_program_is_refused_for_its_host_import() {
        assert_eq!(
            refused(HOST_IMPORT_WIDE_EXPORT),
            "The `stellar` target does not support host imports. `external fn clock_ms` is \
             bound to `host::env`, and the Soroban host-call convention is not bound by this \
             toolchain yet: a contract reaches storage, ledger access and every host object \
             through host functions the host defines, each taking and returning the host's \
             64-bit tagged word, and nothing here maps an `external fn` onto one of them. \
             Remove the host binding to build a contract, or build this program for the \
             `wasm32` target, where a host import is supported; the Stellar host binding is \
             tracked under issue #324."
        );
    }

    /// Two bindings earn one refusal, and the one it names is decided by the
    /// program rather than by the run.
    ///
    /// Both halves of that are a choice nothing else would notice. One binding
    /// is named rather than the inventory, because the way out is the same for
    /// all of them and a list would state one decision once per clause; and the
    /// same one is named every time, because the enumeration is ordered by
    /// module and field name — `host::a` here, though `host::z` is bound first
    /// in the source. A message reading off a hash map would name either
    /// binding on either run of one unchanged program.
    #[test]
    fn two_host_bindings_earn_one_refusal_and_it_names_the_same_one_every_time() {
        let message = refused(TWO_HOST_IMPORTS);
        assert!(
            message.contains("`external fn alpha` is bound to `host::a`"),
            "{message}"
        );
        assert!(
            !message.contains("zulu"),
            "the refusal names one binding, not the inventory: {message}"
        );
    }

    /// The gate refuses a binding rather than a target: the same exported
    /// signature with no `external fn` behind it still compiles here.
    #[test]
    fn a_stellar_program_with_no_host_binding_still_compiles() {
        assert!(!accepted(NO_HOST_IMPORT).is_empty());
    }

    /// The refusal belongs to this target and not to the language: the same
    /// program builds wherever an embedder registers a host against the
    /// WebAssembly signature the import declares.
    ///
    /// Both other targets are named because they answer for different reasons —
    /// one narrows nothing, the other narrows the instruction set and still
    /// admits the binding — and a predicate that had been written as "the
    /// default target only" would pass every other test in this file.
    #[test]
    fn the_targets_that_bind_a_host_accept_what_stellar_refuses() {
        for target in [Target::Wasm32, Target::SpaceWasm] {
            assert!(
                codegen_with_target_mode(HOST_IMPORT, target, CompilationMode::Compile).is_ok(),
                "`{}` must accept a host import",
                target.as_str()
            );
        }
    }
}
