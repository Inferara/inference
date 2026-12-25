# Function Calls Lowering

This document describes how Inference function calls are compiled to WebAssembly `call`
instructions, covering the forward-reference pre-scan, the interlock between parameter
indices and body-local indices, the call lowering pipeline (including method and associated
function calls), drop emission rules, and known limitations.

## Prerequisites

Readers should be familiar with:

- The WebAssembly binary format — specifically function indices, type signatures, and the
  `call` instruction (see
  [WebAssembly spec, section 5.4.1](https://webassembly.github.io/spec/core/binary/instructions.html))
- Inference function syntax (see
  [Inference Language Specification](https://github.com/Inferara/inference-language-spec))
- The overall compilation pipeline described in `core/wasm-codegen/README.md`
- Local variable lowering described in `docs/local-variables-lowering.md`

## Why Forward References Require a Pre-Scan

In WebAssembly, the `call` instruction takes a function index — an integer that identifies
the callee by its position in the WASM function section. The function section is ordered by
definition order in source.

Inference allows forward references: a caller can appear before its callee in the source
file. A single-pass compiler that emits `call` instructions as it encounters calls would
not yet know the index of a callee defined later.

The compiler solves this with a three-stage index registration pass in `lib.rs`
(`register_function_indices`). Importantly, **imported functions occupy the lowest indices
first**, so all local-function indices must be offset by the import count.

### Stage 0 — Import reservation (`register_imports`)

`external fn` declarations bound to a source module via `use … from <module>` are
emitted as WASM function imports. They are registered before any local function so
they occupy indices `0..N`. `set_local_func_base(N)` then seeds the local-function
index counter past the imports.

```text
register_imports(arena, externs, ctx)
    extern_import_idx[def_id(sum)] = 0   (import at index 0)
    extern_import_idx[def_id(neg)] = 1   (import at index 1)
    returns N = 2  (import count)

set_local_func_base(2)                   (locals now start at 2)
```

The map is keyed by the declaring `DefId`, not by the extern's name: whether a
declaration is bound, and to which module, is a property of that declaration
rather than of the name it happens to use, and two files may declare the same
name and bind it to different modules. `register_imports` reads the binding
through `ctx.extern_origin_by_decl`, which answers `None` for a declaration no
`use … from` clause binds; such a declaration is skipped and reserves no import.

Each entry also carries the module path of the file the declaration is written in.
That is the scope a struct or enum named in the declared signature is resolved
from, because that is the scope the name was written in: an extern in a sibling
file may name a type only that file declares, and lowering its signature from the
entry file's scope would fail to resolve a name the program does define.

### Stage 1 — Top-level function registration (`build_func_name_to_idx`)

Local top-level functions are assigned indices starting at `N` (the import count
returned by Stage 0, passed as `base_idx`):

```text
build_func_name_to_idx(arena, func_def_ids, ctx, base_idx=N)
    func_name_to_idx["foo"] = N+0, ["bar"] = N+1, ...
```

### Stage 2 — Method registration (`build_method_name_to_idx`)

Struct methods are indexed under mangled names (`"{StructName}.{method_name}"`) starting
after all top-level functions:

```text
build_method_name_to_idx(arena, method_defs, ctx, base_idx=N+toplevel_count)
    func_name_to_idx["Point.new"]       = N + toplevel + 0
    func_name_to_idx["Point.translate"] = N + toplevel + 1
    method_mangled_names[("Point", "new")]       = "Point.new"
    method_mangled_names[("Point", "translate")] = "Point.translate"
```

All three stages run before any body is compiled, so all callee names resolve correctly
regardless of definition order in the source file and regardless of whether the callee
is an import or a local.

### Diagram

```text
register_function_indices
        |
        +---> register_imports(externs)                // Stage 0
        |         extern_import_idx[def_id(sum)] = 0, ...
        |         returns N = import_count
        |
        +---> set_local_func_base(N)                   // seeds func_idx = N
        |
        +---> build_func_name_to_idx(func_def_ids, base_idx=N)   // Stage 1
        |         func_name_to_idx["foo"] = N+0, ["bar"] = N+1, ...
        |
        +---> build_method_name_to_idx(method_defs, base_idx=N+toplevel)  // Stage 2
        |         func_name_to_idx["Point.new"] = N+toplevel+0, ...
        |         method_mangled_names[("Point","new")] = "Point.new"
        |
        +---> visit_function_definition(func_def_ids[0], None)  // "foo"
        +---> visit_function_definition(func_def_ids[1], None)  // "bar"
        +---> ...
        +---> visit_function_definition(method_def_ids[0], Some("Point"))  // "Point.new"
                  |
                  | lower_function_call / lower_extern_call can look up any index
                  | regardless of definition order or import vs local
```

## How Parameter Indices Interlock with Local Indices

WebAssembly represents function parameters as the first locals in a function body. A
function with signature `(i32, i64) -> i32` has:

- Local 0: first `i32` parameter
- Local 1: `i64` parameter
- Locals 2, 3, ...: additional locals declared in the body

A `u128` or `i128` parameter is two consecutive `i64` parameters, the low word first, and so
takes two locals (`x.lo` and `x.hi` in the name section). A call site passes it the same way:
lowering the argument leaves `[lo, hi]` on the operand stack. A function declared
`(x: u128, y: i32)` therefore has the WebAssembly parameters `(i64, i64, i32)`.

The compiler implements this by processing parameters first, before `pre_scan_locals`:

```text
visit_function_definition
        |
        +---> Process parameters: populate locals_map[param_name] = (0..param_count, vt)
        |         local_idx starts at 0 and increments for each param
        |
        +---> param_count = local_idx  (save watermark)
        |
        +---> pre_scan_locals(body, locals_map, local_idx)
        |         local_idx continues from param_count (no reset)
        |         body locals get indices param_count, param_count+1, ...
        |
        +---> Function::new(local_declarations)
                  only declares locals with index >= param_count
                  (params are implicit from the type signature)
```

This means that within `locals_map`, parameters and body locals share the same namespace
and can be accessed uniformly via `local.get <index>` — the WASM VM handles the
distinction transparently.

### Example

```inference
fn first_of_two(a: i32, b: i32) -> i32 {
    let tmp: i32 = a;
    return tmp;
}
```

`locals_map` after pre-scan:

- `"a"` → (0, I32)
- `"b"` → (1, I32)
- `"tmp"` → (2, I32)

`Function::new` receives only `[(1, I32)]` for `tmp` (index 2, but declared as count=1 of
that type). `a` and `b` are implicit from the type signature.

Generated body:

```text
local.get 0   ; a
local.set 2   ; tmp = a
local.get 2   ; tmp
return
```

## The Call Lowering Pipeline

Before emitting arguments or a `call` instruction, the compiler resolves which function to
call. This resolution is centralised in `resolve_function_callee`, which returns a
`ResolvedCallee` enum:

```text
ResolvedCallee
  ├── Function(name)                        — plain identifier call: foo()
  ├── AssociatedFunction { mangled_name, .. } — Type::method() syntax
  └── InstanceMethod { mangled_name, .. }    — receiver.method() syntax
```

For `AssociatedFunction` and `InstanceMethod`, the mangled name is formed by joining the
struct name and the method name with a dot (`"Point.new"`, `"Point.translate"`). This
matches the name inserted by `build_method_name_to_idx`, so the same `func_name_to_idx`
lookup works for all three callee kinds.

`lower_function_call` in `compiler.rs` handles the steps needed to emit a `call`:

```text
lower_function_call(fce, ctx)
        |
        1. resolve_function_callee → ResolvedCallee (name + optional receiver)
        |
        2. For InstanceMethod: push receiver (self pointer) as first argument
        |
        3. Lower remaining arguments in positional order
        |     for (label, expr) in fce.arguments:
        |         lower_expression(expr, ...)
        |     labels are ignored (WASM is purely positional)
        |
        4. Resolve callee index and emit call
              func_idx = func_name_to_idx[callee_name]
              func.instruction(&Instruction::Call(func_idx))
```

Argument labels (if present in source) are discarded at the WASM level because WebAssembly
has no concept of named arguments. Discarding them is safe because the type checker has
already validated argument count and — for a labelled call — that every argument is
labelled, that each label names a parameter of the callee, and that it names the parameter
declared at that same position. A label therefore never selects a parameter: it is checked
for agreement with the declaration, and lowering stays purely positional.

## 128-bit Results

WebAssembly 1.0 returns at most one value, and a `u128` or `i128` is two `i64` words, so a
function declared `-> u128` or `-> i128` declares an empty result list and takes a hidden
leading `i32` result pointer instead — the parameter slot a struct or array result uses, so
a method's receiver sits behind it at local 1. `return e` pushes the pointer, lowers `e` to
`[lo, hi]` (any expression is legal here, unlike a compound return), and stores the low
word at `+0` and the high word at `+8` with two `i64.store` at alignment 8.

Each function has one result class, `ResultClass::{None, One(ValType), WideSret,
CompoundSret}`, which decides its WebAssembly signature, whether its body ends in explicit
`return`s, and what `return` lowers to. The two pointer classes share the parameter slot
and nothing else: the 128-bit callees are registered in `func_wide_returns`, apart from the
compound maps, because a compound call needs a destination slot and may not stand alone,
while a 128-bit call is a scalar that may stand anywhere.

A caller of such a function — in any expression position, through any of the four callee
shapes — passes the address of its frame's **result staging region**, a 16-byte region
aligned to 8 that `compute_frame_layout` appends after every other slot
(`FrameLayout::wide_ret_offset`), then the receiver and the arguments, calls, and loads both
words straight back:

```text
local.get $__frame_ptr
i32.const <wide_ret_offset>   ; this and the i32.add are omitted when the offset is 0
i32.add
<receiver and arguments>
call $f
local.get $__frame_ptr
i64.load offset=<wide_ret_offset>
local.get $__frame_ptr
i64.load offset=<wide_ret_offset + 8>
```

One region serves every such call in the function, because no other call runs between a
call's store and its load: in `f(g(x), h(y))` the result of `g` is on the operand stack
before `h` writes the region. The region exists only when the body contains a call typed as
a 128-bit integer or a 128-bit `*`, `/` or `%` (below), so every other function keeps its
frame byte for byte; one that has it gets a frame — a `__frame_ptr`, a prologue and an
epilogue — even with no compound slot. It is 16 bytes, or 32 when the body divides. A
standalone `f(x);` passes the pointer and loads nothing. Analysis rule A036 charges the
region by the same questions, and A055 counts the hidden pointer as one parameter word.

### Synthesized 128-bit routines

A 128-bit `*`, `/` or `%` is a call too, to one of four functions the module synthesizes
(`wide_runtime.rs`): `__inf_mul128_u`, `__inf_mul128_s`, `__inf_divmod128_u` and
`__inf_divmod128_s`. A module carries a routine only when one of its bodies applies the
operator it implements, after every function derived from the source — specification
functions included — in that fixed order; a module that applies none of them is unchanged.
A routine is named in the `name` section and nowhere else: it has no export, no
shadow-stack frame, no entry in `frame_sizes` or `inference.checked`, and no source
identity. A program function whose own name starts with `__inf_` is refused
(`CodegenError::ReservedFunctionName`), in every mode, so no function shares a routine's
name. When modules are linked, the static linker keeps one copy of each routine for all of
them (see [Shared Routines](../../wasm-linker/README.md#shared-routines)).

Each routine takes `(a.lo, a.hi, b.lo, b.hi, out: i32)`. The operands are lowered first,
left then right, and the staging region's address is pushed last, so an operand that itself
multiplies, divides or calls a 128-bit-returning function has loaded its own result before
this call writes the region:

```text
<a> <b>                          ; [a.lo, a.hi, b.lo, b.hi]
local.get $__frame_ptr
i32.const <wide_ret_offset>      ; omitted, with the i32.add, when the offset is 0
i32.add
call $__inf_mul128_u             ; -> [overflowed: i32]; the product is at +0
if unreachable end               ; checked; `drop` under wrapping
local.get $__frame_ptr
i64.load offset=<wide_ret_offset>
local.get $__frame_ptr
i64.load offset=<wide_ret_offset + 8>
```

A division tests its operands before the call, under either arithmetic mode — division is
governed by neither: `if unreachable end` when the divisor is zero, and for an `i128`
quotient when the pair is `i128::MIN / -1`. `__inf_divmod128_*` returns nothing; it stores
the quotient at `+0` and the remainder at `+16`, and the site loads the pair its operator
asked for. `i128::MIN % -1` is `0` and does not trap.

A routine uses its own locals only and contains no `unreachable`. Given an `out` address
with 16 writable bytes for a product and 32 for a quotient and its remainder — which every
call site provides from its own frame — no operand values make it trap: its two division
instructions, one `i64.div_u` and one `i64.rem_u` on the one-word fast path, run only when
the divisor is not zero. It terminates for every input: its one loop, which the fast path
skips, runs exactly 128 times when it runs. Its body's bytes are the same in every module.

## Drop Emission Rules

WebAssembly is a stack machine. A value-returning function call leaves its return value on
the operand stack. When the call appears as a standalone expression statement (rather than
being consumed by `local.set` or another expression), that value must be explicitly dropped
to keep the stack balanced.

The `Statement::Expression` arm in `lower_statement` determines whether to emit `drop`
after evaluating an expression:

```rust
Statement::Expression(expression) => {
    self.lower_expression(&expression, ctx, func, locals_map);
    let expr_produces_value = ctx.get_node_typeinfo(expression.id())
        .is_some_and(|ti| !matches!(ti.kind, TypeInfoKind::Unit));
    if expr_produces_value {
        let is_block_result = statements_iterator.peek().is_none()
            && parent_blocks_stack.last()
                .is_some_and(|b| b.is_non_det() && !b.is_void());
        if !is_block_result {
            func.instruction(&Instruction::Drop);
        }
    }
}
```

### Decision Table

| Call return type | Position in block | Drop emitted? | Reason |
|-----------------|-------------------|---------------|--------|
| `()` (void) | anywhere | No | No value on stack |
| non-void | middle of block | Yes | Value not consumed; stack must be balanced |
| non-void | last stmt of non-det block | No | Value is the block's result, consumed by enclosing context |
| non-void | RHS of `let` | No | `local.set` consumes the value (different code path) |
| non-void | RHS of `return` | No | `return` consumes the value |
| `u128`/`i128` | anywhere | No | The result stays in the staging region; nothing is loaded |

## Extern Function Calls

An `external fn` declaration bound to a source module is an import: it has no
local body to compile, but it does have a WASM function index (assigned by Stage
0) and a WASM type signature derived from the declared Inference parameter and
return types.

Resolving the callee is not a probe of a flat, program-wide name table. It goes
through `ExternCallScope::import_target`, which resolves the bare callee name to
a declaration via `TypedContext::extern_index()` — scoped to the file the call is
written in and the `spec` block enclosing it — and then probes
`extern_import_idx` by that declaration's `DefId`. On a hit `lower_function_call`
emits `call <import_idx>` via the same `Instruction::Call` path used for local
functions; on a miss the name is not a bound extern *at this point in the
program*, and resolution falls through to the local-function path.

### Example

```inference
external fn sum(a: i32, b: i32) -> i32;
use { sum } from arith;

pub fn add_three(x: i32) -> i32 {
    return sum(x, 3);
}
```

After Stage 0, `sum` is at import index `0`; after Stage 1, `add_three` is at
local index `1`. The generated WAT:

```wat
(module
  (type (;0;) (func (param i32 i32) (result i32)))
  (type (;1;) (func (param i32) (result i32)))
  (import "arith" "sum" (func (;0;) (type 0)))
  (func $add_three (;1;) (type 1) (param $x i32) (result i32)
    local.get $x
    i32.const 3
    call 0
    return
    unreachable)
  (export "add_three" (func 1)))
```

### Import Section Emission

The import section is emitted in `finish_and_take` between the Type section and
the Function section (the WASM section ordering mandate). It is guarded by
`cov_mark::hit!(wasm_codegen_emit_import_section)` and omitted entirely when
there are no externs and the layout defines its memory. Each function entry
carries the logical module name, the export field name, and the type index from
`intern_type`. A layout that imports its memory puts one more entry first,
`env.memory` with the layout's limits, which occupies memory index 0 and shifts
no function index, since the function index space counts function imports only.

### Type Deduplication

`intern_type` deduplicates function signatures before assigning a type index: an
import and a local function (or two imports) with the same parameter and result
types share one type entry in the type section. This keeps the type section
compact even when multiple externs share a common signature.

## Supported vs Unsupported Callee Kinds

Four callee forms are now supported:

```inference
// Supported: plain identifier (local)
let x = foo(1, 2);
return bar();

// Supported: extern call
let y = sum(x, 3);  // sum is an external fn

// Supported: associated function call
let p = Point::new(1, 2);

// Supported: instance method call
let result = p.translate(5, 10);

// Not supported: higher-order / function pointer
let f = foo;
f(1);               // → refused: the callee resolves to no lowerable form
```

Higher-order calls are not a language feature, so a callee that resolves to nothing is never
valid input. Call lowering refuses it rather than emitting a malformed module: the arm records
`CodegenError::UnsupportedConstruct` naming "a call whose callee resolves to no lowerable form"
in the compiler's poison slot, and the function's compilation returns that error. The same arm
catches the one shape a well-formed program can reach it through — a qualified path to a
proof-only `spec`-inner function, which has no executable index.

Two other `CodegenError` variants belong to this path, and both are refusals as well:

| Variant | Raised when | Guaranteed away by |
|---|---|---|
| `UnknownFunction(name)` | a resolved callee is absent from the pre-built index map | the type checker, which rejects an undefined function |
| `UnsupportedSretReturnExpression` | an sret return or a forwarded sret call is not an identifier, an array literal, or a call to another sret function | analysis rule A031, which rejects an unsupported return-expression form in a compound-returning function |

Both are typed errors, so a helper that already returns `Result` returns them and an
infallible lowering arm poisons them. Neither aborts the process. See
[Fail-Closed Code Generation](type-checker-guarded-panics.md) for the mechanism and for the
invariants that deliberately stay panics.

## Method Name Mangling

Methods are emitted as ordinary WASM functions. To avoid name collisions between methods
on different structs and between methods and top-level functions, the compiler mangles
method names by joining the struct name and method name with a dot:

```text
struct_name + "." + method_name
```

Examples:
- `Point::new` → `"Point.new"`
- `Counter::increment` → `"Counter.increment"`

The dot separator is chosen because it matches Zig's convention and is a standard WASM
name-section idiom. Since `.` is a syntax token in Inference (member access operator), it
cannot appear in any user-defined identifier, making accidental collisions impossible.

The `assert!` in `build_method_name_to_idx` guards against collisions with top-level
function names. A top-level function named `Point.something` would trigger this assertion
at startup, before any code is emitted.

Methods are never emitted as WASM exports, regardless of their declared visibility in
Inference source. Only top-level `pub fn` declarations produce WASM exports.

## Known Limitations

### Recursion

Direct or indirect recursion is forbidden in Inference (Power of 10, Rule 1), and the
analysis pass rejects it: **A035** (`RecursionDetected`) walks the call graph and refuses a
direct or mutual cycle before code generation runs. Codegen itself still does nothing
special with a recursive call — it would emit an ordinary `call` — so A035 is what keeps
one from reaching this lowering at all.

### Uzumaki Arguments

A **compound** `@` cannot be a call argument: an array uzumaki is rejected by **A014**
(`ArrayUzumakiAsArgument`) and a struct uzumaki by **A039** (`StructUzumakiAsArgument`),
both of which ask for an assignment to a named binding first. The reason is the lowering
described above rather than a type-checker gap — a compound value reaches a callee as a
pointer into linear memory, so it needs a named frame slot to point at, and an argument
position supplies none.

## Coverage Marks

| Mark | Count | Meaning |
|------|-------|---------|
| `wasm_codegen_emit_function_params` | 7 | 7 parameters across all functions in `fn_params.inf` |
| `wasm_codegen_emit_function_call` | 5 | 5 call sites in `fn_calls.inf` |
| `wasm_codegen_emit_self_copy_on_entry` | varies | `self` frame copy emitted for each method whose receiver was given a frame slot (a receiver the body assigns through, or one that escapes to an `external fn` declaring a `mut` parameter) |
| `wasm_codegen_param_escapes_to_extern` | varies | A compound parameter or receiver reaches an argument of an `external fn` declaring a `mut` parameter, so the layout pass allocates it a frame slot |
| `wasm_codegen_self_escapes_to_extern` | varies | That escaping parameter was an immutable `self` receiver |
| `wasm_codegen_param_reaches_read_only_extern` | varies | A compound parameter or receiver reaches an `external fn` argument, but every declaration it reaches marks nothing `mut` — the link then admits only a merged body that stores nowhere outside its own stack frames, so no slot is allocated |
| `wasm_codegen_param_by_reference` | varies | A compound parameter or receiver is neither assigned through nor forwarded to an `external fn` that declares a `mut` parameter, so it gets no frame slot and no entry copy |
| `wasm_codegen_emit_import_section` | 1+ | Import section emitted (fires whenever at least one bound `external fn` is present, or the layout imports its memory) |
| `wasm_codegen_emit_extern_call` | 1+ | Extern call lowered to `call <import_idx>` (fires in `single_import_test`) |
| `wasm_codegen_emit_wide_result_call` | varies | A call to a 128-bit-returning function passes the frame's staging region as its result pointer |
| `wasm_codegen_discarded_wide_result_call` | varies | Such a call is a statement of its own, so its result is not loaded |
| `wasm_codegen_emit_wide_result_return` | varies | A `return` in a 128-bit-returning function stores both words through the result pointer |
| `wasm_codegen_wide_mul_call` | varies | A 128-bit `*` calls its multiplication routine |
| `wasm_codegen_wide_divmod_call` | varies | A 128-bit `/` or `%` calls its division routine |
| `wasm_codegen_wide_zero_divisor_check` | varies | A 128-bit division traps on a zero divisor before its call |
| `wasm_codegen_wide_min_over_minus_one_check` | varies | An `i128` quotient traps on `i128::MIN / -1` before its call |
| `wasm_codegen_wide_routine_appended` | varies | A demanded routine is appended to the module, once per routine |
| `wasm_codegen_reserved_function_name_rejected` | varies | A function named with the reserved `__inf_` prefix is refused |
| `wasm_codegen_extern_out_of_scope` | varies | A callee name that is a bound `external fn` elsewhere in the program is not one in the calling scope, so the call resolves as a local function instead |

The `fn_params_test` verifies `wasm_codegen_emit_function_params` fires exactly 7 times
(matching `fn_params.inf`: 1+1+1+2+2 params). The `fn_calls_test` verifies
`wasm_codegen_emit_function_call` fires exactly 5 times. The `single_import_test` checks
both import-section marks together.

## Related Files

- `core/wasm-codegen/src/compiler.rs` — `register_imports`, `build_func_name_to_idx`, `build_method_name_to_idx`, `resolve_function_callee`, `lower_function_call`, `finish_and_take` (import section emission)
- `core/wasm-codegen/src/lib.rs` — `register_function_indices`, `traverse_t_ast_with_compiler`, `collect_emittable_functions` (extern fn routed to imports bucket)
- `core/wasm-codegen/src/errors.rs` — `CodegenError` enum
- `core/wasm-codegen/README.md` — Crate-level overview and compilation phases
- `core/wasm-codegen/docs/local-variables-lowering.md` — Local variable lowering (prerequisite)
- `core/wasm-linker/README.md` — How the linked output is produced from the import-bearing intermediate module
- `tests/test_data/codegen/wasm/extern_import/single_import/single_import.inf` — Minimal one-import fixture
- `tests/test_data/codegen/wasm/extern_import/multi_import/multi_import.inf` — Two imports, index shift
- `tests/test_data/codegen/wasm/extern_import/import_with_locals/import_with_locals.inf` — Import plus two local functions
- `tests/test_data/codegen/wasm/extern_import/import_dedup/import_dedup.inf` — Two same-signature imports sharing one type
- `tests/test_data/codegen/wasm/extern_import/host_import/host_import.inf` — A host binding (`use … from host::env;`) emitting the import module `env`, without the reserved `host` segment
- `tests/test_data/codegen/wasm/extern_import/host_import_fprime/host_import_fprime.inf` — Two host modules in one program, each directive classified on its own
- `tests/src/codegen/wasm/extern_import.rs` — Structural and golden tests for import emission
- `tests/test_data/codegen/wasm/base/fn_params/fn_params.inf` — Parameter test fixture
- `tests/test_data/codegen/wasm/base/fn_calls/fn_calls.inf` — Function call test fixture
- `tests/test_data/codegen/wasm/base/method_assoc/method_assoc.inf` — Associated function call fixture
- `tests/test_data/codegen/wasm/base/method_instance/method_instance.inf` — Instance method call fixture
