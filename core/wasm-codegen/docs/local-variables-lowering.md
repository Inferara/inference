# Local Variables Lowering

This document describes how `let` variable definitions are compiled to WebAssembly locals,
covering the two-pass design that the WebAssembly binary format requires, the expression kinds
that are accepted as initializers, and the type-dispatch logic inside `lower_number_literal`.

## Prerequisites

Readers should be familiar with:

- The WebAssembly binary format and its function body structure (see
  [WebAssembly spec, section 5.4.9](https://webassembly.github.io/spec/core/binary/instructions.html))
- Inference `let` and `const` syntax (see
  [Inference Language Specification](https://github.com/Inferara/inference-language-spec))
- The overall compilation pipeline described in `core/wasm-codegen/README.md`

## Why Two Passes Are Required

WebAssembly mandates that local variable declarations appear at the very beginning of a function
body, before any instructions. The binary format encodes a function body as:

```text
function body:
  local_count: u32
  locals:      [(count: u32, type: ValType)] * local_count
  code:        instruction*
  end:         0x0b
```

Inference functions can declare `let` and `const` locals anywhere inside a function body,
including inside nested blocks such as `forall { }` or `exists { }`. Because the declarations
must physically precede the instructions in the binary, a single-pass approach — declaring a
local at the point where the `let` statement is encountered — is not possible.

The compiler therefore operates in two passes per function:

```text
Pass 1 — pre_scan_locals
  Walk the entire function body (recursively into nested blocks and if/else arms).
  For every VariableDefinition or ConstantDefinition statement encountered,
  assign a sequential local index and record (name -> (index, ValType))
  in locals_map. A u128 or i128 binding takes two consecutive
  indices, its low word first.

Pass 2 — lower_statement
  Walk the function body again to emit instructions.
  When a VariableDefinition or ConstantDefinition is encountered,
  look up its pre-assigned index in locals_map and emit
  the appropriate push instruction followed by local.set <index>.
```

The local declarations collected during Pass 1 satisfy the binary format requirement — but
they are not the *complete* declaration list a function may need, and they are not handed to
`wasm_encoder::Function::new()` immediately. See
[Local Declarations Are Finalized After the Body Is Built](#local-declarations-are-finalized-after-the-body-is-built)
below for why.

### Diagram

```text
visit_function_definition
        |
        +---> pre_scan_locals(body)
        |         |
        |         | Recursively walks all statements (including nested blocks
        |         | and both arms of if/else statements)
        |         | Assigns monotonically increasing local indices
        |         v
        |     locals_map: { "x" -> (0, i32), "y" -> (1, i64), ... }
        |
        +---> Function::new([])   <-- wasm-encoder; body starts with NO
        |         |                  declarations, see note below
        |
        +---> lower_statement(body, ...)
        |         |
        |         | Emits push + local.set for each VariableDefinition /
        |         | ConstantDefinition using indices from locals_map.
        |         | Memory lowerings (region fill/copy) may allocate
        |         | further scratch locals from `RegionEmit` as they go.
        |
        +---> take_completed_function()
                  |
                  | Prefixes the already-encoded body with the complete
                  | declaration list: locals_map's declarations followed by
                  | one entry per allocated scratch local.
```

### Local Declarations Are Finalized After the Body Is Built

Pass 1's `locals_map` covers every named `let`/`const` local, plus the eagerly reserved
frame-pointer, bounds-check, and narrow-division temporaries — everything computable by
walking the AST without emitting any instructions. It does **not** cover the scratch i32
locals (`RegionEmit`) that the region fill and region copy lowerings allocate on demand
while the body is being emitted, for zero-initializing a stack frame or copying a compound
value between two addresses without a bulk-memory instruction (a build that permits bulk
memory emits the instruction and allocates no scratch local at all — see
[docs/arrays-and-memory.md](arrays-and-memory.md#region-fill-and-copy-lowering)). Whether a
function needs those, and how many, depends on what gets lowered — not something Pass 1 can
predict without duplicating the emission logic.

To reconcile this with the requirement that declarations precede instructions, the compiler
builds the body into a `wasm_encoder::Function` created with an *empty* locals vector
(`Function::new([])`). Once the body is fully emitted, `Compiler::take_completed_function`
takes the raw encoded body, strips its (empty) locals-vector prefix, and re-encodes it behind
the real declaration list — the names from `locals_map` followed by one `(1, ValType::I32)`
entry per allocated scratch slot. A function that allocates no scratch locals is
byte-identical to one built with the final declarations from the start.

### Scope Flattening

The pre-scan intentionally flattens all nested scopes into a single WASM local pool. A
local declared inside a `forall { }` block, an `if` arm, an `else` arm, or a `loop` body
shares the same pool as one declared at the top of the function. This is consistent with
how WebAssembly defines locals: they are function-scoped, not block-scoped. The Inference
type-checker enforces lexical scoping for nested (ancestor) shadowing; analysis rule A041
additionally rejects a name declared more than once across disjoint sibling blocks, since
such names are individually well-typed but would otherwise collide in this flat pool.

## Supported Initializer Expression Kinds

The `Statement::VariableDefinition` arm inside `lower_statement` routes through
`lower_named_binding_init`, which dispatches on the binding's recorded type before it looks
at the initializer at all: an array or struct binding takes the compound-copy path, a call
to a compound-returning function takes the sret path (see
[Arrays and Memory](arrays-and-memory.md)), and everything else lowers the initializer as an
ordinary expression and emits `local.set`. The three subsections below document that last
path — the scalar shapes that produce a value for the `local.set` to consume.

Every other expression kind either lowers through the same general expression recursion or
is refused with a diagnostic, never with an abort. Two refusals are raised here in
particular: a binding whose recorded type is unit, which has nothing to store and would
otherwise `local.set` from an empty operand stack, and a binding with no initializer at all.
Both are rejected earlier with a source location by analysis rules A049 and A025
respectively, so the refusals are the defence for a caller that skipped analysis.

### Literal

A value written directly in source. The compiler pushes it onto the operand stack
(`lower_number_literal` for a number), then emits `local.set`.

```inference
let x: i32 = 42;
let flag: bool = true;
let n: i64 = -9223372036854775808;
```

Generated instructions (for `let x: i32 = 42`):

```text
i32.const 42
local.set 0
```

### Identifier

A reference to a previously declared local. The compiler looks up both the source and
destination indices in `locals_map`, emits `local.get <src>`, then `local.set <dst>`.

```inference
let x: i32 = 10;
let y: i32 = x;
```

Generated instructions (for `let y: i32 = x`):

```text
local.get 0   ; x is at index 0
local.set 1   ; y is at index 1
```

### Uzumaki (`@`)

Non-deterministic value generation. The compiler emits the custom `0xfc`-prefixed uzumaki
instruction for the appropriate WASM type, then `local.set`. (The one exception is a
reachability-lowered `exists`/`unique` spec-function body, where a `@` is instead a
`local.get` of its hidden trailing choice parameter — see `hassert/reach.rs`.)

```inference
let a: i32 = @;
let b: i64 = @;
let w: u128 = @;
```

Generated instructions (for `let a: i32 = @`):

```text
0xfc 0x31     ; i32.uzumaki
local.set 0
```

Generated instructions (for `let b: i64 = @`):

```text
0xfc 0x32     ; i64.uzumaki
local.set 1
```

The uzumaki opcode is selected by the node's recorded type: `i64` and `u64` draw with
`UZUMAKI_I64_OPCODE (0x32)`; `bool`, an enum and the integers narrower than 64 bits draw
with `UZUMAKI_I32_OPCODE (0x31)`. A `u128` or `i128` takes two `i64` draws, low word
first, which are then popped into the binding's two locals, high word first.

For a declared type narrower than `i32` (`i8`/`u8`/`i16`/`u16`/`bool`/an enum), the
draw is followed by a domain-constraint sequence before the `local.set`, so the
drawn value is confined to the declared type's value set instead of the full
32-bit draw range. For example, `let c: u8 = @;` lowers to:

```text
0xfc 0x31     ; i32.uzumaki
i32.const 255 ; 0xFF
i32.and
local.set 2
```

`i8`/`i16` use `shl`+`shr_s` (sign-narrow) instead of `and`; `bool` uses `and 1`;
a non-empty enum uses `rem_u <variant count>` (an empty enum is uninhabited and
left unconstrained, since `rem_u 0` would trap). `i32`/`u32`/`i64`/`u64`/`u128`/`i128`
draws — including the examples above — need no constraint, since their value set
already spans the full draw width. See `emit_uzumaki_domain_constraint` in
`compiler.rs`.

## The `lower_number_literal` Type-Dispatch Logic

`lower_number_literal` emits the WASM const instruction, or pair of them, for a number
literal wherever one is lowered. It parses the literal's text at the width of the type
the type-checker recorded on it, read through `TypedContext::get_node_typeinfo`.

### Bool

`bool` literals emit `i32.const 0` for `false` and `i32.const 1` for `true`. WebAssembly
has no native boolean type; by convention, booleans are represented as `i32` with 0/1
encoding.

### Number — Sub-i32 Types

Sub-i32 types require special handling because their source-level values may not fit inside
a Rust `i32` without conversion. WebAssembly stores them all as `i32` on the stack, so the
conversion must preserve the bit pattern expected by the calling convention:

| Inference type | Rust parse target | Widening to `i32`   | WASM instruction |
|----------------|-------------------|---------------------|------------------|
| `i8`           | `i32::parse`      | sign-extended by parser (negative values parse to negative i32) | `i32.const` |
| `i16`          | `i32::parse`      | same as i8          | `i32.const` |
| `i32`          | `i32::parse`      | identity            | `i32.const` |
| `u8`           | `u8::parse`       | `i32::from(u8)` — zero-extends | `i32.const` |
| `u16`          | `u16::parse`      | `i32::from(u16)` — zero-extends | `i32.const` |
| `u32`          | `u32::parse`      | `.cast_signed()` — reinterprets bit pattern | `i32.const` |

The distinction between `i8`/`i16`/`i32` and `u8`/`u16`/`u32` is necessary because:

- Signed sub-i32 types are parsed as `i32` directly. The Inference parser emits the literal
  text including any negative sign, so `i32::parse` already produces the correctly
  sign-extended value (e.g., `-128` parses to `-128_i32`).
- Unsigned sub-i32 types are parsed as their own unsigned Rust type first (`u8`, `u16`,
  `u32`) to validate the source-level range (e.g., `255` is valid for `u8`, but `-1` is
  not). They are then widened to `i32` using `i32::from` (zero-extension for `u8`/`u16`)
  or `.cast_signed()` (bit-reinterpretation for `u32`, where `4294967295_u32` becomes
  `-1_i32`).

### Number — i64 and u64

`i64` literals parse to Rust `i64` and emit `i64.const`. `u64` literals parse to Rust `u64`
and use `.cast_signed()` to obtain the `i64` bit pattern before emitting `i64.const`. This
ensures that `18446744073709551615` (which is `u64::MAX`) is emitted as `i64.const -1`,
the correct 2's-complement bit pattern.

### Number — i128 and u128

A 128-bit literal parses to Rust `i128` or `u128` and is pushed by `wide::emit_const` as
two `i64.const`, the low word and then the high word. For example, `let x: u128 = 1;`
lowers to:

```text
i64.const 1   ; low word
i64.const 0   ; high word
local.set 1   ; x.hi
local.set 0   ; x.lo
```

### The remaining literal kinds

An **array** literal is not lowered as a scalar at all: it needs a named frame slot
to be written into, so it is handled by the compound path described in
[Arrays and Memory](arrays-and-memory.md).

A **unit** literal lowers to nothing, which is the correct lowering for a value that
occupies no operand-stack slot. That is what makes `return;` compile — the parser
synthesizes a unit literal for the missing expression — along with `return ();` and a bare
`();` statement. A unit literal anywhere else is rejected by analysis rule A049.

A **string** literal has no lowering, because there is no layout for a string in linear
memory. Analysis rule A048 rejects it with a source location before code generation runs;
the code generation arm refuses it as well, so a caller that skips analysis gets a refusal
rather than a malformed module.

## Relationship to `ConstantDefinition`

A function-body `const` takes the same path as a `let`: both arms of `lower_statement` call
`lower_named_binding_init`, which lowers the initializer expression and stores the result in
the local (or pair of locals) that `pre_scan_locals` assigned in `locals_map`.

## Coverage Marks

The following `cov_mark` identifiers are used to verify that the described code paths are
exercised in tests:

| Mark | Location | Meaning |
|------|----------|---------|
| `wasm_codegen_emit_variable_definition` | `lower_statement`, `VariableDefinition` arm | A `let` statement was lowered |
| `wasm_codegen_emit_uzumaki_i32` | uzumaki arm, `i32` path | A `@` drawn as one `i32` was lowered |
| `wasm_codegen_emit_uzumaki_i64` | uzumaki arm, `i64` path | A `@` drawn as one `i64` was lowered |
| `wasm_codegen_emit_uzumaki_wide` | uzumaki arm, 128-bit path | A `u128`/`i128` `@` was lowered as two `i64` draws |
| `wasm_codegen_uzumaki_domain_narrow_int` | `emit_uzumaki_domain_constraint`, sub-i32 arm | An `i8`/`u8`/`i16`/`u16` draw was mask/shift-narrowed |
| `wasm_codegen_uzumaki_domain_bool` | `emit_uzumaki_domain_constraint`, `bool` arm | A `bool` draw was constrained via `and 1` |
| `wasm_codegen_uzumaki_domain_enum` | `emit_uzumaki_domain_constraint`, non-empty enum arm | A non-empty enum draw was constrained via `rem_u <variant count>` |
| `wasm_codegen_uzumaki_domain_enum_empty` | `emit_uzumaki_domain_constraint`, empty enum arm | A variantless enum draw was left unconstrained |
| `wasm_codegen_emit_constant_definition` | `lower_statement`, `ConstantDefinition` arm | A `const` statement was lowered |

The `local_variables_test` in `tests/src/codegen/wasm/base.rs` checks that
`wasm_codegen_emit_variable_definition` fires exactly 14 times, matching the 14 `let`
bindings in `tests/test_data/codegen/wasm/base/local_variables/local_variables.inf`.

## Related Files

- `core/wasm-codegen/src/compiler.rs` — `pre_scan_locals`, `lower_statement`, `lower_number_literal`, `take_completed_function`
- `core/wasm-codegen/src/memory.rs` — `RegionEmit`
- `core/wasm-codegen/docs/arrays-and-memory.md` — Region fill/copy lowering that uses `RegionEmit`
- `core/wasm-codegen/README.md` — Crate-level overview and compilation phases
- `tests/test_data/codegen/wasm/base/local_variables/local_variables.inf` — Comprehensive `let` test fixture
- `tests/test_data/codegen/wasm/base/local_variables_exec/local_variables_exec.inf` — Executable test fixture
- `tests/src/codegen/wasm/base.rs` — `local_variables_test` and `local_variables_execution_test`
