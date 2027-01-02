# Specification Obligations

This document describes what a `spec` function becomes in proof mode: how aggregate values,
element access and quantifier nesting are encoded as a `hassert` proof obligation, which
slot each value gets, and which properties are provable as a result. It is written for
someone reading an emitted `.v` file — usually because a proof did not close.

## Prerequisites

Readers should be familiar with:

- Inference `spec` blocks and the non-deterministic constructs `forall`, `exists`,
  `assume`, `unique` and uzumaki (`@`) — see
  [Inference Language Specification](https://github.com/Inferara/inference-language-spec)
- The proof-mode pipeline and the shape of an emitted `.v` file, described in
  [`core/wasm-to-v/ROCQ_CONTRACT.md`](../../wasm-to-v/ROCQ_CONTRACT.md)
- The overall compilation pipeline described in `core/wasm-codegen/README.md`

## The Two Kinds of Obligation

A `forall`-quantified (or plain) spec function states a property of *values*, and becomes a
`ValidSpec` payload: the downstream judgment quantifies every slot the payload reads, over
valuations it constrains in no way.

An `exists`- or `unique`-quantified spec function states that some run of *its own compiled
body* exists (or is unique), and becomes a reachability payload: the body is compiled to
real WebAssembly with one hidden trailing choice parameter per scalar `@`, and the judgment
runs it.

That difference decides almost everything below, and one sentence carries it:

> A `forall` specification is a claim about values, so an aggregate can become as many
> logical variables as it has scalar leaves; an `exists`/`unique` specification is a claim
> about one actual run of its own compiled body, where an aggregate is a single pointer into
> memory and each choice arrives as one scalar parameter — so there, aggregates must still
> be taken apart by hand.

## What a Quantified Variable States

A `ValidSpec` payload is evaluated over valuations the judgment constrains in no way, so
every universally quantified variable states its own hypothesis and the claim sits under it
as an antecedent. That hypothesis has two halves.

The **class** the readouts ride in — `HA_has_type (T_local i) T_i32` or `T_i64`. `i64` and
`u64` ride one 64-bit word; `u128` and `i128` ride two, the low half first, each typed
`T_i64`; `bool`, every enum, and every sub-word integer ride `i32`.

The **value domain** the declaration admits, where that says more than the class does. A
declared `u8` is not every `i32`: it is `0..255`, and left unsaid, a property true of every
`u8` is unprovable at `256`, while its existential mirror — a witness the program can never
draw — discharges while saying nothing about the program. The domain is exactly the set code
generation's normalization of a draw produces, so the obligation and the compiled body range
over the same values.

| declared type | normalization in compiled code | value set | bound emitted over `x` |
| --- | --- | --- | --- |
| `u8` | `and 0xFF` | `0..255` | `x <u 256` |
| `u16` | `and 0xFFFF` | `0..65535` | `x <u 65536` |
| `i8` | `shl 24; shr_s 24` | `-128..127` | `-128 <=s x` **and** `x <s 128` |
| `i16` | `shl 16; shr_s 16` | `-32768..32767` | `-32768 <=s x` **and** `x <s 32768` |
| `bool` | `and 1` (a draw), `!= 0` (an entry parameter) | `{0, 1}` | `x <u 2` |
| `enum` with N ≥ 1 variants | `rem_u N` | `0..N-1` | `x <u N` |
| `enum` with no variants | — | ∅ | **P015** |
| `i32`, `u32`, `i64`, `u64` | none | the whole class | *none* |
| `u128`, `i128` | none — two `i64` words, low half first | every pair of `i64` words | *none*: both halves are typed `T_i64`, nothing more |

Three properties of that table are load-bearing rather than cosmetic, and each is dictated by
what the downstream narrow-idiom lemmas take as their hypothesis:

- **Signedness follows the normalization, not the source spelling.** The widths whose
  normalization zero-extends — `u8`, `u16`, `bool`, an enum tag — are bounded *unsigned*; the
  widths whose normalization sign-extends, `i8` and `i16`, take a *signed* pair. A signed
  guard against an unsigned bound, or the reverse, is an obligation no lemma consumes.
- **The upper bound is strict, at the domain's exclusive top** — `<u 256`, `<s 128` — which
  is also the existing convention for a symbolic index's `i <u N`.
- **A signed width states both bounds.** There is no range predicate in the assertion
  language, so a one-sided signed bound characterizes nothing: every value below the lower
  end would still satisfy it.

The two halves ride as **one** hypothesis per introduction — `HA_and (HA_has_type x T_i32)
<bound>` — rather than as two adjacent conjuncts. That keeps an introduction's cost at one
level of the antecedent's conjunction spine whatever its declared type, and it is the shape
the hand-written downstream examples are written against.

Polarity belongs to the quantifier, not to the bound:

- **universally**, the hypothesis is an `Himpl` antecedent — it narrows what the claim has to
  cover;
- **existentially**, the bound is an `HA_and` conjunct *inside* the binder — it constrains the
  witness. An `Himpl` under an `HA_ex` would let a proof pick an out-of-domain witness, refute
  the antecedent, and discharge the obligation without ever meeting the payload.

A bound over a variable the claim never reads is **dropped**, like every other binder
definition nothing reads. A `let a: u8 = @;` inside an `exists` with nothing asserting
anything about `a` must stay the vacuous `HA_true` that **P010** refuses; conjoining a range
unconditionally would turn it into a trivially true claim that no longer looks vacuous.

A specification function is compiled in proof mode but never exported, so its narrow
parameters receive neither ABI normalization nor an entry tag guard. Their hypothesis is the
only place the declaration's meaning is written down, and it states the same set.

## Aggregates Are Their Scalar Leaves

There is no aggregate *term*. An aggregate — a compound `@`, a compound parameter, an array
or struct literal, the result of a call, or a copy of one — is translated to a
shape-preserving tree whose leaves are ordinary scalar terms. A field access or a constant
index selects a child of that tree at translation time and never appears in the obligation;
only the leaves do.

### The Supported Shapes

| Shape | Supported |
| --- | --- |
| `[i32; 3]`, `[[i32; 2]; 2]`, arrays of scalars at any rank | yes |
| a struct whose fields are scalars, or *one-dimensional* scalar arrays | yes |
| `[Point; 2]` — an array of structs | no |
| a struct with a struct field, or a multidimensional array field | no |
| a field-less struct, or a zero-length array | no — and unreachable: **A045** rejects the first as a value type and the type checker rejects the second |

Note the rank asymmetry: an array of scalars nests to any depth, while a struct field may be
a scalar or a one-dimensional array of scalars and no deeper.

The rule behind the table: *a specification's aggregate support cannot exceed the executable
language's aggregate `@` support*, because proof mode lowers spec bodies through the same
unrolling. Analysis rules **A027** (struct with compound fields) and **A028** (array of
structs) draw that boundary, and they are mode-blind — they fire inside a spec body exactly
as they fire in executable code, so in a normal `infc` build an out-of-surface `@` is
reported by analysis first.

The translator keeps its own rejection for the same shape all the same, and that rejection is
not dead: the corpus gate and the unit-test pipelines run parse → type-check → codegen with
no analysis pass at all, so there it is the only guard. (This is the same reason **P014**
exists beside **A037**.) Out-of-surface *parameters* and *literals* have no analysis rule at
any time and are rejected by the translator alone, as **P004** and **P002** — so the two
surfaces stay the same width whichever position the aggregate appears in.

### Slot Allocation

Two rules fix every `T_local` index in an emitted payload:

- **Enumeration order** within one aggregate: arrays row-major, struct fields in layout
  order, recursing. Over the shapes both sides support — which, by the table above, is every
  shape that gets this far — it is the same order the runtime unrolling of a compound `@`
  uses.
- **Allocation order** within one spec function: parameters first, in declaration order,
  then each `@` in binding order — one slot per scalar leaf.

Leaf order stops being an implementation detail the moment a proof fails and you read
`T_local 2` in a goal, so these are part of the contract.

A *rejected* declaration still costs slots, which matters when you are counting your way back
from a goal to the source. A refused non-scalar parameter and a refused out-of-surface
compound `@` each consume exactly one slot, and an aggregate refused for overrunning the leaf
budget consumes its whole leaf count — in every case the counter advances without anything
being emitted, so every later slot number keeps the position the source gives it.

In a universal payload a hypothesis is emitted for **every** leaf, including leaves the
claim never reads. They are antecedents, so the extra ones only weaken the obligation;
uniformity is preferred to a use analysis that would make slot numbering depend on what the
body happens to mention. The cost is worth knowing: an N-leaf aggregate puts N hypotheses in
front of every obligation of its function. A literal's leaves are constants that neither bind
a variable nor guard one.

A leaf states what its own declared *element* or *field* type says, by the table above — so a
`[u8; 2]` bounds both of its leaves at `0..255`, a struct bounds each field at its own type,
and a leaf of an uninhabited enum is **P015**. An *existential* leaf states the same class and
bound as conjuncts inside its own binder, wherever the claim reads it: the prover chooses the
witness from every value there is, so its class is demanded of it rather than assumed.

### One Obligation, Fully Expanded

```inference
spec AggregateValues {
  fn leaf_bounds() forall {
    let a: [i32; 3] = @;
    assert(a[0] <= a[0]);
  }
}
```

emits (on one line — the layout below is this document's reflow, not the emitter's)

```coq
Definition spec_aggregate_values__AggregateValues_hspec1 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i32)
        (HA_and (HA_has_type (T_local 1%N) T_i32)
                (HA_has_type (T_local 2%N) T_i32)))
        (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S))
                                  (T_local 0%N) (T_local 0%N))
                         (T_const (Vi32 0)))).
```

Three leaves, three slots, three guards drained together at the first structural statement;
the claim reads slot 0 twice, and slots 1 and 2 are quantified but unread. `a[0] <= a[0]` is
a *relop* rather than a logical comparison because the obligation must speak the arithmetic
the compiled program executes, at that operator's own width and signedness.

### Aggregate Equality

`a == b` at aggregate type, in assertion position, is the conjunction of per-leaf equalities;
`a != b` is the dual disjunction. This is the intended language rule: `==` compares values,
and an aggregate's value is exactly its ordered scalar leaves. Aggregate comparison in
*term* position (inside arithmetic) is rejected — there is no aggregate term to compute with.

### Calls That Take or Return an Aggregate

A compiled function takes a struct or an array by address and stores one it returns, or a
128-bit integer, through an address its caller hands it, and an address is not something an
obligation can name. So an obligation does not apply such a function. It applies a *scalar
adapter* of it, a function the proof build appends to the module: it takes every leaf of
every argument as a parameter of its own, writes the structs and arrays into its frame,
calls the real function and returns one word. A result is then one application per leaf, and
two for a 128-bit integer (#560):

```inference
struct Head { whole: u64; rem: u32; }

fn advance(h: Head, x: u64) -> Head {
  let next: Head = Head { whole: wrapping(h.whole + x), rem: h.rem };
  return next;
}

spec Heads {
  fn two_advances_equal_one(h: Head, x: u64, y: u64) forall {
    let mid: Head = advance(h, x);
    let twice: Head = advance(mid, y);
    let once: Head = advance(h, x + y);
    assert(twice == once);
  }
}
```

| In the specification | In the obligation |
| --- | --- |
| `mid.whole` | `T_app "advance$result.whole" [h.whole; h.rem; x]` |
| `mid.rem` | `T_app "advance$result.rem" [h.whole; h.rem; x]` |
| `twice.rem` | `T_app "advance$result.rem" [mid.whole; mid.rem; y]`, with both applications above spelled out in it |
| `twice == once` | one equality per leaf |
| `older(mid, y)`, a function that returns a scalar | `T_app "older$result" [mid.whole; mid.rem; y]` |

A 128-bit result is the pair of its halves, the low one first, in every position a 128-bit
value can take, and so is a 128-bit leaf of a struct or an array a call returns:

```inference
spec Encoding {
  fn a_head_survives_its_encoding(h: Head) forall {
    let back: Head = encode(decode(h));   // decode(h: Head) -> u128, encode(n: u128) -> Head
    assert(back == h);
  }
}
```

| In the specification | In the obligation |
| --- | --- |
| `decode(h)` | `(T_app "decode$result.lo" [h.whole; h.rem], T_app "decode$result.hi" [h.whole; h.rem])` |
| `back.rem` | `T_app "encode$result.rem"` over those two terms |
| `decode(h) as u64` | the low half alone |
| `decode(h) + 1` | a pair of variables that `W_def WB_add` defines over the pair above and `1` |
| `r.amount`, a 128-bit field, after `let r: Entry = renumber(e, 7);` | the pair `renumber$result.amount.lo`, `renumber$result.amount.hi` |

Only the leaves an obligation reads have an adapter in the module. The adapters of one
function are the same instructions up to the last load, so they trap on the same arguments:
reading a result leaf by leaf neither loses nor invents a trap.

A function that takes and returns single scalars has no adapter. Its obligation applies it
directly, and a `u128` or `i128` parameter does not change that: it is two words in the
compiled signature too.

**What is claimed.** A theorem over `advance$result.rem` is about that generated function. It
stands in the same module as `advance` and is printed in the `.v` like any other function, as
`Definition advance_result_rem`, so what it does can be read there: it stores its parameters,
calls the compiled `advance`, the one the program itself calls, and loads one field. Proving
the claim takes the adapter through its frame and through that call.

**What a `let` means.** A `let` in a specification names a term. It runs nothing and stores
nothing, so `let mid: Head = advance(h, x);` states nothing by itself, not even that the call
finishes, and one whose name is never read leaves no trace in the obligation. Read twice, it
puts the application there twice; **P023** in [Caps](#caps) bounds what that can grow to.

**A call that can trap.** Where a function traps, no component of its result has a value. A
claim that reads one is false there, and an `assume` that reads one does *not* set the input
aside: the assumption is undefined there rather than false, so the claim after it still has to
hold. Had `advance` added without `wrapping`, `two_advances_equal_one` would first have to
bound its inputs in terms that cannot trap, such as
`assume { assert(h.whole < 1000 && x < 1000 && y < 1000); }`. The other way round, to claim
that a call finishes, read a component of its result: `assert(mid.rem == mid.rem);`. A
statement `log(h);` claims it for a function that returns nothing, and `decode(h);` for one
that returns a 128-bit integer, over the adapter of the low half.

**Narrow leaves.** The adapter stores a leaf at its declared width, as the program does, so for
a field `level: u8` the callee sees the low eight bits of the term that stands for it, and it
loads a leaf of the result with that leaf's width and signedness: an `i16` field of `-7` is the
`i32` value `-7`.

**Where such a call can stand.** Analysis rule **A016** lets a call that returns a struct or an
array stand only as the whole right-hand side of a `let` or `const` (or as a `return`
operand), in a specification as in executable code. A call that returns a 128-bit integer can
stand anywhere. A literal or an `@` of a struct or array type takes a name before it is passed
(A012, A039; A014 for an array `@`):

| Refused | Accepted |
| --- | --- |
| `let m: Head = advance(advance(h, x), y);` | `let m1: Head = advance(h, x); let m: Head = advance(m1, y);` |
| `assert(advance(h, x).rem == h.rem);` | `let m: Head = advance(h, x); assert(m.rem == h.rem);` |
| `assert(advance(h, x) == h);` | `let m: Head = advance(h, x); assert(m == h);` |
| `advance(h, x);` | `let m: Head = advance(h, x); assert(m.rem == m.rem);` |
| `log(Head { whole: 1, rem: 2 });` | `let h: Head = Head { whole: 1, rem: 2 }; log(h);` |
| `log(@);` | `let h: Head = @; log(h);` |
| | `let b: Head = encode(decode(h));` |
| | `assert(decode(h) + 1 > 0);` |

The rest follows the rules for any aggregate or any call: the shapes are the ones above
(**P004**), the callee is a function of this program and not an `external fn` (**P005**; a
function that forwards to the external one does), and the specification function is
`forall`-bodied or plain, though a call may stand in an `exists` block inside one. A call may
trap, so inside an `assume` its 128-bit result can be compared or converted but not computed
with (**P002**, #568): bind `decode(h) + 1` with a `let` outside the assumption. An element of
an array a call returns, whatever its width, is read there and in a `unique` block at a
constant index only, and no array is read in either at an index that comes from a call, for the
reason *In an `assume` or a `unique` Block, the Index and Every Element Must Have a
Value* gives below.

**`==` means more here than in the program.** `twice == once` in a specification compares every
leaf. The same `==` over two structs or two arrays in executable code compiles today to a
comparison of their two addresses (#384), so a proof of `twice == once` does not say that a
function computing `twice == once` returns `true`. Where the program itself has to compare two
aggregates, write a function that compares their fields.

**A specification can make the stack too small.** An adapter has a frame, and the claim over it
could not be proved if the frame did not fit. So analysis rule **A036** counts it at the start
of the chain through the callee, in every build, and can refuse a program because of a call
only a specification makes. The finding stands at the specification function and names the
frame `scalar adapter of <function> for <specification function>`. In practice this takes a
large array: the frame holds the result and every struct and array argument.

**In a linked build** the adapters are functions of the program like any other. A library's own
adapters stay behind, so `--adopt-external-specs` refuses a library whose obligations apply one
(see [the linker's README](../../wasm-linker/README.md#external-specification-adoption)).

## An Element at a Non-Constant Index

A constant index resolves at translation time. A non-constant one names an element the
translation cannot pick, so it binds a fresh logical variable `v` pinned by

```text
(i <u N) ∧ ⋀_{c<N} Himpl (i = c) (v = leaf c)
```

The range bound is the first conjunct, so a reader of a failing goal meets it before the case
split. A chain may carry **one** such index: constant steps descend eagerly, so `m[1][j]`
splits over the two elements of the already-selected row `[1]`, while `m[i][j]` is rejected —
the split would be the product of the two extents, and one obligation carries one case split
per chain.

### `a[i]` Means "The Element at `i`, Which Exists"

`a[i]` in a specification is not "whatever is stored at index `i`" — it is *the element at
index `i`, which exists*. The obligation defines that element only where `i` is in range, so
`assert(a[i] == a[i])` is not a tautology: it claims that `i` is a valid index and that the
element there equals itself. Constrain the index first, and the claim becomes provable:

```inference
forall {
  let a: [i32; 3] = @;
  let i: i32 = @;
  assume { assert(0 <= i && i < 3); }
  assert(a[i] == a[i]);
}
```

This is deliberate. The alternative — treating an out-of-range access as vacuously satisfied
— would hand you a proof that says nothing about most values of `i`, and Inference already
rejects an obligation that says nothing (**P010**).

This stays a definedness rule rather than a mirror of any runtime trap — but not because
proof mode is unguarded. Proof mode *does* emit the runtime guard now (#214), on the same
terms Compile mode does, so an executable function's dynamic `arr[i]` carries a trap in
the emitted `.v`. The reason is that the bodies this bound is emitted for are not compiled
ones. A `forall`/plain spec function is left out of `mod_funcs` entirely, and the one kind
of body that *is* compiled — a retained `exists`/`unique` body — refuses the non-constant
index that would produce the bound (**P016**). So the bound is a claim about a term this
translation constructs, reached by a different pass, and it would be emitted identically
if the guard did not exist.

### In an `assume` or a `unique` Block, the Index and Every Element Must Have a Value

The definition above names the index and every element it could select. Inside a `forall`
body's `assume` it stands in an antecedent, a negative position, and there it is only sound
when each of those has a value on every input. A drawn index and the elements of a drawn array
always have one. A call's result does not where the call traps, and a division does not where
its divisor is zero. At such an input the definition fails, so the assumption would rule the
input out and the claim would hold there instead of being undefined. That read is refused
(**P002**). Here `pair` is a function that returns `[i32; 2]`:

```inference
forall {
  let n: i32 = @; let m: i32 = @; let i: u32 = @;
  let p: [i32; 2] = pair(n);
  assume { assert(p[i] > m); }      // P002: `pair(n)` may trap
  assert(n > m);
}
```

`a[p[0]]` and `a[n / d]` are refused there as well, whatever `a` holds, because the index may
have no value. `a[i % 2]` is accepted: a division by a constant other than `0` and `-1` never
traps.

Read the element before the assumption and assume over the name. The definition then stands
outside the antecedent, and an input on which the call traps leaves the claim undefined:

```inference
  let v: i32 = p[i];
  assume { assert(v > m); }
```

A constant index, `p[0]`, is accepted in an `assume`: it names nothing, and the one element it
reads stays inside the comparison that reads it.

The width of the element does not matter. A `u128` or `i128` element is named by two variables
under the same definition, and the same read of it is refused.

A `unique` block of a `forall` body is read a second time, as the premise every other value has
to satisfy, and that is a negative position too: a value on which an element or the index traps
would be ruled out as a rival. The same reads are refused there. An element that nothing in the
block decides can be read before it. Otherwise branch on the index, so that each read has a
constant one:

```inference
unique {
  let n: i32 = @;
  let p: [i32; 2] = pair(n);
  if i == 0 { assert(p[0] == 3); } else { assert(p[1] == 3); }
}
```

Where the index itself is the value the block draws, name the result by a drawn array first.
Every element of `a` has a value, so `a[j]` is accepted:

```inference
  let p: [i32; 2] = pair(n);
  let a: [i32; 2] = @;
  assume { assert(a == p); }
  unique { let j: u32 = @; assert(a[j] == 3); }
```

### A Signed Index Needs Both Bounds

The emitted range bound is a single **unsigned** comparison, `i <u N`, and no lower bound is
missing: a negative index arrives as a huge unsigned value and fails `<u N` on its own.

The consequence is a trap worth stating plainly. When the index is *signed*, an `assume` that
supplies only the upper bound compiles clean and produces an obligation that is **false**.
Nothing diagnoses it; it surfaces later as a Rocq goal that will not close.

```inference
// WRONG — compiles, emits an obligation that cannot be proved.
// `i = -1` satisfies the signed `i < 3` and fails the element's unsigned range bound,
// so the element is undefined at an index the assume admits.
forall {
  let a: [i32; 3] = @;
  let i: i32 = @;
  assume { assert(i < 3); }
  assert(a[i] == a[i]);
}
```

```inference
// RIGHT — the signed lower bound is what bridges to the unsigned range bound.
forall {
  let a: [i32; 3] = @;
  let i: i32 = @;
  assume { assert(0 <= i && i < 3); }
  assert(a[i] == a[i]);
}
```

Both bounds are *necessary*, not sufficient: they make the element denote, and nothing more.
A claim about the element's value needs hypotheses about the element's value as well, because
a compound `@` states of each leaf only what that leaf's declared element type says — over
`[i32; 3]` that is the typing alone, and the leaf ranges over the whole class.
So `assert(a[i] >= 0)` does not follow from the bounds alone; it follows from the bounds *and*
an assumption covering every element, which is what the corpus fixture states:

```inference
// From tests/test_data/inf/spec_bounded_iteration.inf — every obligation in that file is
// discharged against wasm-verifier, so this shape is known to close.
forall {
  let a: [i32; 3] = @;
  let i: i32 = @;
  assume { assert(a[0] >= 0 && a[1] >= 0); }
  assume { assert(a[2] >= 0); }
  assume { assert(0 <= i && i < 3); }
  assert(a[i] >= 0);
}
```

An unsigned index needs no lower bound at all, because its source guard lowers to an unsigned
comparison that exactly complements the emitted range bound. The obligation is
correspondingly simpler — one comparison in the antecedent instead of two, and one fewer
nested implication when the lower bound would have been written as its own `assume` block:

```inference
// SIMPLEST — `i < 3` lowers unsigned at `u32`, complementing the range bound directly.
forall {
  let a: [i32; 3] = @;
  let i: u32 = @;
  assume { assert(i < 3); }
  assert(a[i] == a[i]);
}
```

Each operator follows its own operand's type rather than a per-function mode, so an unsigned
index may compare unsigned while a claim about `i32` elements stays signed. Note also that
`i32` and `u32` are indistinguishable in the hypothesis a slot carries: both admit every
value of their class, so over `[i32; 3]` the index takes slot 3 (slots 0-2 are the array's
leaves) and is guarded by exactly `HA_has_type (T_local 3%N) T_i32` either way. The index's
signedness is therefore carried entirely by the relop spellings, and no downstream proof can
catch a wrong operator choice for you. A *narrow* index would differ — it states the values
its declaration admits alongside the width — but a narrow index needs no source guard at all
where its whole domain is already in bounds.

## No-Overflow as a Realization Claim

Arithmetic overflow has no term in the assertion language and could not have one: every
term is machine-width, `HBinop` **is** the wrapping WASM operator, and a 128-bit value is
no escape — it is a pair of `i64` words whose operators (`W_def`) wrap at 128 bits exactly
as `HBinop` wraps at 64, so no width is left above the widest operation for a true result
to be compared at. What can be stated is that a call is
*realized* — and that is `HA_app_ok`, the same atom a bare call statement already emits.
So no-overflow reaches a proof the same way bounds do: the executable function gets a
trap, and the obligation says the trap is not taken on the arguments the specification
admits.

The guard is what puts the trap there. `+`, `-`, `*` and unary `-` carry one wherever
the source has not written `wrapping(...)` around them: it traps through `unreachable`
when the result leaves the operand type. So does an `as` conversion in an executable
body that can lose a value, trapping when the value does not fit its target. Inside a
`wrapping(...)` the operator is the bare machine instruction and there is no trap site at
all.

```inference
pub fn fixmul(a: i64, b: i64) -> i64 {
  const ONE: i64 = 1048576;
  return a * b / ONE;
}

spec OverflowRealization {
  fn fixmul_is_realized() forall {
    let a: i64 = @;
    let b: i64 = @;
    assume { assert(-3037000499 <= a && a <= 3037000499); }
    assume { assert(-3037000499 <= b && b <= 3037000499); }
    fixmul(a, b);
  }
}
```

The emitted obligation, from `tests/test_data/rocq/spec_overflow_realization.v` (line
breaks added, nothing else changed):

```coq
Himpl (HA_and (HA_has_type (T_local 0%N) T_i64)
      (HA_and (HA_has_type (T_local 1%N) T_i64)
      (HA_and (HA_not (term_eq (T_relop T_i64 (Relop_i (ROI_le SX_S))
                                 (T_const (Vi64 (-3037000499))) (T_local 0%N))
                               (T_const (Vi32 0))))
              (HA_not (term_eq (T_relop T_i64 (Relop_i (ROI_le SX_S))
                                 (T_local 0%N) (T_const (Vi64 3037000499)))
                               (T_const (Vi32 0)))))))
 (Himpl (HA_and (HA_not (term_eq (T_relop T_i64 (Relop_i (ROI_le SX_S))
                                   (T_const (Vi64 (-3037000499))) (T_local 1%N))
                                 (T_const (Vi32 0))))
                (HA_not (term_eq (T_relop T_i64 (Relop_i (ROI_le SX_S))
                                   (T_local 1%N) (T_const (Vi64 3037000499)))
                                 (T_const (Vi32 0)))))
        (HA_app_ok 0 ((T_local 0%N) :: (T_local 1%N) :: nil))).
```

Four structural facts a reader should take from it. Two `assume` blocks nest as two
`Himpl`s rather than joining into one antecedent. The `HA_has_type` slot guards fuse into
the **first** antecedent only, one per `@` binder in declaration order, so the second and
later antecedents are the bare conjunction. `&&` inside one `assert` is a plain `HA_and`.
And the relops are emitted at the operand width with their result compared against
`T_const (Vi32 0)`, which is what `HA_not (term_eq … (Vi32 0))` is doing: the comparison
did not yield false.

### The guard is what makes the claim informative

Compile the same specification against a `fixmul` whose multiply is written
`wrapping(a * b)` and the emitted payload is **byte-for-byte the text above** — and
unconditionally true. That body multiplies and then divides by `ONE`, which is neither
zero nor `-1`, so nothing in it can trap for any `(a, b)`, the application is realized
everywhere, and a proof may discharge the claim while ignoring every conjunct the author
wrote. **P010** does not catch this: it tests for the exactly vacuous `HA_true`, and this
obligation is not that.

So the reading to avoid is that an envelope plus a bare call proves no-overflow. It
proves no-overflow only where the callee has a trap for the envelope to rule out. An
`HA_app_ok` over wrapping arithmetic is a true statement that the call returns, and
nothing more.

### Both halves of both bounds are load-bearing

An `i64` declaration contributes only `HA_has_type … T_i64` — a width, never a range — so
the `assume` blocks are the sole source of a bound, and the bound is exact rather than
generous. 3037000499 is the largest N with N² inside `i64`.

Widening a *single* bound by one does not break it: 3037000500 × 3037000499 is
9223372033963249500, which still fits. What breaks it is widening both, or one of them by
two — either admits a pair whose product leaves the type, the guard traps, and the claim
that the application is realized becomes **false** rather than weaker. That asymmetry is
worth knowing before reading a failing goal: a proof that stops closing after a one-bound
edit failed for some other reason.

A narrow operand needs less. `bump(x: i8) -> i8 { return x + 1; }` under
`assume { assert(x < 127); }` closes with one bound, because a drawn `i8` slot carries its
declared value domain into the obligation already: the translator states `-128 <= x < 128`
from the declaration, so the only value the envelope has to exclude is the one whose
successor leaves the type.

### The relops carry the signedness; the guard does not read them

A full-width slot's `HA_has_type` records a width and no signedness, so the only tokens in
the whole obligation that fix signedness are the `SX_S` on the relops the author wrote.
The guard, meanwhile, picks its own shape from the operand's declared type — a signed
multiply and an unsigned one are different rows of the catalogue.

Those two are independent, and nothing downstream reconciles them. An envelope written
with signed comparisons over an unsigned operand describes a different set from the one
the guard tests, and the result is a goal that will not close rather than a diagnostic.
Write each bound in the operand's own signedness.

### Where arithmetic is refused outright

Two positions cannot carry this at all, and both are rejected rather than silently
reinterpreted.

**A body that becomes a term** — `forall`, plain, and a value-returning `fn` declared
inside a `spec` block, which is translated into an obligation of its own — may not carry
either annotation (**P017**, first wording). Its `+`, `-` and `*` are the modular machine
operators and no second operator exists downstream, so both spellings would translate
identically and whichever was written would vanish. State the range as an `assume` over
the operands and leave the guard in the executable function whose realization the
specification claims.

**An `exists`/`unique` body** is the opposite case. It is compiled, and the judgment
reduces it, so an operator whose effective mode traps puts a trap on the reduced path.
Because the judgment fixes an arbitrary typed entry vector before letting the choices
range, that trap makes the theorem false rather than narrowing it — and in a `unique` body
worse than false, since a trapping choice shrinks the successful set. Such an operator is
refused by P017's second wording, with `wrapping(...)` accepted throughout as the remedy,
and a body that *reaches* a guarded function through calls is refused by **P018**. A
checked `as` conversion that can lose a value is refused by P017 too, in words of its own
that name the two types, and with the same remedy: `wrapping(x as u8)` translates.

### Conversions

An `as` conversion translates in every specification body, and to one term: the
wrapping conversion, exactly what the compiled `wrapping(x as T)` computes. A value
rides canonical in its machine word — a 64-bit type in an `i64`, every other type in an
`i32` holding its mathematical value — so the term changes class where the instruction
does. An `i32`-class operand widened to `i64`/`u64` is `T_cvtop T_i64 CVO_extend T_i32`
with `Some SX_S` or `Some SX_U` by the operand's own signedness; an `i64`/`u64` operand
taken to a narrower type is `T_cvtop T_i32 CVO_wrap T_i64 None`; a conversion within one
class (`i32 as u32`, `i8 as u16`) is no conversion at all. A conversion that can lose a
value is then re-narrowed to a sub-word target with the mask or the `shl`/`shr_s` pair the
arithmetic operators use, so `x as u8` is `x & 255` at `i32`. The result has the target's
class, signedness and domain, so `(x as u32) > 0` compares unsigned.

No obligation says that the value fits, and no `HA_defined` conjunct is added:
`T_cvtop` is total on a typed operand. In a `forall` body that makes an unmarked `as` the
wrapping one whatever the default mode, and an annotation around a conversion is P017's
first wording, in a version that names the conversion and spells the fit to state instead
— `assume { assert(0 <= x && x <= 255); }` over an `i32` operand of `x as u8`. In an `exists`/`unique` body a
conversion that cannot lose a value needs no annotation, `wrapping(x as u8)` translates,
and an unmarked or `checked(...)` one that can lose a value is P017, because the compiled
body would trap on the values its target cannot hold.

### What the corpus gate can and cannot say

The `coqc` gate over `spec_overflow_realization` establishes that the emitted `.v`
elaborates. It cannot establish that either obligation is **true**: generated skeletons
end in `Admitted.`, so a false obligation compiles exactly as readily as a true one. Truth
is established downstream against the real library. The one shape the toolchain can
recognise on its own is the audit in `tests/src/rocq_corpus_invariants.rs`, which requires
a universal obligation applying a guarded callee to bound the variables it applies.

## Alternating Quantifiers

A `forall` block nested inside an `exists` or `assume` block of a universal spec function
binds a real universal variable and emits `Hall`, so `∃k. ∀x. P` stays in that order. Giving
the inner `@` a free slot instead would let the outer judgment quantify it, silently turning
the claim into `∀x. ∃k. P` — a different and weaker property.

The same nesting inside an `exists`/`unique`-quantified function is **P007**. There every `@`
is a hidden choice parameter the judgment quantifies operationally, so a universal binder
over one has no representation; move the universal claim into its own `forall`-bodied spec
function.

## Caps

- **64 scalar leaves per spec function**, cumulative across every aggregate introduction
  (**P013**). The resource being protected is assertion-tree depth, and what a leaf costs
  depends on where it comes from: a leaf of a universal `@` or parameter costs one hypothesis
  level; a leaf of a `@` inside a nested `forall` costs a hypothesis level *and* a `Hall`
  level; a leaf of an existential `@` costs two levels, an `HA_ex` and the `HA_and` that
  conjoins its typing (and, at a narrow type, its bound); and a literal's leaves are constants
  and a call result's are applications, which bind nothing and guard nothing, nesting only one
  conjunct apiece through a leafwise comparison. The leaves a call takes are not counted again.
  A `u128`/`i128` leaf counts **twice**, once per 64-bit half, since each half is a binder
  and a hypothesis of its own; the P013 message says so when the value it names holds one. So
  a call that returns a `u128`/`i128` counts two, though a drawn one that stands in no struct
  or array counts nothing, as every drawn scalar does.
  All of those accumulate across every introduction in the function until a structural
  statement drains the guards, so a per-introduction cap would not bound the resource it
  names.

  *Universally* a narrow leaf costs the same **one** level as a full-width one — its bound is
  grouped into that level, not added beside it — and only deepens that level's own subtree,
  on a branch the fold does not continue along. *Existentially* it costs **two**: a read
  narrow binder is `HA_ex (HA_and bound body)` where a full-width one's ⊤ is absorbed and
  leaves a bare `HA_ex`. Signedness makes no difference, because a signed pair's `HA_and` of
  two bounds sits inside that one conjunct node. Measured at the budget's exact ceiling with
  every leaf read:

  | shape | assertion depth |
  | --- | --- |
  | `[i32; 64]`, universal | 66 |
  | `[u8; 64]` / `[u16; 64]` / `[bool; 64]`, universal | 67 |
  | `[i8; 64]` / `[i16; 64]`, universal | 68 |
  | any width at 64 leaves, existential | 192 |

  So the worst case is existential, at 192 of 256, leaving 64 levels for the
  claim. The executable unrolling's own cap is far larger; the two measure different things
  (instruction count versus obligation nesting depth).
- **65536 nodes per obligation** (**P023**), where a node is one constructor of the emitted
  assertion or of a term in it, and a 128-bit operand counts by the terms it holds. A `let`
  in a specification names a term rather than storing a value, so every read of the name is
  one more copy of the term, and a chain of `let`s that each read the one before twice doubles
  at every step:

  ```inference
  let v1: u64 = v0 ^ v0;
  let v2: u64 = v1 ^ v1;   // v0 four times
  let v3: u64 = v2 ^ v2;   // v0 eight times
  ```

  Three numbers are bounded, and the budget sets all three:

  - **One copy.** A term about to be copied is measured first and refused if it is larger
    than the budget, so the cost of a refusal does not depend on the length of the chain.
    The chain above is 2^(n+1) − 1 nodes at its step `n`; its first value over the budget,
    `v16`, is built from two copies that fit and is never read.
  - **The finished obligation.** It is counted once at the end, which adds what the source
    spelled out itself. Fourteen steps are the longest such chain that translates, to 32775
    nodes; the fifteenth value fits as a copy and puts the obligation over the budget.
  - **All the copies together**, against sixteen times the budget (1048576 nodes). A copy
    made for a `let` that only another `let` reads costs memory and time without reaching
    the obligation: a chain of `n` `let`s that each read the one before *once*, adding `k`
    nodes, copies about `k·n²/2` nodes for an obligation of `k·n`. This bound is on the work
    of the translation, not on the size of its result.

  A struct or an array passed to a call is copied leaf by leaf, once per argument, and one a
  call returns is as many applications as it has leaves, each holding every argument (#560); a
  128-bit integer a call returns is two.
  So a chain that passes each result to the next call multiplies by the number of leaves at
  every step, with every name read once, and is held to the same three bounds:

  ```inference
  let h1: Head = advance(h0, x);
  let h2: Head = advance(h1, x);   // h0 four times
  let h3: Head = advance(h2, x);   // h0 eight times
  ```

  The first two are reported as an obligation that is too large. The third has a wording of
  its own, "the translation of `f` copies too much", because the obligation such a function
  leaves may be small. The remedy for all three is to give the repeated value a variable of
  its own, which is one node to read and no copy at all:

  ```inference
  let v1: u64 = @; assume { assert(v1 == (v0 ^ v0)); }
  let v2: u64 = @; assume { assert(v2 == (v1 ^ v1)); }
  ```

  The parentheses matter: `==` binds tighter than `^`, `&` and `|`. A call that returns a
  struct or an array may not stand in the comparison (A016), so it takes a name first:

  ```inference
  let e1: Head = advance(h0, x); let h1: Head = @; assume { assert(h1 == e1); }
  ```

  128-bit arithmetic needs
  no such rewrite, since each result is already pinned to a pair of variables. The budget is a
  margin of more than sixteen over the largest obligation in the test suite (3999 nodes, a
  `unique` block built to overrun the depth cap below), and of two hundred over the largest in
  a `.inf` fixture (321).
- **One non-constant index per access chain** (**P002**), and **none at all in an**
  **`exists`/`unique` body** (**P016**), whose compiled index guard would trap.
- **`MAX_TREE_DEPTH` = 256 assertion-tree levels** overall, all of them usable — the gate
  refuses a tree *deeper* than the maximum, so one exactly at it passes. The depth counts
  assertion nodes only: a term is checked on a counter of its own, so it never extends the
  assertion depth, and printed-paren nesting in the emitted `.v` is a different number. Any
  scalar figure quoted against this cap has to name the shape it was measured on, since `N`
  draws drained at one `assert` and `N` draws each with their own `assert` are different
  trees. Enforced by a fail-closed pre-encode gate that names the offending spec and function
  (`CodegenError::HspecTreeTooDeep`).

## What Stays Rejected, and Why

| Code | Construct | Reason |
| --- | --- | --- |
| P001 | an `assume`-quantified body | `assume` is not a quantifier — it only reinterprets a failing path as a filtered-out one for an enclosing `forall` — so a standalone `assume` body states no property |
| P002 | `loop`, `break` | a loop states a property only through an invariant this translation cannot infer; quantify an index and constrain it instead |
| P002 | `**`, string literals | no assertion encoding |
| P002 | an array/struct literal read in scalar term position, or written at an out-of-surface shape | a literal becomes one term per scalar leaf, so there is neither a whole-value term nor a leaf tree to build |
| P002 | an access chain with two non-constant indices, or one whose non-constant index lands on an aggregate rather than a scalar leaf | one obligation carries one case split per chain, and the split has to end at a leaf |
| P002 | an element read at a non-constant index inside a `forall` body's `assume` or a `unique` block, when the index or one of the elements it could select can fail to have a value: a call's result, or a division by anything but a constant other than `0` and `-1` | the element is named by a separate definition over the index and every candidate, and both places are negative positions, an antecedent and the premise of every rival, so where one of them has no value the definition would rule the input, or the rival, out instead of leaving the claim undefined; read the element with a `let` before the `assume` or the block, or in a `unique` block branch on the index. A constant index is accepted, and so is an index that always has a value into an array whose elements always have one |
| P002 | `<<`/`>>` on `u128`/`i128` | the 128-bit vocabulary has no shift (#568); multiply or divide by `2^k`, or mask with `&` |
| P003 | reassignment | a specification names values, not storage — every name stands for one value throughout the claim |
| P004 | `()`, a function type, an out-of-surface aggregate *parameter* | not representable |
| P004 | an aggregate read whole in term position, such as `==` over two arrays bound to a `let` | an aggregate is not a term; name the component you mean |
| P004 | a call that takes or returns a struct or an array, from an `exists`/`unique` body | the call is part of an actual run, where the value lives in linear memory; a `forall` body applies the callee's scalar adapters to the leaves instead (#560) |
| P004 | a call that takes or returns a struct or an array of an out-of-surface shape, such as an array of structs | there is no leaf tree to pass or to read; call a file-scope function that takes or returns the components the property reads |
| P004 | an *aggregate* parameter of an `exists`/`unique` body | the obligation denotes against a real frame, where the parameter is one pointer local |
| P004 | any `u128`/`i128` value in an `exists`/`unique` body, reported once per body | the obligation denotes against a real frame, where the value is two locals reachability translation does not represent (#567); state it in a `forall` body |
| P004 | a `u128`/`i128` value in a position that takes one machine word, such as an array index | a 128-bit value is two words; convert it with `as` first (#568) |
| P002 | a `u128`/`i128` `/` or `%` inside a `forall` body's `assume` block, at any depth below it; a 128-bit operator there over an operand that can trap (a call, or a division by anything but a constant other than `0` and `-1`) | a 128-bit result is named by a separate definition (`W_div_*`, `W_rem_*`, `W_def`) conjoined with what reads it, and an `assume` is an antecedent — a negative position — so where the operation traps the definition would rule the input out instead of leaving the assumption undefined (#568); state the guard in one `assume`, bind the result with a `let` after it, and assume over the result in a second one. A 128-bit *comparison* over a trapping operand pins nothing and is accepted |
| P004 | any `u128`/`i128` expression in a `unique` block of a `forall` body, reported once per block | the block is read again as the premise every rival satisfies, a negative position, and drawn values are compared with their rivals one word at a time (#567); compute the 128-bit value outside the block |
| P005 | a call that is not a `T_app`: an `extern` callee this build supplies no body for — an *unbound* one (no `use … from` binding, so this build names no module at all to take a body from) or a *host*-bound one (`use … from host::<module>;`, whose body the embedder supplies at run time, so it is never spliced into the artifact an obligation is about) — an instance method, one that does not resolve to a function this module defines or links, a non-deterministic-bodied callee, a function declared inside a `spec` block (a spec free function, or an associated function of a spec-inner struct — not part of the module an obligation is about; move it, or its struct, to file scope), or — in term position only — one that returns nothing | the symbol has to name a function of the emitted module, applied at its real signature; a bare call *statement* is unaffected by a `()` result, becoming `HA_app_ok` |
| P005 | a call that takes or returns a struct or an array, or returns a `u128`/`i128`, of an `external fn` or with more than 1000 scalar leaves among its arguments | the callee is applied through a scalar adapter, a function this build adds: a linked body passes such a value by its own convention, and a function takes at most 1000 parameters (#560) |
| P006 | a struct or array `@` outside a `let` right-hand side, a call argument included | a compound choice needs a name for the obligation to read its leaves back; a scalar `@` is a draw wherever a value is read — an operand, a call argument, a condition, a literal's field or element |
| P007 | `forall` inside an `exists`/`unique` body | see *Alternating Quantifiers* |
| P008 | an out-of-surface compound `@` in **any** body; any compound `@` in an `exists`/`unique` body | out of surface, there is no leaf tree to build; in a reachability body a choice arrives as one scalar parameter of the run |
| P009 | a specification *method* carrying a proof obligation — quantified at any kind, or plain with an `assert` at any depth | a method has no obligation channel, and dropping the claim silently is worse than refusing it; a plain method that asserts nothing stays a helper |
| P010 | an obligation that collapses to the vacuous `HA_true` | an obligation any proof discharges without reading the program is indistinguishable from no verification at all |
| P011 | a call from any specification body to an `exists`/`unique`-quantified spec function | such a function is the subject of a judgment about running its own body with its own choices, not a callable predicate, and its compiled form carries trailing choice parameters no call site supplies |
| P012 | an anonymous `@` (one that is not a `let`'s whole right-hand side) written directly in a `unique` body or a `unique` block (not under a nested `exists`) | a choice nothing names has no source-visible face, so it cannot distinguish exit states; bind it first |
| P013 | an aggregate introduction, or a call's struct, array or 128-bit result, whose scalar leaves pass `SPEC_FN_MAX_QUANTIFIED_LEAVES` | a drawn leaf brings a binder and a hypothesis and any leaf a conjunct of a comparison, so the tree grows with every one and the budget is the resource |
| P014 | a constant-folded out-of-bounds index | the same fact analysis rule A037 states, at the spelling A037 cannot see |
| P015 | a parameter, a `@`, or an aggregate leaf at an `enum` declared with no variants | an uninhabited type has no value for the claim to range over, so the obligation would either say nothing or be unprovable for a reason unrelated to the program; A009 only *warns* about the declaration, so such an enum really does reach here |
| P016 | a non-constant array index inside an `exists`/`unique` body | code generation guards the access with a trap, and a reachability judgment fixes the entry vector before the choices range — an entry whose index trips the guard leaves no successful run, making the claim false rather than narrowing it |
| P017 | `checked(...)` or `wrapping(...)` in a `forall`/plain body; arithmetic or a lossy `as` conversion whose effective mode traps in an `exists`/`unique` body | an obligation's arithmetic and conversions *are* the wrapping machine operations, so an annotation over one would be silently dropped; a reachability body is reduced, so a trap in it empties the observation set and makes the claim false. `wrapping(...)` is the remedy in the second case, and the refusal in the first |
| P018 | an `exists`/`unique` body that reaches a function carrying an overflow guard through calls | the judgment reduces callee activations too, so a guard one call deep is this body's trap; a callee code generation cannot resolve counts as carrying one, and `external fn` callees are skipped for the linker to judge |
| P008 | an aggregate as the value a `unique` block singles out | uniqueness is stated one scalar value at a time; draw one `@` per component |
| P019 | a `let … = @;` inside an `if` arm, an `assume` block or a plain block of a `unique` block or `unique` body | a `unique` scope compares only the values drawn directly in it |
| P020 | a `unique` block or `unique` body that draws no value of its own | with nothing to single out it claims no more than a plain block, or an `exists` function |
| P021 | `unique` blocks nested more than three deep | each level states its block twice, so the obligation doubles per level |
| P022 | an `if` in an `exists` block or an `exists`/`unique` body with no `assert` in either branch | its disjunction `Hor (nz c) (eqz c)` is not `HA_true`, so **P010** misses it, yet it states only that the condition has a value |
| P023 | an obligation, or one term copied into it, over `SPEC_FN_MAX_OBLIGATION_NODES` nodes; or, in a wording of its own, copies that add up to more than sixteen times as many; reported at the function's name | a `let` is inlined at every read, so a chain of `let`s can double at every step, and one that does not still copies each value into the next; a call that returns a struct, an array or a 128-bit integer repeats its arguments once per leaf or 64-bit half; bind the repeated value once with a quantified variable, or split the claim |

Memory-content assertions — addresses, points-to, iterated heaps — are out of scope entirely.
The surface language cannot express them, and the properties this encoding *can* state are
claims about aggregate values rather than about particular heap cells, which is what quantified
scalar leaves express exactly.

## Related Documents

- [`core/wasm-to-v/ROCQ_CONTRACT.md`](../../wasm-to-v/ROCQ_CONTRACT.md) — the emitted `.v`
  contract, including the full `P001`–`P023` registry
- [`docs/arrays-and-memory.md`](arrays-and-memory.md) — the executable lowering of the same
  aggregates, including `compute_struct_field_layout`, whose order the leaf enumeration
  shares
