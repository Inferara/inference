//! The `hassert` obligation IR: terms, assertions, and the per-program map.
//!
//! Every type here mirrors a wasm-verifier inductive from its
//! `theories/Assertions.v`, restricted to what an Inference specification can
//! express. The variant doc comments name each Coq counterpart.

use rustc_hash::FxHashMap;

/// Integer number type of an interpreted term operator.
///
/// Mirrors wasm-verifier's `number_type` restricted to the two widths
/// Inference emits — the language has no floating-point types, so `F32`/`F64`
/// are unrepresentable rather than merely unused.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum HNumType {
    /// `T_i32`.
    I32,
    /// `T_i64`.
    I64,
}

/// Binary operator of a [`HTerm::Binop`], mirroring `WasmCert`'s `Binop_i`
/// family. Signedness is baked into the divide/remainder/shift variants
/// (`DivS`/`DivU`, `RemS`/`RemU`, `ShrS`/`ShrU`) exactly as codegen chooses it
/// from the left operand's type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HBinop {
    Add,
    Sub,
    Mul,
    DivS,
    DivU,
    RemS,
    RemU,
    And,
    Or,
    Xor,
    Shl,
    ShrS,
    ShrU,
}

/// Relational operator of a [`HTerm::Relop`], mirroring `WasmCert`'s `Relop_i`
/// family. Ordered comparisons carry their signedness (`LtS`/`LtU`, …).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HRelop {
    Eq,
    Ne,
    LtS,
    LtU,
    GtS,
    GtU,
    LeS,
    LeU,
    GeS,
    GeU,
}

/// Conversion operator of a [`HTerm::Cvt`], mirroring `WasmCert`'s `cvtop`
/// together with its `option sx`, restricted to the integer-to-integer
/// conversions between the two widths: `T_cvtop` is `target op source sx`, and
/// each variant fixes all four.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HCvt {
    /// `T_cvtop T_i32 CVO_wrap T_i64 None` — the low 32 bits of an `i64`.
    WrapI64,
    /// `T_cvtop T_i64 CVO_extend T_i32 (Some SX_S)` — an `i32` sign-extended.
    ExtendS,
    /// `T_cvtop T_i64 CVO_extend T_i32 (Some SX_U)` — an `i32` zero-extended.
    ExtendU,
}

/// Binary operator of a [`HAssert::WideDef`], mirroring the verifier's
/// `wbinop` (`WasmVerifier.Wide`). Arithmetic wraps modulo 2^128, as all
/// arithmetic in an obligation does; there is no shift or rotate, which the
/// vocabulary does not have.
///
/// **Declaration order is the wire format** and follows upstream's
/// `WB_add | WB_sub | WB_mul | WB_and | WB_or | WB_xor`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HWideOp {
    /// `WB_add`.
    Add,
    /// `WB_sub`.
    Sub,
    /// `WB_mul`.
    Mul,
    /// `WB_and`.
    And,
    /// `WB_or`.
    Or,
    /// `WB_xor`.
    Xor,
}

/// Comparison of a [`HTerm::WideRel`], mirroring the verifier's `wrelop`.
/// Ordered comparisons carry their signedness, as [`HRelop`]'s do.
///
/// **Declaration order is the wire format** and follows upstream's
/// `WR_eq | WR_ne | WR_ltu | WR_leu | WR_gtu | WR_geu | WR_lts | WR_les |
/// WR_gts | WR_ges` — the unsigned four, then the signed four — which is not
/// [`HRelop`]'s interleaved order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HWideRel {
    /// `WR_eq`.
    Eq,
    /// `WR_ne`.
    Ne,
    /// `WR_ltu`.
    LtU,
    /// `WR_leu`.
    LeU,
    /// `WR_gtu`.
    GtU,
    /// `WR_geu`.
    GeU,
    /// `WR_lts`.
    LtS,
    /// `WR_les`.
    LeS,
    /// `WR_gts`.
    GtS,
    /// `WR_ges`.
    GeS,
}

/// The bits of a 128-bit constant, held as two 64-bit words.
///
/// Words rather than a `u128` because a `u128` is 16-byte aligned: as a field
/// it would align [`HTerm`] to 16 bytes and grow it, and every assertion with
/// it, by half — enough to overflow a 2 MiB thread stack while the codec
/// recurses through a tree at [`crate::MAX_TREE_DEPTH`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HWideBits {
    lo: u64,
    hi: u64,
}

impl HWideBits {
    #[must_use = "builds a constant"]
    pub fn new(bits: u128) -> HWideBits {
        #[allow(clippy::cast_possible_truncation)]
        HWideBits {
            lo: bits as u64,
            hi: (bits >> 64) as u64,
        }
    }

    /// The two's-complement bits.
    #[must_use = "returns the bits"]
    pub fn get(self) -> u128 {
        (u128::from(self.hi) << 64) | u128::from(self.lo)
    }

    /// The low 64-bit word.
    #[must_use = "returns the word"]
    pub fn lo(self) -> u64 {
        self.lo
    }

    /// The high 64-bit word.
    #[must_use = "returns the word"]
    pub fn hi(self) -> u64 {
        self.hi
    }

    /// The constant with the given low and high words.
    #[must_use = "builds a constant"]
    pub fn from_words(lo: u64, hi: u64) -> HWideBits {
        HWideBits { lo, hi }
    }
}

