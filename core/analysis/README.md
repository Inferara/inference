# inference-analysis

Static analysis pass for the Inference compiler. Runs after type checking, before code generation, and validates semantic invariants beyond what the type system expresses.

The type checker is responsible only for type correctness — blocking errors that would prevent further analysis. Everything else (control flow validation, lint warnings, codegen restrictions) lives here.

## Pipeline Position

```
parse -> type_check -> analyze -> codegen -> wasm_to_v
```

The `analyze()` function is the entry point. It accepts a `&TypedContext` produced by the type checker and returns either an `AnalysisResult` (success, possibly with warnings) or `AnalysisErrors` (one or more hard errors, all collected before returning).

## Architecture

```
analyze()
    |
    +-- rules::all_rules()  (static slice of &dyn Rule)
         |
         +-- Rule::check(&TypedContext, AnalysisOptions) -> Vec<LabeledDiagnostic>
                  |
                  +-- walker::walk_function_bodies()  (shared traversal)
                  |        visits every Stmt in every function body
                  |        tracks loop_depth, nondet_depth, nondet_block_kind
                  |
                  +-- or custom traversal  (A004 only)
```

Each rule is a zero-sized struct implementing the `Rule` trait. Rules are stateless and `Send + Sync`, which keeps the door open for parallel execution in the future. The `rule!` macro generates the struct and trait implementation from a compact attribute syntax, eliminating boilerplate.

Errors, warnings, and informational findings are partitioned by severity. The `analyze()` function returns `Err(AnalysisErrors)` only when at least one `Error`-severity finding exists; `Warning` and `Info` findings are always returned via the success path or bundled inside `AnalysisErrors`.

`AnalysisOptions` carries the facts about the artifact that some rules measure a program against: the memory layout the build declares — whose stack, once the program's static data is placed above it, A036 clears a call chain against, and whose pages A058 judges the stack and the data against — and the target A055 measures parameter words for. `analyze()` uses the defaults — the layout a default build emits and the default target — and a caller that configures either for code generation passes the matching settings to `analyze_with_options()`.

## Module Organization

| Module | Description |
|--------|-------------|
| `lib.rs` | `analyze()` entry point; partitions findings by severity |
| `rule` | `Rule` trait and `rule!` / `__severity!` macros |
| `errors` | `AnalysisDiagnostic`, `AnalysisErrors`, `AnalysisResult`, `Severity` |
| `walker` | `walk_function_bodies()`, `for_each_function_body()`, `WalkContext` |
| `range` | the value-range analysis over one function body that A056 and A057 read |
| `rules` | `all_rules()` registry and one sub-module per rule |
| `rules::position` | the shared position phrases the value-rejecting rules name in their messages |

## Rules

### Control Flow (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A001 | `BreakOutsideLoop` | error | `break` must be inside a loop body |
| A002 | `BreakInsideNonDetBlock` | error | `break` must not be inside a `forall`/`exists`/`assume`/`unique` block |
| A003 | `ReturnInsideLoop` | error | `return` must not appear inside a loop body |
| A004 | `InfiniteLoopWithoutBreak` | error | `loop { }` without a condition must contain a reachable `break` |
| A005 | `ReturnInsideNonDetBlock` | error | `return` must not appear inside a non-deterministic block |
| A006 | `UzumakiOutsideNonDetBlock` | error | uzumaki (`@`) must not appear outside a `forall`/`exists`/`assume`/`unique` block |
| A007 | `MissingReturn` | error | non-void function must have a `return` statement on every branch (branch-aware) |
| A008 | `StandaloneUzumaki` | error | uzumaki expression that is not assigned to a variable serves no purpose |
| A060 | `NegatedUzumaki` | error | `-@`, `~@` and `!@` draw the same values as `@` |

A060 refuses a unary operator applied directly to an `@`, through parentheses and arithmetic-mode annotations. `@` is one arbitrary value of its type and each unary operator maps that type onto itself, so `-@` can be exactly what `@` can be, yet it reads as "some negative number". A restriction is written `let x: i64 = @; assume { assert(x < 0); }`. An operator over a named draw (`-x`) relates two values and stays legal, as does any binary operator over an `@`.

A003 and A005 require a single exit point per function to simplify formal verification. A002 prevents `break` from prematurely terminating path exploration in non-det blocks.

### Lint Warnings

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A009 | `EmptyEnumDefinition` | warning | enum with no variants is likely an oversight |
| A010 | `MethodNeverAccessesSelf` | warning | method declares `self` but never reads or writes a field through it |
| A011 | `EmptyStructDefinition` | warning | struct with no fields and no methods |

A011 keys on no fields *and* no methods, and stays that way deliberately: a field-less struct that declares methods is the supported method-namespace idiom, so warning on it would flag the exact pattern the language points people at. A045 governs *values* of a field-less struct; A011 governs a declaration that declares nothing at all. The two subjects are disjoint, and where they overlap (a bare empty struct that is also given a value) both fire.

### Variable Initialization (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A025 | `UninitializedVariable` | error | variable declared without an initializer |

### Codegen Restrictions (errors)

These rules cover constructs that are valid in the type system but cannot yet be lowered by the code generator. They live here rather than in the type checker because they are implementation limits, not type errors.

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A012 | `CompoundLiteralAsArgument` | error | compound literal (array or struct) passed directly as a function argument |
| A013 | *(merged into A012)* | — | *(array and struct literal arguments are one rule)* |
| A014 | `ArrayUzumakiAsArgument` | error | array uzumaki (`@`) passed directly as a function argument |
| A015 | `CompoundLiteralPosition` | error | compound literal (array or struct) in an unsupported expression position |
| A016 | `CompoundReturnCallPosition` | error | compound-returning function call in a general expression position |
| A017 | `CompoundReturnCallAssignment` | error | compound-returning function call on the RHS of an assignment statement |
| A018 | `MethodCallChainCompound` | error | method call chained on the result of a compound-returning function |
| A019 | `ArrayIndex64Bit` | error | 64-bit or 128-bit integer used as an array index |
| A022 | `LiteralOutOfRange` | error | numeric literal is outside the valid range for the type its position gave it |
| A023 | `UzumakiInReassignment` | error | uzumaki (`@`) used in a variable reassignment (only `let` initializers are supported) |
| A024 | `ExternFunctionCall` | error | call to an **unbound** `external fn` — one no `use … from` clause binds to a source module |
| A026 | `NestedCompoundDepth` | error | struct field is itself a nested compound type beyond one level of nesting |
| A027 | `UzumakiOnNestedStruct` | error | uzumaki (`@`) assigned to a struct whose fields include another struct or an array of structs |
| A028 | `UzumakiOnStructInArray` | error | uzumaki (`@`) assigned to an array whose element type is a struct |
| A029 | `CompoundLiteralMemberAssign` | error | compound literal (struct or array) used directly as the RHS of a member-access or array-index assignment |
| A030 | *(removed)* | — | *(uzumaki on scalar arrays now supported at any depth)* |
| A031 | `UnsupportedCompoundReturnExpr` | error | return expression in a compound-returning function is not a supported form (identifier, module constant, literal, call, or field/element access) |
| A032 | `ConstInSpecNotSupported` | error | a `const` declared inside a `spec` block, which no evaluation or static data placement reaches (module-scope `const` is supported) |

