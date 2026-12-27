//! Type Information and Representation
//!
//! This module defines the type representation system used throughout the type checker
//! for semantic analysis, type inference, and type checking.
//!
//! ## Type Categories
//!
//! The Inference language type system includes:
//!
//! **Primitive Types**:
//! - `()` - The unit type (similar to void)
//! - `bool` - Boolean type with values `true` and `false`
//! - `string` - UTF-8 encoded strings (partial support)
//! - Numeric types: `i8`, `i16`, `i32`, `i64`, `i128`, `u8`, `u16`, `u32`, `u64`, `u128`
//!
//! **Compound Types**:
//! - Arrays: `[T; N]` with element type `T` and fixed size `N`
//! - Structs: User-defined types with named fields
//! - Enums: User-defined types with named variants (unit variants only currently)
//! - Functions: Function types with parameter and return types
//!
//! **Generic Types**:
//! - Type parameters: Unbound type variables that can be substituted
//! - Generic arrays: `[T; N]` where `T` is a type parameter
//! - Generic functions: Functions with type parameters

use core::fmt;
use core::ops::RangeInclusive;
use std::fmt::{Display, Formatter};

use inference_ast::arena::AstArena;
use inference_ast::ids::TypeId;
use inference_ast::nodes::{Expr, GuardedOp, SimpleTypeKind, TypeNode};
use rustc_hash::FxHashMap;

use crate::const_int::ConstInt;

#[derive(Debug, Eq, PartialEq, Clone, Copy, Hash)]
pub enum NumberType {
    I8,
    I16,
    I32,
    I64,
    I128,
    U8,
    U16,
    U32,
    U64,
    U128,
}