/// One operand of the 128-bit vocabulary: a verifier `wterm`, the pair
/// `(lo, hi)` of two `i64` terms.
///
/// The wide layer is flat. There is no 128-bit term sort and no wide operator
/// result can be an operand: a producer pins every result to a fresh witness
/// pair ([`HAssert::WideDef`], [`HWideDiv`]) and uses that pair instead, so an
/// operand is always one of the four leaf shapes below. That keeps the unfolded
/// obligation linear in the size of the source, and it is why no traversal of
/// [`HTerm`] needs a recursive wide case.
///
/// **Declaration order is the wire format.**
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum HWideOperand {
    /// `(lo, hi)` — two `i64` terms, low half first: a slot pair, a
    /// quantified variable pair, a witness pair. A producer guards BOTH halves
    /// with `HA_has_type … T_i64` wherever the pair is bound; the verifier's
    /// reading lemmas need it, and an untyped half makes false claims provable.
    Pair(Box<HTerm>, Box<HTerm>),
    /// `W_const z` — a 128-bit constant, stored as its two's-complement bits.
    /// The same bits stand for an `i128` and a `u128`; signedness lives in the
    /// operator that reads the constant, never in the constant.
    Const(HWideBits),
    /// `W_ext SX_S t` / `W_ext SX_U t` — an `i64` term sign- or zero-extended
    /// to 128 bits.
    Ext { signed: bool, of: Box<HTerm> },
    /// `W_ext32 SX_S t` / `W_ext32 SX_U t` — an `i32` term sign- or
    /// zero-extended to 128 bits.
    Ext32 { signed: bool, of: Box<HTerm> },
}

impl HWideOperand {
    /// The constant whose two's-complement bits are `bits`.
    #[must_use = "builds an operand"]
    pub fn constant(bits: u128) -> HWideOperand {
        HWideOperand::Const(HWideBits::new(bits))
    }

    /// The pair `(lo, hi)`.
    #[must_use = "builds an operand"]
    pub fn pair(lo: HTerm, hi: HTerm) -> HWideOperand {
        HWideOperand::Pair(Box::new(lo), Box::new(hi))
    }

    /// An `i64` term extended to 128 bits, by its sign when `signed`.
    #[must_use = "builds an operand"]
    pub fn ext(signed: bool, of: HTerm) -> HWideOperand {
        HWideOperand::Ext {
            signed,
            of: Box::new(of),
        }
    }

    /// An `i32` term extended to 128 bits, by its sign when `signed`.
    #[must_use = "builds an operand"]
    pub fn ext32(signed: bool, of: HTerm) -> HWideOperand {
        HWideOperand::Ext32 {
            signed,
            of: Box::new(of),
        }
    }

    /// The machine-word terms this operand is built from, in print order: both
    /// halves of a pair, the extended term, nothing for a constant.
    ///
    /// The one place the operand's shape is taken apart for a traversal that
    /// only visits terms, so such a traversal cannot skip a half.
    pub fn terms(&self) -> impl Iterator<Item = &HTerm> {
        let (first, second): (Option<&HTerm>, Option<&HTerm>) = match self {
            HWideOperand::Pair(lo, hi) => (Some(lo), Some(hi)),
            HWideOperand::Const(_) => (None, None),
            HWideOperand::Ext { of, .. } | HWideOperand::Ext32 { of, .. } => (Some(of), None),
        };
        first.into_iter().chain(second)
    }

    /// Mutable [`Self::terms`], in the same order.
    pub fn terms_mut(&mut self) -> impl Iterator<Item = &mut HTerm> {
        let (first, second): (Option<&mut HTerm>, Option<&mut HTerm>) = match self {
            HWideOperand::Pair(lo, hi) => (Some(lo), Some(hi)),
            HWideOperand::Const(_) => (None, None),
            HWideOperand::Ext { of, .. } | HWideOperand::Ext32 { of, .. } => (Some(of), None),
        };
        first.into_iter().chain(second)
    }

    /// The same operand with every term replaced by `f` of it, in
    /// [`Self::terms`] order.
    #[must_use = "builds an operand"]
    pub fn map_terms(&self, mut f: impl FnMut(&HTerm) -> HTerm) -> HWideOperand {
        match self {
            HWideOperand::Pair(lo, hi) => {
                let lo = f(lo);
                HWideOperand::pair(lo, f(hi))
            }
            HWideOperand::Const(bits) => HWideOperand::Const(*bits),
            HWideOperand::Ext { signed, of } => HWideOperand::ext(*signed, f(of)),
            HWideOperand::Ext32 { signed, of } => HWideOperand::ext32(*signed, f(of)),
        }
    }

    /// The nodes of every term the operand holds; none for a constant.
    #[must_use = "returns the count"]
    pub fn node_count(&self) -> usize {
        self.terms().map(HTerm::node_count).sum()
    }
}

/// A 128-bit witness pair `(lo, hi)`: the result a [`HWideDef`] or a
/// [`HWideDiv`] form pins. Unlike an [`HWideOperand`] it is never a constant
/// or an extension — it names the binders the definition constrains.
pub type HWidePair = (HTerm, HTerm);

/// `W_def op a b out` — the witness pair `out` is `a op b`, wrapping modulo
/// 2^128: the definition a producer pins every 128-bit `+ - * & | ^` result
/// with, so the result is a leaf wherever it is used. Held by
/// [`HAssert::WideDef`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HWideDef {
    pub op: HWideOp,
    pub a: HWideOperand,
    pub b: HWideOperand,
    pub out: HWidePair,
}

impl HWideDef {
    /// Every term of the definition, in print order: `a`'s, `b`'s, then both
    /// halves of `out`.
    pub fn terms(&self) -> impl Iterator<Item = &HTerm> {
        self.a
            .terms()
            .chain(self.b.terms())
            .chain([&self.out.0, &self.out.1])
    }

    /// Mutable [`Self::terms`], in the same order.
    pub fn terms_mut(&mut self) -> impl Iterator<Item = &mut HTerm> {
        self.a
            .terms_mut()
            .chain(self.b.terms_mut())
            .chain([&mut self.out.0, &mut self.out.1])
    }

    /// The same definition with every term replaced by `f` of it, in
    /// [`Self::terms`] order.
    #[must_use = "builds a definition"]
    pub fn map_terms(&self, mut f: impl FnMut(&HTerm) -> HTerm) -> HWideDef {
        let a = self.a.map_terms(&mut f);
        let b = self.b.map_terms(&mut f);
        HWideDef {
            op: self.op,
            a,
            b,
            out: map_pair(&self.out, &mut f),
        }
    }
}