A022 validates a literal against the type the *type checker recorded* for it, and an integer literal takes that type from the position it appears in — an annotation, a call argument, a `return`, a struct field, an array element, or the operand it is compared or combined with. The type is therefore often written somewhere the literal is not, so the diagnostic names the position that supplied it:

```
literal `300` is out of range for type `u8` (valid range: 0..=255)
note: the literal is typed `u8` by the type expected in return statement
```

The note is present only when a position gave the literal its type; a literal left at the `i32` default has nothing to name and the message is the bare range line. The provenance comes from `TypedContext::literal_type_source`, a diagnostics-only side table — the recorded node type stays the single source of truth for what a literal denotes.

A literal is measured exactly as written, un-negated, so A022 hands the separated-sign spelling over to A046 and skips every literal `walker::separated_negated_literal` identifies. Without that handoff, `- 128` at `i8` would report "literal `128` is out of range" — true of `128`, false of the `-128` the author meant. The handoff accepts nothing: every literal A022 stops measuring is one A046 rejects, so `- 300` at `i8` is still an error, and once the spelling is fixed to `-300` the literal carries its sign and is measured as the negative number it is. Parenthesized negation (`-(128)`) is not part of the handoff.

### Recursion (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A035 | `RecursionDetected` | error | direct or indirect (mutual) recursion is forbidden so stack usage stays statically bounded (Power of 10, Rule 1) |

A035 builds a whole-program call graph keyed by `FnKey` (from `inference-fn-key`, the shared canonical function identity used by both this crate and `wasm-codegen`) and reports each call cycle once, pointing at the call site that closes the cycle.

### Static Memory Footprint (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A036 | `StackDepthExceeded` | error | cumulative shadow-stack usage along a call chain must not exceed the stack the build's layout leaves once static data is placed (64 KB by default, less what constant data needs) |
| A058 | `StaticDataExceedsMemory` | error | the shadow stack and the constant data above it must fit the memory's `pages` |

A036 reuses A035's whole-program call graph (a DAG, since recursion is forbidden) and computes the maximum-weight root-to-leaf path, where each node's weight is a conservative upper bound on that function's compound (array/struct) frame size. Scalar locals live in WASM locals and contribute nothing. Two callers outside the graph are charged as a frame of their own at the start of a chain: the wrapper of a Stellar method that returns a 128-bit integer, and the scalar adapter a proof build adds for a function that a `forall`-bodied or plain specification function calls with a struct or an array (or that returns through a pointer). The adapter's frame is computed exactly, competes with the specification function's own rather than adding to it, and is charged in every build. A function no obligation can apply has no adapter and is charged none: one with a parameter or a result a specification cannot take apart into scalars, or one whose parameters come to more than 1000 scalars. The estimate over-approximates codegen's real frame layout by construction, so the rule never accepts a program codegen would overflow. The shared graph construction lives in `src/call_graph.rs`. The finding itemizes the chain's frames, says how far it is over and where the stack's size comes from, and names the smallest layout that holds it (`MemoryLayout::request_to_fit`), in both the manifest's and the command line's spelling.

A058 judges the program's whole static footprint. The type checker computes every module constant and lays the array and struct ones a body reads out as the static data region (`StaticData`); `MemoryLayout::with_static_data` places the region directly above the stack, shrinking a default stack to make room and keeping a requested one as asked. When the placement fails — data that leaves a default stack less than one frame, or a requested stack and the data that need more than `pages` — the rule reports it at the first constant that does not fit, naming the constants largest first and offering more pages and, when the deepest call chain fits one, a smaller stack. With A036 this proves the program never needs more linear memory than it declares (Power of 10, Rule 3); code generation places the same data with the same function, so the stack both rules measure is the one the module declares.

### Array Bounds (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A037 | `ArrayIndexConstOutOfBounds` | error | a constant array index (`arr[c]`) is negative or `>= length` |
| A056 | `ArrayIndexNotProven` | error | a dynamic array index is not proven to lie in `0..length` on every run that reaches the access |
| A057 | `AssertAlwaysFails` | error | an `assert` in executable code fails on every run that reaches it |

