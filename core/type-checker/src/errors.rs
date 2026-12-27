//! Type Checking Error Types
//!
//! This module defines the error types produced by the type checker, providing
//! detailed context and location information for all type checking failures.
//!
//! ## Error Design
//!
//! All type checking errors:
//! - Include precise source location (line and column)
//! - Provide contextual information about the error
//! - Use descriptive error messages via `thiserror`
//! - Are collected and reported together (error recovery)
//!
//! ## Error Categories
//!
//! The error types are organized into logical categories:
//!
//! **Type Errors**:
//! - [`TypeCheckError::TypeMismatch`] - Type doesn't match expected type
//! - [`TypeCheckError::UnknownType`] - Reference to undefined type
//! - [`TypeCheckError::ExpectedArrayType`] - Expected array, found other type
//! - [`TypeCheckError::ExpectedStructType`] - Expected struct, found other type
//! - [`TypeCheckError::ExpectedEnumType`] - Expected enum, found other type
//!
//! **Symbol Resolution Errors**:
//! - [`TypeCheckError::UnknownIdentifier`] - Undeclared variable
//! - [`TypeCheckError::UndefinedFunction`] - Call to undefined function
//! - [`TypeCheckError::UndefinedStruct`] - Reference to undefined struct
//! - [`TypeCheckError::UndefinedEnum`] - Reference to undefined enum
//!
//! **Visibility Errors**:
//! - [`TypeCheckError::PrivateAccessViolation`] - Access to private symbol
//!
//! **Operator Errors**:
//! - [`TypeCheckError::InvalidBinaryOperand`] - Invalid types for binary operator
//! - [`TypeCheckError::InvalidUnaryOperand`] - Invalid type for unary operator
//! - [`TypeCheckError::BinaryOperandTypeMismatch`] - Operand types don't match
//! - [`TypeCheckError::ArithModeOnNonScalar`] - `checked`/`wrapping` over a non-scalar
//! - [`TypeCheckError::InvalidCast`] - `as` between types that are not both integers
//! - [`TypeCheckError::RedundantCast`] - `as` to the type the operand already has
//! - [`TypeCheckError::CastOfLiteral`] - `as` applied to a bare integer literal
//! - [`TypeCheckError::CastOfUzumaki`] - `as` applied to an operand that takes its type
//!   from an `@`
//!
//! **Function and Method Errors**:
//! - [`TypeCheckError::ArgumentCountMismatch`] - Wrong number of arguments
//! - [`TypeCheckError::MethodNotFound`] - Undefined method on type
//! - [`TypeCheckError::MethodCallOnNonStruct`] - Method call on primitive type
//!
//! **Other Errors**:
//! - [`TypeCheckError::FieldNotFound`] - Undefined struct field
//! - [`TypeCheckError::VariantNotFound`] - Undefined enum variant
//! - [`TypeCheckError::ArrayIndexNotNumeric`] - Non-numeric array index
//! - And more...
//!
//! ## Error Recovery
//!
//! The type checker implements error recovery to collect multiple errors:
//!
//! ```ignore
//! fn example() -> i32 {
//!     let x: bool = 42;        // Error 1: type mismatch
//!     let y = undefined_var;   // Error 2: undeclared variable
//!     return "string";         // Error 3: wrong return type
//! }
//! // All three errors reported together
//! ```
//!
//! ## Usage Example
//!
//! ```ignore
//! use inference_type_checker::TypeCheckerBuilder;
//!
//! match TypeCheckerBuilder::build_typed_context(arena) {
//!     Ok(completed) => {
//!         // Type checking succeeded
//!     }
//!     Err(e) => {
//!         // Error contains all collected errors
//!         eprintln!("Type checking failed:");
//!         for error_msg in e.to_string().split("; ") {
//!             eprintln!("  - {}", error_msg);
//!         }
//!     }
//! }
//! ```

use std::fmt::{self, Display, Formatter};

use inference_ast::nodes::{ArithMode, Location, OperatorKind, UnaryOperatorKind};
use thiserror::Error;

use crate::const_int::ConstInt;
use crate::type_info::{CastKind, NumberType, TypeInfo, TypeInfoKind};

/// The note a [`TypeCheckError::InvalidCast`] carries, with its leading line
/// break, or nothing when no advice is more specific than the message.
fn invalid_cast_note(from: &TypeInfo, to: &TypeInfo) -> String {
    match (&from.kind, &to.kind) {
        (TypeInfoKind::Bool, _) => String::from(
            "\nnote: a `bool` has no numeric value; choose the integer with an `if` on it",
        ),
        (TypeInfoKind::Number(_), TypeInfoKind::Bool) => {
            String::from("\nnote: to test an integer, compare it, as in `x != 0`")
        }
        (TypeInfoKind::Generic(name), _) | (_, TypeInfoKind::Generic(name)) => format!(
            "\nnote: `{name}` stands for any type at instantiation, so the conversion cannot be \
             checked once for all of them; take the parameter at a concrete integer type"
        ),
        _ => String::new(),
    }
}

/// The note a [`TypeCheckError::BinaryOperandTypeMismatch`] carries.
///
/// Two integer operands can always be made to agree with `as`, and the note
/// names the conversion that loses nothing when there is one: the narrower
/// operand converted to the wider when one holds every value of the other, or
/// both converted to the narrowest type that holds every value of both. When no
/// type does, choosing is the author's decision, and the note says what the
/// conversion does with a value that does not fit. Operands that are not both
/// integers never combine.
fn binary_mismatch_note(left: &TypeInfo, right: &TypeInfo) -> String {
    let (TypeInfoKind::Number(l), TypeInfoKind::Number(r)) = (&left.kind, &right.kind) else {
        return format!(
            "`{left}` and `{right}` never combine; change one of the two declarations so both \
             operands have the same type"
        );
    };
    let (l, r) = (*l, *r);
    let widening = |side: &str, narrow: NumberType, wide: NumberType| {
        format!(
            "Inference has no implicit widening; convert the {side} operand with `as {wide}` — \
             every `{narrow}` value fits `{wide}`, so this conversion cannot fail",
            narrow = narrow.as_str(),
            wide = wide.as_str()
        )
    };
    if NumberType::cast_kind(l, r) == CastKind::Lossless {
        return widening("left", l, r);
    }
    if NumberType::cast_kind(r, l) == CastKind::Lossless {
        return widening("right", r, l);
    }
    match NumberType::narrowest_common(l, r) {
        Some(common) => format!(
            "Inference has no implicit widening, and neither `{l}` nor `{r}` holds every value of \
             the other; convert both operands with `as {c}`, which holds every value of both",
            l = l.as_str(),
            r = r.as_str(),
            c = common.as_str()
        ),
        None => format!(
            "Inference has no implicit widening, and no integer type holds every value of both \
             `{l}` and `{r}`; decide which type the operation belongs to and convert the other \
             operand with `as`, which traps if the value does not fit (write `wrapping(... as T)` \
             to keep the low bits instead)",
            l = l.as_str(),
            r = r.as_str()
        ),
    }
}

/// How a diagnostic names the kind of value an arithmetic-mode annotation was
/// written over, together with the clause saying why the annotation has nothing
/// to govern there.
///
/// Read off the type the annotation encloses rather than carried beside it, so
/// the phrase and the rendered type cannot describe different things.
///
/// The clause travels with the noun because it is not the same clause for every
/// kind. Only the unit value has no value in expression position; a struct or an
/// array is a perfectly good value, and saying otherwise of one would be a
/// sentence the reader can see is false about the code in front of them. What is
/// true of every kind here is narrower: `+`, `-`, `*` and unary `-` do not apply
/// to it.
fn arith_mode_inner_clause(found: &TypeInfo) -> &'static str {
    match &found.kind {
        // The one kind the "no value in expression position" clause is true of.
        TypeInfoKind::Unit => {
            "the unit value, which those operators never combine and which has no value in \
             expression position here"
        }
        TypeInfoKind::Array(_, _) | TypeInfoKind::Struct(_, _) | TypeInfoKind::Custom(_) => {
            "an aggregate, which those operators never combine"
        }
        // Not reachable from source at this position: a function type is
        // recorded on the callee of a call, and a call expression's own type is
        // its return type, so nothing an annotation can enclose carries one. The
        // arm is here for totality and says what would be true of one.
        TypeInfoKind::Function(_) | TypeInfoKind::FunctionType(..) => {
            "a function value, which is not a number those operators apply to"
        }
        TypeInfoKind::Enum(_, _) => {
            "an enumeration value, which is not a number those operators apply to"
        }
        TypeInfoKind::String => "a string value, which is not a number those operators apply to",
        TypeInfoKind::Generic(_) => {
            "a type variable, which is not a number those operators apply to"
        }
        TypeInfoKind::QualifiedName(_) | TypeInfoKind::Qualified(_) => {
            "a named type, which is not a number those operators apply to"
        }
        TypeInfoKind::Spec(_) => "a specification, which is not a number those operators apply to",
        // Both are accepted by the rule that raises this, so neither reaches the
        // message; the arms keep the classification total and say something true
        // rather than something convenient.
        TypeInfoKind::Bool => "a truth value, which is not a number those operators apply to",
        TypeInfoKind::Number(_) => {
            "a number, which those operators do apply to — a scalar never reaches this message"
        }
    }
}

/// Kind of symbol registration for registration error context.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegistrationKind {
    Struct,
    Enum,
    Spec,
    Function,
    Method,
    Variable,
}

impl Display for RegistrationKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            RegistrationKind::Struct => write!(f, "struct"),
            RegistrationKind::Enum => write!(f, "enum"),
            RegistrationKind::Spec => write!(f, "spec"),
            RegistrationKind::Function => write!(f, "function"),
            RegistrationKind::Method => write!(f, "method"),
            RegistrationKind::Variable => write!(f, "variable"),
        }
    }
}

/// Where a type was required of an expression — the position a mismatch is
/// reported against, and the position that gives an integer literal the type it
/// denotes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypeMismatchContext {
    Assignment,
    Return,
    VariableDefinition,
    BinaryOperation(OperatorKind),
    Condition,
    Assert,
    FunctionArgument {
        function_name: String,
        arg_name: String,
        arg_index: usize,
    },
    MethodArgument {
        type_name: String,
        method_name: String,
        arg_name: String,
        arg_index: usize,
    },
    ArrayElement,
    StructField {
        struct_name: String,
        field_name: String,
    },
    /// An operand that took the type its peer already had, rather than a type
    /// its surroundings required. Provenance only: nothing constructs a
    /// [`TypeCheckError::TypeMismatch`] with it, and
    /// [`TypeMismatchContext::literal_typing_reason`] intercepts it. The
    /// `Display` arm exists so the enum stays renderable in the mismatch frame
    /// if a future position ever does report against an operand.
    BinaryPeerOperand(OperatorKind),
}

impl Display for TypeMismatchContext {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            TypeMismatchContext::Assignment => write!(f, "in assignment"),
            TypeMismatchContext::Return => write!(f, "in return statement"),
            TypeMismatchContext::VariableDefinition => write!(f, "in variable definition"),
            TypeMismatchContext::BinaryOperation(op) => write!(f, "in binary operation `{op:?}`"),
            TypeMismatchContext::Condition => write!(f, "in condition"),
            TypeMismatchContext::Assert => write!(f, "in assert statement"),
            TypeMismatchContext::FunctionArgument {
                function_name,
                arg_name,
                arg_index,
            } => write!(
                f,
                "in argument {arg_index} `{arg_name}` of function `{function_name}`"
            ),
            TypeMismatchContext::MethodArgument {
                type_name,
                method_name,
                arg_name,
                arg_index,
            } => write!(
                f,
                "in argument {arg_index} `{arg_name}` of method `{type_name}::{method_name}`"
            ),
            TypeMismatchContext::ArrayElement => write!(f, "in array element"),
            TypeMismatchContext::StructField {
                struct_name,
                field_name,
            } => write!(f, "in field `{field_name}` of struct `{struct_name}`"),
            TypeMismatchContext::BinaryPeerOperand(op) => {
                write!(f, "in an operand of `{op:?}`")
            }
        }
    }
}

impl TypeMismatchContext {
    /// Why an integer literal has the type this position gave it, phrased as
    /// the tail of "the literal is typed `T` …".
    ///
    /// Most positions render through [`Display`], so a position added later
    /// reads correctly here without being listed. Three do not:
    ///
    /// - A peer-typed operand was required to be nothing by its surroundings;
    ///   it took the type its neighbour already had, which is a different
    ///   sentence, not a different position.
    /// - The two argument positions drop the `arg_name`, which is the
    ///   synthesized `arg{i}` placeholder rather than a name from the source —
    ///   function signatures do not record parameter names. A mismatch message
    ///   has carried that placeholder for a long time; a note explaining where
    ///   a type came from must not introduce an identifier the reader cannot
    ///   find in their own program.
    #[must_use = "this renders a diagnostic note and has no side effects"]
    pub fn literal_typing_reason(&self) -> String {
        match self {
            TypeMismatchContext::BinaryPeerOperand(op) => {
                format!("to match the other operand of `{op:?}`")
            }
            TypeMismatchContext::FunctionArgument {
                function_name,
                arg_index,
                ..
            } => {
                format!(
                    "by the type expected in argument {arg_index} of function `{function_name}`"
                )
            }
            TypeMismatchContext::MethodArgument {
                type_name,
                method_name,
                arg_index,
                ..
            } => format!(
                "by the type expected in argument {arg_index} of method `{type_name}::{method_name}`"
            ),
            position => format!("by the type expected {position}"),
        }
    }
}