impl NumberType {
    /// All numeric type variants for iteration.
    pub const ALL: &'static [NumberType] = &[
        NumberType::I8,
        NumberType::I16,
        NumberType::I32,
        NumberType::I64,
        NumberType::I128,
        NumberType::U8,
        NumberType::U16,
        NumberType::U32,
        NumberType::U64,
        NumberType::U128,
    ];

    /// Returns the canonical lowercase string representation of this numeric type.
    #[must_use = "returns the string representation without modifying self"]
    pub const fn as_str(&self) -> &'static str {
        match self {
            NumberType::I8 => "i8",
            NumberType::I16 => "i16",
            NumberType::I32 => "i32",
            NumberType::I64 => "i64",
            NumberType::I128 => "i128",
            NumberType::U8 => "u8",
            NumberType::U16 => "u16",
            NumberType::U32 => "u32",
            NumberType::U64 => "u64",
            NumberType::U128 => "u128",
        }
    }

    #[must_use = "this is a pure check with no side effects"]
    pub const fn is_signed(&self) -> bool {
        matches!(
            self,
            NumberType::I8
                | NumberType::I16
                | NumberType::I32
                | NumberType::I64
                | NumberType::I128
        )
    }

    /// Whether this type has `op` at all.
    ///
    /// Every one of these types has `+`, `-` and `*`, and every one of them can
    /// overflow at each. Unary `-` is the exception: an unsigned type does not
    /// have it, and a `-x` written at one is a type error rather than an
    /// operation that wraps or traps.
    ///
    /// The answer for [`GuardedOp::Cast`] is `true` only to keep the match
    /// total; nothing consults it. Whether a conversion is governed depends on
    /// both of its types — it is when its [`CastKind`] is narrowing — and is
    /// answered by `TypedContext::governed_operator`.
    ///
    /// The predicate lives here because two passes ask it and must not answer
    /// differently: the rule that reports an annotation with nothing to govern
    /// and the classifier that decides which operators carry an overflow guard.
    /// A rule that counted an operator the emitter never guards would call an
    /// annotation meaningful on the strength of arithmetic that does not exist.
    #[must_use = "this is a pure check with no side effects"]
    pub const fn has_operator(&self, op: GuardedOp) -> bool {
        match op {
            GuardedOp::Add | GuardedOp::Sub | GuardedOp::Mul | GuardedOp::Cast => true,
            GuardedOp::Neg => self.is_signed(),
        }
    }

    /// Every value this type can hold, as the mathematical integers.
    ///
    /// One table for the whole compiler. Three passes need to know whether a
    /// number fits a width — the rule that reports a literal out of range, the
    /// specification translator deciding whether a folded value is one the
    /// source names, and the rule that reports an arithmetic result that leaves
    /// its type — and each of them decides whether a program compiles. Two of
    /// them once carried a copy of these bounds, so a width read one way in one
    /// place and another way in the next was a single typo away.
    ///
    /// [`ConstInt`] is the arithmetic they share: it holds every value of
    /// every width here, so a fold can compute exactly and ask this afterwards.
    #[must_use = "returns the range without modifying self"]
    pub fn range(&self) -> RangeInclusive<ConstInt> {
        match self {
            NumberType::I8 => ConstInt::from(i8::MIN)..=ConstInt::from(i8::MAX),
            NumberType::I16 => ConstInt::from(i16::MIN)..=ConstInt::from(i16::MAX),
            NumberType::I32 => ConstInt::from(i32::MIN)..=ConstInt::from(i32::MAX),
            NumberType::I64 => ConstInt::from(i64::MIN)..=ConstInt::from(i64::MAX),
            NumberType::I128 => ConstInt::from(i128::MIN)..=ConstInt::from(i128::MAX),
            NumberType::U8 => ConstInt::from(u8::MIN)..=ConstInt::from(u8::MAX),
            NumberType::U16 => ConstInt::from(u16::MIN)..=ConstInt::from(u16::MAX),
            NumberType::U32 => ConstInt::from(u32::MIN)..=ConstInt::from(u32::MAX),
            NumberType::U64 => ConstInt::from(u64::MIN)..=ConstInt::from(u64::MAX),
            NumberType::U128 => ConstInt::from(u128::MIN)..=ConstInt::from(u128::MAX),
        }
    }

    /// The bit width of this type: the bound a shift count must stay below,
    /// and the number of low bits a wrapping result keeps.
    #[must_use = "returns the width without side effects"]
    pub const fn bits(&self) -> u32 {
        match self {
            NumberType::I8 | NumberType::U8 => 8,
            NumberType::I16 | NumberType::U16 => 16,
            NumberType::I32 | NumberType::U32 => 32,
            NumberType::I64 | NumberType::U64 => 64,
            NumberType::I128 | NumberType::U128 => 128,
        }
    }

    /// Whether every value of `from` is a value of `to`, which decides what an
    /// `as` conversion from `from` to `to` can do.
    ///
    /// The type checker asks this once per conversion and records the answer.
    /// It is a question about the two ranges and nothing else: a change of sign
    /// is narrowing whenever it can lose a value (`i32` to `u64`, `u32` to
    /// `i32`) and lossless when it cannot (`u32` to `i64`). A type converted to
    /// itself is lossless by this measure; the type checker refuses that
    /// conversion before it asks.
    #[must_use = "this is a pure classification with no side effects"]
    pub fn cast_kind(from: NumberType, to: NumberType) -> CastKind {
        let (source, target) = (from.range(), to.range());
        if target.start() <= source.start() && source.end() <= target.end() {
            CastKind::Lossless
        } else {
            CastKind::Narrowing
        }
    }

    /// The narrowest type that holds every value of both `a` and `b`, or `None`
    /// when no type does (`u128` and any signed type).
    ///
    /// Computed from the ranges and the widths, so a wider type joins the
    /// answer by being listed in [`NumberType::ALL`].
    #[must_use = "this is a pure lookup with no side effects"]
    pub fn narrowest_common(a: NumberType, b: NumberType) -> Option<NumberType> {
        Self::ALL
            .iter()
            .copied()
            .filter(|&candidate| {
                Self::cast_kind(a, candidate) == CastKind::Lossless
                    && Self::cast_kind(b, candidate) == CastKind::Lossless
            })
            .min_by_key(NumberType::bits)
    }
}