/// A 128-bit division or remainder, as a relation on witness pairs, mirroring
/// the verifier's four forms (`WasmVerifier.Wide`, its `WideDivision.v`).
///
/// Each form is UNDEFINED — holds in neither polarity — exactly where its
/// source operator traps, so an obligation cannot be discharged through a
/// division that would have trapped. That is why division is four forms and
/// not one: the quotient forms trap where the source `/` does, and a remainder
/// needs a co-witness of its own because the source `%` traps in fewer places
/// (`MIN % -1` is `0` while `MIN / -1` traps).
///
/// **Declaration order is the wire format.**
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum HWideDiv {
    /// `W_div_u n d q` — `q = n / d`, unsigned; undefined at `d = 0`.
    DivU {
        n: HWideOperand,
        d: HWideOperand,
        q: HWidePair,
    },
    /// `W_rem_u n d q r` — `q = n / d` and `r = n % d`, unsigned; undefined at
    /// `d = 0`. `q` is the remainder's own quotient co-witness.
    RemU {
        n: HWideOperand,
        d: HWideOperand,
        q: HWidePair,
        r: HWidePair,
    },
    /// `W_div_s n d q` — `q = n / d`, signed, truncating toward zero;
    /// undefined at `d = 0` and at `n = MIN, d = -1`.
    DivS {
        n: HWideOperand,
        d: HWideOperand,
        q: HWidePair,
    },
    /// `W_rem_s n d m r` — `r = n % d`, signed, with the sign of the dividend;
    /// undefined at `d = 0` only. The co-witness `m` is the quotient's
    /// UNSIGNED MAGNITUDE `|n| / |d|`, not the signed quotient: at
    /// `n = MIN, d = -1` the quotient does not exist, while `m = 2^127` and
    /// `r = 0` do.
    RemS {
        n: HWideOperand,
        d: HWideOperand,
        m: HWidePair,
        r: HWidePair,
    },
}

impl HWideDiv {
    /// The dividend and the divisor.
    #[must_use = "returns the operands"]
    pub fn operands(&self) -> (&HWideOperand, &HWideOperand) {
        match self {
            HWideDiv::DivU { n, d, .. }
            | HWideDiv::RemU { n, d, .. }
            | HWideDiv::DivS { n, d, .. }
            | HWideDiv::RemS { n, d, .. } => (n, d),
        }
    }

    /// Every term of the form, in print order: the dividend's, the divisor's,
    /// then both halves of each witness pair.
    pub fn terms(&self) -> impl Iterator<Item = &HTerm> {
        let (n, d) = self.operands();
        let (first, second): (&HWidePair, Option<&HWidePair>) = match self {
            HWideDiv::DivU { q, .. } | HWideDiv::DivS { q, .. } => (q, None),
            HWideDiv::RemU { q, r, .. } => (q, Some(r)),
            HWideDiv::RemS { m, r, .. } => (m, Some(r)),
        };
        n.terms()
            .chain(d.terms())
            .chain([&first.0, &first.1])
            .chain(second.into_iter().flat_map(|(lo, hi)| [lo, hi]))
    }

    /// Mutable [`Self::terms`], in the same order.
    pub fn terms_mut(&mut self) -> impl Iterator<Item = &mut HTerm> {
        let (n, d, first, second) = match self {
            HWideDiv::DivU { n, d, q } | HWideDiv::DivS { n, d, q } => (n, d, q, None),
            HWideDiv::RemU { n, d, q, r } => (n, d, q, Some(r)),
            HWideDiv::RemS { n, d, m, r } => (n, d, m, Some(r)),
        };
        n.terms_mut()
            .chain(d.terms_mut())
            .chain([&mut first.0, &mut first.1])
            .chain(second.into_iter().flat_map(|(lo, hi)| [lo, hi]))
    }

    /// The same form with every term replaced by `f` of it, in [`Self::terms`]
    /// order.
    #[must_use = "builds a division form"]
    pub fn map_terms(&self, mut f: impl FnMut(&HTerm) -> HTerm) -> HWideDiv {
        match self {
            HWideDiv::DivU { n, d, q } => {
                let (n, d) = (n.map_terms(&mut f), d.map_terms(&mut f));
                HWideDiv::DivU {
                    n,
                    d,
                    q: map_pair(q, &mut f),
                }
            }
            HWideDiv::RemU { n, d, q, r } => {
                let (n, d) = (n.map_terms(&mut f), d.map_terms(&mut f));
                let q = map_pair(q, &mut f);
                HWideDiv::RemU {
                    n,
                    d,
                    q,
                    r: map_pair(r, &mut f),
                }
            }
            HWideDiv::DivS { n, d, q } => {
                let (n, d) = (n.map_terms(&mut f), d.map_terms(&mut f));
                HWideDiv::DivS {
                    n,
                    d,
                    q: map_pair(q, &mut f),
                }
            }
            HWideDiv::RemS { n, d, m, r } => {
                let (n, d) = (n.map_terms(&mut f), d.map_terms(&mut f));
                let m = map_pair(m, &mut f);
                HWideDiv::RemS {
                    n,
                    d,
                    m,
                    r: map_pair(r, &mut f),
                }
            }
        }
    }
}

/// `pair` with both halves replaced by `f` of them, low half first.
fn map_pair(pair: &HWidePair, f: &mut impl FnMut(&HTerm) -> HTerm) -> HWidePair {
    let lo = f(&pair.0);
    (lo, f(&pair.1))
}

/// A numeric constant. The raw bit pattern is stored; a downstream renderer
/// decides the `Vi32`/`Vi64` spelling. Mirrors `T_const (Vi32 _)` /
/// `T_const (Vi64 _)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HConst {
    I32(i32),
    I64(i64),
}