/// Context for visibility violation errors to provide specific error messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VisibilityContext {
    Function {
        name: String,
    },
    Struct {
        name: String,
    },
    Enum {
        name: String,
    },
    Field {
        struct_name: String,
        field_name: String,
    },
    Method {
        type_name: String,
        method_name: String,
    },
    Import {
        path: String,
    },
    Constant {
        name: String,
    },
}

impl Display for VisibilityContext {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            VisibilityContext::Function { name } => write!(f, "function `{name}`"),
            VisibilityContext::Struct { name } => write!(f, "struct `{name}`"),
            VisibilityContext::Enum { name } => write!(f, "enum `{name}`"),
            VisibilityContext::Field {
                struct_name,
                field_name,
            } => write!(f, "field `{field_name}` of struct `{struct_name}`"),
            VisibilityContext::Method {
                type_name,
                method_name,
            } => write!(f, "method `{method_name}` on type `{type_name}`"),
            VisibilityContext::Import { path } => write!(f, "item `{path}`"),
            VisibilityContext::Constant { name } => write!(f, "constant `{name}`"),
        }
    }
}

/// Categorizes errors that participate in `(DedupKind, name)` deduplication.
///
/// The set is empirical: only variants that the registration and inference
/// passes have actually been observed to emit for the same symbol twice are
/// listed here. Other `TypeCheckError` variants are always recorded as-is.
/// When adding a new diagnostic that the walker can hit from multiple
/// passes, extend both this enum and `TypeCheckError::dedup_key`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum DedupKind {
    UnknownType,
    UndefinedFunction,
    UnknownIdentifier,
    UndefinedStruct,
    UndefinedEnum,
    SpecFunctionShadowsTopLevel,
    ImportedItemNotFound,
}

/// The sentence [`TypeCheckError::AmbiguousExternModule`] carries when the
/// clauses it names mix a linked module with a host import.
///
/// Those two can name one import module string and still be two bindings, which
/// is the one case where the module list alone explains nothing: it reads as a
/// name repeated. What separates them is who supplies the body, so that is what
/// the sentence says.
///
/// Leads with a space: it is concatenated onto the sentence before it, and is
/// empty for a list that names genuinely different modules.
///
/// Crate-internal: the only thing outside the crate can do with half a sentence
/// is match on it, and a caller matching on a fragment of a message would pin
/// wording this module is free to reword.
pub(crate) const MIXED_PROVIDER_NOTE: &str =
    " A `host::` clause and a linked one are two different bindings even when they reduce to the \
     same import module string: a linked body is merged into the artifact at build time, while a \
     host body is supplied by the embedder at run time.";

/// Why a module-scope `const` initializer has no value: the operation in it that
/// would trap if the program ran it, as
/// [`TypeCheckError::ConstEvaluationFailed`] reports it.
///
/// Each reason is a run-time trap the compiler meets ahead of time, worded as
/// the fact about the operands rather than as a trap, because nothing ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConstEvalFailure {
    /// A literal whose value does not fit the type it is written at.
    LiteralOutOfRange { literal: String, number: NumberType },
    /// A checked `+`, `-`, `*` or unary `-` whose exact result does not fit its
    /// type. `op` is the operator as written; `exact` is `None` when the exact
    /// result is beyond the 128-bit range.
    Overflow {
        op: &'static str,
        exact: Option<ConstInt>,
        number: NumberType,
    },
    /// A `/` or `%` whose divisor is zero.
    DivisionByZero { op: &'static str },
    /// A signed `/` of the type's minimum by `-1`, whose quotient is one past
    /// the maximum.
    DivisionOverflow { number: NumberType },
    /// A `<<` or `>>` whose count is not below the operand's bit width.
    ShiftCountOutOfRange {
        op: &'static str,
        count: ConstInt,
        number: NumberType,
    },
    /// An index past the end of the constant array it reads.
    IndexOutOfBounds { index: ConstInt, length: u32 },
    /// A checked narrowing `as` whose operand's value does not fit the target
    /// type `to`.
    CastOutOfRange { value: ConstInt, to: NumberType },
    /// A value of more bytes than the largest linear memory holds. `bytes` is
    /// `u64::MAX` for a size too large to count.
    TooLarge { bytes: u64 },
}

impl Display for ConstEvalFailure {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            ConstEvalFailure::LiteralOutOfRange { literal, number } => {
                let range = number.range();
                write!(
                    f,
                    "the literal `{literal}` does not fit `{}`, whose values are {}..={}",
                    number.as_str(),
                    range.start(),
                    range.end()
                )
            }
            ConstEvalFailure::Overflow { op, exact, number } => {
                let range = number.range();
                let exact = match exact {
                    Some(exact) => exact.to_string(),
                    None => String::from("a value beyond the 128-bit range"),
                };
                write!(
                    f,
                    "`{op}` produces {exact}, which does not fit `{}` ({}..={}); write \
                     `wrapping(...)` around it if the two's-complement wrap is the value you mean",
                    number.as_str(),
                    range.start(),
                    range.end()
                )
            }
            ConstEvalFailure::DivisionByZero { op } => write!(f, "`{op}` divides by zero"),
            ConstEvalFailure::DivisionOverflow { number } => write!(
                f,
                "`/` divides the smallest `{ty}` by -1, and the quotient does not fit `{ty}`",
                ty = number.as_str()
            ),
            ConstEvalFailure::ShiftCountOutOfRange { op, count, number } => write!(
                f,
                "`{op}` shifts by {count}, but a `{}` shift count must be in 0..{}",
                number.as_str(),
                number.bits()
            ),
            ConstEvalFailure::IndexOutOfBounds { index, length } => write!(
                f,
                "index {index} is out of bounds for an array of length {length}; valid indices \
                 are 0..{length}"
            ),
            ConstEvalFailure::TooLarge { bytes } => {
                let size = if *bytes == u64::MAX {
                    String::from("more bytes than a 64-bit count holds")
                } else {
                    format!("{bytes} bytes")
                };
                write!(
                    f,
                    "its value is {size}, and the largest linear memory holds 4294967296"
                )
            }
            ConstEvalFailure::CastOutOfRange { value, to } => {
                let range = to.range();
                write!(
                    f,
                    "`as {ty}` receives {value}, which does not fit `{ty}` ({}..={}); write \
                     `wrapping(... as {ty})` to keep the low {} bits (`{}`) if that is the value \
                     you mean",
                    range.start(),
                    range.end(),
                    to.bits(),
                    value.wrap_into(*to),
                    ty = to.as_str()
                )
            }
        }
    }
}

/// Represents a type checking error with source location.
/// All type errors are tied to AST nodes and must have a location.
#[derive(Debug, Clone, Error)]
pub enum TypeCheckError {
    #[error("{location}: type mismatch {context}: expected `{expected}`, found `{found}`")]
    TypeMismatch {
        expected: TypeInfo,
        found: TypeInfo,
        context: TypeMismatchContext,
        location: Location,
    },

    #[error("{location}: unknown type `{name}`")]
    UnknownType { name: String, location: Location },

    #[error("{location}: use of undeclared variable `{name}`")]
    UnknownIdentifier { name: String, location: Location },

    #[error("{location}: call to undefined function `{name}`")]
    UndefinedFunction { name: String, location: Location },

    /// The callee of a call is an expression a call cannot go through: `0()`,
    /// `(f)()`, `f()()`. `location` is the callee's. The wording does not say
    /// the callee "is not a function": `(f)()` wraps one, and what is refused
    /// is the form.
    #[error("{location}: this expression cannot be called; a call names its function directly, by a name, a `::` path to one, or a method on a value, and not through parentheses or another call's result")]
    CalleeNotAFunction { location: Location },

    #[error("{location}: struct `{name}` is not defined")]
    UndefinedStruct { name: String, location: Location },

    #[error("{location}: field `{field_name}` not found on struct `{struct_name}`")]
    FieldNotFound {
        struct_name: String,
        field_name: String,
        location: Location,
    },

    #[error("{location}: variant `{variant_name}` not found on enum `{enum_name}`")]
    VariantNotFound {
        enum_name: String,
        variant_name: String,
        location: Location,
    },

    #[error("{location}: enum `{name}` is not defined")]
    UndefinedEnum { name: String, location: Location },

    #[error("{location}: type member access requires an enum type, found `{found}`")]
    ExpectedEnumType { found: TypeInfo, location: Location },

    #[error("{location}: method `{method_name}` not found on type `{type_name}`")]
    MethodNotFound {
        type_name: String,
        method_name: String,
        location: Location,
    },

    #[error("{location}: {kind} `{name}` expects {expected} arguments, but {found} provided")]
    ArgumentCountMismatch {
        kind: &'static str,
        name: String,
        expected: usize,
        found: usize,
        location: Location,
    },

