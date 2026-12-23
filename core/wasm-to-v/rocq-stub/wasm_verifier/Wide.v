(* WasmVerifier.Wide -- vendored signature stub for the Inference
   proof-mode Rocq output contract.

   The 128-bit vocabulary an obligation over a `u128` or `i128` value is
   printed in. Upstream, `Wide` re-exports `WideDivision`, which re-exports
   `WideTerms`, which re-exports `WideWords`; this one file mirrors the printed
   subset of all four. Every name is a definition over the existing `term` and
   `hassert` upstream, so nothing here extends `Assertions.v`.

   A 128-bit value is a `wterm`, the pair `(lo, hi)` of two `i64` terms, and
   the emitter writes pairs with the `( , )` notation, so `wterm` is the one
   transparent definition: an opaque type would not accept a pair. Everything
   else is a `Parameter` with upstream's arity.

   Narrowed to what the emitter can print, like `Assertions.v`. The pair
   arithmetic `W_add`, `W_sub`, `W_mul`, `W_and`, `W_or`, `W_xor` and the
   overflow test `W_mul_ovf` are not declared: every 128-bit operator result
   is pinned to a witness pair by `W_def` or a division form, so an operand is
   never an arithmetic term and the emitter has no way to print one. Neither
   are the readings `w_unsigned` / `w_signed`, which take a `valuation` this
   stub does not declare and which a proof, not an obligation, applies.
   README.md tabulates the omissions.

   Nothing in this file may be *declared* under the bare name of the module
   itself: the emitted preamble import puts that token into every module with
   a 128-bit obligation, so such a declaration would count as produced without
   anything referencing it. Signatures only; no semantics, no proofs. See
   README.md. *)

Require Import ZArith.
Require Import Wasm.datatypes.
Require Import WasmVerifier.Assertions.

(* A 128-bit value: its low and its high `i64` half, in that order. *)
Definition wterm : Type := (term * term)%type.

(* The operators a witness pair is defined by, and the comparisons. *)
Inductive wbinop : Type :=
| WB_add : wbinop
| WB_sub : wbinop
| WB_mul : wbinop
| WB_and : wbinop
| WB_or : wbinop
| WB_xor : wbinop.

Inductive wrelop : Type :=
| WR_eq : wrelop
| WR_ne : wrelop
| WR_ltu : wrelop
| WR_leu : wrelop
| WR_gtu : wrelop
| WR_geu : wrelop
| WR_lts : wrelop
| WR_les : wrelop
| WR_gts : wrelop
| WR_ges : wrelop.

(* Operands that are not a pair: a constant (its value modulo 2^128), and an
   `i64` or an `i32` term zero- or sign-extended. *)
Parameter W_const : Z -> wterm.
Parameter W_ext : sx -> term -> wterm.
Parameter W_ext32 : sx -> term -> wterm.

(* A comparison, an `i32` truth term, and the two atoms over a truth term. *)
Parameter W_rel : wrelop -> wterm -> wterm -> term.
Parameter W_true : term -> hassert.
Parameter W_false : term -> hassert.

(* The witness pair (last argument) is the operator's result. *)
Parameter W_def : wbinop -> wterm -> wterm -> wterm -> hassert.

(* Division as a relation on witnesses, dividend and divisor first:
   W_div_u n d q, W_rem_u n d q r, W_div_s n d q, and W_rem_s n d m r, where
   m is the quotient's unsigned magnitude. *)
Parameter W_div_u : wterm -> wterm -> wterm -> hassert.
Parameter W_rem_u : wterm -> wterm -> wterm -> wterm -> hassert.
Parameter W_div_s : wterm -> wterm -> wterm -> hassert.
Parameter W_rem_s : wterm -> wterm -> wterm -> wterm -> hassert.