/// A symbolic reference to a function defined in the *emitted* module: the WASM
/// name-section symbol that function carries there.
///
/// Two producers write those names, and a reference may name either's:
///
/// * code generation, for a function compiled from Inference source (the
///   mangled name it records alongside the function index — `is_prime`,
///   `Point.new`) and for a scalar adapter it generates for an obligation
///   (`advance$result.rem`);
/// * the static-merge linker, for the body of a linked `external fn`, whose
///   merged name is `inference_fn_key::merged_name::root`.
///
/// This crate treats the string as opaque and non-empty; it never resolves a
/// reference to a function. Two phases do, against the module each of them
/// holds: `wasm-to-v` maps the symbol to a `mod_funcs` (defined-function) index
/// after linking, and the static-merge linker maps an obligation's own symbol to
/// an output function index to start a reachability walk from. The one step both
/// of them take first is [`Self::bare_in_spec`], which lives here so the two
/// cannot come to disagree about what a symbol spells. The reference is
/// guaranteed by the producer never to name an import: an `external fn` is a
/// symbol only once its body has been merged in, at which point it is defined
/// like any other.
#[derive(Clone, PartialEq, Eq, Debug, Hash)]
pub struct HFnRef(pub String);

impl HFnRef {
    /// The name this reference carries within `spec_name`: the symbol with the
    /// specification's own `"<spec_name>."` prefix removed where it has one, and
    /// the symbol unchanged where it has not.
    ///
    /// An obligation's own function symbol is spec-folded — `Bounded.witness`
    /// names `witness` inside `Bounded` — while the `name` section a resolver
    /// looks it up in carries the unfolded name a function was compiled under.
    /// A symbol written without the prefix is returned as-is rather than
    /// rejected, because a producer that folds no prefix in has already spelled
    /// the name the section carries.
    ///
    /// Total on purpose: the fallback is half of the rule, and a signature that
    /// left it to the caller would put the same `unwrap_or` at every resolution
    /// site — which is the drift this exists to remove.
    #[must_use = "returns the bare name without modifying the reference"]
    pub fn bare_in_spec(&self, spec_name: &str) -> &str {
        let mut prefix = String::with_capacity(spec_name.len() + 1);
        prefix.push_str(spec_name);
        prefix.push('.');
        self.0.strip_prefix(&prefix).unwrap_or(&self.0)
    }
}

/// A term of the assertion language, mirroring the `term` inductive
/// (`Assertions.v`).
///
/// There is deliberately no `T_global` variant: an Inference specification
/// cannot reference a global.
///
/// **Declaration order is the wire format**, as for [`HAssert`]: a new variant
/// is appended.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum HTerm {
    /// `T_const` — a numeric constant.
    Const(HConst),
    /// `T_lvar` — a logical variable, as a de Bruijn index.
    LVar(u32),
    /// `T_local` — a synthesized `forall`-slot (local) variable.
    Local(u32),
    /// `T_app` — an (uninterpreted) function symbol applied to arguments.
    App(HFnRef, Vec<HTerm>),
    /// `T_binop` — an interpreted binary operator.
    Binop(HNumType, HBinop, Box<HTerm>, Box<HTerm>),
    /// `T_relop` — an interpreted relational operator (result is an i32 truth
    /// value).
    Relop(HNumType, HRelop, Box<HTerm>, Box<HTerm>),
    /// `T_cvtop` — an integer conversion between the two widths.
    Cvt(HCvt, Box<HTerm>),
    /// `W_rel op a b` — a 128-bit comparison, an `i32` truth value exactly as
    /// a [`Self::Relop`] is. Its operands are leaves (see [`HWideOperand`]).
    ///
    /// As an assertion, a comparison is [`HAssert::nz`] or [`HAssert::eqz`] of
    /// this term, built by [`HAssert::wide_holds`] / [`HAssert::wide_fails`];
    /// the printer spells those two shapes `W_true (W_rel …)` /
    /// `W_false (W_rel …)`.
    WideRel(HWideRel, HWideOperand, HWideOperand),
}

impl HTerm {
    /// The 128-bit comparison `a op b`, an `i32` truth term.
    #[must_use = "builds a term"]
    pub fn wide_rel(op: HWideRel, a: HWideOperand, b: HWideOperand) -> HTerm {
        HTerm::WideRel(op, a, b)
    }

    /// The number of nodes in the term: one for each constructor.
    ///
    /// A 128-bit operand is not a node of its own. It counts by the terms it
    /// holds ([`HWideOperand::node_count`]), and a function symbol by the
    /// application that names it.
    #[must_use = "returns the count"]
    pub fn node_count(&self) -> usize {
        1 + match self {
            HTerm::Const(_) | HTerm::LVar(_) | HTerm::Local(_) => 0,
            HTerm::App(_, args) => args.iter().map(HTerm::node_count).sum(),
            HTerm::Binop(_, _, l, r) | HTerm::Relop(_, _, l, r) => l.node_count() + r.node_count(),
            HTerm::Cvt(_, operand) => operand.node_count(),
            HTerm::WideRel(_, a, b) => a.node_count() + b.node_count(),
        }
    }
}