/// What an `as` conversion between two integer types can do to a value.
///
/// Decided by [`NumberType::cast_kind`] and recorded per well-typed conversion
/// by the type checker (see `TypedContext::cast_kind`), so a pass that needs
/// it reads the recorded answer rather than classifying the two types again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CastKind {
    /// The target holds every value of the operand's type, so the conversion
    /// keeps the value and cannot fail.
    Lossless,
    /// Some value of the operand's type is not a value of the target. Under the
    /// checked mode such a value traps; under `wrapping(...)` the conversion
    /// keeps its low bits, read at the target's signedness.
    Narrowing,
}

/// An operator an arithmetic-mode annotation governs, with the two types it is
/// measured between.
///
/// An operator reads a value of `source` and produces a value that has to fit
/// `target`. For `+`, `-`, `*` and unary `-` the two are one type — the
/// operands' — because those operators produce a value of the type they
/// consume. A narrowing conversion is the operator where they differ: it reads
/// its operand's type and its result has to fit the type it names. Carrying
/// both is what keeps a pass from measuring a conversion's result against the
/// range it came from.
///
/// Classified by `TypedContext::governed_operator`, the one classifier the
/// analysis rules and the emitter ask, which upholds `source == target` unless
/// `op` is [`GuardedOp::Cast`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GovernedOperator {
    /// The operator: an arithmetic one, or a conversion that can lose a value.
    pub op: GuardedOp,
    /// The type the operator reads its operand at.
    pub source: NumberType,
    /// The type the operator's result has to fit.
    pub target: NumberType,
}

impl std::str::FromStr for NumberType {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .iter()
            .find(|nt| nt.as_str() == s)
            .copied()
            .ok_or(())
    }
}

/// Discriminates the semantic category of a [`TypeInfo`] value.
///
/// ## Struct and enum identity
///
/// The [`Struct`](Self::Struct) and [`Enum`](Self::Enum) variants carry two
/// strings: the bare type name and the type's *canonical key*. The bare name is
/// what name resolution and code generation read (codegen re-qualifies it by the
/// referencing file's module path); the canonical key is the type's defining-file
/// identity (`a::alpha::Inner` for a non-entry file, the bare name for the entry
/// file). Type identity — `PartialEq`, `Eq`, and `Hash` — is the canonical key
/// alone, so two same-named structs from different files are distinct types while
/// a single-file program's bare name *is* its key and behaves exactly as before.
/// This is what stops a value of one file's `Inner` being accepted where another
/// file's same-named `Inner` is expected.
#[derive(Debug, Clone)]
pub enum TypeInfoKind {
    Unit,
    Bool,
    String,
    Number(NumberType),
    Custom(String),
    Array(Box<TypeInfo>, u32),
    Generic(String),
    QualifiedName(String),
    Qualified(String),
    Function(String),
    /// A function type written in an annotation, `fn(i32, P) -> bool`: its
    /// parameter types and its return type (the unit type when none is
    /// written). Kept as types rather than as the source spelling so the names
    /// inside resolve to their canonical keys, and `fn(P) -> i32` in one file
    /// equals `fn(geom::P) -> i32` in another.
    FunctionType(Vec<TypeInfo>, Box<TypeInfo>),
    /// A struct type: `(bare_name, canonical_key)`. Identity is the canonical key.
    Struct(String, String),
    /// An enum type: `(bare_name, canonical_key)`. Identity is the canonical key.
    Enum(String, String),
    Spec(String),
}