    /// A call writes some of its arguments with a label and the rest without.
    ///
    /// Binding is positional, and a label is only ever checked against the
    /// parameter it sits opposite, so a partly labelled list asserts something
    /// the call cannot honour. Before this was diagnosed no stage read a label
    /// at all: `subtract(left: 10, 3)` compiled as if it had been written
    /// `subtract(10, 3)`, and the reader had no way to tell that the one name
    /// present was decoration. The specification requires all-or-nothing
    /// labelling, which keeps the written form and the binding in agreement.
    #[error(
        "{location}: named and positional arguments cannot be mixed in one call; when any argument is named, all arguments must be named"
    )]
    MixedNamedAndPositionalArguments { location: Location },

    /// A call labels an argument with a name the callee declares for no
    /// parameter.
    ///
    /// Labels were discarded before binding, so a misspelled or stale name
    /// compiled and its argument bound by position to whichever parameter it
    /// faced — renaming a parameter left every call site of the old name
    /// silently valid. A parameter written `_: T`, and every parameter of an
    /// `external fn` declared by type alone, binds no name, so a label aimed at
    /// one of those positions names no parameter and is reported here.
    #[error("{location}: unknown argument label `{label}` in call to {kind} `{name}`")]
    UnknownArgumentLabel {
        kind: &'static str,
        name: String,
        label: String,
        location: Location,
    },

    /// A call labels its arguments with names the callee declares, but not in
    /// declaration order.
    ///
    /// Binding stays positional the whole way down — code generation, the proof
    /// obligations and the emitted Rocq module all consume arguments in written
    /// order — so a reordered list computed something other than what it read
    /// as: `subtract(right: 3, left: 10)` returned `3 - 10` while naming
    /// `left = 10`. A proof discharged against the emitted module was then a
    /// proof about a program the source does not describe. A label asserts the
    /// order it is written in; it does not rearrange the call.
    #[error(
        "{location}: argument label `{label}` is out of order: it names parameter {expected_position} of {kind} `{name}` but appears at position {found_position}; named arguments must be given in declaration order"
    )]
    ArgumentLabelOutOfOrder {
        kind: &'static str,
        name: String,
        label: String,
        expected_position: usize,
        found_position: usize,
        location: Location,
    },

    #[error(
        "{location}: type parameter count mismatch for `{name}`: expected {expected}, found {found}"
    )]
    TypeParameterCountMismatch {
        name: String,
        expected: usize,
        found: usize,
        location: Location,
    },

    #[error(
        "{location}: {expected_kind} operator `{operator:?}` cannot be applied to {operand_desc}"
    )]
    InvalidBinaryOperand {
        operator: OperatorKind,
        expected_kind: &'static str,
        operand_desc: &'static str,
        found_types: (TypeInfo, TypeInfo),
        location: Location,
    },

    /// `checked(e)` / `wrapping(e)` over an expression that is not scalar.
    ///
    /// Both annotations say how the `+`, `-`, `*`, unary `-` and `as`
    /// conversions that can lose a value written inside them treat a result
    /// that does not fit its type. A `bool` expression is
    /// squarely in scope — `checked(a + b == c)` and `wrapping(a * b > c)` are
    /// the comparison-of-sums shapes an author writes at a boundary — so the
    /// line is drawn at the scalar types: a struct, an array, a unit value or a
    /// function has no arithmetic anywhere inside it to govern.
    ///
    /// Whether the annotation actually reaches an operator is a separate
    /// question, and not this one: `wrapping(x)` is well-typed here and is
    /// reported by the analysis rule that owns decorative annotations.
    #[error(
        "{location}: `{spelling}(...)` cannot be applied to `{found_type}`; the annotation fixes \
         how `+`, `-`, `*`, unary `-` and a lossy `as` behave when their result does not fit its \
         type, which is a property of the scalar number types, and `{found_type}` is \
         {clause}\nnote: \
         annotate the arithmetic on the scalar leaves instead, as in \
         `P {{ x: {spelling}(a + b) }}` or `arr[{spelling}(i + 1)]`",
        spelling = .mode.spelling(),
        clause = arith_mode_inner_clause(.found_type)
    )]
    ArithModeOnNonScalar {
        /// The annotation as written. Carried as the mode rather than as its
        /// spelling so this variant holds what every other diagnostic about an
        /// arithmetic-mode annotation holds, and the rendering is one call.
        mode: ArithMode,
        found_type: TypeInfo,
        location: Location,
    },

    /// `e as T` where the operand's type or the target is not an integer type.
    ///
    /// `as` converts between integers and nothing else: a `bool` has no numeric
    /// value to convert, and a generic parameter stands for every type at once,
    /// so no single conversion could be checked for it. The note, when there is
    /// one, names what to write instead (see [`invalid_cast_note`]).
    #[error(
        "{location}: cannot convert `{from}` to `{to}` with `as`; `as` converts only between the \
         integer types (`i8`, `i16`, `i32`, `i64`, `i128`, `u8`, `u16`, `u32`, `u64`, \
         `u128`){note}",
        note = invalid_cast_note(.from, .to)
    )]
    InvalidCast {
        from: TypeInfo,
        to: TypeInfo,
        location: Location,
    },

    /// `e as T` where `e` already has type `T`. The conversion changes nothing,
    /// and in code that is read as a proof a conversion that does nothing is a
    /// question the reader has to answer for no reason.
    #[error(
        "{location}: the operand already has type `{ty}`, so `as {ty}` converts nothing; remove it"
    )]
    RedundantCast { ty: TypeInfo, location: Location },

    /// `literal as T`. A conversion is not a position that gives a literal its
    /// type, so the literal would first default to `i32` and only then be
    /// converted, which is never what writing it next to a type means. `literal`
    /// is the spelling as written, sign included.
    #[error(
        "{location}: `as` cannot be applied to the literal `{literal}`: a literal takes its type \
         from where it is written, and `as` is not such a place (the literal would first default \
         to `i32`)\nnote: write the literal where the type `{to}` is expected, as in \
         `let x: {to} = {literal};`"
    )]
    CastOfLiteral {
        literal: String,
        to: TypeInfo,
        location: Location,
    },

    /// `@ as T`, `(-@) as T`, `(@ + 1) as T`: an operand with no type of its
    /// own. Like a literal, `@` takes its type from where it is written, and a
    /// conversion is not such a place, so the draw would have no type to be
    /// made at. Reported for any operand that is left untyped without a
    /// diagnostic of its own, whatever the target.
    #[error(
        "{location}: `as` cannot be applied to an operand with no type of its own: an `@` takes \
         its type from where it is written, and `as` is not such a place\nnote: write `@` where \
         the type `{to}` is expected, as in `let x: {to} = @;`"
    )]
    CastOfUzumaki { to: TypeInfo, location: Location },

    #[error(
        "{location}: unary operator `{operator:?}` can only be applied to {expected_type}, found `{found_type}`"
    )]
    InvalidUnaryOperand {
        operator: UnaryOperatorKind,
        expected_type: &'static str,
        found_type: TypeInfo,
        location: Location,
    },

    /// Both operands already have types of their own, so neither can take the
    /// other's — an integer literal in either position would have done so. A
    /// reader coming from C expects a promotion, so the note says there is none
    /// and, when both operands are integers, names the `as` conversion that
    /// makes them agree (see [`binary_mismatch_note`]).
    #[error(
        "{location}: cannot apply operator `{operator:?}` to operands of different types: `{left}` and `{right}`\nnote: {note}",
        note = binary_mismatch_note(.left, .right)
    )]
    BinaryOperandTypeMismatch {
        operator: OperatorKind,
        left: TypeInfo,
        right: TypeInfo,
        location: Location,
    },

    #[error("{location}: self reference not allowed in standalone function `{function_name}`")]
    SelfReferenceInFunction {
        function_name: String,
        location: Location,
    },

    #[error("{location}: self reference is only allowed in methods, not functions")]
    SelfReferenceOutsideMethod { location: Location },

    /// An instance call lowers the receiver ahead of the arguments written at
    /// the call site while the callee's parameters keep declaration order, so a
    /// receiver declared after another parameter would bind that argument's
    /// value. Rejecting the declaration is what keeps the confusion out of code
    /// generation: before it was diagnosed, such a method returned a silently
    /// wrong result, and when the swapped values differed in width it emitted a
    /// module that fails WebAssembly validation.
    #[error(
        "{location}: `self` must be the first parameter of method `{function_name}`\nnote: a method call passes the receiver ahead of the arguments written at the call site, so the first parameter position is reserved for it; move `self` (or `mut self`) to the front of the parameter list"
    )]
    SelfReferenceNotFirstParameter {
        function_name: String,
        location: Location,
    },

    /// Two parameters of one function-like declaration bind the same name. A
    /// repeated `self` receiver participates under the name `self`.
    ///
    /// The repeat is not shadowing: a body reference resolves to the first
    /// binding, so the later parameter is unreachable and the value passed for it
    /// is unnameable. Code generation keys parameter slots by name and asserts
    /// the collision away rather than emitting a module, delegating the diagnosis
    /// here. Naming the mistake is what makes that delegation real — the
    /// scope-registration failure it replaces surfaced the symbol table's
    /// internal wording, and covered only declarations whose parameters reach a
    /// scope, leaving an `external fn` accepted.
    #[error(
        "{location}: parameter `{parameter_name}` is declared more than once in `{function_name}`"
    )]
    DuplicateParameterName {
        function_name: String,
        parameter_name: String,
        location: Location,
    },

    /// Two type-parameter binders of one function declaration bind the same name.
    ///
    /// The repeat is not shadowing: an annotation in the signature or the body
    /// resolves to the first binder, so the later one is unnameable while still
    /// counting towards the declared arity. Every call site is then asked for an
    /// argument no parameter position can supply, and the resulting
    /// "cannot infer type parameter" reports the consequence at the caller rather
    /// than the mistake at the declaration.
    #[error(
        "{location}: type parameter `{parameter_name}` is declared more than once in `{function_name}`"
    )]
    DuplicateTypeParameterName {
        function_name: String,
        parameter_name: String,
        location: Location,
    },

    #[error("{location}: cannot resolve import path: {path}")]
    ImportResolutionFailed { path: String, location: Location },

    /// A `::`-qualified path whose prefix names a known namespace (a file or an
    /// imported namespace) but whose final segment does not name a value in it —
    /// either nothing of that name exists, or it names a non-value item such as a
    /// function. Replaces the misleading "enum `lib` is not defined" that the
    /// enum-variant fallback would otherwise produce for a namespace path.
    #[error("{location}: cannot resolve `{path}`{}", names.as_ref().map_or(String::new(), |n| format!(": `{path}` names {n}, not a value")))]
    QualifiedPathNotAValue {
        path: String,
        /// What the final segment names instead of a value (`a function`), or
        /// `None` when nothing of that name exists in the namespace.
        names: Option<String>,
        location: Location,
    },

    /// A namespace-qualified call whose target function exists, but the path is
    /// blocked because an intermediate file imported the next namespace with a
    /// plain `use` rather than `pub use`. The function is reachable in principle
    /// — only the missing re-export hides it — so the fix is to add `pub use`,
    /// not to correct the path. Distinct from [`Self::UndefinedFunction`], which
    /// fires when no such function exists.
    #[error(
        "{location}: call to `{path}` is blocked: an intermediate file imports the next namespace with a plain `use`; change it to `pub use` to re-export the path"
    )]
    QualifiedPathNotReexported { path: String, location: Location },

    /// A path-form `use a::b;` was written without a project context (the
    /// string-parse and REPL paths have only the entry file), so the named file
    /// cannot exist. Distinct from a typo: the fix is to build the project, not
    /// to correct the path.
    #[error(
        "{location}: file imports require a project context: `use {path};` names a source file, which is only resolvable when building a project (not a single string-parsed file)"
    )]
    FileImportWithoutProjectContext { path: String, location: Location },

    /// A qualified call `ns::fn()` whose head `ns` names a file in the project but
    /// was never bound by a `use` in the calling file. The head is a namespace, not
    /// a type, so a "method not found on type `ns`" diagnostic would point at the
    /// wrong fix; the fix is to import the namespace.
    #[error(
        "{location}: namespace `{namespace}` is not imported; add `use {namespace};` to call `{namespace}::{function}`"
    )]
    UnimportedNamespaceCall {
        namespace: String,
        function: String,
        location: Location,
    },

    /// An absolute `dir::file::item` reference whose namespace prefix names a real
    /// project file the accessing file never imported. The full namespace path is
    /// known here, so the fix is exact (`use lib::geom;`). A file may only reach
    /// another file's surface through a `use`; an absolute path — whether a call,
    /// a type, or a const value — is not an exception to that, which is why this
    /// is reported rather than silently resolved.
    #[error(
        "{location}: namespace `{namespace}` is not imported; add `use {namespace};` to reach `{namespace}::{item}`"
    )]
    UnimportedAbsoluteNamespacePath {
        namespace: String,
        item: String,
        location: Location,
    },

    /// A `::`-qualified path whose namespace portion is not an imported namespace,
    /// and whose target file is not in the compilation closure (no `mod_scopes`
    /// key covers the namespace portion). Unlike
    /// [`Self::UnimportedAbsoluteNamespacePath`], the namespace cannot be *proven*
    /// to exist here, so the suggestion is hedged: if `{namespace}` does name a
    /// source file, importing it is the fix; if it is a typo, the path is simply
    /// wrong. The hedged wording keeps the confident variant's "the namespace
    /// provably exists; this exact `use` resolves it" contract intact.
    #[error(
        "{location}: could not resolve `{path}`: `{namespace}` is not an imported namespace. if `{namespace}` names a source file, import it with `use {namespace};`"
    )]
    UnresolvedNamespacePath {
        path: String,
        namespace: String,
        location: Location,
    },

    /// An item import `use a::b::{x};` named an item `x` that does not exist in
    /// file `a::b`.
    #[error("{location}: item `{item}` not found in file `{file}`")]
    ImportedItemNotFound {
        item: String,
        file: String,
        location: Location,
    },

    /// An item import named an item that exists in the target file but is not
    /// `pub`, so it cannot cross the file boundary. Carries the definition site so
    /// the fix (adding `pub`) can be pointed at directly.
    #[error(
        "{location}: item `{item}` in file `{file}` is private\nnote: `{item}` is defined at {definition_location} in file `{file}`; add `pub` to export it"
    )]
    ImportedItemPrivate {
        item: String,
        file: String,
        location: Location,
        definition_location: Location,
    },

    /// An imported name collides with a name already bound in the importing
    /// file — either a local definition or an earlier import.
    #[error("{location}: imported name `{name}` collides with {with} of the same name")]
    ImportNameCollision {
        name: String,
        with: String,
        location: Location,
    },

    /// `use a::b::{};` — a braced item import with no items. The braces say
    /// "import items" but none are listed, so the directive does nothing.
    #[error(
        "{location}: empty import list in `use {path}::{{}};` — import the file (`use {path};`) or list the items to import (`use {path}::{{x, y}};`)"
    )]
    EmptyImportList { path: String, location: Location },

    /// A cycle among definition *values* — consts whose initializers reference
    /// each other — across one or more files.
    /// `cycle` names the members in order (e.g. `A -> B -> A`). File-to-file
    /// import cycles are allowed and never reach here; only value cycles, which
    /// have no computable evaluation order, are rejected.
    #[error("{location}: circular definition detected: {cycle}")]
    CircularDefinition { cycle: String, location: Location },

    #[error("{location}: error registering {kind} `{name}`{}", reason.as_ref().map_or(String::new(), |r| format!(": {}", r)))]
    RegistrationFailed {
        kind: RegistrationKind,
        name: String,
        reason: Option<String>,
        location: Location,
    },

    /// A function defined inside a `spec` block shadows a top-level function
    /// of the same name. Shadowing across the spec/top-level boundary is
    /// rejected because codegen prefers the spec-mangled lookup but the
    /// type-checker types call sites against the closest binding, so the two
    /// layers would silently disagree on which callee is invoked. Rename one
    /// side to disambiguate.
    #[error(
        "{location}: function `{function_name}` inside spec `{spec_name}` shadows a top-level function of the same name; rename one to disambiguate"
    )]
    SpecFunctionShadowsTopLevel {
        spec_name: String,
        function_name: String,
        location: Location,
    },

    #[error("{location}: expected an array type, found `{found}`")]
    ExpectedArrayType { found: TypeInfo, location: Location },

    #[error("{location}: member access requires a struct type, found `{found}`")]
    ExpectedStructType { found: TypeInfo, location: Location },

    #[error("{location}: cannot call method on non-struct type `{found}`")]
    MethodCallOnNonStruct { found: TypeInfo, location: Location },

    #[error("{location}: array index must be of number type, found `{found}`")]
    ArrayIndexNotNumeric { found: TypeInfo, location: Location },

    #[error(
        "{location}: array elements must be of the same type: expected `{expected}`, found `{found}`"
    )]
    ArrayElementTypeMismatch {
        expected: TypeInfo,
        found: TypeInfo,
        location: Location,
    },

    #[error(
        "{location}: cannot infer a type for this `@`: it takes its type from where it is written\nnote: \
         draw the value into a variable first, as in `let x: i32 = @;`"
    )]
    CannotInferUzumakiType { location: Location },

    /// A call site leaves a declared type parameter unbound.
    ///
    /// A type argument is only ever inferred from the argument types at a call
    /// site — a call has no place to write one — so the note names the two
    /// repairs that exist: give some parameter the type parameter's type, or drop
    /// a binder nothing determines. Advising an explicit type argument would name
    /// a repair that cannot be typed.
    ///
    /// One report per unbound parameter is the whole report: a second message
    /// covering the signature would render one failure twice at one location.
    #[error(
        "{location}: cannot infer type parameter `{param_name}` for `{function_name}`\nnote: a type argument is inferred from the argument types at the call site, and no argument here determines `{param_name}`; declare a parameter of type `{param_name}` so a call fixes it, or drop the binder"
    )]
    CannotInferTypeParameter {
        function_name: String,
        param_name: String,
        location: Location,
    },

    #[error(
        "{location}: conflicting types for type parameter `{param_name}`: inferred `{first}` and `{second}`"
    )]
    ConflictingTypeInference {
        param_name: String,
        first: TypeInfo,
        second: TypeInfo,
        location: Location,
    },

    /// Access to a private item from outside its defining file.
    ///
    /// Carries both the use site (`location`) and the definition site
    /// (`definition_location` in file `definition_file`) so the diagnostic points
    /// the user at where to add `pub`. `definition_file` is the `::`-joined module
    /// path of the defining file, empty for the entry file.
    #[error(
        "{location}: cannot access private {context}\nnote: {context} is defined at {definition_location}{}; add `pub` to export it",
        if definition_file.is_empty() { String::new() } else { format!(" in file `{definition_file}`") }
    )]
    PrivateAccessViolation {
        context: VisibilityContext,
        location: Location,
        definition_location: Location,
        definition_file: String,
    },

    /// A `spec`-inner function reached through a qualified path (`Check::verify`,
    /// `lib::Check::verify`). `spec` blocks are proof-only: their functions exist
    /// for verification and are never assigned an executable index, so a qualified
    /// call to one would type-check and then have no callee to lower. A spec
    /// function is reached only by its bare name from within the same spec; this
    /// rejects every qualified form so the proof-only boundary is explicit. The
    /// message names the bare function so the fix (drop the qualifier, call from
    /// within the spec) is concrete.
    #[error(
        "{location}: cannot call spec function `{path}` through a qualified path; spec functions are proof-only and are reached only by their bare name `{function_name}` within the spec"
    )]
    SpecFunctionNotCallable {
        path: String,
        function_name: String,
        location: Location,
    },

    /// Instance method called as associated function.
    ///
    /// This occurs when `Type::method()` syntax is used for a method that requires `self`.
    /// Use `instance.method()` instead.
    #[error("{location}: instance method `{type_name}::{method_name}` requires a receiver, use `instance.{method_name}()` instead")]
    InstanceMethodCalledAsAssociated {
        type_name: String,
        method_name: String,
        location: Location,
    },

    /// Associated function called as instance method.
    ///
    /// This occurs when `instance.function()` syntax is used for an associated function
    /// that doesn't take `self`. Use `Type::function()` instead.
    #[error("{location}: associated function `{type_name}::{method_name}` cannot be called on an instance, use `{type_name}::{method_name}()` instead")]
    AssociatedFunctionCalledAsMethod {
        type_name: String,
        method_name: String,
        location: Location,
    },

    /// Assignment to an immutable variable.
    ///
    /// Variables declared with `let` (without `mut`) cannot be reassigned.
    /// Use `let mut` to declare a mutable binding.
    #[error("{location}: cannot assign to immutable variable `{name}`")]
    AssignToImmutable { name: String, location: Location },

    /// Variable shadows a binding from an outer scope.
    ///
    /// Shadowing is prohibited to prevent ambiguity about which binding is
    /// referenced. Rename the inner variable to avoid confusion.
    #[error("{location}: variable `{name}` shadows a binding from an outer scope")]
    VariableShadowed { name: String, location: Location },

    // LiteralOutOfRange, ArrayLiteralAsArgument, StructLiteralAsArgument,
    // CompoundLiteralInUnsupportedPosition, ArrayUzumakiAsArgument,
    // CompoundReturnCallInExpressionPosition, ArrayIndex64Bit:
    // Migrated to analysis rules A012-A019, A022.

    /// Array size is invalid: zero, negative, or exceeds `u32::MAX`.
    ///
    /// Array sizes must be positive integer literals that fit in 32 bits.
    #[error(
        "{location}: invalid array size `{size}`; must be a positive integer that fits in 32 bits"
    )]
    InvalidArraySize { size: String, location: Location },

    /// A named constant used where an array size is expected: `let a: [i32; N]`.
    ///
    /// Only integer literals are accepted as array sizes today; resolving a
    /// constant here needs compile-time constant evaluation (tracked by #79),
    /// which is not yet implemented. Reported instead of the former `todo!` panic
    /// (#240); the location points at the size identifier so the fix — write a
    /// literal — is anchored where it applies.
    #[error(
        "{location}: array size must be an integer literal; named constant `{name}` is not yet supported as an array size"
    )]
    NonLiteralArraySize { name: String, location: Location },

    /// The power operator `**` used anywhere in an expression: `a ** b`.
    ///
    /// `**` parses (right-associative, binds tightest) but has no code
    /// generation: WASM has no native power instruction, and no lowering via
    /// a runtime helper or compile-time evaluation exists yet. Reported by
    /// the type checker instead of a former codegen panic, for every operand
    /// shape — including operands whose types fail to infer. Compute the
    /// power with repeated multiplication in a loop instead (recursion is
    /// rejected by analysis rule A035).
    #[error(
        "{location}: the power operator `**` is not yet supported; compute the power with repeated multiplication in a loop"
    )]
    PowOperatorNotSupported { location: Location },

    /// A module-scope `const` whose initializer is not a constant expression:
    /// `const N: i32 = compute();`, `const X: i32 = @;`.
    ///
    /// A module constant has no function to run its initializer in, so the
    /// compiler computes the value itself and emits it — inline at every use
    /// for a scalar, as bytes of the static data region for an array or struct.
    /// That is only possible for an expression whose value is fixed before the
    /// program runs. `construct` names the part of the initializer that is not,
    /// as a noun phrase ("a function call").
    #[error(
        "{location}: the initializer of `const {name}` must be a constant expression, but {construct} is not one; a module-scope initializer may combine literals, enum variants, other module constants, arithmetic, comparisons, `checked`/`wrapping`, and array and struct literals of those"
    )]
    NonConstantInitializer {
        name: String,
        construct: &'static str,
        location: Location,
    },

    /// A module-scope `const` initializer that is a constant expression but has
    /// no value: an operation in it would trap at run time.
    ///
    /// The compiler computes a module constant the way the program would, under
    /// the same arithmetic — a checked `+` that overflows, a division by zero, a
    /// shift by more than the width, an index past the end. Where the program
    /// would trap, there is no value to emit, so the build is refused instead,
    /// at the operation that fails.
    #[error("{location}: `const {name}` cannot be computed: {reason}")]
    ConstEvaluationFailed {
        name: String,
        reason: ConstEvalFailure,
        location: Location,
    },

    /// The count of a repeated array literal is neither an integer literal nor
    /// a name: `[0; n + 1]`, `[0; len()]`.
    ///
    /// The count follows the rule an array type's size does, and that rule
    /// admits only an integer literal; a named count is reported as
    /// [`TypeCheckError::NonLiteralArraySize`], as a named type size is. The
    /// parser accepts any expression in the position so this can name it.
    #[error(
        "{location}: the count of a repeated array literal must be an integer literal, as in `[0; 4]`"
    )]
    RepeatCountNotLiteral { location: Location },

    /// A repeated array literal whose value contains `@`: `[@; 4]`.
    ///
    /// The value of `[value; N]` is evaluated once and copied into every
    /// element, so `[@; N]` would draw a single value — not the `N` independent
    /// draws it reads as. A non-deterministic array is already spelled `@` for
    /// the whole array, which draws every element.
    #[error(
        "{location}: `@` cannot be repeated: the value of `[value; N]` is evaluated once and copied into every element, so it would draw one value for all of them; write `@` for the whole array to draw each element"
    )]
    RepeatedUzumaki { location: Location },

    /// A required field is missing from a struct literal.
    #[error("{location}: missing field `{field_name}` in struct literal `{struct_name}`")]
    MissingStructField {
        struct_name: String,
        field_name: String,
        location: Location,
    },

    /// An unknown field is provided in a struct literal.
    #[error("{location}: unknown field `{field_name}` in struct literal `{struct_name}`")]
    UnknownStructField {
        struct_name: String,
        field_name: String,
        location: Location,
    },

    /// A field is provided more than once in a struct literal.
    #[error("{location}: duplicate field `{field_name}` in struct literal `{struct_name}`")]
    DuplicateStructField {
        struct_name: String,
        field_name: String,
        location: Location,
    },

    // MethodCallChainOnCompoundReturn, CompoundReturnCallInAssignment:
    // Migrated to analysis rules A017-A018.

    /// Duplicate field name in a struct definition.
    ///
    /// Each field in a struct definition must have a unique name.
    #[error("{location}: duplicate field `{field_name}` in struct definition `{struct_name}`")]
    DuplicateStructFieldDefinition {
        struct_name: String,
        field_name: String,
        location: Location,
    },

    /// Recursive struct definition where a field's type references the struct itself.
    ///
    /// Struct types must have a finite size, so a struct cannot contain itself
    /// (directly or transitively) as a field.
    #[error(
        "{location}: recursive struct definition: field `{field_name}` of struct `{struct_name}` has type `{field_type}` which creates a cycle"
    )]
    RecursiveStructDefinition {
        struct_name: String,
        field_name: String,
        field_type: String,
        location: Location,
    },

    /// Assignment target is not a valid lvalue.
    ///
    /// Only identifiers, array index accesses, and struct member accesses can
    /// appear on the left side of an assignment.
    #[error("{location}: invalid assignment target; expected a variable, array element, or struct field")]
    InvalidAssignmentTarget { location: Location },

    /// Array literal size does not match the declared array type size.
    #[error(
        "{location}: array literal has {actual} elements but the declared type expects {expected}"
    )]
    ArrayLiteralSizeMismatch {
        expected: u32,
        actual: usize,
        location: Location,
    },

    /// Division or modulo by literal zero.
    #[error("{location}: division by zero")]
    DivisionByZero { location: Location },

    /// Duplicate variant name in an enum definition.
    ///
    /// Each variant in an enum definition must have a unique name.
    #[error("{location}: duplicate variant `{variant_name}` in enum definition `{enum_name}`")]
    DuplicateEnumVariant {
        enum_name: String,
        variant_name: String,
        location: Location,
    },

    /// An `external fn` is named by more than one `use … from <module>` clause
    /// in one file, and the clauses are not the same binding.
    ///
    /// Extern provenance must be unambiguous: one `external fn`, one binding.
    /// A linked extern needs exactly one source module for the linker to take a
    /// body from, and a host import is a different binding from a linked one
    /// even when the two reduce to the same module string — nothing supplies
    /// the second body either way. List the offending clauses and rename or
    /// remove the conflicting ones to disambiguate.
    ///
    /// "Exactly one module" is not the rule, and saying so would be false for
    /// the case two clauses can name one module and still disagree: `from a;`
    /// and `from host::a;` both emit the import module string `a`, so a reader
    /// shown that rule against a list that repeats one name concludes the
    /// compiler is confused. The rule is one *binding*, and `provider_note` is
    /// appended when a linked clause and a host one
    /// in the list reduce to *one* module string, to say what the two spellings
    /// differ in. A list that mixes the kinds across two genuinely different
    /// names — `` (`a`, `host::b`) `` — needs no such sentence and gets none;
    /// there the names already explain themselves.
    #[error(
        "{location}: external function `{name}` is bound to multiple modules ({modules}); each extern must have exactly one binding.{provider_note} Keep exactly one `use … from` clause for `{name}`."
    )]
    AmbiguousExternModule {
        name: String,
        modules: String,
        /// The crate's `MIXED_PROVIDER_NOTE` sentence when one module string in
        /// the list is named by both a linked clause and a host one, empty
        /// otherwise.
        ///
        /// Pre-rendered because the message is a format string with no room for
        /// a branch, and the sentence is only worth its length when the reader
        /// would otherwise read the module list as a repetition.
        provider_note: String,
        location: Location,
    },

    /// A `use { name } from <module>` clause names an import that has no
    /// matching `external fn` declaration.
    ///
    /// A `from` import binds an extern to its source module; without a
    /// corresponding `external fn name(...)` declaration there is nothing to
    /// bind, so the import is dangling. Declare the extern or drop the import.
    #[error(
        "{location}: `use` imports `{name}` from module `{module}`, but no `external fn {name}` is declared"
    )]
    ExternImportNotDeclared {
        name: String,
        module: String,
        location: Location,
    },

    /// A `use … from host;` clause names the reserved `host` segment and nothing
    /// else, so it names no import module at all.
    ///
    /// `host` is not a module: it is the marker that the module named after it
    /// is one the embedder supplies at run time rather than one this build
    /// links. A clause that stops at the marker has said who provides the import
    /// and never said what to import from.
    ///
    /// Reserving the segment is what makes this reachable, and the message says
    /// so: a linked `.wasm` module whose path *opens* with `host` is no longer
    /// nameable in this position and has to be renamed. The reservation is of
    /// the position, not of the name — `host` stays an ordinary identifier
    /// everywhere else, and `host::host` legally imports from a module named
    /// `host`. Only the bare and the nested shapes earn a diagnostic; a
    /// two-segment `from host::io;` is byte-for-byte a well-formed host binding
    /// and is silently taken as one, which is the half of the reservation no
    /// message can state.
    #[error(
        "{location}: `use {{ {items} }} from host;` names no import module: `host` is the reserved first segment of a `from` clause and marks an import the embedder supplies at run time, so exactly one module name must follow it — `from host::env;` imports from the WebAssembly module `env`. If you meant a linked `.wasm` module named `host`, rename the module: `host` is reserved in this position and no longer resolves to a file."
    )]
    HostImportWithoutModule { items: String, location: Location },

    /// A `use … from host::…;` clause names more than one segment after `host`.
    ///
    /// The segment after `host` is not a path this compiler resolves — it is the
    /// module string of a WebAssembly import, which an embedder registers under
    /// one flat name. There is nothing for a second segment to mean, so a path
    /// is rejected rather than joined into a name no embedder would register.
    ///
    /// Reported per directive rather than per imported field: the mistake is in
    /// the `from` clause, which every field in the clause shares.
    #[error(
        "{location}: `use {{ {items} }} from host::{linked_path};` names more than one host import module: after `host`, exactly one segment follows, and it is the WebAssembly import module string the embedder registers — a flat name, never a path. Bind it as `from host::{module};`. If you meant the linked `.wasm` module `host::{linked_path}`, rename it: a module path whose first segment is `host` is reserved in this position and no longer resolves to a file."
    )]
    HostImportModuleNested {
        items: String,
        /// The single segment a correct binding would name — the first one after
        /// `host`.
        module: String,
        /// What the user wrote after `host`.
        ///
        /// Not a module anything ever bound: before the reservation this clause
        /// named the linked module `host::{linked_path}`, and the file under a
        /// search directory is `host/…`. Dropping the segment would name a
        /// different module, so the message quotes this path only to rebuild the
        /// one the author had.
        linked_path: String,
        location: Location,
    },

    /// One import module is bound to two providers: some clause links a `.wasm`
    /// module of that name while another names it as a host import.
    ///
    /// A provider is chosen for an import *module*, not for the
    /// `(module, field)` pair one declaration emits. That is the granularity
    /// both ends of the boundary actually have. The linker's candidate set for
    /// any import is every external bound under that module string — it filters
    /// on the module and then takes whichever of that module's exports carries
    /// the field — so a linked library merged in for one field is offered to
    /// satisfy every other import under the same module name, including the one
    /// its author left for an embedder. And an embedder registers a namespace
    /// under one module name rather than a function at a time, so it cannot be
    /// asked for a module half of which this build already linked away.
    ///
    /// The two clauses naming one *field* is the sharpest case of that, and it
    /// fails a second way. Two files binding one field is ordinary and
    /// supported — each keeps its own declaration and origin, and code
    /// generation folds them onto a single `(import "module" "field" …)` entry,
    /// because one foreign function must not occupy two function indices. That
    /// one entry is either satisfied by a merged body and stripped at link time
    /// or left in the artifact for an embedder, and the two files each compiled
    /// their calls expecting the other outcome.
    ///
    /// Neither reading can be picked. Honouring the linked clause ships an
    /// artifact whose host-bound file calls a body the embedder never gets to
    /// supply; honouring the host clause leaves an import the linked file's
    /// author supplied a `.wasm` file for. So the program is rejected until the
    /// clauses agree, which is the same verdict a cross-file disagreement about
    /// one import's write set already earns.
    ///
    /// Checked across the whole program rather than per file, because that is
    /// the scope both the fold and the linker's candidate set have: the per-file
    /// ambiguity rule is keyed on one imported name, and two clauses that reach
    /// one module through different names leave every file involved internally
    /// consistent.
    #[error(
        "{location}: the import module `{module}` is bound to two providers: `{linked_name}` binds it as a linked module in {linked_file}, and `{host_name}` binds it as a host import in {host_file}. An import module names one provider — the linker offers every export of a `.wasm` module bound under that name to satisfy any import under it, and an embedder registers the module as a whole — so the two clauses cannot both hold. Write the same clause in both places: `from {module};` to link the module, `from host::{module};` to have the embedder supply it."
    )]
    ConflictingExternProvider {
        /// The emitted import module string both clauses bind.
        module: String,
        /// The `external fn` whose clause links the module.
        ///
        /// Often the same name as `host_name` — two files binding one foreign
        /// function is the ordinary shape — but not necessarily: the conflict is
        /// about the module, which either clause may reach through any of the
        /// fields it imports.
        linked_name: String,
        /// The `external fn` whose clause names the module as a host import.
        /// See `linked_name`; the two may be one name or two.
        host_name: String,
        /// The file whose clause links the module, already rendered for the
        /// message: a backticked file label, or `the entry file` for the
        /// document with no module path.
        linked_file: String,
        /// The file whose clause names the module as a host import, rendered
        /// the way `linked_file` is. One file may hold both clauses, in which
        /// case the two read alike, which is the truth about where to look.
        host_file: String,
        location: Location,
    },

    /// A top-level `external fn` and a top-level function share one bare name.
    ///
    /// Not a resolution failure. An `external fn` is identified by its
    /// declaration and a bare call resolves in the scope it is written in, so
    /// every call in such a program reaches exactly one callee and the program
    /// would compile and run correctly. It is rejected as a rule about the name:
    /// a local function that shadows a foreign-boundary declaration is hard to
    /// read, because nothing at a call site distinguishes a call this program
    /// compiles from a call that leaves it. The rule is program-wide for the
    /// same reason — the two spellings are indistinguishable to a reader
    /// wherever the declarations sit.
    ///
    /// Reported against the `external fn`, with the colliding function named as
    /// a note: `function_file` is the [`inference_ast::nodes::file_label`] of the
    /// file defining it, `None` for the entry file. Both sites appear because
    /// neither is at fault on its own — renaming either one resolves it.
    #[error(
        "{location}: `external fn {name}` and the function `{name}` share one name; a name is either a local function or an `external fn`, never both in one program, so rename one\nnote: the function `{name}` is defined at {function_location} in {}",
        function_file.as_ref().map_or_else(|| "the entry file".to_string(), |file| format!("file `{file}`"))
    )]
    ExternFunctionNameCollision {
        name: String,
        location: Location,
        function_location: Location,
        function_file: Option<String>,
    },
}

