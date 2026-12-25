# Type Checker Error Reference

Complete catalog of type checking errors with examples and solutions.

## Error Overview

The type checker produces one error variant per distinct failure, each with specific context and
location information. All errors implement the `Error` trait and provide detailed messages.

Not all variants are covered in detail below. The authoritative list of variants and their
`#[error]` messages is in `core/type-checker/src/errors.rs`.

All errors include a precise source location in the form `line:column:` at the start of their
message. The `TypeCheckError::location()` method returns the associated `Location` directly.

## Error Categories

1. [Type Mismatch Errors](#type-mismatch-errors)
2. [Symbol Resolution Errors](#symbol-resolution-errors)
3. [Visibility Errors](#visibility-errors)
4. [Function and Method Errors](#function-and-method-errors)
5. [Operator Errors](#operator-errors)
6. [Import Errors](#import-errors)
7. [Registration Errors](#registration-errors)
8. [Structural Errors](#structural-errors)
9. [Generic Type Errors](#generic-type-errors)
10. [Non-Deterministic Errors](#non-deterministic-errors)
11. [Mutability and Shadowing Errors](#mutability-and-shadowing-errors)
12. [Codegen Restriction Errors](#codegen-restriction-errors) _(migrated to analysis)_
13. [Struct Errors](#struct-errors)
14. [Struct Definition Errors](#struct-definition-errors)
15. [Assignment and Initialization Errors](#assignment-and-initialization-errors)
16. [Enum Definition Errors](#enum-definition-errors)

---

## Type Mismatch Errors

### `TypeMismatch`

Type of an expression does not match the expected type.

**`TypeMismatchContext` variants**:

```rust
pub enum TypeMismatchContext {
    Assignment,
    Return,
    VariableDefinition,
    BinaryOperation(OperatorKind),
    Condition,
    Assert,
    FunctionArgument { function_name, arg_name, arg_index },
    MethodArgument { type_name, method_name, arg_name, arg_index },
    ArrayElement,
    StructField { struct_name, field_name },
    BinaryPeerOperand(OperatorKind),
}
```

The enum has a second job beyond naming the site of a mismatch: it is also what records *why* an integer literal has the type it has, since a literal takes its type from the position it appears in (see [Integer Literal Typing](./type-system.md#integer-literal-typing)). `TypeMismatchContext::literal_typing_reason` renders that half, and analysis rule A022 appends it to an out-of-range diagnostic:

```
literal `300` is out of range for type `u8` (valid range: 0..=255)
note: the literal is typed `u8` by the type expected in return statement
```

The two argument variants drop their `arg_name` in that note — it is a synthesized `arg{i}` placeholder, since a function signature records parameter types but not their names, and a note explaining where a type came from must not introduce an identifier the reader cannot find in their own program.

Two variants deserve a note:

- `StructField` reports a struct-literal field value against the field's declared type, naming both. Before it existed these mismatches reported `VariableDefinition`, which pointed at nothing the reader could act on.
- `BinaryPeerOperand` is **provenance only**. Nothing constructs a `TypeMismatch` with it — it records that an operand took the type its peer already had, which is a source of a type rather than a site of an error. Its `Display` arm exists so the enum stays renderable if a position ever does report against an operand.

**Examples**:

```rust
// Return statement mismatch
fn test() -> i32 {
    return true;  // Error: type mismatch in return statement: expected `i32`, found `bool`
}

// Variable definition mismatch
fn test() {
    let x: i32 = true;  // Error: type mismatch in variable definition: expected `i32`, found `bool`
}

// Function argument mismatch
fn greet(name: string) -> string { return name; }

fn test() {
    greet(42);  // Error: type mismatch in argument 0 `name` of function `greet`: expected `string`, found `i32`
}

// Struct field mismatch
struct P { x: i32; }

fn test() {
    let p: P = P { x: true };  // Error: type mismatch in field `x` of struct `P`: expected `i32`, found `bool`
}
```

**Solution**: Ensure the expression evaluates to the expected type.

### `ArrayElementTypeMismatch`

Array elements must all share the same type. Emitted when a later element differs from the
first element's type.

**Example**:

```rust
fn test() {
    let arr: [i32; 3] = [1, 2, true];
    // Error: array elements must be of the same type: expected `i32`, found `bool`
}
```

---

## Symbol Resolution Errors

### `UnknownType`

Referenced type name is not defined in scope.

**Example**:

```rust
fn test(x: UndefinedType) -> i32 {  // Error: unknown type `UndefinedType`
    return 42;
}
```

**Solution**: Define the type before using it, or check for typos in the type name.

### `UnknownIdentifier`

Variable or identifier is used before declaration.

**Example**:

```rust
fn test() {
    let y = x + 10;  // Error: use of undeclared variable `x`
}
```

**Solution**: Declare the variable before use, or check for typos.

### `UndefinedFunction`

Function is called but not defined.

**Example**:

```rust
fn test() {
    let result = unknown_function(42);  // Error: call to undefined function `unknown_function`
}
```

**Solution**: Define the function, import it, or check for typos.

### `CalleeNotAFunction`

The callee of a call is an expression that names no function: a literal, a parenthesized
expression, or the result of another call. The error is reported at the callee.

**Example**:

```rust
fn test() -> i32 {
    let mut i: i32 = 8;
    i = 0();
    // Error: this expression cannot be called; a call names its function directly,
    // by a name, a `::` path to one, or a method on a value, and not through
    // parentheses or another call's result
    return i;
}
```

A callee that is a name which resolves to nothing is `UndefinedFunction` instead.

### `UndefinedStruct`

Struct literal or field access references a struct that is not defined.

**Example**:

```rust
fn test() {
    let p = MissingStruct { x: 1 };  // Error: struct `MissingStruct` is not defined
}
```

### `UndefinedEnum`

Enum variant access references an enum that is not defined.

**Example**:

```rust
fn test() {
    let c = UnknownEnum::Variant;  // Error: enum `UnknownEnum` is not defined
}
```

### `MethodNotFound`

Method is called on a type but the method is not defined in any `impl` block for that type.

**Example**:

```rust
struct Point { x: i32, y: i32 }

fn test() {
    let p = Point { x: 10, y: 20 };
    let result = p.distance();  // Error: method `distance` not found on type `Point`
}
```

**Solution**: Define the method in an `impl` block for the type, or check for typos.

### `FieldNotFound`

Struct field access names a field that does not exist on the struct.

**Example**:

```rust
struct Point { x: i32, y: i32 }

fn test() {
    let p = Point { x: 10, y: 20 };
    let z = p.z;  // Error: field `z` not found on struct `Point`
}
```

**Solution**: Use an existing field name or add the field to the struct definition.

### `VariantNotFound`

Enum variant access names a variant that is not defined on the enum.

**Example**:

```rust
enum Color { Red, Green, Blue }

fn test() {
    let c = Color::Yellow;  // Error: variant `Yellow` not found on enum `Color`
}
```

**Solution**: Use an existing variant or add it to the enum definition.

### `VariableShadowed`

A variable declaration in an inner scope uses the same name as a variable already visible in
an enclosing scope. Shadowing is unconditionally prohibited.

**Message format**: `{location}: variable \`{name}\` shadows a binding from an outer scope`

**Example**:

```rust
fn test() {
    let x: i32 = 1;
    {
        let x: i32 = 2;  // Error: variable `x` shadows a binding from an outer scope
    }
}
```

**Solution**: Rename the inner variable to a distinct name.

Note: variables declared in sibling scopes (separate `if`/`else` arms, sequential blocks at the
same nesting level) do not shadow each other and are not affected by this rule.

---

## Visibility Errors

### `PrivateAccessViolation`

Attempting to access a private symbol from outside its defining file. An item is
accessible iff the access is within its defining file (including that file's spec
scopes) or the item is `pub` and reached through an import. Fields carry no
visibility of their own — a field is accessible exactly when its struct is.

The error is dual-location: it names the use site, then a note pointing at the
definition site and the defining file (`add \`pub\` to export it`).

A private item of the *entry* file is simply not in scope by bare name in an
imported file (the entry file is the program root; only its `pub` items are
reachable by bare name across the file boundary). Such an access therefore
reports an ordinary "not defined" / "undeclared variable" error rather than
`PrivateAccessViolation` — the item was never brought into scope to begin with.

**`VisibilityContext` variants**:

```rust
pub enum VisibilityContext {
    Function { name },
    Struct { name },
    Enum { name },
    Field { struct_name, field_name },
    Method { type_name, method_name },
    Import { path },
    Constant { name },
}
```

**Examples**:

```rust
// Private field access
struct Point {
    x: i32,  // Private by default
    y: i32,
}

fn test() {
    let p = Point { x: 10, y: 20 };
    let x = p.x;  // Error: cannot access private field `x` of struct `Point`
}

// Private method
struct Counter { value: i32 }

impl Counter {
    fn internal_reset(&self) {}  // Private method
}

fn test() {
    let c = Counter { value: 0 };
    c.internal_reset();  // Error: cannot access private method `internal_reset` on type `Counter`
}
```

**Solution**: Make the symbol public with `pub` or access it only from within its defining scope.

---

## Function and Method Errors

### `ArgumentCountMismatch`

Function or method called with the wrong number of arguments.

**Example**:

```rust
fn add(a: i32, b: i32) -> i32 { return a + b; }

fn test() {
    let result = add(42);  // Error: function `add` expects 2 arguments, but 1 provided
}
```

**Solution**: Provide the correct number of arguments.

### `MixedNamedAndPositionalArguments`

One call passes some arguments with a label and others without. When any argument is named,
all of them must be named.

**Example**:

```rust
fn subtract(left: i32, right: i32) -> i32 { return left - right; }

fn test() -> i32 {
    return subtract(left: 10, 3);  // Error: named and positional arguments cannot be mixed in one call
}
```

**Solution**: Label every argument, or none of them.

### `UnknownArgumentLabel`

An argument label names no parameter of the callee. A parameter that binds no name — `_: i32`,
or a bare type as in `external fn sub(i32, i32)` — can only be passed positionally, so any
label aimed at one is reported here.

**Example**:

```rust
fn subtract(left: i32, right: i32) -> i32 { return left - right; }

fn test() -> i32 {
    return subtract(wrong: 10, nonexistent: 3);  // Error: unknown argument label `wrong` in call to function `subtract`
}
```

**Solution**: Spell the label exactly as the parameter it names, or drop it.

### `ArgumentLabelOutOfOrder`

An argument label names a parameter the callee declares at a different position. Labels do
not select parameters — arguments bind positionally — so a label is required to agree with
the declaration rather than to reorder it.

**Example**:

```rust
fn subtract(left: i32, right: i32) -> i32 { return left - right; }

fn test() -> i32 {
    return subtract(right: 3, left: 10);  // Error: argument label `right` is out of order: it names parameter 2 of function `subtract` but appears at position 1
}
```

Without this check the call bound positionally and returned `-7`, while the labelled reading
of the source says `7`.

**Solution**: Write the arguments in declaration order — `subtract(left: 10, right: 3)`.

### `SelfReferenceInFunction`

`self` appears inside a free function (not inside an `impl` method).

**Example**:

```rust
fn test() {
    let x = self.value;  // Error: self reference not allowed in standalone function `test`
}
```

**Solution**: `self` is only valid inside method definitions.

### `SelfReferenceOutsideMethod`

`self` is used in a position that is not inside any method or `impl` block.

**Example**:

```rust
fn test() {
    return self;  // Error: self reference is only allowed in methods, not functions
}
```

### `SelfReferenceNotFirstParameter`

A method declares its `self` (or `mut self`) receiver somewhere other than the first
parameter.

**Example**:

```rust
struct Number {
    value: i32;

    fn plus(delta: i32, self) -> i32 {
        // Error: `self` must be the first parameter of method `Number::plus`
        // note: a method call passes the receiver ahead of the arguments written at
        //       the call site, so the first parameter position is reserved for it;
        //       move `self` (or `mut self`) to the front of the parameter list
        return self.value + delta;
    }
}
```

**Solution**: Move `self` (or `mut self`) to the front of the parameter list:
`fn plus(self, delta: i32) -> i32`.

### `DuplicateParameterName`

A function-like declaration — a free function, a method, or an `external fn` — binds the same
parameter name more than once. A repeated `self` (or `mut self`) receiver participates under the
name `self`, since no named parameter can spell it.

**Examples**:

```rust
// Named parameter repeated
pub fn add(x: i32, x: i32) -> i32 { return x; }  // Error: parameter `x` is declared more than once in `add`

// Repeated `self` receiver
struct Number {
    value: i32;

    fn plus(self, self) -> i32 {
        // Error: parameter `self` is declared more than once in `Number::plus`
        return self.value;
    }
}
```

**Solution**: Rename or remove the repeated parameter. Only the first binding of a repeated name
is reachable from the body — the later parameter is unreachable and the argument passed for it is
unnameable.

### `DuplicateTypeParameterName`

A function-like declaration binds the same type-parameter name more than once. A repeat is not
shadowing: an annotation resolves to the first binder, so the later one names nothing while still
raising the declared arity, and every call site is then asked for a type argument that no
parameter position can supply.

**Examples**:

```rust
// Free function
fn g T' T'(x: i32) -> i32 { return x; }  // Error: type parameter `T` is declared more than once in `g`

// Struct method
struct S {
    x: i32;

    fn m T' T'(self) -> i32 {
        // Error: type parameter `T` is declared more than once in `S::m`
        return self.x;
    }
}
```

**Solution**: Rename the repeated binder, or drop it. A binder no parameter determines is the
duplicate's other symptom, reported per call site as `CannotInferTypeParameter`.

### `InstanceMethodCalledAsAssociated`

An instance method (one that takes `self`) was called using `Type::method()` syntax instead of
`instance.method()`.

**Example**:

```rust
struct Point { x: i32 }

impl Point {
    fn mirror(&self) -> Point { return Point { x: -self.x }; }
}

fn test() {
    Point::mirror();
    // Error: instance method `Point::mirror` requires a receiver, use `instance.mirror()` instead
}
```

### `AssociatedFunctionCalledAsMethod`

An associated function (one that does not take `self`) was called on an instance using
`instance.function()` syntax instead of `Type::function()`.

**Example**:

```rust
struct Counter { value: i32 }

impl Counter {
    fn new() -> Counter { return Counter { value: 0 }; }
}

fn test() {
    let c = Counter { value: 0 };
    c.new();
    // Error: associated function `Counter::new` cannot be called on an instance,
    //        use `Counter::new()` instead
}
```

### `MethodCallOnNonStruct`

A method call is made on a non-struct (primitive) type.

**Example**:

```rust
fn test() {
    let x: i32 = 42;
    x.some_method();  // Error: cannot call method on non-struct type `i32`
}
```

---

## Operator Errors

### `InvalidBinaryOperand`

A binary operator is applied to operands whose types are incompatible with that operator
(e.g., arithmetic on booleans).

**Example**:

```rust
fn test() {
    let x: bool = true;
    let y: bool = false;
    let result = x + y;  // Error: numeric operator `Add` cannot be applied to non-numeric types
}
```

**Operator requirements**:

| Operators | Required operand types |
|-----------|----------------------|
| `+`, `-`, `*`, `/`, `%`, `**` | Numeric (same type) |
| `<`, `<=`, `>`, `>=` | Numeric (same type) |
| `==`, `!=` | Any (same type) |
| `&&`, `\|\|` | `bool` |
| `&`, `\|`, `^`, `<<`, `>>` | Integer (same type) |

### `InvalidUnaryOperand`

A unary operator is applied to an incompatible type.

**Examples**:

```rust
fn test() {
    let x: u32 = 10;
    let neg = -x;  // Error: unary operator `Neg` can only be applied to signed integers, found `u32`

    let y: i32 = 42;
    let not = !y;  // Error: unary operator `Not` can only be applied to booleans, found `i32`
}
```

**Unary operator requirements**:

| Operator | Source syntax | Required type | Result type |
|----------|--------------|---------------|-------------|
| `Not` | `!x` | `bool` | `bool` |
| `Neg` | `-x` | Signed integer (i8/i16/i32/i64/i128) | Same as operand |
| `BitNot` | `~x` | Integer (signed or unsigned) | Same as operand |

### `BinaryOperandTypeMismatch`

A binary operator is applied to two operands of different types.

**Example**:

```rust
fn test() {
    let x: i32 = 10;
    let y: i64 = 20;
    let z: i32 = x + y;
    // Error: cannot apply operator `Add` to operands of different types: `i32` and `i64`
    // note: Inference has no implicit widening; convert the left operand with `as i64` —
    //       every `i32` value fits `i64`, so this conversion cannot fail
}
```

**Solution**: Convert an operand with `as`, or change one of the two declarations so both operands have the same type.

The note is computed from the two operand types, and names the conversion that loses nothing whenever there is one:

| Operand types | Note |
|---|---|
| Both integers, one holds every value of the other (`i32` and `i64`, `u16` and `i32`) | Convert the narrower operand with `as` the wider type; the conversion cannot fail. |
| Both integers, neither holds the other, a wider type holds both (`i32` and `u32` → `i64`, `i64` and `u64` → `i128`) | Convert both operands with `as` the narrowest type that holds every value of both. |
| Both integers, no type holds both (`u128` and `i64`) | Decide which type the operation belongs to and convert the other operand with `as`, which traps if the value does not fit (`wrapping(... as T)` keeps the low bits instead). |
| Not both integers (`bool` and `i32`) | The two never combine; change one of the two declarations. |

**This is not the same as an integer literal in an operand position.** Two *typed* values of different widths never combine on their own: Inference has no implicit widening, so the fix is an explicit `as` conversion or a change at a declaration. An integer *literal* is a different thing — it has no type of its own until a position gives it one, so `let x: i64 = 10; let z: i64 = x + 20;` is fine: the literal `20` takes `x`'s type rather than being widened from `i32`. See [Integer Literal Typing](./type-system.md#integer-literal-typing) for which positions supply a type and how far it descends.

The note never suggests an annotation on an operand, because in the usual case both operands are typed variables and there is nothing to annotate. One shape still slips past the non-integer wording: a literal beside a non-numeric peer (`b == 1` with `b: bool`) keeps its `i32` default — peer typing only offers integer types — and reports `bool` against `i32`, where "change one of the two declarations" names a declaration the literal does not have.

### `InvalidCast`

An `as` conversion whose operand type or target type is not an integer type. `as` converts only between `i8`, `i16`, `i32`, `i64`, `i128`, `u8`, `u16`, `u32`, `u64` and `u128`.

**Example**:

```rust
fn test(flag: bool, x: i32) {
    let a: i32 = flag as i32;
    // Error: cannot convert `bool` to `i32` with `as`; `as` converts only between the
    //        integer types (`i8`, `i16`, `i32`, `i64`, `i128`, `u8`, `u16`, `u32`, `u64`,
    //        `u128`)
    // note: a `bool` has no numeric value; choose the integer with an `if` on it
    let b: bool = x as bool;
    // note: to test an integer, compare it, as in `x != 0`
}
```

A generic parameter is refused too, with a note saying why: `T` stands for any type at instantiation, so the conversion cannot be checked once for all of them. Take the parameter at a concrete integer type instead. A struct, an enum, an array or the unit type carries no note.

The conversion's type is its target even when it is refused, so `return x as bool;` in a function returning `bool` reports the conversion and nothing else. Toward a target that is not an integer type the operand is inferred like any other expression, so `5 as bool` is this error (from `i32`), not `CastOfLiteral`.

### `RedundantCast`

An `as` conversion to the type its operand already has.

```rust
fn test(x: u64) -> u64 {
    return x as u64;
    // Error: the operand already has type `u64`, so `as u64` converts nothing; remove it
}
```

### `CastOfLiteral`

An `as` conversion applied to a bare integer literal: a literal, a literal in parentheses, or a literal under a unary `-`. A literal takes its type from where it is written, and `as` is not such a place, so the literal would first default to `i32` and only then be converted.

```rust
fn test() -> u64 {
    return 5 as u64;
    // Error: `as` cannot be applied to the literal `5`: a literal takes its type from where
    //        it is written, and `as` is not such a place (the literal would first default
    //        to `i32`)
    // note: write the literal where the type `u64` is expected, as in `let x: u64 = 5;`
}
```

Write the literal where its type is expected — `return 5;` already denotes a `u64` here. An expression built from literals, such as `(1 + 2) as u64`, is not a bare literal and is not refused by this error.

### `CastOfUzumaki`

An `as` conversion whose operand has no type of its own: `@`, possibly in parentheses, or an expression that takes its type from an `@`, such as `-@` or `@ + 1`. Like a literal, `@` takes its type from where it is written, and `as` is not such a place. The refusal does not depend on the target: `@ as bool` is refused the same way.

```rust
spec S {
    fn f() exists {
        let n: u64 = @ as u64;
        // Error: `as` cannot be applied to an operand with no type of its own: an `@` takes
        //        its type from where it is written, and `as` is not such a place
        // note: write `@` where the type `u64` is expected, as in `let x: u64 = @;`
    }
}
```

### How a conversion is classified

A conversion that passes these checks is classified once, by `NumberType::cast_kind`, and the class is recorded on the conversion (`TypedContext::cast_kind`):

- **Lossless** — the target holds every value of the operand's type (`u8 as u32`, `u32 as i64`). The value is kept and the conversion cannot fail.
- **Narrowing** — every other pair, including a change of sign that can lose a value (`i32 as u64`, `u32 as i32`, `u64 as i64`). Under the checked mode a value the target cannot hold traps; under `wrapping(...)` the conversion keeps the value's low bits, read at the target's signedness.

In a module `const` initializer the conversion is evaluated: a checked narrowing conversion of a value that does not fit is reported as a constant evaluation failure, for example `` `as u8` receives 300, which does not fit `u8` (0..=255); write `wrapping(... as u8)` to keep the low 8 bits (`44`) if that is the value you mean ``. In a function body a conversion compiles: a checked narrowing one compares its operand against the target's bounds and traps when it does not fit, and analysis rule A059 rejects one whose operand folds — from literals and the function body's own `const` bindings, what A052's fold sees — to a value the target cannot hold. A module-scope constant operand is not folded, so such a conversion is left to its run-time guard. A narrowing conversion is an operator `wrapping(...)` and `checked(...)` govern, so `wrapping(A as u8)` is the spelling that keeps the low bits; a lossless one governs nothing. In a specification body compiled under proof mode a conversion translates to the wrapping one, whatever the mode governing it ([#559](https://github.com/Inferara/inference/issues/559)); an `exists`/`unique` body, which the proof runs, refuses a checked one that can lose a value.

---

## Import Errors

### `ImportResolutionFailed`

Import path does not resolve to a valid module or symbol.

**Example**:

```rust
use std::nonexistent::Module;  // Error: cannot resolve import path: std::nonexistent::Module
```

### `QualifiedPathNotAValue`

A `::`-qualified path used in value position resolves *through* a known namespace
(a source file or an imported namespace) but its final segment is not a value:
either nothing of that name exists, or it names a non-value item such as a
function. This replaces the misleading "enum `lib` is not defined" that the
enum-variant fallback would otherwise emit for the namespace head. A single
qualifier `Enum::Variant` is unaffected — its prefix is not a namespace, so it is
left to the variant code.

**Examples**:

```inference
// final segment does not exist in the namespace
const X: i32 = lib::vals::NOPE;
// Error: cannot resolve `lib::vals::NOPE`

// final segment names a function, used in value position
const Y: i32 = lib::vals::add;
// Error: cannot resolve `lib::vals::add`: `lib::vals::add` names a function, not a value
```

**Solution**: Name a `const` (or other value) that exists in the namespace, or
call the function rather than naming it as a value.

### `CircularDefinition`

A cycle among definition *values*: `const` initializers that reference each
other, across one or more files. File-to-file
import cycles are allowed; only value cycles, which have no evaluation order, are
errors. The message names the cycle members in order.

**Example**:

```rust
const A: i32 = B;  // A depends on B
const B: i32 = A;  // B depends on A → Error: circular definition detected: A -> B -> A
```

---

## Registration Errors

### `RegistrationFailed`

Failed to register a symbol (type, struct, enum, function, method, or variable) in the symbol
table. The most common cause is a duplicate definition.

**`RegistrationKind` variants**:

```rust
pub enum RegistrationKind {
    Type,
    Struct,
    Enum,
    Spec,
    Function,
    Method,
    Variable,
}
```

**Example**:

```rust
fn test() {}
fn test() {}  // Error: error registering function `test`
```

**Solution**: Ensure symbol names are unique within their scope.

---

## Structural Errors

### `ExpectedArrayType`

An array indexing expression (`arr[i]`) is applied to a value that is not an array.

**Example**:

```rust
fn test() {
    let x: i32 = 42;
    let y = x[0];  // Error: expected an array type, found `i32`
}
```

### `ExpectedStructType`

A member access expression (`value.field`) is applied to a non-struct type.

**Example**:

```rust
fn test() {
    let x: i32 = 42;
    let y = x.value;  // Error: member access requires a struct type, found `i32`
}
```

### `ExpectedEnumType`

A type member access expression (`Type::Variant`) is applied to a non-enum type.

**Example**:

```rust
struct Point {}

fn test() {
    let x = Point::SomeVariant;
    // Error: type member access requires an enum type, found `Point`
}
```

### `ArrayIndexNotNumeric`

The index expression in an array access is not a numeric type.

**Example**:

```rust
fn test() {
    let arr: [i32; 5] = [1, 2, 3, 4, 5];
    let x = arr[true];  // Error: array index must be of number type, found `bool`
}
```

### `RepeatCountNotLiteral`

The count of a repeated array literal `[value; N]` is an expression an array type's size could
not spell. The count is held to the same rule as the size in `[T; N]` — an integer literal of at
least 1 that fits in 32 bits — so a zero or out-of-range count is `InvalidArraySize` and a named
count is `NonLiteralArraySize`, exactly as in a type. Anything else is this error.

**Message format**: `` {location}: the count of a repeated array literal must be an integer literal, as in `[0; 4]` ``

**Example**:

```rust
fn test() {
    let arr: [i32; 4] = [0; 2 + 2];  // Error: the count ... must be an integer literal
}
```

A count that disagrees with a declared type is an ordinary `TypeMismatch` between `[i32; 3]` and
`[i32; 4]`.

---

## Generic Type Errors

The type checker handles generics in full, so these diagnostics all still fire; a program that
reaches one is nonetheless refused later by analysis rule A051, which has no lowering to offer a
type parameter.

### `TypeParameterCountMismatch`

A call supplies a number of type arguments that differs from the callee's type-parameter list.

No call reaches this today: a call site has no syntax for a type-argument list, so a type
argument is only ever inferred from the argument types — see `CannotInferTypeParameter` for
the diagnostic a call that determines no argument gets instead.

### `CannotInferTypeParameter`

A type parameter could not be inferred from the arguments at the call site.

**Example**:

```rust
fn example T'(flag: bool) -> i32 { return 0; }

fn test() {
    example(true);
    // Error: cannot infer type parameter `T` for `example`
    // note: a type argument is inferred from the argument types at the call site, and no
    // argument here determines `T`; declare a parameter of type `T` so a call fixes it, or
    // drop the binder
}
```

### `ConflictingTypeInference`

The same type parameter was inferred as two different concrete types from different arguments.

**Example**:

```rust
fn pair T'(a: T, b: T) -> bool { return true; }

fn test() {
    pair(42, true);
    // Error: conflicting types for type parameter `T`: inferred `i32` and `bool`
}
```

---

## Non-Deterministic Errors

### `CannotInferUzumakiType`

An `@` (uzumaki) is written where nothing gives it a type. Like an integer literal, an `@` has no
type of its own. It takes the type its position expects, through parentheses, `-`, `~`,
`wrapping(...)`, `checked(...)` and the arithmetic, bitwise and shift operators, or the type of the
other operand of a binary operator. Under `!`, `&&` and `||`, and as a whole condition, it is a
`bool`. Unlike a literal it has no default type, so a literal beside it does not help.

A struct or array `@` is typed only where it is written directly: `let p: Point = @;`, not
`let p: Point = (@);`.

**Example**:

```rust
forall {
    let a: [i32; 2] = @;
    assert(@ == 1);       // Error: cannot infer a type for this `@`
    assert(a[@] == 0);    // Error: an index is not expected to have one particular type
}
```

**Solution**: Draw the value into a variable first, which gives it a type:

```rust
forall {
    let a: [i32; 2] = @;
    let x: i32 = @;       // OK: `@` is an `i32`
    assert(x == 1);
    assert(@ + 1 == x);   // OK: `@` takes the type of `x`
}
```

The error is reported once per `@`, after inference, and only when the program has no other type
error: an `@` inside an expression refused for another reason is not a second mistake.

`-@`, `~@` and `!@` are typed, and analysis rule A060 then refuses them: they draw the same values
as `@`.

### `RepeatedUzumaki`

A repeated array literal whose value contains `@`, at any depth: `[@; 4]`, `[P { x: @, y: 0 }; 4]`.
The value of `[value; N]` is evaluated once and copied into every element, so `[@; 4]` would draw
one value for all four elements rather than the four independent draws it reads as.

**Message format**: `` {location}: `@` cannot be repeated: the value of `[value; N]` is evaluated once and copied into every element, so it would draw one value for all of them; write `@` for the whole array to draw each element ``

**Solution**: Write `@` for the whole array, which draws every element:

```rust
forall {
    let xs: [i32; 4] = @;  // OK: four independent draws
}
```

---

## Mutability and Shadowing Errors

### `AssignToImmutable`

Assignment to a variable or compound target that was declared without `mut`.

**Message format**: `{location}: cannot assign to immutable variable \`{name}\``

**Example**:

```rust
fn test() {
    let x: i32 = 1;
    x = 2;  // Error: cannot assign to immutable variable `x`

    let arr: [i32; 3] = [1, 2, 3];
    arr[0] = 99;  // Error: cannot assign to immutable variable `arr`

    struct Point { x: i32, y: i32 }
    let p: Point = Point { x: 1, y: 2 };
    p.x = 10;  // Error: cannot assign to immutable variable `p`
}
```

**Solution**: Declare the variable with `let mut`.

The root variable name is extracted from the assignment left-hand side, including nested array index and member access expressions (`arr[i].field` extracts `arr`).

### `VariableShadowed`

A variable declared in an inner scope reuses a name already visible from an enclosing scope.

See the [Symbol Resolution Errors](#symbol-resolution-errors) section for full documentation.

### `LiteralOutOfRange`

A numeric literal is outside the valid range for the declared type.

**Message format**: `{location}: literal \`{value}\` is out of range for type \`{type_name}\` (valid range: {min}..={max})`

**Example**:

```rust
fn test() {
    let x: u8 = 300;   // Error: literal `300` is out of range for type `u8` (valid range: 0..=255)
    let y: i8 = -200;  // Error: literal `-200` is out of range for type `i8` (valid range: -128..=127)
}
```

**Solution**: Use a literal that fits within the type's range, or change the type annotation.

---

## Codegen Restriction Errors

> **Note**: These checks have been migrated to the analysis pass (`core/analysis`) as rules A012–A019, A022–A024. The type checker no longer emits these variants. This section is retained for historical reference; see `core/analysis/README.md` for the current authoritative documentation.

### `ArrayLiteralAsArgument`

An array literal was passed directly as a function argument.

**Example**:

```rust
fn take_arr(a: [i32; 3]) {}

fn test() {
    take_arr([1, 2, 3]);  // Error: array literals cannot be passed directly as function arguments
}
```

**Solution**: Assign the array to a variable first: `let a = [1, 2, 3]; take_arr(a);`

### `StructLiteralAsArgument`

A struct literal was passed directly as a function argument.

**Example**:

```rust
struct Point { x: i32, y: i32 }
fn take_point(p: Point) {}

fn test() {
    take_point(Point { x: 1, y: 2 });  // Error: struct literal cannot be used directly as a function argument
}
```

**Solution**: Assign the struct to a variable first: `let p = Point { x: 1, y: 2 }; take_point(p);`

### `CompoundLiteralInUnsupportedPosition`

A struct or array literal appears in an expression position that does not correspond to a variable initializer, assignment RHS, return value, or struct field value.

**Message format**: `{location}: {kind} literals can only be used in variable declarations, assignments, return statements, or as struct field values`

**Example**:

```rust
struct Point { x: i32, y: i32 }

fn test() {
    let p: Point = Point { x: 1, y: 2 };
    // Using a struct literal as a binary operand is unsupported:
    if Point { x: 0, y: 0 } == p { }  // Error
}
```

### `ArrayUzumakiAsArgument`

An array uzumaki (`@`) was passed directly as a function argument.

**Example**:

```rust
fn take_arr(a: [i32; 3]) {}

fn test() {
    take_arr(@);  // Error: array uzumaki (@) cannot be used as a function argument
}
```

**Solution**: Assign the uzumaki to a variable first: `let a: [i32; 3] = @; take_arr(a);`

### `CompoundReturnCallInExpressionPosition`

A call to a compound-returning function (one that returns an array or struct) appears in an expression position other than a `let` binding or `return` statement.

**Example**:

```rust
fn make() -> [i32; 3] { return [1, 2, 3]; }

fn test() {
    let x: i32 = make()[0];  // Error: compound-returning function calls can only appear in `let` bindings
}
```

**Solution**: Assign the result to a variable: `let arr = make(); let x = arr[0];`

### `InvalidArraySize`

The array size expression is zero, negative, or too large to fit in 32 bits.

**Example**:

```rust
fn test() {
    let arr: [i32; 0] = [];  // Error: invalid array size `0`
}
```

### `ArrayIndex64Bit`

The index expression in an array access has a 64-bit integer type. Array address computation uses 32-bit arithmetic.

**Example**:

```rust
fn test() {
    let arr: [i32; 5] = [1, 2, 3, 4, 5];
    let i: i64 = 2;
    let x = arr[i];  // Error: array index must be a 32-bit integer type, found `i64`
}
```

### `CompoundReturnCallInAssignment`

A call to a compound-returning function (one that returns an array or struct) appears on the
right-hand side of an assignment statement. The sret convention requires the caller to supply
a destination pointer, which cannot be an existing variable slot.

**Message format**: `{location}: cannot assign from a compound-returning function call; use a new variable binding instead`

**Example**:

```inference
fn make_point() -> Point { return Point { x: 1, y: 2 }; }

fn test() {
    let mut p: Point = Point { x: 0, y: 0 };
    p = make_point();  // Error: cannot assign from a compound-returning function call
}
```

**Solution**: Use a new `let` binding: `let p = make_point();`

### `MethodCallChainOnCompoundReturn`

A method call is chained directly on the result of a compound-returning function call, creating
an implicit temporary that has no named variable binding.

**Message format**: `{location}: cannot chain method calls on compound-returning functions; assign the intermediate result to a variable first`

**Example**:

```inference
fn make_point() -> Point { return Point { x: 1, y: 2 }; }

fn test() {
    let v = make_point().get_x();  // Error: cannot chain method calls on compound-returning functions
}
```

**Solution**: Assign the intermediate result first: `let p = make_point(); let v = p.get_x();`

---

## Struct Errors

### `EmptyStruct`

A struct definition has no fields and no methods.

**Message format**: `{location}: struct \`{name}\` has no fields and no methods`

**Example**:

```rust
struct Empty {}  // Error: struct `Empty` has no fields and no methods
```

**Solution**: Add at least one field, add methods in an `impl` block, or remove the struct.

### `MethodNeverAccessesSelf`

A method declares a `self` parameter but never accesses it in the body.

**Message format**: `{location}: method \`{struct_name}::{method_name}\` declares \`self\` but never accesses it; consider making it an associated function`

**Example**:

```rust
struct Counter { value: i32 }

impl Counter {
    fn reset(&self) -> i32 {
        return 0;  // never uses self
        // Error: method `Counter::reset` declares `self` but never accesses it
    }
}
```

**Solution**: Either access `self` in the body, or remove the `self` parameter and call as `Counter::reset()`.

### `MissingStructField`

A struct literal omits a required field.

**Message format**: `{location}: missing field \`{field_name}\` in struct literal \`{struct_name}\``

**Example**:

```rust
struct Point { x: i32, y: i32 }

fn test() {
    let p = Point { x: 1 };  // Error: missing field `y` in struct literal `Point`
}
```

**Solution**: Provide all fields in the struct literal.

### `UnknownStructField`

A struct literal provides a field name that does not exist on the struct.

**Message format**: `{location}: unknown field \`{field_name}\` in struct literal \`{struct_name}\``

**Example**:

```rust
struct Point { x: i32, y: i32 }

fn test() {
    let p = Point { x: 1, y: 2, z: 3 };  // Error: unknown field `z` in struct literal `Point`
}
```

**Solution**: Remove the extra field or check for a typo.

### `DuplicateStructField`

A struct literal provides the same field name more than once.

**Message format**: `{location}: duplicate field \`{field_name}\` in struct literal \`{struct_name}\``

**Example**:

```rust
struct Point { x: i32, y: i32 }

fn test() {
    let p = Point { x: 1, x: 2, y: 3 };  // Error: duplicate field `x` in struct literal `Point`
}
```

**Solution**: Provide each field exactly once.

---

## Struct Definition Errors

### `DuplicateStructFieldDefinition`

A struct definition uses the same field name more than once.

**Message format**: `{location}: duplicate field \`{field_name}\` in struct definition \`{struct_name}\``

**Example**:

```rust
struct Bad { x: i32, x: bool }  // Error: duplicate field `x` in struct definition `Bad`
```

**Solution**: Rename one of the duplicate fields.

### `RecursiveStructDefinition`

A struct field's type creates a size cycle, making the struct infinitely large.

**Message format**: `{location}: recursive struct definition: field \`{field_name}\` of struct \`{struct_name}\` has type \`{field_type}\` which creates a cycle`

Cycles through arrays (e.g., `struct A { items: [A; 3] }`) are detected too.

**Example**:

```rust
struct Node { value: i32, next: Node }  // Error: recursive struct definition
```

**Solution**: Use an index or identifier to break the cycle, or redesign the data structure.

---

## Assignment and Initialization Errors

### `InvalidAssignmentTarget`

The left-hand side of an assignment statement is not a valid lvalue.

**Message format**: `{location}: invalid assignment target; expected a variable, array element, or struct field`

Valid assignment targets are identifiers, array index expressions, and struct member access expressions.

**Example**:

```rust
fn test() {
    let mut x = 5;
    (x + 1) = 10;  // Error: invalid assignment target
}
```

### `ArrayLiteralSizeMismatch`

An array literal has a different number of elements than the declared array type specifies.

**Message format**: `{location}: array literal has {actual} elements but the declared type expects {expected}`

**Example**:

```rust
fn test() {
    let arr: [i32; 3] = [1, 2];  // Error: array literal has 2 elements but the declared type expects 3
}
```

### `DivisionByZero`

A literal zero appears in the divisor position of a `/` or `%` expression.

**Message format**: `{location}: division by zero`

**Example**:

```rust
fn test() -> i32 {
    return 10 / 0;  // Error: division by zero
}
```

---

## Enum Definition Errors

### `DuplicateEnumVariant`

An enum definition uses the same variant name more than once.

**Message format**: `{location}: duplicate variant \`{variant_name}\` in enum definition \`{enum_name}\``

**Example**:

```rust
enum Status { Active, Inactive, Active }  // Error: duplicate variant `Active`
```

**Solution**: Rename or remove the duplicate variant.

---

## Error Recovery

The type checker implements error recovery to collect multiple errors before failing. All five
compilation phases run to completion even when earlier phases produce errors. Within the
inference phase, errors from one function do not prevent checking subsequent functions.

**Example**:

```rust
fn test() -> i32 {
    let x: bool = 42;        // Error 1: type mismatch in variable definition
    let y = undefined_var;   // Error 2: use of undeclared variable
    return "string";         // Error 3: type mismatch in return statement
}
// All three errors are reported together
```

## Error Deduplication

Errors that share both an error kind and an offending symbol name are deduplicated using
a typed `(DedupKind, String)` key. The set of variants that participate is listed in
`DedupKind` (`UnknownType`, `UndefinedFunction`, `UnknownIdentifier`, `UndefinedStruct`,
`UndefinedEnum`, `SpecFunctionShadowsTopLevel`); other variants are always recorded as-is.
This means the same missing symbol is reported once regardless of how many times it is
referenced, even when registration and inference both visit it.

## Location Information

All errors include a `Location` value accessible via `TypeCheckError::location()`. The struct
has flat fields (not nested `Position` structs):

```rust
pub struct Location {
    pub offset_start: u32,
    pub offset_end: u32,
    pub start_line: u32,
    pub start_column: u32,
    pub end_line: u32,
    pub end_column: u32,
}
```

Error messages format the location as `start_line:start_column:` at the beginning:

```
1:5: type mismatch in return statement: expected `i32`, found `bool`
```

## Related Documentation

- [API Guide](./api-guide.md) - How to handle errors in code
- [Architecture](./architecture.md) - Error recovery implementation details
- [Type System](./type-system.md) - Type checking rules