/// Equality and hashing key the [`Struct`](TypeInfoKind::Struct) and
/// [`Enum`](TypeInfoKind::Enum) variants on their canonical key alone (the second
/// field), so a same-named type from a different file is a distinct type. Every
/// other variant compares and hashes exactly as a derive would. For a single-file
/// program the canonical key equals the bare name, so this is byte-identical to
/// the previous derived behavior.
impl PartialEq for TypeInfoKind {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (TypeInfoKind::Unit, TypeInfoKind::Unit)
            | (TypeInfoKind::Bool, TypeInfoKind::Bool)
            | (TypeInfoKind::String, TypeInfoKind::String) => true,
            (TypeInfoKind::Number(a), TypeInfoKind::Number(b)) => a == b,
            (TypeInfoKind::Custom(a), TypeInfoKind::Custom(b))
            | (TypeInfoKind::Generic(a), TypeInfoKind::Generic(b))
            | (TypeInfoKind::QualifiedName(a), TypeInfoKind::QualifiedName(b))
            | (TypeInfoKind::Qualified(a), TypeInfoKind::Qualified(b))
            | (TypeInfoKind::Function(a), TypeInfoKind::Function(b))
            | (TypeInfoKind::Spec(a), TypeInfoKind::Spec(b)) => a == b,
            (TypeInfoKind::Array(a, an), TypeInfoKind::Array(b, bn)) => a == b && an == bn,
            (TypeInfoKind::FunctionType(ap, ar), TypeInfoKind::FunctionType(bp, br)) => {
                ap == bp && ar == br
            }
            (TypeInfoKind::Struct(_, a_key), TypeInfoKind::Struct(_, b_key))
            | (TypeInfoKind::Enum(_, a_key), TypeInfoKind::Enum(_, b_key)) => a_key == b_key,
            _ => false,
        }
    }
}

impl Eq for TypeInfoKind {}

impl std::hash::Hash for TypeInfoKind {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            TypeInfoKind::Unit | TypeInfoKind::Bool | TypeInfoKind::String => {}
            TypeInfoKind::Number(n) => n.hash(state),
            TypeInfoKind::Custom(s)
            | TypeInfoKind::Generic(s)
            | TypeInfoKind::QualifiedName(s)
            | TypeInfoKind::Qualified(s)
            | TypeInfoKind::Function(s)
            | TypeInfoKind::Spec(s) => s.hash(state),
            TypeInfoKind::Array(elem, len) => {
                elem.hash(state);
                len.hash(state);
            }
            TypeInfoKind::FunctionType(params, ret) => {
                params.hash(state);
                ret.hash(state);
            }
            TypeInfoKind::Struct(_, key) | TypeInfoKind::Enum(_, key) => key.hash(state),
        }
    }
}

/// Renders a type as the source spells it, because every diagnostic that quotes
/// a type quotes it through here: a reader who copies the type out of a message
/// has to get something the language accepts. A builtin uses the spelling
/// [`TypeInfoKind::as_builtin_str`] gives it (`()`, `bool`, `string`, the
/// integer names), an array renders its element the same way at every depth,
/// and a struct or enum is named by its canonical key.
impl Display for TypeInfoKind {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match self {
            TypeInfoKind::Unit => write!(f, "()"),
            TypeInfoKind::Bool => write!(f, "bool"),
            TypeInfoKind::String => write!(f, "string"),
            TypeInfoKind::Number(number_type) => write!(f, "{}", number_type.as_str()),
            TypeInfoKind::Array(ty, length) => write!(f, "[{ty}; {length}]"),
            // Render structs and enums by their canonical key so a cross-file type
            // mismatch reads `a::alpha::Inner` vs `b::beta::Inner` rather than a
            // confusing `Inner` vs `Inner`. The key equals the bare name in a
            // single-file program, so single-file diagnostics are unchanged.
            TypeInfoKind::Struct(_, key) | TypeInfoKind::Enum(_, key) => write!(f, "{key}"),
            TypeInfoKind::Custom(ty)
            | TypeInfoKind::Spec(ty)
            | TypeInfoKind::QualifiedName(ty)
            | TypeInfoKind::Qualified(ty)
            | TypeInfoKind::Function(ty) => write!(f, "{ty}"),
            TypeInfoKind::FunctionType(params, ret) => {
                write!(f, "fn(")?;
                for (index, param) in params.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{param}")?;
                }
                write!(f, ") -> {ret}")
            }
            TypeInfoKind::Generic(ty) => write!(f, "{ty}'"),
        }
    }
}