A037 is the static half of array bounds checking. When the index is a constant integer literal, the array length is known at compile time from the array sub-expression's `Array(_, length)` type info, so an out-of-range access is rejected with zero runtime cost in every build profile and compilation mode. A negative literal such as `arr[-1]` lowers to a single `NumberLiteral` whose text keeps the leading `-`, so it is caught here as well. Dynamic (non-literal) indices are out of A037's scope — they are guarded at run time by `core/wasm-codegen`, in every build and every compilation mode (see that crate's docs), and A056 requires each of them to be proven in bounds.

A056 makes an out-of-range dynamic index a path the program handles rather than an implicit trap. The runtime guard `index >= length -> unreachable` halts the program; A056 requires the program to make that guard unreachable, by proving from the code the programmer wrote that the index lies in `0..length` wherever the access runs. The proof comes from `src/range.rs`, a value-range analysis over one function body. It needs no control-flow graph, because control flow is structured: an `if` joins its arms, a loop iterates to a fixpoint at its head (widening a moving bound to its type's limit), a `break` carries its state to the loop's exit, and a `return` ends its path. Facts come from `if` and `loop` conditions, from the left operand of a short-circuiting `&&`/`||`, from initializers, and from arithmetic modelled as codegen emits it — a checked `+`, `-`, `*` or unary `-` that did not trap produced the mathematical result, a `wrapping(...)` one that can leave its type can be any value of it, an `as` conversion keeps every operand value its target holds (and under `wrapping(...)` can reinterpret the rest as any value of the target), so `a[i as u32]` with `i: u64` or `i: u128` is proven under `if i < 8`, `/` and `%` by a positive divisor and `&` with a non-negative operand are bounded by it. Every integer type is tracked, up to `u128` and `i128`; a result past the widest bound the analysis can hold is an explicit infinity, never clamped, so a wrapping 128-bit sum that can wrap is not mistaken for one that stays in range. So the usual shapes pass unannotated — a counter that starts at `0` and grows under `loop i < N`, a binary search's `mid`, `i % N`, a `u8` index into a `[T; 256]` — while a signed index guarded only from above, a parameter indexed without a guard, and a counter advanced before its access are rejected. The analysis is sound because a scalar local changes only through `x = …` (value semantics, no references or globals) and names identify bindings within a body (no shadowing). Only a plain local is narrowed by a condition, so a guarded `s.i` is rejected with advice to bind it to a local first. An `assert` is deliberately not a source of facts: it establishes its condition only by halting. The rule is intraprocedural, since the language has no preconditions, and examines the bodies codegen lowers. By default the runtime guard stays under every proven access. Under the `omit-proven` bounds-check policy (`AnalysisOptions::bounds_checks`), a passing `analyze_with_options()` also returns the accesses the analysis bounded within `0..length` (`AnalysisResult::proven_in_bounds()`, a `ProvenInBounds`), read off the same per-access verdict the rule reports from, so the set code generation is handed and the set A056 accepts cannot drift apart, and code generation omits their guards. An access A056 accepts only because no run reaches it is not in the set. The set is computed only under that policy, from the same range-analysis pass that produces A056's findings, and returned only once every rule has passed; a default build and the editor, which runs the rules one by one, never compute it.

A057 closes the matching path on the other side of a guard: `if i < 8 { a[i] } else { assert(false); }` satisfies A056 while halting on exactly the index A056 exists to handle. An `assert` in executable code is reported when no state the range analysis admits at that point satisfies its condition, so it fails on every run that reaches it. Specification bodies are skipped, since an `assert` there states a claim rather than checking one.

### Uzumaki in unsupported positions (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A038 | `UzumakiOnCompoundField` | error | uzumaki (`@`) used as the value of a struct- or array-typed field in a struct literal (e.g. `Outer { inner: @ }`); only scalar and enum fields may use `@` |
| A039 | `StructUzumakiAsArgument` | error | struct-typed uzumaki (`@`) passed directly as a function argument; assign to a local variable first (struct sibling of A014, which covers array uzumaki) |
| A040 | `UzumakiOnCompoundArrayElement` | error | uzumaki (`@`) used as a struct- or array-typed element of an array literal (e.g. `[p, @]` where `p` is a struct); only scalar and enum elements may use `@` |

A compound (struct or array) `@` is lowered by writing into a *named* frame slot, which only a `let`/`const` binding supplies, so `@` of such a type is rejected wherever no slot exists. These complement A014 (array `@` as a function argument) and A027/A028 (whole-binding compound `@`). A scalar or enum `@` is unaffected: the type checker threads it its declared field/element type, so it lowers to a single uzumaki opcode. Array-literal arguments are handled separately by A012, so these rules do not extend to that position.

### Duplicate Local Names (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A041 | `DuplicateLocalName` | error | a function-local name (`let`/`const`) declared more than once per function body; well-typed across disjoint sibling blocks but collides in the flat WebAssembly local namespace — rename or hoist a single declaration |

A041 rejects a function-local name introduced more than once in a single function body, even when the two declarations sit in disjoint sibling blocks (`if`/`else` arms, sequential `if`s, `loop` bodies, or non-deterministic blocks) and are individually well-typed — the type checker's scope-based shadowing check never flags them, since sibling scopes never coexist. The conflict surfaces one phase later: `core/wasm-codegen` flattens every body local into a single name-keyed WebAssembly local namespace, so two sibling declarations of the same name would otherwise collide. This is a simplicity and auditability rule, not a proof-soundness requirement — the Rocq translation addresses locals by numeric index, so the flat namespace exists only to preserve a 1:1 mapping between source name, WASM local, and proof index for humans reading traces and proofs. The diagnostic cites both declaration sites and suggests renaming one of them or hoisting a single declaration above the blocks.

### Non-Deterministic Constructs Outside `spec` (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A042 | `NonDetOutsideSpec` | error | a non-deterministic block (`forall`/`exists`/`assume`/`unique`), inline or as a function-body modifier, used lexically outside a `spec` declaration |

A042 enforces that the non-deterministic block forms — inline `forall`/`exists`/`assume`/`unique` statement blocks and the function-body-modifier form (`fn f() forall { … }`) — appear only lexically inside a `spec` declaration, where they describe formal specifications rather than executable code. A block in a top-level function, a top-level struct method, or nested inside either is rejected. The check is purely lexical (it never inspects types), so it is independent of the compilation mode and runs in both compile and proof modes. Only the outermost non-det block on each path is reported: a `forall { exists { … } }` outside a spec yields one diagnostic, not two. Uzumaki (`@`) outside a spec is covered transitively — `@` already requires an enclosing non-det block (A006), and A042 rejects that block — so no separate `@` check lives in this rule.

### Shift Count Out of Range (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A044 | `ShiftCountOutOfRange` | error | a shift (`<<`/`>>`) whose count is a literal that is negative or `>=` the operand type's bit width |

A044 rejects a shift whose count operand is a statically-known literal outside `0..width` for the operand type — `x << 32` or `x >> -1` on an `i32`. It complements the runtime rule that a shift count is taken modulo the operand type's bit width: a literal that lands outside the valid range is a program error, not a value to fold silently. Parenthesized and negated literals are resolved (`x << (33)`, `x >> -1`); dynamic counts and const-declared counts (`const K: i32 = 33; x << K`) are not detected, the same statically-known-literal scope as A022 and the division-by-zero check. The width is read from the operand type, so every integer width is covered in practice as well as in principle: a literal count takes the type of the operand being shifted, which makes `x << 64` on an `i64` and `x << 8` on a `u8` reachable, and where both operands are literals the type expected of the whole shift fixes the width (`let x: i64 = 1 << 64;` is rejected, `1 << 40` is not). A044 skips only the literals it cannot read, unparseable ones and those beyond the 128-bit range; A022 owns those.

### Field-less Struct Values (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A045 | `FieldLessStructValue` | error | a field-less struct used as a value (literal, binding, parameter, return, field, `self` receiver) |

A045 rejects *values* of a struct with no fields. Such a struct occupies zero bytes, so there is no memory region to hold, copy, or reason about one of its values: codegen's frame layout allocates a struct slot only when the size is greater than zero, while struct-literal lowering unconditionally requires one, and a binding or parameter that survives is lowered as a pointer into nothing. The rule covers the struct literal in every expression position, the declared type of a `let` or of a `const` at function or module scope, function/method/`external fn` parameters (including `_: E`) and return types, struct fields, and a `self`/`mut self` receiver declared on such a struct — looking through array nesting at any depth, since an array is zero-sized exactly when its element type is.

Rejecting a field-less struct as the type of a *field* is what closes the hole: a struct all of whose fields are zero-sized would itself be zero-sized, so forbidding a zero-sized field collapses that composition into the base case. In an accepted program a struct is therefore zero-sized if and only if it has no fields, which lets the predicate be `fields.is_empty()` plus array recursion — no transitive size computation, no visited set, no cycle handling. With every value-introducing position rejected, assignments, reads, and method calls on such values need no checks of their own (each requires a binding, parameter, or field that is already rejected), so a program reports one diagnostic per offending declaration rather than one per use. A module-scope `const` is checked here in its own right. It was never left to A032, which once rejected *every* top-level `const` as not yet implemented: a closure resting on a gate for an unimplemented feature goes silently incomplete the day that feature lands — as it has, now that module-scope `const` is supported and A045 is the rule that refuses a field-less one.

*Declaring* a field-less struct stays legal. A field-less struct with associated functions is the supported method-namespace idiom (`E::helper()`) and compiles unchanged; the `self` receiver is rejected because once no value of the struct can exist the method is uncallable by construction, and the fix — dropping `self` — produces exactly that idiom. `external fn` signatures are checked for their ABI surface rather than for the closure (A024 rejects a call to an *unbound* extern outright, and a bound extern's declared parameter and return types are themselves in scope above, so no field-less value flows through either). One documented non-scope: generics, since a type parameter never resolves to a struct, so a generic signature (`fn id T'(x: T) -> T`) is outside the predicate — nothing is missed by that today, because the compiler does not monomorphize and A051 rejects a generic declaration before code generation, so there is no instantiation at a field-less struct to check.

### Spaced Negative Literals (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A046 | `SpacedNegativeLiteral` | error | a unary minus applied to a numeric literal is written apart from the digits (`- 128`) instead of glued (`-128`) |

A046 requires that a unary minus applied to a numeric literal be written against the digits. `-128` is one token: the lexer folds the sign into the digits, and the literal is ranged and lowered as the negative number it spells. `- 128` is not a literal at all — it is a `Neg` over the bare literal `128`, which every later rule measures on its own. That is what made the same value compile or fail on a space: at `i8`, `- 100` was accepted (`100` fits) while `- 128` was rejected as "literal `128` is out of range", a diagnostic about a value the author never wrote and a limit `-128` does not exceed. Every signed minimum was unreachable in that spelling and only in that spelling. Rather than teach the range check to look through a negation, the rule removes the second spelling, leaving one canonical way to write a negative literal — the same readability argument A033 makes for combined unary operators.

The predicate lives in `walker::separated_negated_literal` and is shared with A022, which skips exactly the literals A046 claims (see above). Separation is measured on offsets, not on source text: a `PrefixUnary` node starts at its operator, so the glued spelling is the only one whose digits begin at `offset_start + 1`; a space, several, a newline, and a line comment are all the same offence. A literal whose own text carries a sign is excluded, because that is the grammar's eager lexing of `--42` / `- -42` and belongs to A033 — advising the glued form there would recommend a spelling A033 rejects.

Negating anything that is not a literal stays legal (`- x`, `- g()`): there is no token to glue the sign to and so no second spelling to choose between. Binary subtraction (`a - 1`, `a-1`) has a left operand, is never a `PrefixUnary`, and is never seen. Two documented non-scopes: `~ 5` and `! x`, since only `-` is folded into a literal by the lexer and so only `-` has a whitespace-dependent alternative to remove; and `-(128)`, whose operand is a parenthesized expression rather than a literal — it cannot be closed up into a token, A022's reading of it is unchanged, and peeling the parentheses would demand a rewrite the syntax does not offer.

### External Write Through an Immutable Argument (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A047 | `ExternMutArgument` | error | a compound argument at a `mut` `external fn` parameter whose root binding is not declared `mut` |

A047 requires that a struct or array argument landing on a `mut` `external fn` parameter be rooted at a `mut` binding. A linked external shares the caller's single linear memory, so a compound argument is not copied across the call at all: the caller hands over a raw pointer into its own frame, and the foreign body reads and writes the caller's bytes directly. `mut` on the declaration is the statement that it may store through that address, and the linker checks the claim against the merged body. That makes this the one place a write to a binding is invisible in Inference source — the store lives in a `.wasm` the type checker never reads — so the call site has to carry the statement instead, exactly as it would for an assignment written out in full.

Four conditions decide the report: the callee resolves through `ExternIndex` to an `external fn` declaration; that declaration's parameter at the argument's position is `mut`; the parameter's declared type passes a *region*, meaning an array at any depth or a name that resolves to a struct; and the argument is not rooted at a `mut` binding. Correspondence is positional — `call_args[i]` is declaration parameter `i` whether or not the call labels its arguments, since nothing in the pipeline reorders by label — and a call whose arity does not match the declaration is a type error reported before analysis runs.

An enum is out of scope because it lowers to a bare `i32` tag, and so is every scalar: neither passes a region, which is what keeps the documented `external fn store_at(mut ptr: i32, ..)` idiom untouched. The region predicate deliberately does not mirror codegen's own compound test, which is private to `inference-wasm-codegen` — a crate this one does not and must not depend on — and it carries no field-less-struct carve-out, because A045 already rejects a field-less struct as an `external fn` parameter type at any array depth; a future relaxation of A045 must revisit it.

Resolution is scope-aware, as in A024: an `external fn` may be declared at a file's top level or inside a `spec`, the two may share a name, and each call is measured against the declaration visible from where it stands. Mutability is read from the argument's *root* binding, so `p`, `p.inner`, `arr[i]` and `(p)` are all judged by the binding they reach into — a projection of a `mut` binding is memory that binding's own declaration already says may change. An argument rooted at no binding at all (a compound literal, the result of a call, a draw) is reported rather than silently accepted, but it is never the only diagnostic such a program gets: A012, A016 and A014/A039 already reject those shapes as arguments, so this half of the rule is defense in depth.

### String Values (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A048 | `StringNotSupported` | error | a `string` value: a string literal, or `string`/`String` as the type of a binding, parameter, return, or struct field |

A048 rejects every position at which a string value could be introduced. `string` and `String` are root-scope builtin type names, so every annotation that spells one type-checks — and nothing after the type checker can act on it. There is no layout for a string in linear memory, so frame layout has no byte size to give one; there is no WebAssembly value type to pass one in, so a signature carrying one has nothing to lower to; and there is no term for a proof to describe one with. The three failure modes that produced were an abort on the literal, an abort one layer earlier in the byte-size computation that lays out a frame or a struct, and a clean unsupported-type error on a signature — none of them a diagnostic anyone could act on.

Covered: a string literal in every expression position; the recorded type of a `let` or of a `const` at function or module scope; a function, method, or `external fn` parameter, including `_: string` and a bare positional `string`; a function, method, or `external fn` return type; and a struct field — with array nesting looked through at any depth, since an array of strings is exactly as unrepresentable as a string and an array type is never a value position on its own. Reporting is per offending construct, so `let s: string = "hi";` reports twice: the annotation and the literal are two separate things to remove. A module-scope `const` is checked in its own right, for the reason A045 records.

The type name is kept and the values are rejected, so an author who writes `string` is told the feature is not implemented and what to model text with instead — a `[u8; N]` with its bytes written as numbers, or an enum tag when the value is one of a fixed set — rather than being told `string` is an unknown type. Type positions are read from the annotation as written rather than from the resolved struct table, because the predicate is a builtin type kind that `TypeInfo::from_type_id` decides on its own; the binding half reads the type the checker recorded, which is the resolved one. One documented non-scope: the `self` receiver, whose type is the enclosing struct. `spec` bodies are covered — a spec function is lowered to a real WebAssembly function in proof mode and reaches the same expression lowering — and the proof translation's own rejection covers a string literal in an *assertion term*, which is a different path. The rule is a gate on an unimplemented feature: the day strings are implemented, it is deleted whole.

### Unit Values (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A049 | `UnitAsValue` | error | a `()` value: a unit literal outside the two exempt statement forms, or `()` as the type of a binding, parameter, or struct field |

A049 draws the line between the *absence* of a value and a *value of nothing*. The first is the point of the unit type and is implemented: a function whose return type is `()` or omitted returns nothing, and code generation gives it an empty result list. The second is a declaration that cannot be honoured — a unit value carries no information, so it occupies no bytes and has no WebAssembly type. A parameter declared `()` is given no argument slot to arrive in, a binding of it has nothing to store, an array of it has no element size for frame layout to compute, and a struct field of it has no offset that means anything.

Covered: a unit literal, the recorded type of a `let` or of a `const` at function or module scope, a function/method/`external fn` parameter (including `_: ()`), and a struct field — arrays peeled at any depth. The type has one spelling, `()`: `unit` is a reserved word the parser refuses before analysis runs. **The return type is not covered**, because it is the one place unit means something. Two statement forms are exempt: a unit literal as the whole expression of a `return` or of an expression statement, parentheses peeled. That exemption is load-bearing rather than cosmetic — the parser synthesizes a unit literal for the missing expression of a bare `return;`, so a rule that rejected the literal unconditionally would reject every void function ever written. The exemption reaches the root and nothing below it, so `f(())` is still reported.

The repair the message offers follows the position, on the pattern A047 uses: a declaration is repaired by editing or deleting the declaration, while an expression standing where a value was required has no declaration to edit, so the same advice would send the author looking for one that is not there.

The rule generalizes a judgement the linker already makes on the extern path alone, where lowering an `external fn` signature fails for a parameter whose value type comes back empty. A049 applies it to every function and to the other carrier positions and moves it from link time to analysis; the link-time check stays in place as defence in depth, which is why "has no value representation" is the phrase both use. `spec` bodies are covered for A048's reason. The binding half reads the type the checker recorded rather than the raw annotation: lowering is total, so a `let` with no type child is given a synthesized unit type node — unreachable from a clean parse, because the grammar requires `: type`, but a rule reading the raw annotation would be one grammar relaxation away from rejecting every binding in the language.

### Unnamed Parameters (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A050 | `UnnamedParameter` | error | a parameter of a function with a body declared as a bare positional type (`fn f(i32)`) rather than `name: T` or `_: T` |

A050 requires a parameter of a defined function to be written with a name or with `_`. The grammar admits three spellings, and on a function with a body the bare positional type says strictly less than `_: T` while occupying the same slot: it binds nothing, so the body has no name to read the value through; it cannot be labelled, so a call site that names its arguments has nothing to name it by; and where `_: T` is a deliberate declaration that the parameter exists and is not read, a bare `T` states nothing at all. It is also the grammar's fallback arm, which is what lets a forgotten annotation misparse — `fn f(x)` is a parameter whose *type* is `x`, not a parameter named `x`. Removing the weaker of two spellings for one concept is the direction A033 and A046 already take.

The check is a declaration walk over free functions, struct methods, `spec` functions, and methods of a struct declared inside a `spec`. The index counts the declared parameters from zero with a `self` receiver excluded, so `fn m(self, i32)` reports parameter 0 — the number the type checker already uses when it talks about an argument of that method, since the parameter lists those messages index into are built with the receiver filtered out. A method is rendered `Struct::method`. `external fn` is a documented non-scope: an extern declares an ABI signature with no body to read a parameter in, so a positional type is a complete statement of it, and it is the spelling the corpus uses. It is nonetheless the wrong form on an extern whose linked body *writes* through a parameter, because `mut` is a field of a named parameter alone and an unnamed one cannot carry the write-set contract A047 checks — a recommendation the rule does not enforce, since a read-only extern is a fine use of the bare form. Unlike A048 and A049, this rule is not a gate on an unimplemented feature: `_: T` is supported, and the bare form is rejected because one spelling for the concept is better than two.

### Generic Code (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A051 | `GenericNotSupported` | error | a `fn` declaring type parameters (`fn id T'`), or a type application (`Q i32'`) written as a type or standing in expression position |

A051 refuses generic code before code generation. The type checker handles generics in full — at each call site it infers a type argument from the arguments it was given and checks the body against it — and nothing carries that substitution any further. The compiler does not monomorphize, so a type parameter arrives at code generation still standing for no type at all: no layout to size a frame slot with, no WebAssembly value type to pass a value in, no term for a proof to describe one with. A type *argument* is worse off still, because no type declaration in the language accepts one: a struct, an enum and an `external fn` each declare a bare name, and only a function binds a type parameter, so `Q i32'` names no declaration at all.

What that produced before the rule was three outcomes, and only the first was a failure. A binder appearing in a lowered type reached an unsupported-type refusal with no location, because signature lowering sees a type node and no enclosing type parameters and so cannot tell `T` from a misspelled type name. A binder appearing nowhere lowered — `fn h T'(x: i32)`, `pub fn main T'()` — was emitted, exported, and in proof mode shipped a complete obligation with the binder discarded, while being uncallable from Inference: with the binder absent from the parameter list nothing can be inferred, so the type checker refuses every call. And a binder shadowing a declared type was read one way by the type checker and the other by code generation, producing a program that exits 0 and emits a module WebAssembly validation rejects.

Covered: a `fn` declaring type parameters — free function, struct method, `spec` function, or method of a struct declared inside a `spec` — as one finding per declaration caretted on the first binder; a type application as a function/method/`external fn` parameter or return type, as a struct field, or as the declared type of a `let` or of a `const` at function or module scope; and a type application in expression position at any depth, which is why the expression half is a recursive descent rather than a pass over statement roots — `(Q i32');` puts the type inside a parenthesization. Arrays are looked through at any depth, one finding on the annotation that carries the element. The declaration predicate is the declared binders and nothing else: no reachability filter and no entry-point carve-out, since each candidate narrowing leaves one of the three outcomes above standing. Reporting anchors on declarations and annotations, never on call sites, on the principle A045 states; where a declaration is both (`fn g T'(p: Q T')`) the two findings are separate, because the binder and the application are two different edits. `spec` bodies are covered for A048's reason. The rendered spelling comes from the arena rather than from the type the checker recorded, whose rendering puts a tick on the base as well (`Q' i32'`) — a spelling the grammar rejects — and drops the arguments when it peels array nesting.

Function types (`fn(i32) -> i32`) are refused for their own reason, with or without a type parameter in them, and this rule does not claim them.

Only the declaration half is a gate on an unimplemented feature, and it is deleted the day monomorphization lands, which is tracked in issue #76. **The type-application and expression-position halves survive that day** and must not be deleted with it: no type declaration accepts type arguments whether or not functions can be monomorphized. The architecturally correct home for that half is the type checker's own validation of a written type; A051 is the gate until it moves there.

### Constant Arithmetic Overflow

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A052 | `ConstantArithmeticOverflow` | error | an operation whose operands fold to constants and whose result leaves the type it is performed at |
| A059 | `ConversionAlwaysTraps` | error | a checked `as` conversion that can lose a value, whose operand folds (literals, function-body `const`s) to a constant outside its target |

`+`, `-`, `*` and unary `-` trap when their result leaves the operand type, so an operation whose operands are known before the program runs and whose result does not fit is not a value at all: it is a trap taken on every run that reaches it, and no `assume`, envelope or specification can recover a result the type cannot hold. Reporting it here is the difference between a diagnostic naming the expression and a program that stops at a machine instruction.

What folds: literals, the `const` bindings of the same function body, parentheses, arithmetic-mode annotations, nested arithmetic, and `as` conversions — the latter the way the type checker evaluates one in a module constant: to the operand's value when the target holds it, to its wrap under `wrapping(...)`, and to nothing under the checked mode. A `let` binding does not — it names a variable, and a rule that folded one would report a value the language does not promise stays put — and neither does a call, which the annotation does not reach into either. A body's `const` bindings are collected into one flat map because they share one flat namespace: A041 rejects a body declaring a name twice, in disjoint blocks included, and the type checker rejects a body local that shadows a parameter, so a name in that map names exactly one binding wherever it is read.

An operator inside a `wrapping(...)` is exempt, and its region folds **modularly** rather than not at all: after this rule `wrapping(2147483647 + 1)` is the only way to write a constant that wraps, so the fold looks *through* the annotation and hands the wrapped value to whatever encloses it. Under a checked region the opposite holds — an operation whose result leaves the type folds to nothing, because there is no such value for an enclosing operation to use, which is also what makes a chain report its innermost overflow once instead of at every level above it.

A022 owns a literal that does not fit the type it is measured at, and this rule folds nothing that contains one, so `let x: u8 = 300 + 1;` is one finding, A022's, about `300`. The handoff reads `walker::literal_leaves_range` rather than restating the comparison, the convention A044 and A046 already use. Everything the fold does produce is therefore in range, which is what lets the message tell a reader that both operands fit the type and the operation does not — the clause that keeps it from reading as a second complaint about an operand. The expression is rendered from the arena, so `const max: i32 = 2147483647; return max + 1;` is reported as `max + 1` with `2147483647` and `1` given as the folded operand values; rendering only the folded form would show an expression nobody wrote. The wrapped result appears only in the remedy: under a default that traps, saying the type "holds" it would be false.

A `forall`-quantified specification function's body, and an unquantified one's, are turned into obligation **terms** and never lowered — code generation emits no instruction for either, in either mode, and a term's `+` is the machine's modular operator with no trap in it. The finding this rule states is false of them, so they are skipped. The line is the body's own quantifier, keyed the way the proof-mode rules key theirs and never lexical containment in `spec { }`: an `exists`/`unique` body *is* compiled and reduced, so it is examined like any other, and so is a function outside the `spec` block that a specification merely calls. Marking a retained body's arithmetic `wrapping(...)`, which the reachability rules require of it anyway, folds it modularly and silences this rule for the same reason it does everywhere else.

The overflow the checked-arithmetic work opened with — a fixed-point multiply whose product leaves `i64` — is **not** one of this rule's findings. Its operands are parameters, nothing folds, and that overflow is the emitted guard's to catch at run time.

A059 is the same finding for a conversion. An `as` that can lose a value — a narrower target, or a change of sign that can drop a value — traps under the checked mode on an operand its target cannot hold, so one whose operand folds to such a constant traps on every run that reaches it. The rule runs on A052's walk with A052's fold (`for_each_checked_node` and `Folder`, shared rather than copied), so the two examine the same bodies and skip the same specification bodies, and one mistake is one finding: `(A + B) as u8` whose sum overflows is A052's alone, since the sum folds to nothing, and an operation over a conversion that traps is not reported by A052 either. `wrapping(A + B) as u8` converts the wrapped sum, which A059 reports when it does not fit. The message names the operand as written and the constant it folds to, states that the constant is a value of its own type, and offers `wrapping(...)` with the value it computes. A conversion that cannot lose a value is never a candidate. The operand folds exactly as far as A052's fold reaches — literals, the function body's own `const` bindings and arithmetic over them — so not every constant operand is caught: a module-scope constant is not folded, and `A as u8` with a module-scope `const A: i32 = 300;` is left to the conversion's run-time guard.

### Arithmetic-Mode Annotations

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A053 | `ArithModeGovernsNothing` | error | a `checked(...)` or `wrapping(...)` with no `+`, `-`, `*` or unary `-` at an overflowable type, and no lossy `as`, inside it |
| A054 | `ArithModeChangesNothing` | warning | an annotation naming the mode already in force where it is written |

`checked(e)` and `wrapping(e)` say how the `+`, `-`, `*`, unary `-` and lossy `as` conversions written *between their own parentheses* treat a result that does not fit its type. A conversion that cannot lose a value, such as `x as u64` on a `u32`, is not among them. Two ways to write one that does nothing, split by severity because they are different mistakes.

A053 is the typo: nothing inside the annotation is an operator it could govern. Two shapes account for nearly all instances and the message names both, because neither is visible from the site the rule fires on. A **call** — `wrapping(mix(s))` annotates the call, and the annotation does not reach into `mix`'s body, which is the mistake authors of hashes, mixers and pseudo-random generators make most often. And a **glued negative literal** — `-2147483648` is one token carrying its own sign rather than a negation applied to a value, so `wrapping(-2147483648)` governs nothing; the detached spelling is a negation, and A046 rejects that spelling for its own reasons. Two wordings, because a `wrapping(...)` that governs nothing is inert while a `checked(...)` that governs nothing reads as a guarantee no guard backs. An error rather than a warning: the annotation is somewhere other than where it was meant to go, and no default makes it right.

A054 is the redundancy: the mode the annotation names is already the mode in force. It is a **warning** because which spelling is redundant is decided by the language's default, so the same source is redundant under one default and meaningful under the other; a hard error there would break source the previous release taught people to write, with no deprecation window. This is the position rustc takes on `unused_attributes`, and languages whose opt-out is an operator (`+%`, `&+`) have no such rule at all, because such a spelling cannot be redundant. The comparison is against the **enclosing** effective mode, never the default alone, so `checked(a * wrapping(b + c))` is redundant nowhere: the outer annotation changes the `*` and the inner restores wrapping inside the region the outer made checked. A stack of same-mode annotations reports its outermost member and stops — the convention A048 and A049 already use for nested array annotations. An annotation A053 owns is skipped, through the same containment predicate both rules read, so the handoff cannot drift.

Both rules read one definition of which operators an annotation governs, and so does code generation's guard classifier, so what a rule calls a governed operator and what the emitter puts a guard on are one set. The definition is assembled in one place, `TypedContext::governed_operator` in `inference-type-checker`, which every rule and the emitter ask, from pieces each kept where it can see what it needs: `GuardedOp` in `inference-ast` names the operators; `AstArena::guarded_operator`, beside it, turns an arithmetic node into a `GuardedOp` and its operand; `NumberType::has_operator(GuardedOp)` decides whether a type has that operator at all — the one asymmetry being unary `-`, which an unsigned type does not have, so `wrapping(-x)` at a `u32` is a type error rather than an operator to govern; and the `CastKind` the type checker recorded decides whether a conversion is governed, which only a narrowing one is. The answer carries the type the operator reads and the type its result has to fit, which differ only for a conversion, so no rule measures a conversion's result against the range it came from. A rule that counted an operator the emitter never guards would call an annotation meaningful on the strength of arithmetic that does not exist.

### Target Limits (errors)

| ID | Struct | Severity | What it checks |
|----|--------|----------|----------------|
| A055 | `ParamWordsExceeded` | error | at the `spacewasm` target, a function's lowered signature declares more than 255 four-byte parameter words |

A055 is the rule that reads the build target, from `AnalysisOptions::target`. SpaceWasm's interpreter counts a function's parameters in four-byte words — two for `i64` and `u64`, four for `i128` and `u128`, one for any other type, a struct or an array being passed as its address — and keeps the count in a single byte, so it refuses to load a module whose function declares more than 255. The post-link conformance check in `inference-target-conformance` has always refused such a module, naming the WebAssembly function; this rule asks the same question of the source, reports it on the declaration's parameter list, and itemizes where the words went: each parameter type's count and cost, a `self` receiver, and the hidden pointer a struct, array or 128-bit integer result is written through. Every other target sets no such limit, and the rule is silent for it.

The count mirrors code generation's signature lowering rather than calling it, since that lowering lives in `inference-wasm-codegen`, a later phase. `param_words` exports the count for the differential test in `inference-tests`, which holds it to the parameter words the conformance checker reads off every function of every corpus module built for the target, and to the words in the checker's own refusal at the boundary. The functions measured are the ones a compile-mode artifact defines: top-level functions and struct methods, not a `spec`, which a compile-mode build strips, and not an `external fn`, which is an import. A function a linked module brings into the artifact has no declaration here, and the post-link check is what measures it.

## Diagnostic Output Format

```
<line>:<column>: <severity>[<rule_id>]: <message>
```

All diagnostics are sorted by source location (line, then column) before display. Messages follow a `what; why; how` structure separated by semicolons.

Example output for two violations:

```
1:5: error[A001]: break statement is only valid inside a loop body; if you intended to exit the function, use 'return'
3:10: error[A002]: break statement is not allowed inside a 'forall' block; break would interfere with the path exploration required for formal verification; move the break outside the 'forall' block
```

## Usage

```rust
use inference_analysis::{analyze, errors::{AnalysisErrors, AnalysisResult}};
use inference_type_checker::typed_context::TypedContext;

fn run(ctx: &TypedContext) {
    match analyze(ctx) {
        Ok(result) => {
            // Compilation can continue. result.warnings() and result.infos()
            // may still contain non-fatal findings.
            if result.has_findings() {
                eprintln!("{result}");
            }
        }
        Err(errors) => {
            // At least one hard error. errors.errors() is guaranteed non-empty.
            // errors.warnings() and errors.infos() may also be populated.
            eprintln!("{errors}");
            std::process::exit(1);
        }
    }
}
```

The orchestration layer in `core/inference/src/lib.rs` wraps this call and re-exports `analyze()` as part of the public compiler API.

## How to Add a New Rule

1. Create `src/rules/my_rule.rs` using the `rule!` macro (copy an existing simple rule such as `break_outside_loop.rs` as a starting point).
2. Add `pub mod my_rule;` to `src/rules/mod.rs`.
3. Add `&MyRule` to the slice in `all_rules()`.
4. Add a matching `AnalysisDiagnostic` variant to `errors.rs` with `rule_id()` returning the new ID.
5. Update the integration test in `lib.rs` (`rule_ids_match_diagnostic_rule_ids`) to include the new variant.
6. Add the rule to the catalog in `src/lib.rs`'s module documentation, under the family it belongs to.
7. Add a row to the rule table of that family above, and a row to the test-file table below.
8. Add `tests/src/analysis/rules_aNNN.rs` in `inference-tests` and declare it in `tests/src/analysis/mod.rs`.
9. Add the rule to `book/src/static-analysis.md` — a row in its family table, a paragraph stating the argument for it, and the counts at the head of *Current Rules*, which are re-derived from `all_rules()` rather than incremented — and extend the `A001`…`ANNN` range in `book/src/the-language-server.md`.
10. Add a `CHANGELOG.md` entry under *Analysis*, ending with the new `all_rules()` count.
11. If a code generation backstop names the id in a `rule:` field, add the id to `NAMED_ANALYSIS_RULES` in `core/wasm-codegen/src/errors.rs`; a test pins that list against the sources in both directions.

Rules that need scoping logic beyond `loop_depth` and `nondet_depth` can implement a custom traversal. See `InfiniteLoopWithoutBreak` (`src/rules/infinite_loop_without_break.rs`) for an example: it uses `for_each_function_body()` directly and provides its own recursive descent so that `break` inside a nested loop is not counted as a break for the outer loop.

## The Shared Walker

`walk_function_bodies()` drives traversal for most rules. It visits every statement in every function body (including struct methods, spec functions, and module-level functions) in pre-order and calls a `dyn FnMut` visitor with two arguments:

- `StmtId` — the current statement
- `&WalkContext` — read-only snapshot of traversal state:
  - `loop_depth: u32` — incremented when entering a `Loop` body, decremented on exit
  - `nondet_depth: u32` — incremented when entering a non-det block, decremented on exit
  - `nondet_block_kind: Option<&'static str>` — label of the innermost non-det block (`"forall"`, `"exists"`, `"assume"`, or `"unique"`)

Using `dyn FnMut` instead of a generic parameter avoids monomorphization cost when the number of rules grows.

The walker module also exposes several type-inspection helpers used by multiple rules:

- `array_nesting_depth(kind)` — returns how many array layers deep a type is (`[[i32; 3]; 2]` → 2, `i32` → 0)
- `has_compound_fields(ctx, kind)` — returns true if a struct or array type contains fields that are themselves structs, arrays of structs, or multidimensional arrays; used by A026, A027, and A028
- `fieldless_struct_name(ctx, kind, module_path)` — returns the bare name of the field-less struct a type is, or is an array of at any depth; resolves all four type carriers (canonical `Struct`, bare `Custom`, and both `::`-qualified forms) so a same-named struct in another file is not picked up by its bare name; used by A045
- `is_compound_return_call(arena, expr_id, ctx)` — returns true when an expression is a function call that returns a compound type (struct or array); used by A016, A017, and A018
- `separated_negated_literal(arena, expr_id)` — returns the numeric literal a `-` is applied to but written apart from, measuring separation on offsets rather than source text; used by A046, which rejects the spelling, and by A022, which skips exactly those literals so the two cannot drift apart
- `innermost_element(kind)` — returns the element type at the bottom of any array nesting (`[[i32; 2]; 3]` → `i32`), and a non-array kind unchanged; used by A048 and A049, which ask their question of the element and report the annotation that carries it once rather than once per layer

The position strings the value-rejecting rules name in their messages (`"a struct literal"`, `"the type of a parameter"`, …) live in `src/rules/position.rs` so A045, A048 and A049 cannot drift into naming the same position two ways. The values are asserted by the message tests, so they must not change without those.

## Testing

Unit tests live alongside each source file in `src/`. The integration test `rule_ids_match_diagnostic_rule_ids` in `lib.rs` asserts that:
- The number of registered rules equals the number of `AnalysisDiagnostic` variants.
- Each rule's `id()` matches the `rule_id()` of its corresponding diagnostic variant.

End-to-end tests that compile `.inf` source and assert on diagnostic output live in `tests/src/analysis/` (part of the `inference-tests` crate). Run them with:

```
cargo test -p inference-tests analysis
```

Test files are organized by rule group:

| File | Rules covered |
|------|---------------|
| `rules_a006_a011.rs` | A006–A011 (uzumaki, missing return, lint warnings) |
| `rules_a012_a022.rs` | A012–A022 (codegen restrictions, literal range) |
| `rules_a023.rs` | A023 (uzumaki in reassignment) |
| `rules_a024.rs` | A024 (extern function calls) |
| `rules_a025.rs` | A025 (uninitialized variable) |
| `rules_a026_a028.rs` | A026–A028 (nested compound depth, uzumaki on nested structs, uzumaki on struct arrays) |
| `rules_a029_a030.rs` | A029 (compound literal in compound assign), A030 removal acceptance tests |
| `rules_a031.rs` | A031 (unsupported compound return expression) |
| `rules_a032.rs` | A032 (`const` inside a `spec` block; module-scope `const` accepted) |
| `rules_a035.rs` | A035 (direct and mutual/indirect recursion) |
| `rules_a036.rs` | A036 (cumulative stack depth exceeded) |
| `rules_a037.rs` | A037 (constant array index out of bounds) |
| `rules_a038.rs` | A038 (uzumaki on compound struct field) |
| `rules_a039.rs` | A039 (struct uzumaki passed as function argument) |
| `rules_a040.rs` | A040 (uzumaki as compound element of an array literal) |
| `rules_a041.rs` | A041 (duplicate function-local name across sibling blocks) |
| `rules_a042.rs` | A042 (non-deterministic construct outside a `spec` declaration) |
| `rules_a044.rs` | A044 (shift count literal out of range) |
| `rules_a045.rs` | A045 (field-less struct values) |
| `rules_a046.rs` | A046 (unary minus separated from the literal it negates) |
| `rules_a047.rs` | A047 (compound argument at a `mut` `external fn` parameter) |
| `rules_a048.rs` | A048 (`string` values) |
| `rules_a049.rs` | A049 (unit values) |
| `rules_a050.rs` | A050 (unnamed parameter on a defined function) |
| `rules_a051.rs` | A051 (generic declarations and type applications) |
| `rules_a052.rs` | A052 (constant arithmetic that overflows its type) |
| `rules_a053.rs` | A053 (arithmetic-mode annotation with nothing to govern) |
| `rules_a054.rs` | A054 (arithmetic-mode annotation that changes nothing) |
| `rules_a055.rs` | A055 (parameter words over SpaceWasm's limit), and the differential test that holds its count to the words code generation emits |
| `rules_a056.rs` | A056 (dynamic array index not proven in bounds) |
| `rules_a057.rs` | A057 (assert that always fails) |
| `rules_a058.rs` | A058 (static data that does not fit the memory), A036 against a stack constant data shrank, and following each finding's help |
| `rules_a059.rs` | A059 (checked conversion of a constant its target cannot hold) |
| `rules_a060.rs` | A060 (unary operator applied to an uzumaki) |
| `walker_tests.rs` | `walk_function_bodies`, `WalkContext` depth tracking |

## Dependencies

| Crate | Role |
|-------|------|
| `inference-ast` | AST arena types, node kinds, `Location` |
| `inference-type-checker` | `TypedContext` input to every rule |
| `inference-compiler-interface` | `TargetName`, the build target A055 reads, and `FRAME_ALIGNMENT`, the frame rounding A036's estimate uses |
| `inference-fn-key` | `FnKey` — shared canonical function identity used to key the call graph |
| `thiserror` | Derive `Error` for `AnalysisDiagnostic` |

## Current Limitations

1. The walker visits all statements but does not expose expression-level traversal. Rules that need to inspect expressions must do their own descent.
2. Rules are executed sequentially on a single thread. The infrastructure is designed for parallel execution (rules are `Send + Sync`) but parallelism is not yet enabled.
3. `AssignToImmutable` and `VariableShadowed` remain in the type checker because they depend on scope state that the type checker tracks but the analysis pass does not replicate.
4. Nested compound type support (A026) limits nesting depth to one level. Structs whose fields are structs or arrays of structs are permitted; structs whose fields contain further nested structs or arrays-of-structs are rejected. This bound matches what the code generator can lower.
