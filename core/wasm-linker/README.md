# inference-wasm-linker

Static-merge linker for the Inference compiler: folds external `.wasm` function
bodies into the main module so no cross-module imports remain in the output.

## Overview

When an Inference program declares `external fn` bindings and calls them, the
compiler emits the main module with `(import …)` entries — one per external
function — at the lowest function indices. `inference-wasm-linker` consumes that
intermediate module plus the resolved external `.wasm` binaries and produces a
**single self-contained module** with those imports satisfied and removed.
The result has no dangling cross-module imports and flows directly into
`wasm-to-v` for Rocq translation.

This approach mirrors `wasm-ld`: compile first, link second. Keeping the link
pass in a separate crate makes it testable in isolation and reusable for the
C-library half of issue #9.

## How the Merge Works

For each import in the main module the linker performs these steps:

```text
1. Find which external module exports a function of that name under the
         matching logical module
2. Compute the transitive closure of that export inside its source module
         (the functions it calls, recursively, plus any helpers)
3. Classify the closure's feasibility tier (A, B, or C — see below)
4. Dedup the closure's function types into the output type section
5. Append the closure's bodies after the main module's local functions,
         rewriting every index-bearing instruction into the unified index space
         (a copy of a 128-bit routine the output already has is left out)
6. Remove the satisfied import and redirect the main module's calls
         from the old import index onto the merged body's new index
```

### Index Space After Merging

The output module defines a single function index space:

```text
[0 .. main_local_count)          main module's local functions (imports removed)
[main_local_count .. total)      merged external functions, in closure order,
                                 less the routines the output already had
```

Every `call`, `ref.func`, and `call_indirect` type index in all copied bodies is
rewritten through the `rewrite` module to land in this space.

### Operator Re-encoding

The `rewrite` module walks each copied body's operator stream and re-encodes only
the index-bearing operators (`Call`, `ReturnCall`, `RefFunc`, `CallIndirect`,
`ReturnCallIndirect`, block/loop/if when carrying a function type index). Every
other operator is copied verbatim from the source bytes, so the output is
byte-identical to the input wherever no index changes.

### Type Deduplication