impl TypeInfoKind {
    /// The builtin types a source file refers to by *name*, and the names.
    ///
    /// The unit type is not among them: it is spelled `()`, which the parser
    /// lowers to its own simple kind, and `unit` is a reserved word the parser
    /// refuses before any name reaches the table.
    pub const NON_NUMERIC_BUILTINS: &'static [(&'static str, TypeInfoKind)] = &[
        ("bool", TypeInfoKind::Bool),
        ("string", TypeInfoKind::String),
        ("String", TypeInfoKind::String),
    ];

    #[must_use = "this is a pure check with no side effects"]
    pub fn is_number(&self) -> bool {
        matches!(self, TypeInfoKind::Number(_))
    }

    /// How a builtin type is spelled in source, for a message that quotes a
    /// type back to its author: its name, or `()` for the unit type.
    ///
    /// [`Self::from_builtin_str`] inverts it for every builtin but the unit type,
    /// whose spelling is punctuation the parser reads rather than a name the
    /// symbol table resolves.
    #[must_use = "returns the builtin name without modifying self"]
    pub fn as_builtin_str(&self) -> Option<&'static str> {
        match self {
            TypeInfoKind::Unit => Some("()"),
            TypeInfoKind::Bool => Some("bool"),
            TypeInfoKind::String => Some("string"),
            TypeInfoKind::Number(nt) => Some(nt.as_str()),
            _ => None,
        }
    }

    #[must_use = "parsing result should be checked; returns None if not a builtin"]
    pub fn from_builtin_str(s: &str) -> Option<Self> {
        if let Ok(number_type) = s.parse::<NumberType>() {
            return Some(TypeInfoKind::Number(number_type));
        }
        Self::NON_NUMERIC_BUILTINS
            .iter()
            .find(|(name, _)| *name == s)
            .map(|(_, kind)| kind.clone())
    }
}

/// The semantic type of a value expression after type checking.
#[derive(Debug, Eq, PartialEq, Clone, Hash)]
pub struct TypeInfo {
    pub kind: TypeInfoKind,
    pub type_params: Vec<String>,
}

impl Default for TypeInfo {
    fn default() -> Self {
        Self {
            kind: TypeInfoKind::Unit,
            type_params: vec![],
        }
    }
}

/// Renders the kind as its own [`Display`] does, followed by each type parameter
/// primed. A generic *application* (`Array u32'`) is lowered to a
/// [`Generic`](TypeInfoKind::Generic) kind carrying its arguments, so its base is
/// named unprimed: only a bare type-parameter reference (`T'`) takes the prime.
impl Display for TypeInfo {
    fn fmt(&self, f: &mut Formatter) -> fmt::Result {
        match &self.kind {
            TypeInfoKind::Generic(base) if !self.type_params.is_empty() => write!(f, "{base}")?,
            kind => write!(f, "{kind}")?,
        }
        for type_param in &self.type_params {
            write!(f, " {type_param}'")?;
        }
        Ok(())
    }
}

impl TypeInfo {
    #[must_use]
    pub fn boolean() -> Self {
        Self {
            kind: TypeInfoKind::Bool,
            type_params: vec![],
        }
    }

    #[must_use]
    pub fn string() -> Self {
        Self {
            kind: TypeInfoKind::String,
            type_params: vec![],
        }
    }

    /// Convert an arena-allocated type node to its semantic `TypeInfo` representation.
    #[must_use]
    pub fn from_type_id(arena: &AstArena, ty_id: TypeId) -> Self {
        Self::from_type_id_with_type_params(arena, ty_id, &[])
    }