/// An assertion, mirroring the `hassert` inductive plus its three transparent
/// sugars `Himpl`/`Hor`/`Hall` (`Assertions.v`).
///
/// The heap fragment (`HA_emp`/`HA_star`/`HA_iter`/`HA_pto`/`HA_size`) and the
/// general `HA_pred` are omitted: memory constructs are never produced, and
/// [`Self::TermEq`] is the only predicate form (the `pred_eq`/2 discipline).
///
/// **Declaration order is the wire format.** `codec.rs` assigns each variant a
/// tag by its position here, and those tags are part of the `inference.hspecs`
/// format — so a new variant is *appended*, never inserted beside a relative it
/// reads like ([`Self::All`] belongs next to [`Self::Ex`] by meaning and last
/// by contract).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum HAssert {
    /// `HA_true` — ⊤.
    True,
    /// `HA_false` — ⊥.
    False,
    /// `HA_not` — ¬H.
    Not(Box<HAssert>),
    /// `HA_and` — H ∧ H'.
    And(Box<HAssert>, Box<HAssert>),
    /// `Himpl p q` — p → q, the transparent De Morgan sugar
    /// `HA_not (HA_and p (HA_not q))`. Kept explicit so the printer renders
    /// `Himpl` without matching an encoding.
    Imp(Box<HAssert>, Box<HAssert>),
    /// `Hor p q` — p ∨ q, the transparent sugar
    /// `HA_not (HA_and (HA_not p) (HA_not q))`. Kept explicit like [`Self::Imp`].
    Or(Box<HAssert>, Box<HAssert>),
    /// `HA_ex` — ∃x. H, binding de Bruijn logical variable 0 in its body.
    Ex(Box<HAssert>),
    /// `term_eq a b` (= `HA_pred pred_eq [a; b]`) — the only predicate form.
    TermEq(HTerm, HTerm),
    /// `HA_has_type τ t` — τ denotes a value of numeric type `t`.
    HasType(HTerm, HNumType),
    /// `HA_defined τ` — τ denotes (is not `None`).
    Defined(HTerm),
    /// `HA_app_ok f τs` — the application `f(τs)` is realized, at any result
    /// arity (including a `void` result, where the scalar `T_app` is never
    /// defined).
    AppOk(HFnRef, Vec<HTerm>),
    /// `Hall` — ∀x. H, the transparent sugar `HA_not (HA_ex (HA_not H))`,
    /// binding de Bruijn logical variable 0 in its body exactly as
    /// [`Self::Ex`] does. Kept explicit like [`Self::Imp`]/[`Self::Or`] so the
    /// printer renders `Hall` without pattern-matching an encoding.
    ///
    /// Declared after [`Self::AppOk`] on purpose, against meaning: see the
    /// type's own note — the tag order is the declaration order and is part of
    /// the wire format.
    All(Box<HAssert>),
    /// `W_def op a b out` (see [`HWideDef`]).
    WideDef(Box<HWideDef>),
    /// A 128-bit division or remainder form: `W_div_u`, `W_rem_u`, `W_div_s`
    /// or `W_rem_s` (see [`HWideDiv`]).
    ///
    /// Both wide nodes are boxed: they carry two operands and one or two
    /// witness pairs, which inline would double the size of every assertion
    /// node and of every frame the codec recurses through.
    WideDiv(Box<HWideDiv>),
}

impl HAssert {
    /// Conjunction with ⊤ as the (absorbed) identity: `⊤ ∧ x = x`,
    /// `x ∧ ⊤ = x`. Right-folding a statement list through this constructor is
    /// what keeps a translated obligation free of trailing `∧ ⊤` noise.
    #[must_use = "builds an assertion"]
    pub fn and(a: HAssert, b: HAssert) -> HAssert {
        match (a, b) {
            (HAssert::True, b) => b,
            (a, HAssert::True) => a,
            (a, b) => HAssert::And(Box::new(a), Box::new(b)),
        }
    }

    /// Implication with ⊤ simplified away: `⊤ → q = q`, `p → ⊤ = ⊤`.
    #[must_use = "builds an assertion"]
    pub fn imp(p: HAssert, q: HAssert) -> HAssert {
        match (p, q) {
            (_, HAssert::True) => HAssert::True,
            (HAssert::True, q) => q,
            (p, q) => HAssert::Imp(Box::new(p), Box::new(q)),
        }
    }

    /// Disjunction with ⊤ as the absorbing element (the dual of ⊤ being the
    /// identity for [`Self::and`]): `⊤ ∨ x = ⊤`, `x ∨ ⊤ = ⊤`.
    #[must_use = "builds an assertion"]
    pub fn or(a: HAssert, b: HAssert) -> HAssert {
        match (a, b) {
            (HAssert::True, _) | (_, HAssert::True) => HAssert::True,
            (a, b) => HAssert::Or(Box::new(a), Box::new(b)),
        }
    }

    /// Existential quantification, simplifying `∃x. ⊤ = ⊤`. The body binds de
    /// Bruijn logical variable 0.
    #[must_use = "builds an assertion"]
    pub fn ex(body: HAssert) -> HAssert {
        match body {
            HAssert::True => HAssert::True,
            body => HAssert::Ex(Box::new(body)),
        }
    }

    /// Universal quantification, simplifying `∀x. ⊤ = ⊤` — the dual of
    /// [`Self::ex`], and sound for the same reason: the assertion language's
    /// domain is never empty, so a body that claims nothing claims nothing
    /// under either quantifier. The body binds de Bruijn logical variable 0.
    #[must_use = "builds an assertion"]
    pub fn all(body: HAssert) -> HAssert {
        match body {
            HAssert::True => HAssert::True,
            body => HAssert::All(Box::new(body)),
        }
    }

    /// "τ is non-zero": `¬(τ = 0)`, mirroring the canonical `nz` helper. The
    /// zero constant is always i32 — every truthiness position (a relop
    /// result, a bool, a `&&`/`||` result, a bool-returning call) is i32 in
    /// WASM.
    #[must_use = "builds an assertion"]
    pub fn nz(t: HTerm) -> HAssert {
        HAssert::Not(Box::new(HAssert::TermEq(t, HTerm::Const(HConst::I32(0)))))
    }

    /// "τ is zero": `τ = 0` (strict term equality), the positive dual of
    /// [`Self::nz`].
    #[must_use = "builds an assertion"]
    pub fn eqz(t: HTerm) -> HAssert {
        HAssert::TermEq(t, HTerm::Const(HConst::I32(0)))
    }

    /// "the 128-bit comparison `a op b` holds": [`Self::nz`] of
    /// [`HTerm::WideRel`], printed `W_true (W_rel op a b)`.
    ///
    /// A wide comparison is an `i32` truth term like any other, and the
    /// assertion that it holds is the same [`Self::nz`] a narrow comparison
    /// gets, so a producer's condition handling needs no wide case. The
    /// verifier's `W_true t` is by definition `HA_not (term_eq t i32z)`, which
    /// is exactly this node, so the printer spells the shape by that name
    /// whenever the term is a [`HTerm::WideRel`] — deterministically, and with
    /// no change in meaning. The name matters because the verifier's
    /// `hdenote_wide` tactic matches obligations syntactically on
    /// `W_true (W_rel …)`; a dedicated assertion node would have said the same
    /// thing twice, with two producers to keep agreeing.
    #[must_use = "builds an assertion"]
    pub fn wide_holds(op: HWideRel, a: HWideOperand, b: HWideOperand) -> HAssert {
        HAssert::nz(HTerm::wide_rel(op, a, b))
    }