impl TypeCheckError {
    /// Returns the source location associated with this error.
    #[must_use]
    pub fn location(&self) -> &Location {
        match self {
            TypeCheckError::TypeMismatch { location, .. }
            | TypeCheckError::UnknownType { location, .. }
            | TypeCheckError::UnknownIdentifier { location, .. }
            | TypeCheckError::UndefinedFunction { location, .. }
            | TypeCheckError::CalleeNotAFunction { location }
            | TypeCheckError::UndefinedStruct { location, .. }
            | TypeCheckError::FieldNotFound { location, .. }
            | TypeCheckError::VariantNotFound { location, .. }
            | TypeCheckError::UndefinedEnum { location, .. }
            | TypeCheckError::ExpectedEnumType { location, .. }
            | TypeCheckError::MethodNotFound { location, .. }
            | TypeCheckError::ArgumentCountMismatch { location, .. }
            | TypeCheckError::MixedNamedAndPositionalArguments { location }
            | TypeCheckError::UnknownArgumentLabel { location, .. }
            | TypeCheckError::ArgumentLabelOutOfOrder { location, .. }
            | TypeCheckError::TypeParameterCountMismatch { location, .. }
            | TypeCheckError::InvalidBinaryOperand { location, .. }
            | TypeCheckError::InvalidUnaryOperand { location, .. }
            | TypeCheckError::ArithModeOnNonScalar { location, .. }
            | TypeCheckError::InvalidCast { location, .. }
            | TypeCheckError::RedundantCast { location, .. }
            | TypeCheckError::CastOfLiteral { location, .. }
            | TypeCheckError::CastOfUzumaki { location, .. }
            | TypeCheckError::BinaryOperandTypeMismatch { location, .. }
            | TypeCheckError::SelfReferenceInFunction { location, .. }
            | TypeCheckError::SelfReferenceOutsideMethod { location }
            | TypeCheckError::SelfReferenceNotFirstParameter { location, .. }
            | TypeCheckError::DuplicateParameterName { location, .. }
            | TypeCheckError::DuplicateTypeParameterName { location, .. }
            | TypeCheckError::ImportResolutionFailed { location, .. }
            | TypeCheckError::QualifiedPathNotAValue { location, .. }
            | TypeCheckError::QualifiedPathNotReexported { location, .. }
            | TypeCheckError::FileImportWithoutProjectContext { location, .. }
            | TypeCheckError::UnimportedNamespaceCall { location, .. }
            | TypeCheckError::UnimportedAbsoluteNamespacePath { location, .. }
            | TypeCheckError::UnresolvedNamespacePath { location, .. }
            | TypeCheckError::ImportedItemNotFound { location, .. }
            | TypeCheckError::ImportedItemPrivate { location, .. }
            | TypeCheckError::ImportNameCollision { location, .. }
            | TypeCheckError::EmptyImportList { location, .. }
            | TypeCheckError::CircularDefinition { location, .. }
            | TypeCheckError::RegistrationFailed { location, .. }
            | TypeCheckError::ExpectedArrayType { location, .. }
            | TypeCheckError::ExpectedStructType { location, .. }
            | TypeCheckError::MethodCallOnNonStruct { location, .. }
            | TypeCheckError::ArrayIndexNotNumeric { location, .. }
            | TypeCheckError::ArrayElementTypeMismatch { location, .. }
            | TypeCheckError::CannotInferUzumakiType { location }
            | TypeCheckError::CannotInferTypeParameter { location, .. }
            | TypeCheckError::ConflictingTypeInference { location, .. }
            | TypeCheckError::PrivateAccessViolation { location, .. }
            | TypeCheckError::SpecFunctionNotCallable { location, .. }
            | TypeCheckError::InstanceMethodCalledAsAssociated { location, .. }
            | TypeCheckError::AssociatedFunctionCalledAsMethod { location, .. }
            | TypeCheckError::AssignToImmutable { location, .. }
            | TypeCheckError::VariableShadowed { location, .. }
            | TypeCheckError::InvalidArraySize { location, .. }
            | TypeCheckError::NonLiteralArraySize { location, .. }
            | TypeCheckError::PowOperatorNotSupported { location }
            | TypeCheckError::NonConstantInitializer { location, .. }
            | TypeCheckError::ConstEvaluationFailed { location, .. }
            | TypeCheckError::RepeatCountNotLiteral { location }
            | TypeCheckError::RepeatedUzumaki { location }
            | TypeCheckError::MissingStructField { location, .. }
            | TypeCheckError::UnknownStructField { location, .. }
            | TypeCheckError::DuplicateStructField { location, .. }
            | TypeCheckError::DuplicateStructFieldDefinition { location, .. }
            | TypeCheckError::RecursiveStructDefinition { location, .. }
            | TypeCheckError::InvalidAssignmentTarget { location, .. }
            | TypeCheckError::ArrayLiteralSizeMismatch { location, .. }
            | TypeCheckError::DivisionByZero { location, .. }
            | TypeCheckError::DuplicateEnumVariant { location, .. }
            | TypeCheckError::AmbiguousExternModule { location, .. }
            | TypeCheckError::ExternImportNotDeclared { location, .. }
            | TypeCheckError::HostImportWithoutModule { location, .. }
            | TypeCheckError::HostImportModuleNested { location, .. }
            | TypeCheckError::ConflictingExternProvider { location, .. }
            | TypeCheckError::ExternFunctionNameCollision { location, .. }
            | TypeCheckError::SpecFunctionShadowsTopLevel { location, .. } => location,
        }
    }