    /// Create `TypeInfo` from an arena type ID, with awareness of type parameters.
    #[must_use]
    pub fn from_type_id_with_type_params(
        arena: &AstArena,
        ty_id: TypeId,
        type_param_names: &[String],
    ) -> Self {
        let type_data = &arena[ty_id];
        match &type_data.kind {
            TypeNode::Simple(simple) => Self {
                kind: Self::type_kind_from_simple_type_kind(simple),
                type_params: vec![],
            },
            TypeNode::Generic { base, params } => Self {
                kind: TypeInfoKind::Generic(arena[*base].name.clone()),
                type_params: params.iter().map(|p| arena[*p].name.clone()).collect(),
            },
            TypeNode::QualifiedName { qualifier, name } => Self {
                kind: TypeInfoKind::QualifiedName(format!(
                    "{}::{}",
                    arena[*qualifier].name,
                    arena[*name].name
                )),
                type_params: vec![],
            },
            TypeNode::Qualified { .. } => {
                // Carry the full `::`-joined path (`lib::geom::Point`), not just
                // the leaf: the qualifier names the file-namespace chain the type
                // is reached through, and resolution needs every segment to walk
                // it. The string is a pre-resolution carrier; `resolve_custom_type`
                // rewrites it to a canonical `Struct`/`Enum` once the path is bound.
                Self {
                    kind: TypeInfoKind::Qualified(
                        type_data.kind.qualified_path(arena).unwrap_or_default(),
                    ),
                    type_params: vec![],
                }
            }
            TypeNode::Array { element, size } => {
                let array_size = extract_array_size_from_arena(arena, *size);
                Self {
                    kind: TypeInfoKind::Array(
                        Box::new(Self::from_type_id_with_type_params(
                            arena,
                            *element,
                            type_param_names,
                        )),
                        array_size,
                    ),
                    type_params: vec![],
                }
            }
            TypeNode::Function { params, ret } => {
                let param_types: Vec<TypeInfo> = params
                    .iter()
                    .map(|p| TypeInfo::from_type_id_with_type_params(arena, *p, type_param_names))
                    .collect();
                let return_type = ret
                    .map(|r| TypeInfo::from_type_id_with_type_params(arena, r, type_param_names))
                    .unwrap_or_default();
                Self {
                    kind: TypeInfoKind::FunctionType(param_types, Box::new(return_type)),
                    type_params: vec![],
                }
            }
            TypeNode::Custom(ident_id) => {
                let name = &arena[*ident_id].name;
                if type_param_names.contains(name) {
                    return Self {
                        kind: TypeInfoKind::Generic(name.clone()),
                        type_params: vec![],
                    };
                }
                Self {
                    kind: Self::type_kind_from_simple_type(name),
                    type_params: vec![],
                }
            }
        }
    }

    #[must_use]
    pub fn is_number(&self) -> bool {
        self.kind.is_number()
    }

    #[must_use]
    pub fn is_array(&self) -> bool {
        matches!(self.kind, TypeInfoKind::Array(_, _))
    }

    /// Whether this type is an array whose declared size was rejected.
    ///
    /// A `0` element count is never a valid array length; it is the sentinel
    /// recorded when the size expression was not a positive literal — a named
    /// constant, or a zero or out-of-range literal — and the precise cause has
    /// already been diagnosed where the annotation was validated. Callers use
    /// this to suppress follow-on mismatch errors that would otherwise stack
    /// onto an already-ill-formed type.
    #[must_use]
    pub fn has_rejected_array_size(&self) -> bool {
        matches!(self.kind, TypeInfoKind::Array(_, 0))
    }

    #[must_use]
    pub fn is_bool(&self) -> bool {
        matches!(self.kind, TypeInfoKind::Bool)
    }

    #[must_use]
    pub fn is_struct(&self) -> bool {
        matches!(self.kind, TypeInfoKind::Struct(_, _))
    }

    #[must_use]
    pub fn is_generic(&self) -> bool {
        matches!(self.kind, TypeInfoKind::Generic(_))
    }

    #[must_use = "this is a pure check with no side effects"]
    pub fn is_signed_integer(&self) -> bool {
        if let TypeInfoKind::Number(nt) = &self.kind {
            nt.is_signed()
        } else {
            false
        }
    }