    /// "the 128-bit comparison `a op b` does not hold": [`Self::eqz`] of
    /// [`HTerm::WideRel`], printed `W_false (W_rel op a b)` — the verifier's
    /// `W_false t` is by definition `term_eq t i32z`. The dual of
    /// [`Self::wide_holds`].
    #[must_use = "builds an assertion"]
    pub fn wide_fails(op: HWideRel, a: HWideOperand, b: HWideOperand) -> HAssert {
        HAssert::eqz(HTerm::wide_rel(op, a, b))
    }

    /// `W_def op a b out`: the witness pair `out` is `a op b`.
    #[must_use = "builds an assertion"]
    pub fn wide_def(op: HWideOp, a: HWideOperand, b: HWideOperand, out: HWidePair) -> HAssert {
        HAssert::WideDef(Box::new(HWideDef { op, a, b, out }))
    }

    /// A division or remainder form.
    #[must_use = "builds an assertion"]
    pub fn wide_div(form: HWideDiv) -> HAssert {
        HAssert::WideDiv(Box::new(form))
    }

    /// The number of nodes in the assertion: one for each [`HAssert`]
    /// constructor, plus [`HTerm::node_count`] of every term in it. A 128-bit
    /// definition counts its operands and its result by the terms they hold.
    #[must_use = "returns the count"]
    pub fn node_count(&self) -> usize {
        1 + match self {
            HAssert::True | HAssert::False => 0,
            HAssert::Not(inner) | HAssert::Ex(inner) | HAssert::All(inner) => inner.node_count(),
            HAssert::And(l, r) | HAssert::Imp(l, r) | HAssert::Or(l, r) => {
                l.node_count() + r.node_count()
            }
            HAssert::TermEq(a, b) => a.node_count() + b.node_count(),
            HAssert::HasType(t, _) | HAssert::Defined(t) => t.node_count(),
            HAssert::AppOk(_, args) => args.iter().map(HTerm::node_count).sum(),
            HAssert::WideDef(def) => def.terms().map(HTerm::node_count).sum(),
            HAssert::WideDiv(form) => form.terms().map(HTerm::node_count).sum(),
        }
    }
}

/// Frame metadata of a reachability obligation — an `exists`- or
/// `unique`-quantified specification function whose body is retained in the
/// emitted module and reduced under vanilla semantics.
///
/// Mirrors the non-payload fields of wasm-verifier's `reachability_spec`
/// record (its `theories/Exists.v`): `reach_entry_arity` and
/// `reach_visible_locs`. The function reference itself stays symbolic (the
/// enclosing [`HSpecEntry::fn_symbol`]); `wasm-to-v` resolves it to the
/// record's `reach_func` index.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ReachMeta {
    /// Number of source-declared parameters, before the hidden trailing
    /// choice parameters codegen appends for each scalar `@`. Carried on the
    /// wire rather than re-derived from the function type, so producer drift
    /// surfaces as a loud consistency error downstream instead of an
    /// unprovable theorem.
    pub entry_arity: u32,
    /// The producer-declared source-visible frame slots, strictly ascending.
    /// `unique` compares exit states projected through this list; hidden
    /// choice parameters and compiler temporaries are deliberately excluded.
    pub visible_locs: Vec<u32>,
}

/// The quantifier kind of one obligation: which downstream judgment consumes
/// the entry's assertion.
///
/// A `Forall` payload is a free logical formula discharged denotationally
/// (`ValidSpec`, over unconstrained valuations); an `Exists`/`Unique` payload
/// is evaluated against the frame an actual execution reaches
/// (`ValidExistsSpec`/`ValidUniqueSpec`), so those kinds carry the
/// [`ReachMeta`] that judgment needs — and only those kinds can: a universal
/// entry with stray reachability metadata is unrepresentable.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SpecKind {
    /// A universally quantified obligation (`ValidSpec`).
    Forall,
    /// An at-least-one-path reachability obligation (`ValidExistsSpec`).
    Exists(ReachMeta),
    /// An exactly-one-observation reachability obligation
    /// (`ValidUniqueSpec`).
    Unique(ReachMeta),
}

/// One specification function's translated obligation: the function's own
/// symbol paired with its assertion and its quantifier kind.
///
/// The symbol lets `wasm-to-v` align an obligation with its emitted function
/// without depending on position — a spec block may also contain methods, so
/// entries are *not* index-aligned with the `inference.spec_funcs` list.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct HSpecEntry {
    /// The obligation's own function symbol.
    pub fn_symbol: HFnRef,
    /// The translated assertion.
    pub hassert: HAssert,
    /// The quantifier kind selecting the downstream judgment, with the
    /// reachability metadata for the non-universal kinds.
    pub kind: SpecKind,
}

impl HSpecEntry {
    #[must_use = "constructs an entry"]
    pub fn new(fn_symbol: HFnRef, hassert: HAssert, kind: SpecKind) -> Self {
        Self {
            fn_symbol,
            hassert,
            kind,
        }
    }
}