Two functions with identical signatures share one type entry in the output type
section. The deduplication key is a byte-packed encoding of the parameter and
result value types. This prevents the type section from growing with duplicate
entries as more external closures are merged in. Function bodies are not
deduplicated, however alike, except for the
[shared routines](#shared-routines) below. Unreachable functions are excluded
earlier by the transitive closure walk, before any output index is committed.

### Shared Routines

`infc` compiles `*`, `/` and `%` on `u128` and `i128` to calls to routines it adds
to the module: `__inf_mul128_u`, `__inf_mul128_s`, `__inf_divmod128_u` and
`__inf_divmod128_s`. A program and its libraries may each carry one. The merge
keeps a single copy: a library's routine is left out, and its callers call the
copy the output already has, when all of these hold (`src/routine.rs`):

- its name is an identifier starting with `__inf_`, which no function of an
  Inference program may be named with. A method such as `__inf_S.new` is not a
  routine, nor is a body an earlier link named `mathlib::#__inf_mul128_u`;
- its name, its signature and its body bytes, locals included, equal the copy's;
- its body names no function, type, global, table or segment, so equal bytes mean
  equal behaviour in every module.

The program's copy is used first, unless the program lists it as a specification
function, then the first library's. A library whose
routine differs keeps its own copy, and so does one whose `name` section was
stripped. Such a library may have been built by another version of `infc` or
rewritten by an optimizer. The module is then larger, and still correct. A
function that itself satisfies an import is never shared, because it is named
after the import.

### Linear-Memory Reconciliation

The output has one linear memory, shared by the main module and every merged
external whose closure touches memory, which a load, a store, `memory.size` and
`memory.grow` all do, or has a stack frame in it. Any other external contributes
nothing, whatever its module declares. The memory is computed once, from every
contributing import together, so it does not depend on the order the main module
lists its imports in — which is the order the program wrote its `external fn`
declarations in:

- **The main module declares a memory.** Its maximum is kept and governs every
  linked module, whatever their own caps; the minimum widens to the largest any
  module declares. An external whose minimum exceeds main's maximum is refused.
  A module whose merged closure grows memory under a different maximum of its
  own is linked all the same, and the link raises one
  `LinkWarning::MemoryMaximumOverridden` naming each such import as
  `module::field`, sorted by module and then field whatever order the imports
  came in. It says whether the program's maximum raised or lowered each module's
  and where `memory.grow` there now stops; the warning changes no emitted byte.
  A program built with `infc --max-memory-pages 10` that links `b::growB`, whose
  module declares `(memory 1 2)`, prints:

  ```text
  warning: the program's linear memory has a maximum of 10 pages, which governs
           `memory.grow` in every linked module and replaces the maximum a
           growing module declares where the two differ: raised for the module
           providing `b::growB`, which declares a maximum of 2 pages, so
           `memory.grow` there now stops at 10 pages instead of 2. Under a
           raised maximum, `memory.grow` can succeed where the module alone
           would return -1. The program decides the maximum by design, which is
           what lets libraries whose maximums differ link together. This is not
           a fault found in the program or the library; the program's maximum is
           set by `max-pages` in the `[memory]` table of `Inference.toml`, or by
           `infc --max-memory-pages <N>`.
  ```

  The warning is silent when the program's maximum equals the module's, and for
  a module whose merged closure never grows memory, because only `memory.grow`
  observes the maximum. A module that declares no maximum is named whenever the
  program's memory can grow but has a maximum, as every growable memory
  Inference emits does, since its `memory.grow` is now bounded. A declared but
  never-called `external fn` counts, by the per-import rule at the end of this
  section.
- **The main module is memoryless.** The memory is the tightest fit to the
  externals' own declarations: the largest declared minimum and the smallest
  declared maximum, unbounded only when none declares one. That is the memory
  WebAssembly import matching would accept for every one of them, so no module's
  bound is relaxed, and a lone external's memory is adopted as declared. Two
  outcomes are refused rather than settled by picking one module's bound over
  another's: declarations no memory satisfies (one module's minimum above
  another's maximum), and a module that grows memory under a cap other than the
  shared one, whose `memory.grow` would stop somewhere its own module never
  declared:

  ```text
  error: cannot reconcile linear memory for `growA`: the external grows linear
         memory up to 10 pages, but the module providing `b::growB`, which shares
         that memory, declares a maximum of 2 pages, so `memory.grow` in `growA`
         would stop at 2 pages instead of 10; the linker does not choose one
         module's bound over another's. Give the main module its own memory, whose
         maximum then governs `memory.grow` in every linked module: `max-pages` in
         the `[memory]` table of `Inference.toml`, or `infc --max-memory-pages <N>`
  ```

  A module whose cap is lowered but that never grows memory is not refused:
  nothing can observe the maximum except `memory.grow`, and a memoryless main
  exports no memory for a host to grow.

In either case, an external whose closure grows memory is refused when the
resulting memory is pinned (`max == min`), since its every `memory.grow` would
fail. That holds for a lone external adopted as declared too: one declaring five
pages that may grow to five, whose closure grows memory, is refused onto a
memoryless main rather than linked with a memory it can never grow.

Every refusal names the remedy on the main module's side. A configured `[memory]`
table makes the program declare a memory of its own even when its code touches
none, and that memory's maximum is then the one bound. One page that may grow to
one page is the default layout, though, so `max-pages = 1` alone leaves the
program memoryless. Contributions are counted per satisfied import, not per call:
an `external fn` the program declares but never calls still contributes its
module's memory.

### Main-Module Data Segments

Inference codegen places module-scope compound constants (arrays and structs) in
linear memory above the shadow stack, at `[stack_size, stack_size + data_bytes)`,
and initializes that region with a single active data segment. The merge carries
the main module's segments into the output unchanged — same order, same
`i32.const` offsets, same bytes — in a Data section written right after the Code
section. A module with no segments gets no Data section, so the output for a
data-free program is byte-identical to what it was before segments were carried.

"Unchanged" is correct here rather than merely convenient, on three facts:

- **No data index moves.** Only `memory.init` and `data.drop` name a segment by
  index. Inference codegen emits neither, the main-body re-encoder refuses both,
  and an external closure using either is Tier C, so no external segment ever
  joins the data index space to shift main's.
- **No offset moves.** Main's memory stays memory 0 of the output, so a constant
  offset names the same byte before and after the merge.
- **The segment still fits.** Memory reconciliation only ever widens the minimum
  from main's and keeps main's maximum, so a segment that fit main's memory fits
  the output's.

The output never carries a `DataCount` section (id 12): SpaceWasm cannot decode
it, and the validator requires one only of code that names a segment, which the
first fact rules out.

Every other main-side segment shape is refused with `LinkError::UnsupportedConstruct`
naming the segment and what disqualifies it: a **passive** segment (it exists
only to be named by a `memory.init` the merge does not carry), a segment over a
**memory other than 0** (the output has one shared memory), and an **offset
expression other than a lone `i32.const`** (a constant expression codegen never
emits, which would need its own argument that it still denotes the same address
after the merge). A main body that names a segment with `memory.init` or
`data.drop` is refused the same way, since carrying it would need the `DataCount`
section the output withholds. External modules' data segments are a different
question and stay Tier C — see [Declaration versus use](#declaration-versus-use).

### Name Section

The linker preserves the `name` custom section so the Rocq translator emits
named `Definition`s rather than opaque `func_<uuid>` placeholders:

- Main module local functions keep their source debug names (re-indexed onto the
  import-free output space).
- Every merged external function is named under its source's logical module,
  joined with `::` (`inference_fn_key::merged_name`):
  - A merged closure **root** is named `<module>::<import field>` — a closure
    that satisfies import `sum` bound under logical module `mathlib` becomes
    `mathlib::sum`.
  - A merged **inner callee** the source module named keeps that name behind an
    internal mark: `mathlib::#helper`.
  - A **nameless** inner callee (an external stripped of its name section) is
    given a deterministic fallback derived from its output index, in the same
    form: `mathlib::#func_<idx>`.
- The exception is a [shared routine](#shared-routines) appended from a library.
  It keeps its bare name, `__inf_divmod128_u`, when no other function of the
  output has it and no obligation of the program applies it, and is named as an
  inner callee otherwise.
- If no function carries a name, the name section is omitted entirely.

Four separations keep that half of the section unambiguous:

- `::` is the boundary against the **program** half. A compiled function's
  name-section symbol is built from Inference identifiers joined by `.`, so it
  can never contain a `:` — a source module named `mathlib` and a linked logical
  module named `mathlib` therefore cannot collide, however deliberately the two
  are made to match. A routine's bare name has no `::`; code generation refuses a
  program function whose name starts with `__inf_`, and the linker checks the
  names the program really carries.
- The **module prefix** separates externals from each other: two bound under
  different logical modules may export — and internally call — functions of the
  same field, and an unprefixed scheme would drive the Rocq translator down its
  index-suffix disambiguation (`sum` vs `sum_2`), which is index-dependent and
  shifts across merges.
- The **internal mark** separates a module's roots from its own private callees.
  A root is named after an import field, which is an Inference identifier; an
  inner callee keeps the debug name its foreign module gave it, which is
  unconstrained and may be exactly that field.
- A **second `#spec#` mark** separates an adopted external specification's own
  symbol from every merged body of the same module (see
  [External specification adoption](#external-specification-adoption)). This one
  is a separation by convention plus a link-time check rather than by
  construction: both forms build on an unconstrained foreign name, so a library
  whose private callee is literally named `spec#DoubleSpec.doubles` produces the
  same `mathlib::#spec#DoubleSpec.doubles` string, and the merge refuses that
  link rather than letting the coincidence stand.

A WASM name map holds one name per function index, so when one foreign body
satisfies several imports — an export bound under two fields — only the least of
its root names is recorded, and any obligation over the others is rewritten onto
it before the section is emitted. Picking the least rather than the last keeps
the output independent of the order the main module lists its imports in.

The Rocq translator (`core/wasm-to-v/src/rocq_names.rs`) maps every byte outside
`[A-Za-z0-9_]` to `_` and collapses the runs, so `mathlib::sum` reads as
`Definition mathlib_sum` in the `.v`, exactly as it did before the separator
changed. A residual name collision after sanitization (two distinct logical
modules that sanitize to one identifier) is still disambiguated by the
translator's index suffix; the scheme above removes the common cases rather than
every possible one.

Before it emits, the merge checks that every function symbol the main module's
obligations apply is carried by exactly one function of the output — see
`LinkError::UnresolvedObligationSymbol` and `LinkError::AmbiguousObligationSymbol`
in the error reference. That check lives here rather than in the translator
because this is the last phase that still knows which import supplied which body.

## Proof-Mode Custom Sections

Two more custom sections carry proof-mode verification metadata across the
link: `inference.spec_funcs` (per-spec WASM function indices) and
`inference.hspecs` (per-spec `hassert` verification obligations, decoded via
the shared `inference-hassert` crate — the same codec `wasm-codegen` writes
and `wasm-to-v` reads). Both are handled identically at a high level, driven
by the parsed module's role and — for an external — by the caller's
external-specification policy:

- **An external's verification sections are decoded only when the caller asks
  for adoption** (`LinkOptions::external_specs == ExternalSpecPolicy::Adopt`).
  Under `Ignore` and `Warn` the `inference.hspecs` section's *presence* is
  recorded in `ParsedModule::carries_hspecs` and neither section's bytes are
  read, so under those two policies a malformed one in a library nothing needed
  cannot fail the link — the merge only ever mines an external for the
  executable closure of a satisfied export. That is a property of the two
  default policies and not of the link: `Adopt` decodes every supplied
  external's sections, contributing or not (see
  [External specification adoption](#external-specification-adoption)).
- **`Warn` is the default and says so.** It raises
  `LinkWarning::ExternalSpecsDropped` naming each contributing library whose
  obligations the output does not carry, together with both spellings of the
  opt-in. It emits byte-for-byte what `Ignore` emits: the policy decides what is
  *said*, not what is written. Under `Adopt` a malformed or duplicate payload is
  a `LinkError::Parse` naming the logical module — see
  [External specification adoption](#external-specification-adoption).
- **The main module decodes and validates both up front.** A malformed
  payload, or a **second** `inference.spec_funcs`/`inference.hspecs` section
  in the main module, is a hard `LinkError::Parse` rather than a silent
  last-wins overwrite — both sections are verification deliverables the merge
  must not drop.
- **`inference.spec_funcs` is remapped.** Its `spec_name -> [func_idx]` payload
  is expressed in the *pre-link* function-index space, so `Plan::remap_spec_funcs`
  rewrites every recorded index through the exact same `map_main_func` map
  that repoints the main module's own `call` targets and exports, then
  `crate::spec_funcs::encode` re-emits it canonically. `map_main_func` bounds-checks
  each index here too — a garbage or out-of-range spec index is rejected with a
  `LinkError` instead of being silently remapped onto the wrong (or a
  nonexistent) function and reaching the Rocq proof obligation.
- **`inference.hspecs` needs no remap.** Its obligations reference callees
  *symbolically*, by function name, not by index, so the merge carries the
  decoded map through unchanged in content — it is simply re-encoded
  canonically (`inference_hassert::encode`) once the merge is otherwise
  complete. Every symbol stays resolvable post-link because the main module's
  own function names survive the rebuilt name section verbatim (only merged
  external names are synthesized), so nothing in the payload needs updating.

`inference.spec_funcs` is emitted when the main module carried one **or** when
anything was adopted; `inference.hspecs` likewise. A self-contained module with
no `spec` blocks, linked without adoption, still produces neither `inference.*`
section — the executable-code-only output of a plain merge, byte-identical to
before this policy existed. When present they are emitted in that order,
directly after the rebuilt `name` section. A main module carrying an *empty*
`inference.spec_funcs` section still re-emits an empty one, because the
section's presence is itself a producer's statement.

### The `inference.checked` section and the reachability check

A third `inference.*` section crosses the link, and it is the only one this
crate *reads* rather than merely carries. `inference.checked` lists the
functions of a module whose bodies trap when a `+`, `-`, `*` or unary `-`
leaves its type. Its **absence means the module holds no Inference-emitted
overflow guard**, which is exactly true of a module produced by any other
toolchain — none of them emits one — so a foreign `.wasm` with no section is
read correctly rather than merely conservatively. The producer never writes an
empty section, so presence and a non-empty list say the same thing.

Presence is the ordinary case rather than the exceptional one. `+`, `-`, `*`
and unary `-` trap unless the source wrote `wrapping(...)` around them, so a
module carries the section unless its arithmetic is modular throughout or it has
none — which is what makes the rejection below something a caller meets in
practice rather than a corner.

The section has a second wire form, told apart by its leading version: version 1
names the guarded functions, version 2 names none of them and says only that
*some* function of the module carries a guard. The linker decodes both. An
opaque input is read as guarded **everywhere** — every function that module
contributed is a candidate, bar a [shared routine](#shared-routines) that another
module brings too and does answer for, by its own list or by having none — and a
merge that absorbed one re-emits the opaque form rather than a list, since a list
naming only the exact inputs' functions would state that the opaque input's bodies
are unguarded. Code generation never writes version 2; `infs` does, and [the paragraph on post-build
optimization](#post-build-optimization-and-the-sections-contract) says why.

It differs from the other two on three points:

- **It is decoded under every role**, not only under adoption. The obligation
  sections describe a library the output is not; this one describes the bodies
  the merge actually splices in, and whether one of them traps is not a question
  the caller's specification policy can waive.
- **It is remapped like `inference.spec_funcs`**, through `map_main_func` for
  the main module's entries and through the merge's own closure index for each
  external's, and re-emitted as one merged list. A library's guarded function
  that no closure pulled in is simply not in the output and contributes nothing.
- **It drives a rejection.** For every retained `exists`/`unique` specification
  function of the program, the merge walks the merged module's `call` edges and
  raises `LinkError::CheckedGuardUnderReachabilitySpec` if the walk reaches a
  guarded function.

That rejection exists because a reachability obligation is a claim about
*running* the retained body: the downstream judgment fixes an entry vector first
and only then lets the choices range, so a trap anywhere in the activation
leaves no successful run at all and the claim becomes false rather than
narrowing to the entries that avoid it. For `unique` it is worse than false —
shrinking the set of successful runs is how a claim of uniqueness comes to hold
by accident. Code generation refuses the same reach for every callee whose body
it can see (`P018`), and it can never see an `external fn`'s: it is handed a
typed context, while the dependency bytes arrive one phase later, here.

**Every** guarded function of the output is a rejection, whichever module
supplied it. Narrowing to the library-supplied ones would rest on the program's
own having been refused already, which holds on the compiler driver — `P018`
reports it against the source line that wrote the arithmetic, a better place to
hear it than a link diagnostic naming two output functions — and does not hold
on the public `link`, whose main bytes are whatever a caller handed over. The
two phases still do not double-report: a library's closure never leads back into
the program, because a closure reaching the external's own imports is already
refused. The one function of the program it may call is a
[shared routine](#shared-routines), which calls nothing and traps on no overflow.
So a path from a specification to a guarded main body lies wholly inside the
program and `P018` has already walked it. The message says which of the two cases
it fired on, and names the logical module a library-supplied body was bound under
rather than the library's own name for itself, because that is the name the program
wrote.

The walk itself is not narrowed to any module — it follows every edge, whichever
module the body came from — because a path from the specification into a library
may run through the program's own functions.

The walk has to start somewhere, and its roots are the merged module's own
`exists`/`unique` obligations, each resolved from its `fn_symbol` through the
merged `name` section, narrowed to the functions `inference.spec_funcs` lists
under that specification. A symbol that resolves to nothing is
`LinkError::UnresolvedReachabilitySpecFunction` rather than a skipped root: a
check that skipped it would report no guard for exactly the modules it can say
least about. The specification-prefix half of that resolution is shared code
(`HFnRef::bare_in_spec`), read here and by the proof translator alike, so a
private copy cannot drift and quietly resolve nothing.

A `call_indirect` anywhere in the walked set makes the reachable set unbounded
(the target is a table entry chosen at run time), and the check then treats the
specification as reaching every function of the module. Nothing in this pipeline
produces one: Inference code generation emits no `call_indirect`, and an
external whose closure names the table space is Tier C.

#### Post-build optimization and the section's contract

The contract is that the section describes the artifact **as its producer
emitted it**, *or* says that it can no longer.

The second half exists because of what a post-build optimizer does to the first.
Binaryen's `wasm-opt` carries an unknown custom section through untouched —
measured through `-O3`, `-Oz`, `--strip-debug` and `--strip`, which drop only the
`name` section — while inlining, removing and reordering the very functions the
indices name. The exact list survives the optimizer and stops being true.

The exposure is real rather than theoretical: this linker runs on
code-generation output, but a *library* is an ordinary compile-mode artifact, and
`infs` optimizes one whenever its manifest declares `[build.wasm-opt]`. A later
link then reads a stale list out of it. Reproduced against the managed Binaryen
(version_130): a module whose private guarded helper is inlined at `-Oz` comes
back with its `name` section gone and its payload still the three bytes
`1, 1, 0` — version 1, one guarded function, index 0 — over a function space
those indices no longer describe. `infs` writes the single byte `2` over it
instead.

Two things close that. An index naming a function the module does not have is
refused at parse time, which catches removal. A reorder that removes nothing
leaves every index in range and naming the wrong body, which no check on the
section alone can see — so `infs` rewrites the section into the opaque form after
running the optimizer, and this crate reads that as "every function of this
module". `--no-wasm-opt`, and `enabled = false` under `[build.wasm-opt]`, are
how a library keeps an exact record.

The cost of the opaque form falls entirely on reachability. A library optimized
with any unmarked arithmetic in it is guarded everywhere as far as this crate is
concerned, so no `exists`/`unique` specification of the linking program may reach
it at all, whatever it actually calls. `forall` specifications and ordinary
linking are untouched: neither reads this section.

### The `inference.bounds_elided` section

A fourth `inference.*` section shares `inference.checked`'s wire format — both
are decoded by one codec, `src/func_list.rs` — and is carried rather than read.
It lists the functions of a module that hold an array access emitted without its
runtime bounds guard, which only a build under the `omit-proven` bounds-check
policy writes. Its **absence means every dynamic array access Inference emitted
in the module keeps its guard**; a foreign module has no Inference guard to
omit, so its missing section says nothing about how it indexes memory.

Nothing in a module's instructions says which policy produced them, so the
merge keeps this record rather than dropping it as an unknown section: the case
it exists for is a program that keeps every guard linking a library that did
not, and the merged module is the only artifact left to say so. It is decoded
under every role, refused when duplicated or when an index is out of range,
rewritten through the same index mappings the bodies are, and re-emitted as one
merged list; a library function no closure pulled in drops out of it, and an
opaque input — what `infs` writes after `[build.wasm-opt]` renumbers a module —
makes the merged list opaque. No link is refused over its contents.

### External specification adoption

Under `ExternalSpecPolicy::Adopt` — `infc --adopt-external-specs`, or
`adopt-external-specs = true` under the manifest's `[verification]` table — each
contributing library's verification sections are decoded and its **universal**
(`forall`) obligations are written into the merged module's own sections, keyed
under `<logical module>_<library's spec name>`: `mathlib` plus `DoubleSpec`
gives `mathlib_DoubleSpec`, and `a::b` gives `a_b_DoubleSpec`. Every function
symbol such an obligation applies is resolved in the *library's own* `name`
section, required to be one of the bodies this merge actually folded in, and
rewritten to the exact string the output's `name` section carries for that body
— read out of the same `MergedFunc::name` field the encoder reads, not
reformatted, so the symbol an adopted obligation is pointed at cannot drift from
the symbol the section records. An adopted obligation therefore names the body
its author wrote it about, and never a same-named function of the program. The
adopted spec has no specification function of its own in the output, so its
`inference.spec_funcs` entry lists no index, which is what a universal
obligation needs: `ValidSpec` is discharged denotationally and never reduces a
spec body.

`exists` and `unique` obligations are **not** adopted, and each one left behind
is reported through `LinkWarning::ReachabilityObligationsNotAdopted`. Their
judgments are evaluated against the frame an execution of the specification
function reaches, and that function is precisely what does not cross the merge.
A library whose obligations are all reachability obligations contributes no spec
at all rather than an empty one: a `ValidSpec` over an empty list is true of
every module and would state nothing about the program.

Turning adoption on widens what a link reads. Every supplied external's two
sections are decoded at parse time, whether or not it contributed a merged body,
while adoption itself is scoped to the ones that did — so a corrupt or duplicate
section in a dependency nothing imports from fails an adopting link even though
nothing would have adopted from it. The decode is unconditional because a
library's bytes are either well-formed or they are not, and a build that has
asked to carry obligations should not have that answer depend on which of its
dependencies happened to be reached.

Adoption fails closed. A spec name colliding with one the program declares or
with another library's, a name the proof translation cannot spell as an
identifier, a symbol the library's own name section carries on no function or on
several, an obligation over a function this merge did not need, an adopted
specification symbol the merged output already carries, and a library whose two
verification sections disagree with each other are each a hard `LinkError`
naming the library, the specification and the symbol — see the
[Error Reference](#error-reference).

Adoption carries obligations, not proofs: each arrives as a `ValidSpec` theorem
with an unfilled proof, to be discharged against the merged module. That is what
makes it sound across everything the merge changes about the library's
environment — one shared linear memory, remapped globals, renumbered calls.

The linker restates the translator's **structural** identifier rule
(`spec_name_problem`) but not its Rocq stdlib/keyword denylist, which it would
have to track by hand. A name the linker admits and the translator refuses fails
at translation in the same `infc -v` invocation, before any artifact is written,
and a test in this crate pins that the denylist is the only thing in that
direction — in both directions, so the deferral cannot widen silently. Two
denylist entries contain `_` (`eq_refl`, `well_founded`), so the gap is
reachable: a library spec named `refl` bound under logical module `eq` folds to
`eq_refl`. The cost is a message that names the identifier but not the library.

The other direction has one entry of its own: the linker refuses a key ending in
`_`, which `validate_rocq_identifier` admits. The translator enforces that
downstream in its crate-private `validate_spec_join_boundary`, where no test
outside that crate can observe it, so the linker states the clause itself — and
gets to name the library and the specification in the rejection, which the
translator's message cannot.

## Feasibility Tiers

Whether an external function can be merged depends on what its transitive closure
touches. The tier model ships the common cases first and gates the hard case
behind a clear error rather than attempting an unsound merge.

### Tier A — No Access to the Program's Memory

No memory accesses outside the closure's own stack frames, no table access, no
data segments. The closure may read and write its own module's globals. Examples: `sum`, `sub`, `abs`, any function that
only reads its parameters and does arithmetic, and a function that keeps a
counter or a mode flag in a global.

Merge cost: copy the body, dedup the type, rewrite `call` targets and global
indices. No address relocation needed.

A library built by Inference itself shares the program's stack. A function gets a
stack frame for a compound binding, for a call to a function returning a struct
or an array, and for a call to a function returning a `u128` or `i128`, whose
result the caller stages in its frame; a 128-bit `*`, `/` or `%` is such a call
too. The frame is addressed through `__stack_pointer`, a global `infc` exports,
and the merge maps the library's onto the program's, so the two never overlap. A
library whose accesses all stay inside its own frames is still Tier A.

The linker admits a frame only after it has shown that every access to it is at a
constant position inside it, that every function restores the stack pointer, and
that the deepest call chain of the merged module fits the stack. A library that
fails the first two is refused with `LinkError::LibraryFrameRefused`, which says
what to change, and a stack too small with `LinkError::StackBudgetExceeded`.

That last check assumes the program's stack is laid out as `infc` lays it out: it
fills the addresses from 0 up to the initial value of `__stack_pointer`, and
nothing else lives there. The bytes of a module cannot confirm it, so a program
built another way that keeps data below its stack is linked without a warning
although a library's frames may overwrite the data. A host that calls back into
the program from an imported function uses stack this check does not count.

```wat
;; Tier A: pure arithmetic — trivially mergeable
(func $sum (param i32 i32) (result i32)
  local.get 0
  local.get 1
  i32.add)
```

### Tier B — Memory Through Caller-Passed Pointers

The closure loads or stores through addresses the caller supplies, beside its own
stack frames, but defines no static data of its own and names no table or element
entry. Examples:
`sort(ptr, len)`, `memcpy(dst, src, n)`.

Merge cost: same as Tier A. The function shares the single linear memory the main
module owns; no address relocation is required because every address is
caller-supplied at runtime or lies in a frame on the stack both share.

```wat
;; Tier B: writes to a caller-supplied address — mergeable
(func $store_at (param $addr i32) (param $val i32)
  local.get $addr
  local.get $val
  i32.store)
```

#### What Tier B guarantees — and what it does not

Tier B admission rests on two proofs. The first, **derivation**, shows every
address outside the closure's own stack frames flows from a caller-supplied
parameter. (An access to a stack frame is different: the frame's size is known,
and the access is proven to stay inside it.) Derivation carries no sizes, so by
itself it passes all of these:

| Form derivation passes | Where it actually lands |
|---|---|
| `p + 1048576` | 1 MiB past the caller's pointer |
| `p + q` (two parameters, no constant) | anywhere the caller's two values sum to |
| `p + (q << 2)` (a scaled index) | equally unbounded, in strides |
| `ptr = p; loop { store ptr; ptr += 4 }` | off the end of any buffer |

`Param + Param` is a deliberate, test-pinned admission: the caller supplied both
operands, so under the derivation property their sum is the caller's business.
It is also why bounding the *constant* displacement would buy nothing — the
cheapest way to address arbitrarily far from `p` uses no constant at all.

`p + p` is **not** admitted, though an earlier revision admitted it. Two copies
of one parameter sum to `2p`, and thirty-two chained doublings reach
`2^32 * p == 0` — a fixed absolute address built from `i32.add` alone. What
separates it from `p + q` is not magnitude but *coefficient parity*, which is why
the lattice tracks that and rejects a sum whose two operands may share a
parameter.

**Derivation alone therefore bounds nothing**: a body it admits can address
anywhere in the shared linear memory. Containment is a second proof, run on
every Tier-B closure whenever the link carries the `external fn` declarations
(the checked mode the compiler always uses).

#### Containment in the declared region

Each parameter of an `external fn` grants the bytes of its declared type: an
array or struct parameter is an address and grants `size_of(type)` bytes from
it, and a scalar parameter grants none. The driver lowers those sizes into
`ImportWriteSet::param_regions`, and the linker proves that every load, store,
`memory.copy` and `memory.fill` of the closure stays inside one of them.

The analysis is an abstract interpretation of the merged bytes. Every value is
an offset range from at most one declared pointer parameter, with a stride, and
its bounds may be affine in one scalar argument (`4*n - 4`). Branches refine
ranges, loops are widened to the bounds the body itself compares against, and
calls inside the closure are followed. It is sound and incomplete: what it
cannot bound it rejects.

| Body | Declared as | Verdict |
|---|---|---|
| `store at p + 12` | `p: [i32; 2]` | rejected, 4 bytes at offset 12 of 8 |
| `store at p + 4` | `p: [i32; 2]` | linked |
| `store at p` | `p: i32` | rejected, a scalar grants no memory |
| `if (n > 0) store at p` | `p: i32, n: i32` | linked, guarded `n <= 0` |
| `store at p + (i << 2)` | `p: [i32; 4], i: i32` | linked, guarded `0 <= i <= 3` |
| `if (i >=u 4) return; store at p + (i << 2)` | same | linked, no guard |
| `for i in 0..n { load p + 4*i }` | `p: [i32; 4], n: i32` | linked, guarded `n <= 4` |
| `n = max(n, 0); while (n--) { load p; p += 4 }` | `p: [i32; 4], n: i32` | linked, guarded `n <= 4` |
| `while (load p) { p += 4 }` | `p: [i32; 4]` | rejected, no upper bound |
| `p + q` with both declared arrays | any | rejected, two regions in one address |

A rejection is `LinkError::ExternEscapesDeclaredRegion` and names the access and
the region it may leave.

**Entry guards.** When the proof holds only under a bound on scalar arguments,
typically a length, the merge enforces that bound: it prepends
`local.get n; i32.const 4; i32.gt_s; if unreachable end` to the body the import
resolves to and reports `LinkWarning::ContainmentGuardInserted` with the
condition. A call that violates it traps at entry instead of reading or writing
past the declared type. The guard is sufficient, not necessary, so it can
refuse a call that would in fact have stayed inside; it is placed in the body
itself, so calls to that function from inside the library meet it too; and a
body two imports share is guarded by the intersection of what each needs.
An import whose closure calls a body guarded for another import needs no guard
of its own and still traps where that call leaves the guard; the merge reports
`LinkWarning::ContainmentGuardReached` for it, naming both imports and the
condition. An `exists` or `unique` specification whose calls reach a guarded
body is refused with `LinkError::ContainmentGuardUnderReachabilitySpec`, since
the added trap changes which runs succeed. Calls and nested blocks open at once are bounded in total across the
call chain, and a closure past the bound is refused, not analyzed.

A guard can also cut off an access no region could hold. A walk declared over a
bare address, `sum_n(p: i32, n: i32)`, has nothing to stay inside, but it
touches memory only when `n > 0`; it links guarded by `n <= 0`, the calls in
which it reads nothing. An access through a scalar on every path has no such
guard and is rejected.

**What the proof assumes.** The caller's argument really does point at
`size_of(type)` bytes of linear memory that end below 2^32. Inference codegen
guarantees that for every compound argument it passes. The proof covers
accesses only: it says nothing about an integer the external *returns*, nor
about recursion, which it rejects.

**The unchecked mode proves derivation only.** With `contracts: None` no
declaration reaches the linker, so there is nothing to hold a body to. There
the end of the memory is the only limit, an accidental backstop that never
covered the regions the program itself occupies (the shadow stack and the
constant region, see [Main-Module Data Segments](#main-module-data-segments)),
and `LinkWarning::TierBInMultiPageMemory` says so when the output reserves more
than one page.

#333 supplies the companion channel: a
declared **write set** — which of an external's parameters its merged body may
store through, via `mut` on the `external fn` declaration — checked by the
linker at link time (see [Declared Write-Set Check](#declared-write-set-check)).
That check narrows *which* parameter a store may be attributed to; which bytes
within that parameter's region are touched is the containment proof's half.

The constant region is worth a sentence of its own, because nothing in the
program writes it. The declared path into it would be a `mut` parameter whose
argument is data-resident, and the compiler never passes one: analysis rule
A047 refuses a compound argument at a `mut` `external fn` parameter unless it is
rooted at a `mut` binding, which a `const` is not, and the repair it offers
copies the constant into a `mut` binding on the stack. Should a data-resident
argument reach a parameter not declared `mut`, the write-set check — in the
checked mode the compiler always links under — refuses a closure that stores
through it. That closes the declared path and nothing more:
a scalar `i32` the program passes, or a displacement past a granted buffer, can
reach a constant exactly as it can reach a caller's frame.

Because the memory is now configurable, a link that admits a Tier-B external into
a reconciled memory of more than one page raises a
`LinkWarning::TierBInMultiPageMemory` naming those externals — see
[Entry Point](#entry-point). The condition is the *reconciled* page count, not a
raised manifest setting: a main configured to two pages and a memoryless main
adopting a seventeen-page external memory have lost the same backstop.

#### Declared Write-Set Check

Tier-B admission alone answers *whether* an address is caller-derived, not
*which* parameter a caller-supplied write is licensed against. `mut` on an
`external fn` parameter is the Inference-side declaration of that licence: it
states that the foreign body may store through the address that parameter
denotes. The linker checks the claim, keyed on `(module, field)` — the same
pair an import is satisfied on:

- **No parameter marked `mut`** (an empty declared set) is checked
  *structurally* — the merged closure must record no `Store` access outside its
  own stack frames, not merely an attributed write set that came out empty —
  because a caller relying on "this closure changes no memory of mine" inherits
  none of the attribution pass's own assumptions.
- **Some parameter marked `mut`** is checked against a second, forward
  least-fixpoint attribution pass, distinct from the greatest-fixpoint
  `trusted[g]` pass above: it computes, for every function in the closure,
  which of the *root export's* parameters each of that function's own
  parameters may derive from, seeded at the root and propagated along every
  call site's argument dependencies. Every `Store` access's address is then
  attributed to the union of root parameters its dependencies may derive
  from — using the full may-contribute support, not just the narrower
  bijective-derivation subset the Tier-B admission proof itself uses. The
  attributed set must be a subset of the declared one, or the link fails with
  `LinkError::UndeclaredExternWrite`, naming the offending parameter by index
  and, where the declaration named it, by name.

`mut` covers stores through an address you pass. A library's stores into its own
stack frame need no `mut`; the linker proves they stay inside that frame.

An import the checked mode's declaration list does not mention is treated as
declaring **no** `mut` parameter, never skipped — see
[Entry Point](#entry-point) for the two `contracts` modes that decide whether
this check runs at all.

**This check by itself licenses derivation-to-a-parameter, not containment
within it.** `W ⊆ D` bounds which parameter a store's *address* derives from;
it says nothing about which *bytes* the store touches. `external fn
writer(mut a: [i32; 2], b: [i32; 2]);` whose body stores at `a + 8` — past
`a`'s own two elements — passes it, because the address still derives from
parameter 0. That link is refused all the same, by the
[containment proof](#containment-in-the-declared-region), which runs beside
this check in the same mode.

That narrower guarantee nonetheless licenses one thing safely:
`core/wasm-codegen`'s by-reference optimization elides a compound parameter's
entry copy only when **every** external it reaches declares no `mut`
parameter at all. An empty declared set forces the structural "no `Store`
access outside its own frames" fact above. Those frames lie below the stack
pointer the caller calls with, and every struct or array a caller passes lies at
or above it, so such a closure cannot disturb a caller's elided copy — no
containment property is needed for that narrower claim. A *mixed* declaration
(`writer(mut a, b)`) still costs every parameter it reaches a copy, including
`b`'s: per-position elision is not implemented. It would rest on the
containment proof, which codegen does not consult. See `core/wasm-codegen/docs/arrays-and-memory.md` for the codegen side
of this decision.

The attribution's affine support also makes the required declaration broader
than "this parameter is a written-through address" suggests: it counts every
parameter that may contribute a term to a store's address, base pointer and
scaling index alike. `set_elem(ptr: i32, idx: i32, val: i32)` storing at
`ptr + (idx << 2)` attributes `W = {0, 1}` — both `ptr` and `idx` — so the
declaration must mark `idx` `mut` too, though `idx` never itself denotes a
location the body writes to; it only scales `ptr`'s. Narrowing the
attribution to the operand that syntactically looks like a base pointer would
need to distinguish that role from an offset's, which an affine form alone
does not carry; over-attributing is the safe direction, since it can only
widen the required declaration, never admit a body whose real write set
exceeds it.

The read/write split (`AccessKind::{Load, Store, Extent}`) is what keeps this
from over-reaching further: `memory.copy(dest, src, size)` records `dest` as
a `Store` but `src` as a `Load`, and only `Store` dependencies seed the
write-set attribution, so a pure source pointer never contributes to `W`
merely because the same instruction also writes `dest`. The over-attribution
above is specific to a *store's own* address computation — every affine
contributor to where a write lands, `idx`-style scaling parameters included
— not to every parameter an instruction touches.

### Tier C — Own Static Data, Table Use, or an Address the Caller Did Not Supply

Any of three signals puts a candidate here: the module carries its own baked-in
data segments (lookup tables, string constants) or an element segment that
initializes a table; the closure names the table space (indirect calls,
`table.*`, `ref.func`); or a memory access reaches an address the provenance
analysis can neither trace back to a parameter of the exported function nor place
in one of the closure's stack frames. The first two
would silently produce an incorrect module, because the absolute addresses and
dispatch tables would alias unpredictably with the main module. The third is the
same hazard arriving through a body rather than a section: an address the caller
never supplied is an address in whatever the merged module's memory happens to
hold at that offset.

Global access is **not** among them. The merge carries the whole global section
of every external whose closure touches one into the output, re-indexed above the
main module's; see [Merged globals](#merged-globals) for what that is and is not
sound for.

The linker rejects Tier-C inputs with `LinkError::RequiresRelocatableBuild` and
a list of specific reasons. Build the external module with a
relocatable/position-independent toolchain to enable future Tier-C support.

```text
error: external function `lookup` requires a relocatable build:
         defines or initializes its own static data segments
```

### Classification Logic

`tier::classify` decides in two steps. First `tier_c_reasons` inspects the parsed
module structure and the closure's `ClosureEffects`, accumulating every signal
that applies so one error names all of them:

| Signal | Tier-C reason |
|--------|---------------|
| `module.data_count > 0` or closure uses `memory.init` / `data.drop` | defines or initializes its own static data segments |
| closure uses `call_indirect` / `table.*` / `ref.func` | performs an indirect call or otherwise names the table space |
| `module.element_count > 0` | declares an element segment |

If that list is empty, `provenance::uses_shared_stack` checks that every function
of the closure restores the stack pointer it shares with the program, whether or
not it accesses memory, and refuses the closure with `LibraryFrameRefused` if one
does not.

If then no body accesses memory (load/store/copy/fill/size/grow), the closure is
Tier A and the decision is over. Otherwise
`provenance::verify_param_addressing` runs, and it is the second half of the same
decision rather than a check applied to a settled tier: it either admits the
closure, as Tier A when it stays inside its own stack frames and as Tier B
otherwise, or produces the fourth Tier-C reason, *accesses memory at an
address not derived from the exported function's parameters*. A rejection there is
reported as `RequiresRelocatableBuild` exactly like the three above, and is always
alone — the analysis stops at the first address it cannot account for. When that
address leads back to a stack frame, the refusal is `LibraryFrameRefused` instead,
which names the function and what to change.

Success carries a second obligation now, not only the tier verdict. On
admission `verify_param_addressing` also returns the closure's may-write
set — which root parameters each `Store` access's address may derive from,
computed by a distinct forward least-fixpoint attribution pass over the same
call graph — and `tier::classify` checks it against the `external fn`
declaration's `mut` parameters before returning a tier, failing with
`LinkError::UndeclaredExternWrite` rather than `RequiresRelocatableBuild` when
the declaration falls short. See [Declared Write-Set Check](#declared-write-set-check).

Global use contributes no reason and decides no tier.

#### Declaration versus use

Table use is gated on **use**; data and element segments on **declaration**. The
asymmetry is deliberate.

A global no closure body reads or writes, and a table with no element segment
that no instruction names, are inert — nothing observes them, so dropping them
from the merged output changes nothing. This matters because real toolchain
output is full of exactly that boilerplate: lld puts a `__stack_pointer` mutable
global into every `wasm32-unknown-unknown` artifact, and an empty
`(table 1 1 funcref)` into every `std` one. Rejecting on the declaration would
exclude every such artifact over state a leaf integer function never touches.

That claim is checked rather than asserted. `tests/test_data/wasmlib/rustlib.wasm`
is a committed `cargo build --release --target wasm32-unknown-unknown` artifact
carrying exactly that `__stack_pointer` global, and
`tests/src/codegen/wasm/extern_link_toolchain.rs` merges it into `infc`-produced
mains and executes the result. Its `README.md` records what makes a stock
`#![no_std]` crate fit — chiefly that `std` is what brings the data segments and
the function table the envelope actually rejects, and that optimization is
load-bearing: at `opt-level = 0` every function gets a stack frame and addresses
memory through `__stack_pointer`, which provenance rejects even for a function
that touches no memory once optimized.

The two declaration-gated signals rest on different arguments and should not be
collapsed into one.

An *active* **data segment** writes linear memory at instantiation whether or not
any instruction names it, so an unreferenced one still changes what the merged
program observes. That is a correctness argument. A *passive* segment would be
inert, so dropping one is in principle unobservable. The parser now records each
segment's kind — the merge needs it to carry the *main* module's active segments
(see [Main-Module Data Segments](#main-module-data-segments)) — but this gate still
keys on declaration alone and rejects both kinds in an external: admitting a
passive one by dropping it is a relaxation to make deliberately, not a side
effect of the parser having learned the difference.

An **element segment** is rejected as *conservatism*, not on the data-segment
argument. Dropping one is in fact unobservable: the merged output declares no
table for it to initialize, so nothing can read what it wrote. It stays rejected
because an element segment marks a module built around indirect dispatch, and
admitting one would silently discard a construct the author wrote. Relaxing it is
a deliberate decision, not an oversight.

Dropping an admitted external's inert globals and its tables is sound because
`ClosureEffects` is **closure-scoped**: it is accumulated over the bodies
reachable from the root export, so a closure admitted with no global or table
effect contains no operator naming either index space.

Both halves are fail-safe if that were ever violated, for different reasons. A
closure whose globals were dropped as untouched has an **empty** global remap, so
a leaked `global.get` finds no mapping and surfaces a clean `LinkError`. For
**tables** no table section is emitted at all, so a leaked table operator names a
table the output does not have and validation rejects it as unknown.

### Merged globals

The output global space is the main module's globals at indices `0..`, followed by
the global section of each external whose merged closure reads or writes one, less
its stack pointer when that is recognized: a mutable `i32` exported as
`__stack_pointer` and starting inside the memory the external declares. Accesses
to that go to the main module's own pointer. A main module without a memory has
none, so the merge appends one after main's globals and exports it as
`__stack_pointer`, which is what lets the output be linked as a library in turn.
When main already exports something under that name the added pointer stays
unexported, and a function of the output that uses the stack cannot be linked
again. Main's indices never shift, so its bodies and its global exports need no
rewriting. Externals are appended in slice order, so the layout depends only on
the input.

Structurally identical globals are **not** deduplicated the way signatures and
[routines](#shared-routines) are. A type is a description — two modules naming the
same shape mean the same thing by it — and a routine keeps no state, so nothing can
tell whose copy ran. A global is a variable. Two externals that each declare
`(global (mut i32) (i32.const 0))` have a counter apiece, and collapsing them
would splice two modules' independent state into one cell, where each module's
writes silently become the other's reads.

**A globals lift is sound only for globals used as pure scalar state.** The merge
re-indexes a global correctly and relocates its *value* not at all, and in real
toolchain output that value is often an address: `__stack_pointer` and
`__heap_base` hold positions in the layout the external was compiled for. Two
things keep the admitted set narrow. Address provenance runs for every closure
that touches memory and treats a value read from a global as not
parameter-derived — which rejects the shadow-stack idiom of an external whose
stack pointer is not recognized. And the main module cannot name an external's
globals at all, since its own indices are unchanged and a main that *imports* a
global is rejected up front.

That protection is conditional: provenance runs only for a memory-touching
closure. An external that merely *returns* an unexported
`global.get $__stack_pointer` to a caller which then dereferences it is Tier A, admitted, and hands over an address
that means something else after the merge. This is not opened by merging globals
— nothing analyzes a scalar an external returns, and the same function written as
`i32.const 1048576` links today with no global anywhere — but merging globals
makes the shape common rather than exotic.

For why this capability and a future one that places external data segments at
their original addresses are mutually exclusive, see the module documentation of
`src/tier.rs`.

### What this does not buy

Clearing the tier gate is necessary for linking stock toolchain output, not
sufficient. A `wasm32-unknown-unknown` artifact also declares a multi-page linear
memory, and reconciliation never relaxes the main module's declared bound — so
against an Inference main whose memory is the default, a fixed one-page
`(memory 1 1)`, such an artifact now passes tier classification and fails at
memory reconciliation instead:

```text
error: cannot reconcile linear memory for `sum`: the reconciled minimum
       (17 pages) exceeds the declared maximum (1 pages) of the memory it is
       merged into; the kept memory bound is not relaxed. Give the main module
       a memory large enough to hold the external: `pages` in the `[memory]`
       table of `Inference.toml`, or `infc --memory-pages <N>`
```

This is reachable only for an external whose closure actually addresses memory.
A pure leaf function does not contribute its module's declared memory at all, so
a `wasm32-unknown-unknown` artifact whose merged closure only computes links
against a single-page main with main's own memory kept unchanged.

An external whose closure *grows* memory meets the same kept bound from the
other side. Against a main whose memory is fixed, every `memory.grow` it runs
would fail, so the merge refuses it rather than emit a module that silently
cannot grow — and names the knob that admits the growth:

```text
error: cannot reconcile linear memory for `grow_by`: the external grows linear
       memory, but the reconciled memory's maximum (1 pages) does not exceed its
       minimum (1 pages); the kept memory bound is not relaxed. Give the main
       module a memory that may grow: `max-pages` in the `[memory]` table of
       `Inference.toml`, or `infc --max-memory-pages <N>`
```

With a maximum declared, growth proceeds up to it and no further: the output
keeps main's maximum, so a `memory.grow` past it returns -1.

## Entry Point

```rust
use inference_wasm_linker::{link, LinkError};

let unified: Vec<u8> = link(
    main_wasm,
    &[("arith", arith_wasm), ("crypto", crypto_wasm)],
    None,
)?;
```

`link` takes the main module bytes, a slice of `(logical_module, bytes)`
pairs — each external tagged with the logical module name codegen emitted for
it — and a third argument, `contracts: Option<&[ImportWriteSet]>`. It returns
the unified module bytes, or a `LinkError` if any module fails to parse, a
merged closure reaches a transitive host import, a closure is Tier C, a library's
stack frames cannot be shown safe or do not fit the program's stack, or — in
the checked mode — a Tier-B closure's write set is not covered by its
declaration (`LinkError::UndeclaredExternWrite`). See the
[Error Reference](#error-reference) for the full list.

`contracts` is an explicit mode rather than an optional slice, because `link`,
`link_with_warnings` and `link_with_options` are the *only* entry points — every
caller passes through one of them — so an empty slice would have to mean two
different things at once:

- **`None`** — merge mechanics only; [Declared Write-Set Check](#declared-write-set-check)
  does not run. The mode for a caller with no Inference declaration behind the
  main module: hand-written `.wasm` fixtures, the fuzz targets, and this
  crate's own integration tests.
- **`Some(list)`** — every satisfied import is held to a declared write set.
  An import `list` does not mention is treated as declaring **no** `mut`
  parameter, never as a skipped check. This is the mode `core/inference`'s
  driver builds from every bound `external fn` declaration in the program and
  passes for the `infc`/`infs` pipeline.

`link_with_options` is the one entry point; `link_with_warnings` is it with the
default options, and `link` is that with the warnings discarded.
`LinkOptions::external_specs` decides what the merge does with a linked
library's own verification sections and defaults to `Warn`, which changes no
emitted byte relative to `Ignore` — so the default is the one that cannot
silently lose a proof obligation for a caller who never chose.

`link_with_warnings` and `link_with_options` return a `LinkOutput` that keeps
the `LinkWarning`s the merge raised alongside the bytes. A warning is never a
defect found in the merged program: it states where the merge's own reach stops,
at a point where the emitted artifact makes that limit visible, or where the
program's own memory replaced a library's declared bound — a Tier-B external
merged with no declarations into a memory of more than one page, where an
address past the caller's buffer lands in valid memory instead of trapping (see
[What Tier B guarantees — and what it does not](#what-tier-b-guarantees--and-what-it-does-not));
a bound on a scalar argument the containment proof needed and the merge
enforces with an entry guard (see
[Containment in the declared region](#containment-in-the-declared-region)); a growing library whose declared maximum the program's own
memory replaced, so its `memory.grow` follows the program's maximum instead of
its own declaration (see
[Linear-Memory Reconciliation](#linear-memory-reconciliation)); a linked library
whose own proof obligations the output does not carry; and a library whose
reachability obligations adoption left behind.

Every import in the main module must be satisfiable by one of the supplied
external modules. The match is by **both** the logical module name and the export
field name: `find_export` (in `src/merge.rs`) only considers externals whose
`logical_module` equals the import's module, then matches the field. So an import
`("arith", "sum")` binds to the `sum` export of the external tagged `arith` — not
to a same-named `sum` exported by a different module.

## Error Reference

| Error | Meaning |
|-------|---------|
| `LinkError::Parse(msg)` | A module's bytes could not be parsed as valid WASM. Also covers a malformed, out-of-range-indexed, or duplicate main-module `inference.spec_funcs`/`inference.hspecs` section, and a malformed, duplicate or out-of-range `inference.checked` or `inference.bounds_elided` section in *any* module (those two are decoded under every role). A duplicate names what a second copy would cost — the first section's guarded functions, dropped without a word by a last-wins assignment — rather than being framed around adoption, which is true of the other two sections and not of this one. An external's two sections are decoded **only** when adoption is requested, in which case a malformed or duplicate one is reported here with the logical module named; under every other policy they are not decoded at all and cannot fail a link |
| `LinkError::UnsatisfiedImport { field }` | No external module exports a function named `field` |
| `LinkError::TransitiveHostImport { module, field }` | A body inside the merged closure calls one of the external module's own imports; there is no body to copy for it |
| `LinkError::RequiresRelocatableBuild { field, reasons }` | The closure for `field` is Tier C; `reasons` lists the specific signals |
| `LinkError::LibraryFrameRefused { module, field, function, reason }` | `function` of the library has a stack frame, or moves `__stack_pointer`, in a way the linker cannot show to be safe. `reason` says what it does, and the message what to change |
| `LinkError::StackBudgetExceeded { chain, needed, available }` | The merged module's deepest call chain, library frames included, needs more bytes of stack than the program has. `infc` adds the stack size that would fit |
| `LinkError::StackUnbounded { cycle }` | A call cycle of the merged module uses stack, so its depth has no bound. Checked only when a library has a frame |
| `LinkError::ProgramStackUnsupported(problem)` | A library has a frame, but the program's own stack cannot be read: it declares a memory and exports no `__stack_pointer` inside it, or one of its functions moves the pointer in a form `infc` does not emit |
| `LinkError::UnsupportedConstruct(msg)` | A body contains an unmergeable construct: any floating-point instruction (diagnosed with the exact mnemonic, e.g. `floating-point instruction 'f32.add' is not supported`), a float or `v128` value type in a merged signature/local/block type, a reference-typed value, a tail call (`return_call`/`return_call_indirect`), a segment-indexed table op (`table.init`/`elem.drop`/`table.copy`), a verification-only non-det or uzumaki opcode in an external body, or the external module importing its environment (non-function imports). Also raised when the main module carries a section the merge cannot preserve: a start function, a table section, non-function imports, an element segment, or a data segment that is passive, targets a memory other than 0, or has an offset other than a lone `i32.const` (an active memory-0 `i32.const` segment is carried; see [Main-Module Data Segments](#main-module-data-segments)), and when a main body names a data segment with `memory.init`/`data.drop`. The message names the specific construct. |
| `LinkError::UnsupportedWasmFeature { module, details }` | The external module is well-formed WASM but uses a feature outside the supported subset: any floating-point type or instruction, saturating float-to-int, reference types, SIMD, atomics, exceptions, `memory64`, multi-memory, multi-value, GC, or tail calls. The `details` field carries the validator's feature-named diagnostic. |
| `LinkError::IncompatibleMemory { field, reason }` | No single linear memory satisfies the main module and the merged externals that address memory: an unsupported memory shape (`memory64`, `shared`, a custom page size), an external minimum above the main module's maximum, declarations no one memory satisfies onto a memoryless main, a growing external whose cap the shared memory would move, or growth against a pinned result. `field` is the import concerned; `reason` names the other module where one is involved, and the `[memory]` setting that resolves it. See [Linear-Memory Reconciliation](#linear-memory-reconciliation). |
| `LinkError::UndeclaredExternWrite { module, field, param_index, param_name }` | Checked mode only: a Tier-B closure's attributed write set is not covered by its `external fn` declaration's `mut` parameters. Names the offending parameter by index and, when the declaration used a named form, by name; when it used an unnamed form, the message says to name it first. See [Declared Write-Set Check](#declared-write-set-check). |
| `LinkError::UnresolvedObligationSymbol { symbol, merged_roots }` | A function symbol the main module's `inference.hspecs` obligations apply is carried by no function of the merged output. `merged_roots` lists every `<module>::<field>` the merge did satisfy, so the message can say what was on offer. |
| `LinkError::AmbiguousObligationSymbol { symbol, carriers }` | Two or more functions of the merged output carry one applied obligation symbol. `carriers` says where each came from — the program's own code, a satisfied import, or a linked module's private function. |
| `LinkError::CheckedGuardUnderReachabilitySpec { spec_function, guarded_function, external }` | A retained `exists`/`unique` specification function reaches, through calls, a function of the merged output whose body traps on arithmetic overflow. The obligation is a claim about running that body, so a trap in the activation makes it false rather than narrower. `external` names the logical module a library-supplied body was bound under, and is `None` for one of the program's own. See [The `inference.checked` section and the reachability check](#the-inferencechecked-section-and-the-reachability-check) |
| `LinkError::UnresolvedReachabilitySpecFunction { spec, symbol, reason }` | An `exists`/`unique` obligation of the main module names a specification function the merged module does not answer for. That function is where the reachability walk starts, so an unresolved symbol is not a check that passes but one that never ran. The proof translation rejects the same module one phase later; this is the earlier of the two and the only one that runs when no `.v` is asked for |
| `LinkError::AdoptedSpecUnlisted { module, spec }` | Adoption only: the library ships obligations under a specification its own `inference.spec_funcs` section does not list, so its two verification sections disagree |
| `LinkError::AdoptedSpecNameInvalid { module, spec, key, reason }` | Adoption only: the name an adopted specification would take is not one the proof translation can spell as an identifier; `reason` is the structural clause. The Rocq stdlib/keyword denylist is not restated here — see [External specification adoption](#external-specification-adoption) |
| `LinkError::AdoptedSpecNameCollision { spec, module, contender }` | Adoption only: the name an adopted specification would take is already claimed by a specification the program declares (`contender: None`) or by another library's adopted specification |
| `LinkError::AdoptedObligationSymbolUnresolved { module, spec, symbol }` | Adoption only: an adopted obligation applies a symbol no function of its own library's `name` section carries |
| `LinkError::AdoptedObligationSymbolAmbiguous { module, spec, symbol, carriers }` | Adoption only: several functions of the library carry the symbol an adopted obligation applies; `carriers` lists their indices in the library |
| `LinkError::AdoptedObligationUnmergedSymbol { module, spec, symbol, imported }` | Adoption only: an adopted obligation applies a function of its library that this merge did not fold in — one outside the export closure (`imported: false`) or one of the library's own imports (`imported: true`) |
| `LinkError::AdoptedSpecSymbolCollision { module, spec, symbol }` | Adoption only: the merged-namespace symbol an adopted specification function would take is one a function of the merged output already carries |

## Supported Subset

The linker accepts only the following WebAssembly feature set (see `SUPPORTED_WASM_FEATURES` in `src/lib.rs`):

- Integer core: `i32`/`i64` value types, all integer arithmetic, comparisons, and loads/stores, plus the integer-to-integer width conversions (`i32.wrap_i64`, `i64.extend_i32_s/u`). No conversion naming a float on either side.
- Mutable globals, bulk memory (`memory.copy`/`memory.fill`), and sign-extension (`i32.extend8_s`, …).

Rejected at the feature gate (external modules using any of these produce `UnsupportedWasmFeature`):

- **Floats** — `f32`/`f64` value types in any signature, local, or global; any float instruction. The Inference language has no `f32`/`f64` types and the Rocq translator models none.
- **Saturating float-to-int** (`i32.trunc_sat_f32_s`, etc.) — its operands are floats, and the Rocq translator has no lowering.
- Reference types, SIMD, atomics/threads, exceptions, `memory64`, multi-memory, multi-value, GC, tail calls.

The safety allow-list (`src/safety.rs`) provides an independent per-opcode backstop. It additionally rejects, as `UnsupportedConstruct`:

- Tail calls (`return_call`/`return_call_indirect`) — the Rocq translator has no lowering.
- Segment-indexed table ops (`table.init`/`elem.drop`/`table.copy`) — carry element segments the merge cannot relocate, and the Rocq translator has no lowering.
- Float instructions that reach the allow-list from the main-module re-encode path (which bypasses the feature gate), diagnosed with the exact mnemonic. This includes every conversion naming a float — `trunc`, `trunc_sat`, `convert`, `demote`, `promote`, `reinterpret` — because the Rocq translator declares no float number type for such a term to mention.
- Verification-only constructs (`forall`/`exists`/`assume`/`unique` blocks, `i32.uzumaki`/`i64.uzumaki`) in an external body — they have no executable semantics.

## Current Limitations

- Only Tier-A and Tier-B external functions merge. Tier-C inputs produce a clear
  `RequiresRelocatableBuild` error until a follow-on adds relocation metadata
  support.
- A library's stack frames link only in the form `infc` emits, with every access at
  a constant position. A frame array indexed at run time is refused, and so is a
  frame above 128 bytes in a library built without `bulk-memory`, a helper that
  receives a pointer to a frame from one caller and a pointer from the program from
  another, and a `memory.copy` between a frame and a pointer from the program. A
  library that keeps its stack pointer to itself, as Rust and C toolchains do, is
  refused when it addresses memory through it.
- An external module that itself imports its host environment (non-function
  imports — memory, global, tag) is rejected as `UnsupportedConstruct`. A module
  importing only other functions from its host is rejected as
  `TransitiveHostImport` when the closure reaches one of those imports.
- Reference-typed values (`funcref`, `externref`) and `v128` in merged signatures or bodies
  are rejected as `UnsupportedConstruct`. The Inference codegen output uses only `i32`/`i64`,
  so this limit does not affect Inference-generated main modules.
- The main module must not declare a start function, a table section, element
  segments, or non-function imports — the static merge does not preserve these sections, so
  each is rejected up front rather than silently dropped. Inference codegen emits a start
  function, a table section or an element segment in none of its output, and a non-function
  import in one case only: the memory import `(import "env" "memory" …)` of a layout that
  asks to import its memory (`[memory] import = true`, `infc --import-memory`; see
  [Importing the memory](../../book/src/memory-allocation-in-wasm-codegen.md#importing-the-memory)).
  The merge models only a memory its modules define, not one a host supplies, so a main module
  that imports its memory is still rejected as `UnsupportedConstruct`. The Inference compiler
  does not rely on that guard: it refuses an imported memory beside a linked module before the
  linker is reached (tracked under issue #546), and an imported-memory build that links no
  module ships its bytes without a merge, once its import section is checked to hold exactly
  the memory import the layout asked for. The guards otherwise apply to hand-built or
  third-party main modules fed to the public `link()`.
- The main module's data segments are carried only in the shape Inference codegen emits:
  active, over memory 0, at a lone `i32.const` offset, with no main body naming a segment
  through `memory.init`/`data.drop`. A passive segment, a segment over another memory, or a
  computed offset is rejected as `UnsupportedConstruct` (see
  [Main-Module Data Segments](#main-module-data-segments)). An external's data segments,
  of any kind, remain Tier C.
- One `.wasm` library version per logical name. Multi-version resolution is
  deferred to the manifest layer (issue #96).
- Adoption carries a library's universal obligations only. `exists`/`unique`
  obligations are reported and left behind, because the specification function
  their judgment reduces never crosses the merge.

## Module Organization

| File | Responsibility |
|------|---------------|
| `src/lib.rs` | Public API (`link`, `link_with_warnings`, `link_with_options`, `LinkOptions`, `ExternalSpecPolicy`, `LinkError`, `LinkWarning`, `OverriddenMaximum`), crate-level documentation |
| `src/parse.rs` | `ParsedModule` — section-by-section owned representation, including each data segment's kind, offset and bytes (`DataSegment`); `ParsedModule::parse`, and `ParsedModule::parse_external`, which decodes a library's verification sections only when adoption asks for them |
| `src/closure.rs` | `compute` — transitive closure via BFS; `ClosureEffects` for tier classification |
| `src/tier.rs` | `classify` — Tier A/B/C feasibility decision, plus `check_write_contract`, the declared write-set check that gates Tier-B admission |
| `src/provenance.rs` | `verify_param_addressing` — the address-provenance abstract interpretation proving Tier-B addresses are parameter-derived; also runs the root write-set attribution and returns it |
| `src/provenance/attribution.rs` | `root_write_set` — the forward least-fixpoint pass computing, for a memory-touching closure, which of the *root export's* parameters each `Store` access's address may be attributed to |
| `src/provenance/frame.rs` | `frame_form` — whether a function handles `__stack_pointer` exactly as `infc` does — and `Exact`, a value's constant distance from the frame pointer or a parameter |
| `src/provenance/containment.rs` | `ParamWindows` — whether an access stays inside a stack frame. An access that does is admitted without deriving from a parameter |
| `src/provenance/refusal.rs` | `frame_refusal` — which function a closure with a stack frame was refused for, and why |
| `src/stack_budget.rs` | `check` — whether the merged module's deepest call chain fits its shadow stack. Run when a library has a frame |
| `src/routine.rs` | `Routine` — whether a function is one of the compiler's 128-bit routines and which copies are equal — and `RoutineCopies`, the copies the output has and how an appended one is named |
| `src/merge.rs` | `Plan::build` + `Plan::emit` — the full merge pass; index allocation, type dedup, body re-encoding, the main module's data segments, name section, `inference.spec_funcs` remap, `inference.hspecs` re-encode, the `inference.checked` remap and its reachability check, the `inference.bounds_elided` remap, and the external-specification policy (the dropped-obligations report, and the adoption of a library's universal obligations) |
| `src/rewrite.rs` | `reencode_body` — operator-level re-encoding under a new index space; `call_edges` — the call targets of one body, read off the same operator stream |
| `src/checked.rs` | The `inference.checked` custom section — the guarded-function list the reachability check in `src/merge.rs` reads — decoded through `src/func_list.rs` |
| `src/bounds_elided.rs` | The `inference.bounds_elided` custom section — the functions holding an array access emitted without its bounds guard, carried through the merge — decoded through `src/func_list.rs` |
| `src/func_list.rs` | The function-index list codec both sections share, kept as a self-contained copy of `inference_wasm_codegen`'s encoders: an exact ascending list, or the opaque form a post-build optimizer's marker writes |
| `src/spec_funcs.rs` | Codec for the `inference.spec_funcs` custom section — mirrors `inference_wasm_codegen`'s encoder as a self-contained copy rather than a cross-crate dependency (the sibling `inference.hspecs` section, by contrast, shares its codec via the `inference-hassert` crate) |
| `tests/link.rs` | Integration tests: Tier A, Tier B, Tier C rejection, transitive closure, type dedup, name section, multiple externals, diamond closure |
| `tests/shared_stack.rs` | Integration tests: libraries with stack frames, the refusals of each, and the stack budget |
| `tests/shared_routines.rs` | Integration tests: which routines are shared, how the copies are named, and what the function lists say of a shared one |

## Testing

The integration tests in `tests/link.rs` build all fixtures from inline WAT via
the `wat` crate and assert on the linked module structure via `inf-wasmparser`:

```bash
cargo test -p inference-wasm-linker
```

Fixtures written here are inputs the envelope was designed around, so they cannot
answer whether a *foreign* compiler's output fits. That question is settled in the
`inference-tests` crate, against a committed `wasm32-unknown-unknown` artifact:
`extern_link_toolchain.rs` links and executes its merged bodies, and
`rocq_typecheck.rs` compiles their Rocq translation with `coqc`.

Test coverage includes:

- **Tier A** — two pure functions (`sum`, `sub`) merged from one external
- **Tier A call targets** — `call` operands in the main body repoint to merged indices
- **Name section** — merged closure roots named after satisfied import fields; main names survive
- **Type dedup** — shared `(i32,i32)->i32` signature collapses to one type entry
- **Transitive closure** — `sum` delegates to an unexported `add_impl`; both are merged
- **Dead-code exclusion** — an unreferenced `unused` function is not merged
- **Tier B** — `store_at` writes to a caller address; merge succeeds; memory export survives
- **Tier C (data segment)** — `lookup` using `memory.init` is rejected with a data-segment reason
- **Main-module data segments** — an active memory-0 `i32.const` segment survives
  the merge with its offset and bytes, no DataCount section is emitted, and the
  linked module reads the constant under wasmtime; two segments keep their order
  inside a memory a Tier-B external widened; a data-free merge emits no Data
  section; a passive segment, a segment over memory 1, a computed offset, and a
  main body using `data.drop` are each refused by name
- **Merged globals** — a global-reading external links and its body names the *external's* remapped global, not main's; two externals' structurally identical globals stay distinct; a global-bearing external merges onto a globalless main; a global used to address memory is still rejected by provenance, unless it is the recognized stack pointer
- **Tier C (indirect call)** — `call_indirect` use is rejected with a table/element reason
- **Multiple externals** — `sum` from one library and `sub` from another; both satisfied
- **Unsatisfied import** — missing `sub` fails with `UnsatisfiedImport`
- **No-import passthrough** — self-contained module links without modification
- **Transitive host import** — a closure body that calls its own module's import is rejected
- **Body re-encoding** — locals, value-typed blocks, mixed types, `return_call`, `call_indirect`
- **Diamond closure** — two roots sharing one internal callee; merged exactly once
- **Stack frames** — a library's frame does not overlap the program's or another
  library's; every kind of refused frame has its exact message; a call chain that
  exactly fills the stack links and one frame more does not
- **Shared routines** — a program and its libraries keep one copy; a function that
  differs in name, signature or body, or that names something of its module, keeps
  its own; a root is never shared; every import order gives the same bodies and the
  same results, though two different bodies may swap names
- **Main globals** — main module globals and global exports survive the merge
- **Environment import** — external module importing its host environment is rejected
- **Memory reconciliation in either import order** — two memory-declaring providers linked behind a main importing them in both orders give the same memory and warnings, or the same refusal: the tightest fit onto a memoryless main, refusals for declarations no memory satisfies and for a growing provider whose cap would move, growth checked against a memory a later provider pins, and main's own maximum governing both, with the same warning from either order naming a growing provider whose declared maximum it raised in one case and lowered in another. The unit tests in `src/merge.rs` check the same property, memory and warning together, over every ordering of two and three imports drawn from a pool of limits, asserting that a memoryless or pinned main never warns, and check the warning over every ordering of eight imports
- **Adversarial robustness** — a hand-seeded corpus of malformed/adversarial
  externals (one per confirmed Issue #9 robustness-audit defect) plus a
  deterministic byte-mutation sweep is fed through `link` by
  `adversarial_corpus_never_panics_and_only_emits_valid_modules`, asserting the
  contract on every input: `link` returns `Err` **or** a validator-clean module,
  and never panics, hangs, or emits a silently-invalid artifact
- **Declared write-set check** — an empty declaration rejects a storing closure
  and names the parameter the *attribution* found (not a default), including
  when the store lands on the second parameter; a non-empty declaration that
  covers the wrong parameter is still rejected; a declaration covering the real
  store, an unexercised `mut`, an unmentioned import (held to an empty write
  set, never skipped), a read-only closure against an empty declaration, a
  Tier-A closure against every declaration, and an unnamed parameter's
  "name it first" message are all pinned; the unchecked (`None`) mode is shown
  to admit what the checked mode rejects on identical bytes, so the two modes
  are distinguishable rather than a nullable spelling of one
- **External-specification policy** — a library carrying obligations is warned
  about by default and silent under `Ignore`, with identical bytes either way;
  a `spec_funcs`-only library and one that satisfied no import raise nothing;
  several contributing libraries are named in one ascending warning; and a
  malformed or duplicated external verification section fails the link only
  under `Adopt`
- **Adoption** — a universal obligation reaches both merged sections with its
  applied symbol rewritten onto the merged body's name, main's own `spec_funcs`
  order preserved and the adopted key appended, and every other section
  byte-identical; a spec whose obligations are all reachability obligations
  mints no key and is reported instead; and each refusal is pinned — an
  `hspecs` key absent from the library's own `spec_funcs`, a key that is not a
  legal identifier or that collides with the program's or another library's, an
  external bound under an empty logical module, an applied symbol carried by no
  function or by two of the library's, a target outside the merged closure or
  one of the library's own imports, and a specification symbol the output
  already carries

## Fuzzing

Two coverage-guided `cargo-fuzz` targets live in `fuzz/`, a crate detached from
the main workspace (so `cargo build`/`cargo test` never touch it): `link` splits
arbitrary bytes into a main module and externals and links them, and
`link_memory` generates links whose memories and import lists interact, links
each in three import orders, and requires every order to give the same memory,
refusal and warnings, and the memory rule above to predict them. `cargo-fuzz`
and nightly are not part of the default build; where they are available, from
the repository root:

```bash
cargo install cargo-fuzz
cargo +nightly fuzz run --fuzz-dir core/wasm-linker/fuzz link
cargo +nightly fuzz run --fuzz-dir core/wasm-linker/fuzz link_memory
```

The deterministic property test above mirrors the `link` fuzzer's invariant and
seed corpus, and `tests/link_memory_seeds.rs` replays the `link_memory`
generator and checks over its committed seeds and a deterministic sweep, so both
seams are exercised under stable `cargo test` even without `cargo-fuzz`. See
`fuzz/README.md` for the corpus directories and the committed seeds.

## Related Resources

- `core/wasm-codegen` — emits the intermediate module with `(import …)` entries consumed by this crate, plus the `inference.spec_funcs`/`inference.hspecs` sections this crate remaps/carries through
- `core/hassert` — the `HAssert`/`HTerm` IR and `inference.hspecs` codec shared by `wasm-codegen`, this crate, and `wasm-to-v`
- `core/wasm-to-v/ROCQ_CONTRACT.md` — how the Rocq translator consumes both sections downstream of this crate
- `core/inference/src/lib.rs` — driver entry points (`codegen`, `link`, `wasm_to_v`)
- [WebAssembly binary format](https://webassembly.github.io/spec/core/binary/index.html) — section ordering, index spaces
- [WASM name custom section](https://github.com/WebAssembly/extended-name-section/blob/main/proposals/extended-name-section/Overview.md) — function debug names