    #[must_use = "substitution returns a new TypeInfo, original is unchanged"]
    pub fn substitute(&self, substitutions: &FxHashMap<String, TypeInfo>) -> TypeInfo {
        match &self.kind {
            TypeInfoKind::Generic(name) => {
                if let Some(concrete) = substitutions.get(name) {
                    concrete.clone()
                } else {
                    self.clone()
                }
            }
            TypeInfoKind::Array(elem_type, length) => {
                let substituted_elem = elem_type.substitute(substitutions);
                TypeInfo {
                    kind: TypeInfoKind::Array(Box::new(substituted_elem), *length),
                    type_params: vec![],
                }
            }
            TypeInfoKind::FunctionType(params, ret) => TypeInfo {
                kind: TypeInfoKind::FunctionType(
                    params.iter().map(|p| p.substitute(substitutions)).collect(),
                    Box::new(ret.substitute(substitutions)),
                ),
                type_params: vec![],
            },
            TypeInfoKind::Unit
            | TypeInfoKind::Bool
            | TypeInfoKind::String
            | TypeInfoKind::Number(_)
            | TypeInfoKind::Custom(_)
            | TypeInfoKind::QualifiedName(_)
            | TypeInfoKind::Qualified(_)
            | TypeInfoKind::Function(_)
            | TypeInfoKind::Struct(_, _)
            | TypeInfoKind::Enum(_, _)
            | TypeInfoKind::Spec(_) => self.clone(),
        }
    }

    #[must_use = "this is a pure check with no side effects"]
    pub fn has_unresolved_params(&self) -> bool {
        match &self.kind {
            TypeInfoKind::Generic(_) => true,
            TypeInfoKind::Array(elem_type, _) => elem_type.has_unresolved_params(),
            TypeInfoKind::FunctionType(params, ret) => {
                params.iter().any(TypeInfo::has_unresolved_params) || ret.has_unresolved_params()
            }
            TypeInfoKind::Unit
            | TypeInfoKind::Bool
            | TypeInfoKind::String
            | TypeInfoKind::Number(_)
            | TypeInfoKind::Custom(_)
            | TypeInfoKind::QualifiedName(_)
            | TypeInfoKind::Qualified(_)
            | TypeInfoKind::Function(_)
            | TypeInfoKind::Struct(_, _)
            | TypeInfoKind::Enum(_, _)
            | TypeInfoKind::Spec(_) => false,
        }
    }

    fn type_kind_from_simple_type(simple_type_name: &str) -> TypeInfoKind {
        TypeInfoKind::from_builtin_str(simple_type_name)
            .unwrap_or_else(|| TypeInfoKind::Custom(simple_type_name.to_string()))
    }

    fn type_kind_from_simple_type_kind(kind: &SimpleTypeKind) -> TypeInfoKind {
        match kind {
            SimpleTypeKind::Unit => TypeInfoKind::Unit,
            SimpleTypeKind::Bool => TypeInfoKind::Bool,
            SimpleTypeKind::I8 => TypeInfoKind::Number(NumberType::I8),
            SimpleTypeKind::I16 => TypeInfoKind::Number(NumberType::I16),
            SimpleTypeKind::I32 => TypeInfoKind::Number(NumberType::I32),
            SimpleTypeKind::I64 => TypeInfoKind::Number(NumberType::I64),
            SimpleTypeKind::I128 => TypeInfoKind::Number(NumberType::I128),
            SimpleTypeKind::U8 => TypeInfoKind::Number(NumberType::U8),
            SimpleTypeKind::U16 => TypeInfoKind::Number(NumberType::U16),
            SimpleTypeKind::U32 => TypeInfoKind::Number(NumberType::U32),
            SimpleTypeKind::U64 => TypeInfoKind::Number(NumberType::U64),
            SimpleTypeKind::U128 => TypeInfoKind::Number(NumberType::U128),
        }
    }
}