    /// Returns the deduplication key for variants that participate in
    /// name-based deduplication, or `None` for variants that are always
    /// reported as-is. The returned tuple of `(DedupKind, String)` is used
    /// as a `FxHashSet` key inside the type checker so the same diagnostic
    /// for the same symbol is recorded only once even when both registration
    /// and inference visit it.
    pub(crate) fn dedup_key(&self) -> Option<(DedupKind, String)> {
        match self {
            TypeCheckError::UnknownType { name, .. } => {
                Some((DedupKind::UnknownType, name.clone()))
            }
            TypeCheckError::UndefinedFunction { name, .. } => {
                Some((DedupKind::UndefinedFunction, name.clone()))
            }
            TypeCheckError::UnknownIdentifier { name, .. } => {
                Some((DedupKind::UnknownIdentifier, name.clone()))
            }
            TypeCheckError::UndefinedStruct { name, .. } => {
                Some((DedupKind::UndefinedStruct, name.clone()))
            }
            TypeCheckError::UndefinedEnum { name, .. } => {
                Some((DedupKind::UndefinedEnum, name.clone()))
            }
            TypeCheckError::SpecFunctionShadowsTopLevel {
                spec_name,
                function_name,
                ..
            } => Some((
                DedupKind::SpecFunctionShadowsTopLevel,
                format!("{spec_name}:{function_name}"),
            )),
            // A cyclic or transitive unresolvable item re-export is reported from
            // every failing import site that names the same target file, producing
            // identical "item X not found in file Y" text. Dedup by `(item, file)`
            // — deliberately excluding the location — so each unresolved item is
            // surfaced once regardless of how many import sites hit it.
            TypeCheckError::ImportedItemNotFound { item, file, .. } => Some((
                DedupKind::ImportedItemNotFound,
                format!("{item}@{file}"),
            )),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::type_info::{NumberType, TypeInfoKind};

    fn test_location() -> Location {
        Location {
            offset_start: 4,
            offset_end: 9,
            start_line: 1,
            start_column: 5,
            end_line: 1,
            end_column: 10,
        }
    }

    #[test]
    fn display_type_mismatch() {
        let err = TypeCheckError::TypeMismatch {
            expected: TypeInfo {
                kind: TypeInfoKind::Bool,
                type_params: vec![],
            },
            found: TypeInfo::default(),
            context: TypeMismatchContext::Assignment,
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: type mismatch in assignment: expected `bool`, found `()`"
        );
    }

    #[test]
    fn display_unknown_type() {
        let err = TypeCheckError::UnknownType {
            name: "Foo".to_string(),
            location: test_location(),
        };
        assert_eq!(err.to_string(), "1:5: unknown type `Foo`");
    }

    #[test]
    fn display_field_not_found() {
        let err = TypeCheckError::FieldNotFound {
            struct_name: "Point".to_string(),
            field_name: "z".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: field `z` not found on struct `Point`"
        );
    }

    #[test]
    fn display_registration_failed_without_reason() {
        let err = TypeCheckError::RegistrationFailed {
            kind: RegistrationKind::Struct,
            name: "Foo".to_string(),
            reason: None,
            location: test_location(),
        };
        assert_eq!(err.to_string(), "1:5: error registering struct `Foo`");
    }

    #[test]
    fn display_registration_failed_with_reason() {
        let err = TypeCheckError::RegistrationFailed {
            kind: RegistrationKind::Method,
            name: "bar".to_string(),
            reason: Some("duplicate definition".to_string()),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: error registering method `bar`: duplicate definition"
        );
    }

    #[test]
    fn display_type_mismatch_context() {
        assert_eq!(TypeMismatchContext::Assignment.to_string(), "in assignment");
        assert_eq!(
            TypeMismatchContext::Return.to_string(),
            "in return statement"
        );
        assert_eq!(TypeMismatchContext::Condition.to_string(), "in condition");
        assert_eq!(
            TypeMismatchContext::Assert.to_string(),
            "in assert statement"
        );
        assert_eq!(
            TypeMismatchContext::FunctionArgument {
                function_name: "foo".to_string(),
                arg_name: "x".to_string(),
                arg_index: 0
            }
            .to_string(),
            "in argument 0 `x` of function `foo`"
        );
        assert_eq!(
            TypeMismatchContext::MethodArgument {
                type_name: "Point".to_string(),
                method_name: "move_by".to_string(),
                arg_name: "dx".to_string(),
                arg_index: 0
            }
            .to_string(),
            "in argument 0 `dx` of method `Point::move_by`"
        );
        assert_eq!(
            TypeMismatchContext::ArrayElement.to_string(),
            "in array element"
        );
        assert_eq!(
            TypeMismatchContext::VariableDefinition.to_string(),
            "in variable definition"
        );
        assert_eq!(
            TypeMismatchContext::BinaryOperation(OperatorKind::Add).to_string(),
            "in binary operation `Add`"
        );
        assert_eq!(
            TypeMismatchContext::StructField {
                struct_name: "Point".to_string(),
                field_name: "x".to_string(),
            }
            .to_string(),
            "in field `x` of struct `Point`"
        );
        assert_eq!(
            TypeMismatchContext::BinaryPeerOperand(OperatorKind::Add).to_string(),
            "in an operand of `Add`"
        );
    }

    /// Every position renders through `Display` unless naming it that way
    /// would say something untrue about where a literal's type came from.
    #[test]
    fn literal_typing_reason_delegates_to_display_by_default() {
        assert_eq!(
            TypeMismatchContext::Return.literal_typing_reason(),
            "by the type expected in return statement"
        );
        assert_eq!(
            TypeMismatchContext::VariableDefinition.literal_typing_reason(),
            "by the type expected in variable definition"
        );
        assert_eq!(
            TypeMismatchContext::ArrayElement.literal_typing_reason(),
            "by the type expected in array element"
        );
        assert_eq!(
            TypeMismatchContext::StructField {
                struct_name: "Point".to_string(),
                field_name: "x".to_string(),
            }
            .literal_typing_reason(),
            "by the type expected in field `x` of struct `Point`"
        );
        // No position ever records a literal here, but the wildcard is what
        // keeps a later one readable without an edit.
        assert_eq!(
            TypeMismatchContext::Condition.literal_typing_reason(),
            "by the type expected in condition"
        );
    }

    /// A peer-typed operand copied its neighbour's type; no position asked
    /// anything of it, so the sentence is a different one.
    #[test]
    fn literal_typing_reason_names_the_operator_for_a_peer_operand() {
        assert_eq!(
            TypeMismatchContext::BinaryPeerOperand(OperatorKind::Shl).literal_typing_reason(),
            "to match the other operand of `Shl`"
        );
    }

    /// `arg_name` is the synthesized `arg{i}`, not an identifier from the
    /// program, so the note names the position by index only.
    #[test]
    fn literal_typing_reason_omits_the_synthesized_argument_name() {
        let function = TypeMismatchContext::FunctionArgument {
            function_name: "take".to_string(),
            arg_name: "arg0".to_string(),
            arg_index: 0,
        };
        assert_eq!(
            function.literal_typing_reason(),
            "by the type expected in argument 0 of function `take`"
        );
        assert!(!function.literal_typing_reason().contains("arg0"));

        let method = TypeMismatchContext::MethodArgument {
            type_name: "Point".to_string(),
            method_name: "move_by".to_string(),
            arg_name: "arg1".to_string(),
            arg_index: 1,
        };
        assert_eq!(
            method.literal_typing_reason(),
            "by the type expected in argument 1 of method `Point::move_by`"
        );
        assert!(!method.literal_typing_reason().contains("arg1"));
    }

    #[test]
    fn display_registration_kind() {
        assert_eq!(RegistrationKind::Struct.to_string(), "struct");
        assert_eq!(RegistrationKind::Enum.to_string(), "enum");
        assert_eq!(RegistrationKind::Spec.to_string(), "spec");
        assert_eq!(RegistrationKind::Function.to_string(), "function");
        assert_eq!(RegistrationKind::Method.to_string(), "method");
        assert_eq!(RegistrationKind::Variable.to_string(), "variable");
    }

    #[test]
    fn error_location_accessor() {
        let loc = test_location();
        let err = TypeCheckError::UnknownType {
            name: "Foo".to_string(),
            location: loc,
        };
        assert_eq!(err.location(), &loc);
    }

    #[test]
    fn display_unknown_identifier() {
        let err = TypeCheckError::UnknownIdentifier {
            name: "myVar".to_string(),
            location: test_location(),
        };
        assert_eq!(err.to_string(), "1:5: use of undeclared variable `myVar`");
    }

    #[test]
    fn display_undefined_function() {
        let err = TypeCheckError::UndefinedFunction {
            name: "myFunc".to_string(),
            location: test_location(),
        };
        assert_eq!(err.to_string(), "1:5: call to undefined function `myFunc`");
    }

    #[test]
    fn display_undefined_struct() {
        let err = TypeCheckError::UndefinedStruct {
            name: "MyStruct".to_string(),
            location: test_location(),
        };
        assert_eq!(err.to_string(), "1:5: struct `MyStruct` is not defined");
    }

    #[test]
    fn display_method_not_found() {
        let err = TypeCheckError::MethodNotFound {
            type_name: "Point".to_string(),
            method_name: "rotate".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: method `rotate` not found on type `Point`"
        );
    }

    #[test]
    fn display_argument_count_mismatch() {
        let err = TypeCheckError::ArgumentCountMismatch {
            kind: "function",
            name: "add".to_string(),
            expected: 2,
            found: 3,
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: function `add` expects 2 arguments, but 3 provided"
        );
    }

    #[test]
    fn display_mixed_named_and_positional_arguments() {
        let err = TypeCheckError::MixedNamedAndPositionalArguments {
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: named and positional arguments cannot be mixed in one call; \
             when any argument is named, all arguments must be named"
        );
    }

    #[test]
    fn display_unknown_argument_label() {
        let err = TypeCheckError::UnknownArgumentLabel {
            kind: "function",
            name: "subtract".to_string(),
            label: "wrong".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: unknown argument label `wrong` in call to function `subtract`"
        );
    }

    #[test]
    fn display_argument_label_out_of_order() {
        let err = TypeCheckError::ArgumentLabelOutOfOrder {
            kind: "function",
            name: "subtract".to_string(),
            label: "right".to_string(),
            expected_position: 2,
            found_position: 1,
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: argument label `right` is out of order: it names parameter 2 of function \
             `subtract` but appears at position 1; named arguments must be given in \
             declaration order"
        );
    }

    #[test]
    fn display_type_parameter_count_mismatch() {
        let err = TypeCheckError::TypeParameterCountMismatch {
            name: "Vec".to_string(),
            expected: 1,
            found: 2,
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: type parameter count mismatch for `Vec`: expected 1, found 2"
        );
    }

    #[test]
    fn display_invalid_binary_operand() {
        let err = TypeCheckError::InvalidBinaryOperand {
            operator: OperatorKind::Add,
            expected_kind: "numeric",
            operand_desc: "non-numeric types",
            found_types: (
                TypeInfo {
                    kind: TypeInfoKind::Bool,
                    type_params: vec![],
                },
                TypeInfo {
                    kind: TypeInfoKind::Bool,
                    type_params: vec![],
                },
            ),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: numeric operator `Add` cannot be applied to non-numeric types"
        );
    }

    #[test]
    fn display_invalid_unary_operand() {
        let err = TypeCheckError::InvalidUnaryOperand {
            operator: UnaryOperatorKind::Not,
            expected_type: "booleans",
            found_type: TypeInfo {
                kind: TypeInfoKind::Bool,
                type_params: vec![],
            },
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: unary operator `Not` can only be applied to booleans, found `bool`"
        );
    }

    #[test]
    fn display_binary_operand_type_mismatch() {
        let err = TypeCheckError::BinaryOperandTypeMismatch {
            operator: OperatorKind::Add,
            left: TypeInfo {
                kind: TypeInfoKind::Number(NumberType::I32),
                type_params: vec![],
            },
            right: TypeInfo {
                kind: TypeInfoKind::Number(NumberType::I64),
                type_params: vec![],
            },
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot apply operator `Add` to operands of different types: `i32` and `i64`\n\
             note: Inference has no implicit widening; convert the left operand with `as i64` — \
             every `i32` value fits `i64`, so this conversion cannot fail"
        );
    }

    fn number(number: NumberType) -> TypeInfo {
        TypeInfo {
            kind: TypeInfoKind::Number(number),
            type_params: vec![],
        }
    }

    fn mismatch(left: TypeInfo, right: TypeInfo) -> String {
        TypeCheckError::BinaryOperandTypeMismatch {
            operator: OperatorKind::Mul,
            left,
            right,
            location: test_location(),
        }
        .to_string()
    }

    #[test]
    fn display_binary_operand_type_mismatch_right_operand_is_narrower() {
        assert_eq!(
            mismatch(number(NumberType::U64), number(NumberType::U8)),
            "1:5: cannot apply operator `Mul` to operands of different types: `u64` and `u8`\n\
             note: Inference has no implicit widening; convert the right operand with `as u64` — \
             every `u8` value fits `u64`, so this conversion cannot fail"
        );
        assert_eq!(
            mismatch(number(NumberType::I64), number(NumberType::U32)),
            "1:5: cannot apply operator `Mul` to operands of different types: `i64` and `u32`\n\
             note: Inference has no implicit widening; convert the right operand with `as i64` — \
             every `u32` value fits `i64`, so this conversion cannot fail"
        );
    }

    #[test]
    fn display_binary_operand_type_mismatch_with_a_third_common_type() {
        assert_eq!(
            mismatch(number(NumberType::I32), number(NumberType::U32)),
            "1:5: cannot apply operator `Mul` to operands of different types: `i32` and `u32`\n\
             note: Inference has no implicit widening, and neither `i32` nor `u32` holds every \
             value of the other; convert both operands with `as i64`, which holds every value of \
             both"
        );
        assert_eq!(
            mismatch(number(NumberType::U8), number(NumberType::I8)),
            "1:5: cannot apply operator `Mul` to operands of different types: `u8` and `i8`\n\
             note: Inference has no implicit widening, and neither `u8` nor `i8` holds every \
             value of the other; convert both operands with `as i16`, which holds every value of \
             both"
        );
    }

    /// The pairs that had no common type until `i128` existed: one signed and
    /// one 64-bit unsigned operand now meet at `i128`.
    #[test]
    fn display_binary_operand_type_mismatch_with_i128_as_the_common_type() {
        assert_eq!(
            mismatch(number(NumberType::I64), number(NumberType::U64)),
            "1:5: cannot apply operator `Mul` to operands of different types: `i64` and `u64`\n\
             note: Inference has no implicit widening, and neither `i64` nor `u64` holds every \
             value of the other; convert both operands with `as i128`, which holds every value \
             of both"
        );
        assert_eq!(
            mismatch(number(NumberType::U64), number(NumberType::I8)),
            "1:5: cannot apply operator `Mul` to operands of different types: `u64` and `i8`\n\
             note: Inference has no implicit widening, and neither `u64` nor `i8` holds every \
             value of the other; convert both operands with `as i128`, which holds every value \
             of both"
        );
    }

    /// `u128` and any signed type have no common type: nothing holds both
    /// `u128::MAX` and a negative value.
    #[test]
    fn display_binary_operand_type_mismatch_with_no_common_type() {
        let note = |a: &str, b: &str| {
            format!(
                "note: Inference has no implicit widening, and no integer type holds every value \
                 of both `{a}` and `{b}`; decide which type the operation belongs to and convert \
                 the other operand with `as`, which traps if the value does not fit (write \
                 `wrapping(... as T)` to keep the low bits instead)"
            )
        };
        for signed in [NumberType::I8, NumberType::I64, NumberType::I128] {
            let s = signed.as_str();
            assert_eq!(
                mismatch(number(NumberType::U128), number(signed)),
                format!(
                    "1:5: cannot apply operator `Mul` to operands of different types: `u128` and \
                     `{s}`\n{}",
                    note("u128", s)
                )
            );
            assert_eq!(
                mismatch(number(signed), number(NumberType::U128)),
                format!(
                    "1:5: cannot apply operator `Mul` to operands of different types: `{s}` and \
                     `u128`\n{}",
                    note(s, "u128")
                )
            );
        }
    }

    #[test]
    fn display_binary_operand_type_mismatch_with_a_non_integer_operand() {
        assert_eq!(
            mismatch(TypeInfo::boolean(), number(NumberType::I32)),
            "1:5: cannot apply operator `Mul` to operands of different types: `bool` and `i32`\n\
             note: `bool` and `i32` never combine; change one of the two declarations so both \
             operands have the same type"
        );
        assert_eq!(
            mismatch(number(NumberType::U8), TypeInfo::default()),
            "1:5: cannot apply operator `Mul` to operands of different types: `u8` and `()`\n\
             note: `u8` and `()` never combine; change one of the two declarations so both \
             operands have the same type"
        );
    }

    fn invalid_cast(from: TypeInfo, to: TypeInfo) -> String {
        TypeCheckError::InvalidCast {
            from,
            to,
            location: test_location(),
        }
        .to_string()
    }

    const INVALID_CAST_HEAD: &str = "`as` converts only between the integer types (`i8`, \
                                     `i16`, `i32`, `i64`, `i128`, `u8`, `u16`, `u32`, `u64`, \
                                     `u128`)";

    #[test]
    fn display_invalid_cast_of_a_bool_operand() {
        assert_eq!(
            invalid_cast(TypeInfo::boolean(), number(NumberType::U8)),
            format!(
                "1:5: cannot convert `bool` to `u8` with `as`; {INVALID_CAST_HEAD}\nnote: a \
                 `bool` has no numeric value; choose the integer with an `if` on it"
            )
        );
        assert_eq!(
            invalid_cast(TypeInfo::boolean(), TypeInfo::default()),
            format!(
                "1:5: cannot convert `bool` to `()` with `as`; {INVALID_CAST_HEAD}\nnote: a \
                 `bool` has no numeric value; choose the integer with an `if` on it"
            )
        );
    }

    #[test]
    fn display_invalid_cast_to_bool() {
        assert_eq!(
            invalid_cast(number(NumberType::I64), TypeInfo::boolean()),
            format!(
                "1:5: cannot convert `i64` to `bool` with `as`; {INVALID_CAST_HEAD}\nnote: to \
                 test an integer, compare it, as in `x != 0`"
            )
        );
    }

    /// The headline renders a type parameter primed, as every diagnostic
    /// quotes a type, while the note names the parameter bare.
    #[test]
    fn display_invalid_cast_of_a_generic_parameter() {
        let generic = TypeInfo {
            kind: TypeInfoKind::Generic(String::from("T")),
            type_params: vec![],
        };
        let note = "note: `T` stands for any type at instantiation, so the conversion cannot be \
                    checked once for all of them; take the parameter at a concrete integer type";
        assert_eq!(
            invalid_cast(generic.clone(), number(NumberType::U64)),
            format!("1:5: cannot convert `T'` to `u64` with `as`; {INVALID_CAST_HEAD}\n{note}")
        );
        assert_eq!(
            invalid_cast(number(NumberType::U64), generic),
            format!("1:5: cannot convert `u64` to `T'` with `as`; {INVALID_CAST_HEAD}\n{note}")
        );
    }

    #[test]
    fn display_invalid_cast_without_a_note() {
        assert_eq!(
            invalid_cast(TypeInfo::default(), number(NumberType::I32)),
            format!("1:5: cannot convert `()` to `i32` with `as`; {INVALID_CAST_HEAD}")
        );
        let array = TypeInfo {
            kind: TypeInfoKind::Array(Box::new(number(NumberType::I32)), 2),
            type_params: vec![],
        };
        assert_eq!(
            invalid_cast(number(NumberType::I32), array),
            format!("1:5: cannot convert `i32` to `[i32; 2]` with `as`; {INVALID_CAST_HEAD}")
        );
    }

    #[test]
    fn display_redundant_cast() {
        let err = TypeCheckError::RedundantCast {
            ty: number(NumberType::U16),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: the operand already has type `u16`, so `as u16` converts nothing; remove it"
        );
    }

    #[test]
    fn display_cast_of_literal() {
        let err = TypeCheckError::CastOfLiteral {
            literal: String::from("-5"),
            to: number(NumberType::I64),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: `as` cannot be applied to the literal `-5`: a literal takes its type from where \
             it is written, and `as` is not such a place (the literal would first default to \
             `i32`)\nnote: write the literal where the type `i64` is expected, as in \
             `let x: i64 = -5;`"
        );
    }

    #[test]
    fn display_cast_of_uzumaki() {
        let err = TypeCheckError::CastOfUzumaki {
            to: number(NumberType::U64),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: `as` cannot be applied to an operand with no type of its own: an `@` takes its \
             type from where it is written, and `as` is not such a place\nnote: write `@` where \
             the type `u64` is expected, as in `let x: u64 = @;`"
        );
    }

    #[test]
    fn display_cast_out_of_range() {
        for (value, to, expected) in [
            (
                256,
                NumberType::U8,
                "`as u8` receives 256, which does not fit `u8` (0..=255); write \
                 `wrapping(... as u8)` to keep the low 8 bits (`0`) if that is the value you mean",
            ),
            (
                -1,
                NumberType::U64,
                "`as u64` receives -1, which does not fit `u64` (0..=18446744073709551615); write \
                 `wrapping(... as u64)` to keep the low 64 bits (`18446744073709551615`) if that \
                 is the value you mean",
            ),
            (
                128,
                NumberType::I8,
                "`as i8` receives 128, which does not fit `i8` (-128..=127); write \
                 `wrapping(... as i8)` to keep the low 8 bits (`-128`) if that is the value you \
                 mean",
            ),
        ] {
            let failure = ConstEvalFailure::CastOutOfRange { value: value.into(), to };
            assert_eq!(failure.to_string(), expected);
            let err = TypeCheckError::ConstEvaluationFailed {
                name: String::from("B"),
                reason: failure,
                location: test_location(),
            };
            assert_eq!(
                err.to_string(),
                format!("1:5: `const B` cannot be computed: {expected}")
            );
        }
    }

    /// An overflow whose exact result has a figure quotes it; one whose exact
    /// result is beyond the 128-bit range says so instead of quoting a number.
    /// No width the language has today reaches the second arm, so its wording
    /// is pinned here.
    #[test]
    fn display_const_evaluation_overflow_with_and_without_an_exact_result() {
        for (exact, expected) in [
            (
                Some(ConstInt::from(256)),
                "`+` produces 256, which does not fit `u8` (0..=255); write `wrapping(...)` \
                 around it if the two's-complement wrap is the value you mean",
            ),
            (
                None,
                "`+` produces a value beyond the 128-bit range, which does not fit `u8` \
                 (0..=255); write `wrapping(...)` around it if the two's-complement wrap is the \
                 value you mean",
            ),
        ] {
            let failure = ConstEvalFailure::Overflow {
                op: "+",
                exact,
                number: NumberType::U8,
            };
            assert_eq!(failure.to_string(), expected);
            let err = TypeCheckError::ConstEvaluationFailed {
                name: String::from("C"),
                reason: failure,
                location: test_location(),
            };
            assert_eq!(
                err.to_string(),
                format!("1:5: `const C` cannot be computed: {expected}")
            );
        }
    }

    #[test]
    fn display_self_reference_in_function() {
        let err = TypeCheckError::SelfReferenceInFunction {
            function_name: "standalone_fn".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: self reference not allowed in standalone function `standalone_fn`"
        );
    }

    #[test]
    fn display_self_reference_outside_method() {
        let err = TypeCheckError::SelfReferenceOutsideMethod {
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: self reference is only allowed in methods, not functions"
        );
    }

    #[test]
    fn display_self_reference_not_first_parameter() {
        let err = TypeCheckError::SelfReferenceNotFirstParameter {
            function_name: "Number::plus".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: `self` must be the first parameter of method `Number::plus`\n\
             note: a method call passes the receiver ahead of the arguments written at the call \
             site, so the first parameter position is reserved for it; move `self` (or `mut self`) \
             to the front of the parameter list"
        );
    }

    #[test]
    fn display_duplicate_parameter_name() {
        let err = TypeCheckError::DuplicateParameterName {
            function_name: "Number::plus".to_string(),
            parameter_name: "self".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: parameter `self` is declared more than once in `Number::plus`"
        );
    }

    #[test]
    fn display_duplicate_type_parameter_name() {
        let err = TypeCheckError::DuplicateTypeParameterName {
            function_name: "g".to_string(),
            parameter_name: "T".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: type parameter `T` is declared more than once in `g`"
        );
    }

    /// The advice names a repair that can be written. A call site has no place
    /// to carry a type argument, so advising one would name nothing.
    #[test]
    fn display_cannot_infer_type_parameter() {
        let err = TypeCheckError::CannotInferTypeParameter {
            function_name: "id".to_string(),
            param_name: "U".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot infer type parameter `U` for `id`\n\
             note: a type argument is inferred from the argument types at the call site, and no \
             argument here determines `U`; declare a parameter of type `U` so a call fixes it, or \
             drop the binder"
        );
    }

    #[test]
    fn display_import_resolution_failed() {
        let err = TypeCheckError::ImportResolutionFailed {
            path: "std::collections::HashMap".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot resolve import path: std::collections::HashMap"
        );
    }

    #[test]
    fn display_circular_definition() {
        let err = TypeCheckError::CircularDefinition {
            cycle: "A -> B -> A".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: circular definition detected: A -> B -> A"
        );
    }

    #[test]
    fn display_expected_array_type() {
        let err = TypeCheckError::ExpectedArrayType {
            found: TypeInfo {
                kind: TypeInfoKind::Number(NumberType::I32),
                type_params: vec![],
            },
            location: test_location(),
        };
        assert_eq!(err.to_string(), "1:5: expected an array type, found `i32`");
    }

    #[test]
    fn display_expected_struct_type() {
        let err = TypeCheckError::ExpectedStructType {
            found: TypeInfo {
                kind: TypeInfoKind::Number(NumberType::I32),
                type_params: vec![],
            },
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: member access requires a struct type, found `i32`"
        );
    }

    #[test]
    fn display_method_call_on_non_struct() {
        let err = TypeCheckError::MethodCallOnNonStruct {
            found: TypeInfo {
                kind: TypeInfoKind::Bool,
                type_params: vec![],
            },
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot call method on non-struct type `bool`"
        );
    }

    #[test]
    fn display_array_index_not_numeric() {
        let err = TypeCheckError::ArrayIndexNotNumeric {
            found: TypeInfo {
                kind: TypeInfoKind::Bool,
                type_params: vec![],
            },
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: array index must be of number type, found `bool`"
        );
    }

    #[test]
    fn display_array_element_type_mismatch() {
        let err = TypeCheckError::ArrayElementTypeMismatch {
            expected: TypeInfo {
                kind: TypeInfoKind::Number(NumberType::I32),
                type_params: vec![],
            },
            found: TypeInfo {
                kind: TypeInfoKind::Number(NumberType::I64),
                type_params: vec![],
            },
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: array elements must be of the same type: expected `i32`, found `i64`"
        );
    }

    #[test]
    fn display_cannot_infer_uzumaki_type() {
        let err = TypeCheckError::CannotInferUzumakiType {
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot infer a type for this `@`: it takes its type from where it is written\n\
             note: draw the value into a variable first, as in `let x: i32 = @;`"
        );
    }

    #[test]
    fn display_variant_not_found() {
        let err = TypeCheckError::VariantNotFound {
            enum_name: "Color".to_string(),
            variant_name: "Yellow".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: variant `Yellow` not found on enum `Color`"
        );
    }

    #[test]
    fn display_undefined_enum() {
        let err = TypeCheckError::UndefinedEnum {
            name: "UnknownEnum".to_string(),
            location: test_location(),
        };
        assert_eq!(err.to_string(), "1:5: enum `UnknownEnum` is not defined");
    }

    #[test]
    fn display_expected_enum_type() {
        let err = TypeCheckError::ExpectedEnumType {
            found: TypeInfo {
                kind: TypeInfoKind::Number(NumberType::I32),
                type_params: vec![],
            },
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: type member access requires an enum type, found `i32`"
        );
    }

    #[test]
    fn display_visibility_context_function() {
        let ctx = VisibilityContext::Function {
            name: "helper".to_string(),
        };
        assert_eq!(ctx.to_string(), "function `helper`");
    }

    #[test]
    fn display_visibility_context_struct() {
        let ctx = VisibilityContext::Struct {
            name: "Data".to_string(),
        };
        assert_eq!(ctx.to_string(), "struct `Data`");
    }

    #[test]
    fn display_visibility_context_enum() {
        let ctx = VisibilityContext::Enum {
            name: "Color".to_string(),
        };
        assert_eq!(ctx.to_string(), "enum `Color`");
    }

    #[test]
    fn display_visibility_context_field() {
        let ctx = VisibilityContext::Field {
            struct_name: "Point".to_string(),
            field_name: "x".to_string(),
        };
        assert_eq!(ctx.to_string(), "field `x` of struct `Point`");
    }

    #[test]
    fn display_visibility_context_method() {
        let ctx = VisibilityContext::Method {
            type_name: "Counter".to_string(),
            method_name: "increment".to_string(),
        };
        assert_eq!(ctx.to_string(), "method `increment` on type `Counter`");
    }

    #[test]
    fn display_visibility_context_import() {
        let ctx = VisibilityContext::Import {
            path: "inner::private_fn".to_string(),
        };
        assert_eq!(ctx.to_string(), "item `inner::private_fn`");
    }

    #[test]
    fn display_private_access_violation_function() {
        let err = TypeCheckError::PrivateAccessViolation {
            context: VisibilityContext::Function {
                name: "helper".to_string(),
            },
            location: test_location(),
            definition_location: test_location(),
            definition_file: "lib::arith".to_string(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot access private function `helper`\n\
             note: function `helper` is defined at 1:5 in file `lib::arith`; add `pub` to export it"
        );
    }

    #[test]
    fn display_private_access_violation_field() {
        let err = TypeCheckError::PrivateAccessViolation {
            context: VisibilityContext::Field {
                struct_name: "Point".to_string(),
                field_name: "x".to_string(),
            },
            location: test_location(),
            definition_location: test_location(),
            definition_file: "lib::geo".to_string(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot access private field `x` of struct `Point`\n\
             note: field `x` of struct `Point` is defined at 1:5 in file `lib::geo`; add `pub` to export it"
        );
    }

    #[test]
    fn display_private_access_violation_method() {
        let err = TypeCheckError::PrivateAccessViolation {
            context: VisibilityContext::Method {
                type_name: "Counter".to_string(),
                method_name: "reset".to_string(),
            },
            location: test_location(),
            definition_location: test_location(),
            definition_file: "lib::counter".to_string(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot access private method `reset` on type `Counter`\n\
             note: method `reset` on type `Counter` is defined at 1:5 in file `lib::counter`; add `pub` to export it"
        );
    }

    #[test]
    fn display_private_access_violation_entry_file_omits_file_note() {
        let err = TypeCheckError::PrivateAccessViolation {
            context: VisibilityContext::Function {
                name: "helper".to_string(),
            },
            location: test_location(),
            definition_location: test_location(),
            definition_file: String::new(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot access private function `helper`\n\
             note: function `helper` is defined at 1:5; add `pub` to export it"
        );
    }

    #[test]
    fn display_instance_method_called_as_associated() {
        let err = TypeCheckError::InstanceMethodCalledAsAssociated {
            type_name: "Point".to_string(),
            method_name: "distance".to_string(),
            location: test_location(),
        };
        let msg = err.to_string();
        assert!(msg.contains("Point"));
        assert!(msg.contains("distance"));
        assert!(msg.contains("requires a receiver"));
    }

    #[test]
    fn display_associated_function_called_as_method() {
        let err = TypeCheckError::AssociatedFunctionCalledAsMethod {
            type_name: "Point".to_string(),
            method_name: "new".to_string(),
            location: test_location(),
        };
        let msg = err.to_string();
        assert!(msg.contains("Point"));
        assert!(msg.contains("new"));
        assert!(msg.contains("cannot be called on an instance"));
    }

    #[test]
    fn display_assign_to_immutable() {
        let err = TypeCheckError::AssignToImmutable {
            name: "x".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: cannot assign to immutable variable `x`"
        );
    }

    // Tests for migrated error variants (A012-A019, A022) removed.
    // See analysis rules tests for coverage.

    #[test]
    fn display_invalid_array_size_overflow() {
        let err = TypeCheckError::InvalidArraySize {
            size: "999999999999999999".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: invalid array size `999999999999999999`; must be a positive integer that fits in 32 bits"
        );
    }

    #[test]
    fn display_invalid_array_size_zero() {
        let err = TypeCheckError::InvalidArraySize {
            size: "0".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: invalid array size `0`; must be a positive integer that fits in 32 bits"
        );
    }

    #[test]
    fn display_non_literal_array_size() {
        let err = TypeCheckError::NonLiteralArraySize {
            name: "N".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: array size must be an integer literal; named constant `N` is not yet supported as an array size"
        );
    }

    #[test]
    fn repeat_count_not_literal_display() {
        let err = TypeCheckError::RepeatCountNotLiteral {
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: the count of a repeated array literal must be an integer literal, as in `[0; 4]`"
        );
    }

    #[test]
    fn repeated_uzumaki_display() {
        let err = TypeCheckError::RepeatedUzumaki {
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: `@` cannot be repeated: the value of `[value; N]` is evaluated once and copied \
             into every element, so it would draw one value for all of them; write `@` for the \
             whole array to draw each element"
        );
    }

    #[test]
    fn pow_operator_not_supported_display() {
        let err = TypeCheckError::PowOperatorNotSupported {
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: the power operator `**` is not yet supported; compute the power with repeated multiplication in a loop"
        );
    }

    #[test]
    fn display_variable_shadowed() {
        let err = TypeCheckError::VariableShadowed {
            name: "x".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: variable `x` shadows a binding from an outer scope"
        );
    }

    #[test]
    fn display_missing_struct_field() {
        let err = TypeCheckError::MissingStructField {
            struct_name: "Point".to_string(),
            field_name: "y".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: missing field `y` in struct literal `Point`"
        );
    }

    #[test]
    fn display_unknown_struct_field() {
        let err = TypeCheckError::UnknownStructField {
            struct_name: "Point".to_string(),
            field_name: "z".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: unknown field `z` in struct literal `Point`"
        );
    }

    #[test]
    fn display_duplicate_struct_field() {
        let err = TypeCheckError::DuplicateStructField {
            struct_name: "Point".to_string(),
            field_name: "x".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: duplicate field `x` in struct literal `Point`"
        );
    }

    #[test]
    fn display_duplicate_struct_field_definition() {
        let err = TypeCheckError::DuplicateStructFieldDefinition {
            struct_name: "Point".to_string(),
            field_name: "x".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: duplicate field `x` in struct definition `Point`"
        );
    }

    #[test]
    fn display_recursive_struct_definition() {
        let err = TypeCheckError::RecursiveStructDefinition {
            struct_name: "Node".to_string(),
            field_name: "next".to_string(),
            field_type: "Node".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: recursive struct definition: field `next` of struct `Node` has type `Node` which creates a cycle"
        );
    }

    #[test]
    fn display_invalid_assignment_target() {
        let err = TypeCheckError::InvalidAssignmentTarget {
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: invalid assignment target; expected a variable, array element, or struct field"
        );
    }

    #[test]
    fn display_array_literal_size_mismatch() {
        let err = TypeCheckError::ArrayLiteralSizeMismatch {
            expected: 3,
            actual: 5,
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: array literal has 5 elements but the declared type expects 3"
        );
    }

    #[test]
    fn display_division_by_zero() {
        let err = TypeCheckError::DivisionByZero {
            location: test_location(),
        };
        assert_eq!(err.to_string(), "1:5: division by zero");
    }

    #[test]
    fn display_duplicate_enum_variant() {
        let err = TypeCheckError::DuplicateEnumVariant {
            enum_name: "Color".to_string(),
            variant_name: "Red".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: duplicate variant `Red` in enum definition `Color`"
        );
    }

    #[test]
    fn display_ambiguous_extern_module() {
        let err = TypeCheckError::AmbiguousExternModule {
            name: "sort".to_string(),
            modules: "`sorting`, `collections`".to_string(),
            provider_note: String::new(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: external function `sort` is bound to multiple modules (`sorting`, `collections`); each extern must have exactly one binding. Keep exactly one `use … from` clause for `sort`."
        );
    }

    /// Two clauses that reduce to one import module string are the case the
    /// general sentence cannot carry: the list repeats a name, so without the
    /// note the message shows a rule the program does not break. The whole
    /// string is pinned because the note only earns its length if it lands in
    /// the right place — appended to the rule, ahead of the remedy.
    #[test]
    fn display_ambiguous_extern_module_mixing_providers() {
        let err = TypeCheckError::AmbiguousExternModule {
            name: "f".to_string(),
            modules: "`a`, `host::a`".to_string(),
            provider_note: MIXED_PROVIDER_NOTE.to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: external function `f` is bound to multiple modules (`a`, `host::a`); each extern must have exactly one binding. A `host::` clause and a linked one are two different bindings even when they reduce to the same import module string: a linked body is merged into the artifact at build time, while a host body is supplied by the embedder at run time. Keep exactly one `use … from` clause for `f`."
        );
    }

    #[test]
    fn display_extern_import_not_declared() {
        let err = TypeCheckError::ExternImportNotDeclared {
            name: "hash".to_string(),
            module: "crypto".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: `use` imports `hash` from module `crypto`, but no `external fn hash` is declared"
        );
    }

    /// The whole string is pinned because the remedy is the message. A clause
    /// that stops at `host` is most often a linked module that used to be named
    /// `host`, and the last sentence is the only place the user is told the name
    /// is now reserved.
    #[test]
    fn display_host_import_without_module() {
        let err = TypeCheckError::HostImportWithoutModule {
            items: "telemetry, command".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: `use { telemetry, command } from host;` names no import module: `host` is the reserved first segment of a `from` clause and marks an import the embedder supplies at run time, so exactly one module name must follow it — `from host::env;` imports from the WebAssembly module `env`. If you meant a linked `.wasm` module named `host`, rename the module: `host` is reserved in this position and no longer resolves to a file."
        );
    }

    /// Both remedies are pinned: binding the first segment alone, and renaming
    /// the linked module the clause used to name. A message that kept only one
    /// would send half the users who hit this the wrong way.
    ///
    /// The second remedy names `host::fprime_core::v2` and not `fprime_core::v2`
    /// on purpose. The linked module this clause bound before the reservation is
    /// the whole path including `host`, so advising the shorter one would send a
    /// reader with a real linked module to a file that does not exist.
    #[test]
    fn display_host_import_module_nested() {
        let err = TypeCheckError::HostImportModuleNested {
            items: "telemetry".to_string(),
            module: "fprime_core".to_string(),
            linked_path: "fprime_core::v2".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: `use { telemetry } from host::fprime_core::v2;` names more than one host import module: after `host`, exactly one segment follows, and it is the WebAssembly import module string the embedder registers — a flat name, never a path. Bind it as `from host::fprime_core;`. If you meant the linked `.wasm` module `host::fprime_core::v2`, rename it: a module path whose first segment is `host` is reserved in this position and no longer resolves to a file."
        );
    }

    /// Both files are named, and named by the role that tells them apart: a
    /// reader who is shown two file labels and one module still has to open both
    /// to learn which clause to change. Each clause is named by the
    /// `external fn` that carries it for the same reason — the rule is about the
    /// module, so the two halves need not share a name and a message that
    /// printed only one would leave half the conflict unlocatable.
    #[test]
    fn display_conflicting_extern_provider() {
        let err = TypeCheckError::ConflictingExternProvider {
            module: "env".to_string(),
            linked_name: "clock_ms".to_string(),
            host_name: "sleep_ms".to_string(),
            linked_file: "`lib::timing`".to_string(),
            host_file: "the entry file".to_string(),
            location: test_location(),
        };
        assert_eq!(
            err.to_string(),
            "1:5: the import module `env` is bound to two providers: `clock_ms` binds it as a linked module in `lib::timing`, and `sleep_ms` binds it as a host import in the entry file. An import module names one provider — the linker offers every export of a `.wasm` module bound under that name to satisfy any import under it, and an embedder registers the module as a whole — so the two clauses cannot both hold. Write the same clause in both places: `from env;` to link the module, `from host::env;` to have the embedder supply it."
        );
    }

    /// A second location renders as a `line:col` alone, so the file it belongs
    /// to has to be spelled out or a cross-file note reads as a same-file one.
    #[test]
    fn display_extern_function_name_collision_in_a_named_file() {
        let err = TypeCheckError::ExternFunctionNameCollision {
            name: "scale".to_string(),
            location: test_location(),
            function_location: Location::new(40, 45, 7, 1, 7, 6),
            function_file: Some("lib::math".to_string()),
        };
        assert_eq!(
            err.to_string(),
            "1:5: `external fn scale` and the function `scale` share one name; a name is either a local function or an `external fn`, never both in one program, so rename one\nnote: the function `scale` is defined at 7:1 in file `lib::math`"
        );
    }

    /// The entry file has no label, so it is named in words rather than left
    /// unqualified — an unqualified note beside a file-prefixed error would read
    /// as pointing into that same file.
    #[test]
    fn display_extern_function_name_collision_in_the_entry_file() {
        let err = TypeCheckError::ExternFunctionNameCollision {
            name: "scale".to_string(),
            location: test_location(),
            function_location: Location::new(40, 45, 7, 1, 7, 6),
            function_file: None,
        };
        assert_eq!(
            err.to_string(),
            "1:5: `external fn scale` and the function `scale` share one name; a name is either a local function or an `external fn`, never both in one program, so rename one\nnote: the function `scale` is defined at 7:1 in the entry file"
        );
    }

    // Tests for CompoundReturnCallInAssignment and MethodCallChainOnCompoundReturn
    // migrated to analysis rules A017 and A018.
}