/// A whole program's obligations, keyed by folded specification name
/// (`fold_spec_name`), each mapping to its entries in source order.
pub type HSpecMap = FxHashMap<String, Vec<HSpecEntry>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn and_absorbs_true_on_either_side() {
        let p = HAssert::Defined(HTerm::Local(0));
        assert_eq!(HAssert::and(HAssert::True, p.clone()), p);
        assert_eq!(HAssert::and(p.clone(), HAssert::True), p);
        assert_eq!(
            HAssert::and(p.clone(), p.clone()),
            HAssert::And(Box::new(p.clone()), Box::new(p))
        );
    }

    #[test]
    fn imp_simplifies_true_antecedent_and_consequent() {
        let q = HAssert::Defined(HTerm::Local(0));
        // ⊤ → q = q
        assert_eq!(HAssert::imp(HAssert::True, q.clone()), q);
        // p → ⊤ = ⊤, even when p is non-trivial
        assert_eq!(HAssert::imp(q.clone(), HAssert::True), HAssert::True);
        // ⊤ → ⊤ = ⊤
        assert_eq!(HAssert::imp(HAssert::True, HAssert::True), HAssert::True);
        // otherwise an explicit Imp node
        assert_eq!(
            HAssert::imp(q.clone(), q.clone()),
            HAssert::Imp(Box::new(q.clone()), Box::new(q))
        );
    }

    #[test]
    fn or_absorbs_true_and_is_otherwise_explicit() {
        let p = HAssert::Defined(HTerm::Local(0));
        assert_eq!(HAssert::or(HAssert::True, p.clone()), HAssert::True);
        assert_eq!(HAssert::or(p.clone(), HAssert::True), HAssert::True);
        assert_eq!(
            HAssert::or(p.clone(), p.clone()),
            HAssert::Or(Box::new(p.clone()), Box::new(p))
        );
    }

    #[test]
    fn ex_simplifies_a_trivial_body() {
        assert_eq!(HAssert::ex(HAssert::True), HAssert::True);
        let body = HAssert::Defined(HTerm::LVar(0));
        assert_eq!(HAssert::ex(body.clone()), HAssert::Ex(Box::new(body)));
    }

    #[test]
    fn all_simplifies_a_trivial_body() {
        assert_eq!(HAssert::all(HAssert::True), HAssert::True);
        let body = HAssert::Defined(HTerm::LVar(0));
        assert_eq!(HAssert::all(body.clone()), HAssert::All(Box::new(body)));
    }

    /// Every constructor is one node over its children's, and a 128-bit operand
    /// is the terms it holds.
    #[test]
    fn node_count_counts_every_constructor_once() {
        let leaf = || HTerm::Local(0);
        let sum = || {
            HTerm::Binop(
                HNumType::I64,
                HBinop::Add,
                Box::new(leaf()),
                Box::new(HTerm::Const(HConst::I64(1))),
            )
        };
        assert_eq!(leaf().node_count(), 1);
        assert_eq!(HTerm::LVar(3).node_count(), 1);
        assert_eq!(sum().node_count(), 3);
        assert_eq!(HTerm::Cvt(HCvt::WrapI64, Box::new(sum())).node_count(), 4);
        assert_eq!(
            HTerm::Relop(HNumType::I64, HRelop::Eq, Box::new(sum()), Box::new(sum())).node_count(),
            7
        );
        let name = || HFnRef("f".to_string());
        assert_eq!(HTerm::App(name(), vec![]).node_count(), 1);
        assert_eq!(HTerm::App(name(), vec![sum(), leaf()]).node_count(), 5);

        assert_eq!(HWideOperand::constant(7).node_count(), 0);
        assert_eq!(HWideOperand::pair(leaf(), sum()).node_count(), 4);
        assert_eq!(HWideOperand::ext(true, sum()).node_count(), 3);
        assert_eq!(HWideOperand::ext32(false, leaf()).node_count(), 1);
        let pair = || (HTerm::LVar(0), HTerm::LVar(1));
        assert_eq!(
            HTerm::wide_rel(
                HWideRel::Eq,
                HWideOperand::ext(true, sum()),
                HWideOperand::constant(0)
            )
            .node_count(),
            4
        );

        assert_eq!(HAssert::True.node_count(), 1);
        assert_eq!(HAssert::False.node_count(), 1);
        // The negation, the equation, the zero it compares with, and the term.
        assert_eq!(HAssert::nz(sum()).node_count(), 6);
        assert_eq!(HAssert::HasType(leaf(), HNumType::I64).node_count(), 2);
        assert_eq!(HAssert::Defined(sum()).node_count(), 4);
        assert_eq!(HAssert::AppOk(name(), vec![sum(), leaf()]).node_count(), 5);
        let p = || HAssert::Defined(leaf());
        assert_eq!(HAssert::and(p(), p()).node_count(), 5);
        assert_eq!(HAssert::imp(p(), p()).node_count(), 5);
        assert_eq!(HAssert::or(p(), p()).node_count(), 5);
        assert_eq!(HAssert::ex(p()).node_count(), 3);
        assert_eq!(HAssert::all(p()).node_count(), 3);
        let operand = || HWideOperand::pair(leaf(), leaf());
        assert_eq!(
            HAssert::wide_def(HWideOp::Add, operand(), HWideOperand::constant(1), pair())
                .node_count(),
            1 + 2 + 2
        );
        let (n, d) = (operand(), operand());
        let remainder = HWideDiv::RemU {
            n,
            d,
            q: pair(),
            r: pair(),
        };
        assert_eq!(HAssert::wide_div(remainder).node_count(), 1 + 2 + 2 + 2 + 2);
    }

    /// The two binders are distinct nodes over the same body: nothing in the
    /// IR lets an `Ex` stand in for an `All`, which is the whole reason the
    /// universal binder is explicit rather than the `¬∃¬` encoding.
    #[test]
    fn all_is_not_ex_over_the_same_body() {
        let body = HAssert::Defined(HTerm::LVar(0));
        assert_ne!(HAssert::all(body.clone()), HAssert::ex(body));
    }

    #[test]
    fn nz_and_eqz_compare_against_the_i32_zero() {
        let t = HTerm::Local(3);
        assert_eq!(
            HAssert::nz(t.clone()),
            HAssert::Not(Box::new(HAssert::TermEq(
                t.clone(),
                HTerm::Const(HConst::I32(0))
            )))
        );
        assert_eq!(
            HAssert::eqz(t.clone()),
            HAssert::TermEq(t, HTerm::Const(HConst::I32(0)))
        );
    }

    /// Transcription of wasm-verifier's `prime_hspec1`
    /// (its `theories/examples/PrimeExample.v`): the single most important
    /// expressiveness anchor. Building it through the smart constructors must
    /// reproduce the hand-spelled explicit tree node-for-node — pinning slot
    /// numbering, the `assume`→`Himpl` / exists-arm→`HA_and` polarity split,
    /// the `&&` split into two `nz`, the `nz`/`term_eq` guard pair, the `HA_ex`
    /// placement, the `T_lvar 0` / `SX_S` choices, and the `HA_has_type`
    /// argument-typing guard each universal slot leads its antecedent with (the
    /// exists arm's witness needs none).
    #[test]
    fn canonical_prime_hspec1_structure() {
        // Shared sub-terms (PrimeExample.v).
        let n = || HTerm::Local(0); // n_term = T_local 0
        let m_then = || HTerm::Local(1); // m_then = T_local 1
        let m_ex = || HTerm::LVar(0); // exists-arm m = T_lvar 0
        let one = || HTerm::Const(HConst::I32(1));
        let gt =
            |l: HTerm, r: HTerm| HTerm::Relop(HNumType::I32, HRelop::GtS, Box::new(l), Box::new(r));
        let lt =
            |l: HTerm, r: HTerm| HTerm::Relop(HNumType::I32, HRelop::LtS, Box::new(l), Box::new(r));
        let rem = |l: HTerm, r: HTerm| {
            HTerm::Binop(HNumType::I32, HBinop::RemS, Box::new(l), Box::new(r))
        };
        let is_prime_call = || HTerm::App(HFnRef("is_prime".to_string()), vec![n()]);

        let built = HAssert::imp(
            HAssert::and(
                HAssert::HasType(n(), HNumType::I32),
                HAssert::nz(gt(n(), one())),
            ),
            HAssert::and(
                HAssert::imp(
                    HAssert::nz(is_prime_call()),
                    HAssert::imp(
                        HAssert::and(
                            HAssert::HasType(m_then(), HNumType::I32),
                            HAssert::and(
                                HAssert::nz(gt(m_then(), one())),
                                HAssert::nz(lt(m_then(), n())),
                            ),
                        ),
                        HAssert::nz(gt(rem(n(), m_then()), HTerm::Const(HConst::I32(0)))),
                    ),
                ),
                HAssert::imp(
                    HAssert::TermEq(is_prime_call(), HTerm::Const(HConst::I32(0))),
                    HAssert::ex(HAssert::and(
                        HAssert::and(HAssert::nz(gt(m_ex(), one())), HAssert::nz(lt(m_ex(), n()))),
                        HAssert::TermEq(rem(n(), m_ex()), HTerm::Const(HConst::I32(0))),
                    )),
                ),
            ),
        );

        // The same tree spelled with primitive constructors, mirroring the Coq
        // source line-for-line.
        let nz =
            |t: HTerm| HAssert::Not(Box::new(HAssert::TermEq(t, HTerm::Const(HConst::I32(0)))));
        let expected = HAssert::Imp(
            Box::new(HAssert::And(
                Box::new(HAssert::HasType(n(), HNumType::I32)),
                Box::new(nz(gt(n(), one()))),
            )),
            Box::new(HAssert::And(
                Box::new(HAssert::Imp(
                    Box::new(nz(is_prime_call())),
                    Box::new(HAssert::Imp(
                        Box::new(HAssert::And(
                            Box::new(HAssert::HasType(m_then(), HNumType::I32)),
                            Box::new(HAssert::And(
                                Box::new(nz(gt(m_then(), one()))),
                                Box::new(nz(lt(m_then(), n()))),
                            )),
                        )),
                        Box::new(nz(gt(rem(n(), m_then()), HTerm::Const(HConst::I32(0))))),
                    )),
                )),
                Box::new(HAssert::Imp(
                    Box::new(HAssert::TermEq(
                        is_prime_call(),
                        HTerm::Const(HConst::I32(0)),
                    )),
                    Box::new(HAssert::Ex(Box::new(HAssert::And(
                        Box::new(HAssert::And(
                            Box::new(nz(gt(m_ex(), one()))),
                            Box::new(nz(lt(m_ex(), n()))),
                        )),
                        Box::new(HAssert::TermEq(
                            rem(n(), m_ex()),
                            HTerm::Const(HConst::I32(0)),
                        )),
                    )))),
                )),
            )),
        );

        assert_eq!(built, expected);
    }

    #[test]
    fn bare_in_spec_strips_the_specification_s_own_prefix() {
        let sym = HFnRef("Bounded.witness".to_string());
        assert_eq!(sym.bare_in_spec("Bounded"), "witness");
    }

    #[test]
    fn bare_in_spec_returns_an_unprefixed_symbol_unchanged() {
        // The fallback half of the rule. A producer that folded no prefix in
        // already spelled the name the `name` section carries, so a resolver
        // must look that string up rather than fail.
        let sym = HFnRef("witness".to_string());
        assert_eq!(sym.bare_in_spec("Bounded"), "witness");
    }

    #[test]
    fn bare_in_spec_strips_only_the_named_specification_s_prefix() {
        // A symbol folded under one specification is not un-folded by another:
        // the prefix is the spec's own name plus a dot, not any dotted head.
        let sym = HFnRef("Bounded.witness".to_string());
        assert_eq!(sym.bare_in_spec("Other"), "Bounded.witness");
    }

    #[test]
    fn bare_in_spec_requires_the_dot() {
        // `BoundedWitness` starts with `Bounded` but is one identifier, so the
        // separator has to be part of what is matched.
        let sym = HFnRef("BoundedWitness".to_string());
        assert_eq!(sym.bare_in_spec("Bounded"), "BoundedWitness");
    }

    #[test]
    fn bare_in_spec_strips_the_first_prefix_only() {
        // A function whose own name repeats the specification's keeps the
        // repetition: only the fold this specification applied comes off.
        let sym = HFnRef("S.S.f".to_string());
        assert_eq!(sym.bare_in_spec("S"), "S.f");
    }
}