/// Extracts the array size from an expression stored in the arena.
///
/// This conversion is total: every array node yields a `u32` and none panic, so
/// building a `TypeInfo` never aborts the compiler or the IDE analysis. Only an
/// integer literal carries a real size; every other size expression (a named
/// constant such as `[i32; N]`, an out-of-range literal, or the synthesized size
/// of a malformed `[T]`) collapses to `0`, a sentinel that is never a valid array
/// length. The accompanying diagnostic is raised separately by the type checker's
/// [`validate_array_size`], which sees the original expression and reports the
/// precise cause (`NonLiteralArraySize` for a constant, `InvalidArraySize` for a
/// bad literal). Resolving a constant here needs compile-time evaluation (#79).
///
/// [`validate_array_size`]: crate::type_checker
fn extract_array_size_from_arena(arena: &AstArena, size_expr_id: inference_ast::ids::ExprId) -> u32 {
    if let Expr::NumberLiteral { value } = &arena[size_expr_id].kind {
        return value.parse::<u32>().unwrap_or(0);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::NumberType;
    use crate::const_int::ConstInt;

    #[test]
    fn wrap_reduces_into_every_width() {
        let wrap = |number: NumberType, value: i128| ConstInt::from(value).wrap_into(number);
        assert_eq!(wrap(NumberType::I8, 128), ConstInt::from(-128));
        assert_eq!(wrap(NumberType::I8, -129), ConstInt::from(127));
        assert_eq!(wrap(NumberType::U8, 256), ConstInt::from(0));
        assert_eq!(wrap(NumberType::U32, -1), ConstInt::from(u32::MAX));
        assert_eq!(
            wrap(NumberType::I64, i128::from(i64::MAX) + 1),
            ConstInt::from(i64::MIN)
        );
        assert_eq!(wrap(NumberType::U64, -1), ConstInt::from(u64::MAX));
    }

    /// [`NumberType::range`] is the machine range of the type it names.
    ///
    /// Derived here from Rust's own primitives rather than restated, so the one
    /// table the compiler folds against cannot drift from the widths the emitted
    /// module actually has. Every variant is listed: a width added to the enum
    /// without a row here would leave the fold measuring against nothing.
    #[test]
    fn range_is_the_machine_range_at_every_width() {
        let expected: Vec<(NumberType, ConstInt, ConstInt)> = vec![
            (NumberType::I8, i8::MIN.into(), i8::MAX.into()),
            (NumberType::I16, i16::MIN.into(), i16::MAX.into()),
            (NumberType::I32, i32::MIN.into(), i32::MAX.into()),
            (NumberType::I64, i64::MIN.into(), i64::MAX.into()),
            (NumberType::I128, i128::MIN.into(), i128::MAX.into()),
            (NumberType::U8, 0_u8.into(), u8::MAX.into()),
            (NumberType::U16, 0_u16.into(), u16::MAX.into()),
            (NumberType::U32, 0_u32.into(), u32::MAX.into()),
            (NumberType::U64, 0_u64.into(), u64::MAX.into()),
            (NumberType::U128, 0_u128.into(), u128::MAX.into()),
        ];
        assert_eq!(
            expected.len(),
            NumberType::ALL.len(),
            "every numeric type needs a range"
        );
        let one = ConstInt::from(1_u8);
        for (number, min, max) in expected {
            let range = number.range();
            assert_eq!(
                (*range.start(), *range.end()),
                (min, max),
                "range of `{}`",
                number.as_str()
            );
            let below = min.checked_sub(one).expect("one below every minimum is held");
            assert!(!range.contains(&below), "`{}` below", number.as_str());
            match max.checked_add(one) {
                Some(above) => assert!(!range.contains(&above), "`{}` above", number.as_str()),
                None => assert_eq!(
                    (number, max),
                    (NumberType::U128, ConstInt::MAX),
                    "only `u128::MAX` is the largest value held, so nothing is above it"
                ),
            }
        }
    }
}
