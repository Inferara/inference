From Coq Require Import List.
From Coq Require Import String.
From Coq Require Import BinNat.
From Coq Require Import ZArith.
From Wasm Require Import bytes numerics datatypes host.
From WasmVerifier Require Import Assertions Verifier Wide.

Definition Vi32 i := VAL_int32 (Wasm_int.int_of_Z i32m i).
Definition Vi64 i := VAL_int64 (Wasm_int.int_of_Z i64m i).
Definition Mt l et := {|modtab_type := {|tt_limits := l; tt_elem_type := et|}|}.
Definition Mm l := {|modmem_type := l|}.
Definition Mg mut t init := {|modglob_type := {|tg_mut := mut; tg_t := t|}; modglob_init := init|}.

Definition Mi m n d := {|
  imp_module := list_byte_of_string m;
  imp_name := list_byte_of_string n;
  imp_desc := d;
|}.

Definition Me n d := {|
  modexp_name := list_byte_of_string n;
  modexp_desc := d;
|}.

Definition Ma ofs al := {|memarg_offset := ofs; memarg_align := al|}.

Definition main : module_func := {|
  modfunc_type := 0%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_const_num (Vi32 0) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition f_inf_mul128_u : module_func := {|
  modfunc_type := 3%N;
  modfunc_locals := T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil;
  modfunc_body :=
    BI_local_get 1%N ::
    BI_const_num (Vi64 0) ::
    BI_relop T_i64 (Relop_i ROI_ne) ::
    BI_local_get 3%N ::
    BI_const_num (Vi64 0) ::
    BI_relop T_i64 (Relop_i ROI_ne) ::
    BI_binop T_i32 (Binop_i BOI_and) ::
    BI_local_set 9%N ::
    BI_local_get 0%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_set 6%N ::
    BI_local_get 0%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_set 7%N ::
    BI_local_get 0%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_get 6%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_get 7%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_get 0%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 6%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_get 7%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_set 5%N ::
    BI_local_get 0%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_local_get 3%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_set 6%N ::
    BI_local_get 0%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 3%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_set 7%N ::
    BI_local_get 0%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 3%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_get 6%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_get 7%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_get 0%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_local_get 3%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 6%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_get 7%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_const_num (Vi64 0) ::
    BI_relop T_i64 (Relop_i ROI_ne) ::
    BI_local_get 9%N ::
    BI_binop T_i32 (Binop_i BOI_or) ::
    BI_local_set 9%N ::
    BI_local_get 5%N ::
    BI_local_get 0%N ::
    BI_local_get 3%N ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_tee 8%N ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_tee 5%N ::
    BI_local_get 8%N ::
    BI_relop T_i64 (Relop_i (ROI_lt SX_U)) ::
    BI_local_get 9%N ::
    BI_binop T_i32 (Binop_i BOI_or) ::
    BI_local_set 9%N ::
    BI_local_get 1%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_set 6%N ::
    BI_local_get 1%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_set 7%N ::
    BI_local_get 1%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_get 6%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_get 7%N ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_get 1%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 6%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_get 7%N ::
    BI_const_num (Vi64 4294967295) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_const_num (Vi64 32) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_const_num (Vi64 0) ::
    BI_relop T_i64 (Relop_i ROI_ne) ::
    BI_local_get 9%N ::
    BI_binop T_i32 (Binop_i BOI_or) ::
    BI_local_set 9%N ::
    BI_local_get 5%N ::
    BI_local_get 1%N ::
    BI_local_get 2%N ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_tee 8%N ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_local_tee 5%N ::
    BI_local_get 8%N ::
    BI_relop T_i64 (Relop_i (ROI_lt SX_U)) ::
    BI_local_get 9%N ::
    BI_binop T_i32 (Binop_i BOI_or) ::
    BI_local_set 9%N ::
    BI_local_get 0%N ::
    BI_local_get 2%N ::
    BI_binop T_i64 (Binop_i BOI_mul) ::
    BI_local_set 8%N ::
    BI_local_get 4%N ::
    BI_local_get 8%N ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 4%N ::
    BI_local_get 5%N ::
    BI_store T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 9%N ::
    nil;
|}.

Definition f_inf_divmod128_u : module_func := {|
  modfunc_type := 4%N;
  modfunc_locals := T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: nil;
  modfunc_body :=
    BI_local_get 3%N ::
    BI_testop T_i64 TO_eqz ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 0) ::
    BI_relop T_i64 (Relop_i ROI_ne) ::
    BI_binop T_i32 (Binop_i BOI_and) ::
    BI_if (BT_valtype None) (
      BI_local_get 1%N ::
      BI_local_get 2%N ::
      BI_binop T_i64 (Binop_i (BOI_rem SX_U)) ::
      BI_local_set 5%N ::
      BI_local_get 1%N ::
      BI_local_get 2%N ::
      BI_binop T_i64 (Binop_i (BOI_div SX_U)) ::
      BI_local_set 1%N ::
      BI_local_get 5%N ::
      BI_testop T_i64 TO_eqz ::
      BI_if (BT_valtype None) (
        BI_local_get 0%N ::
        BI_local_get 2%N ::
        BI_binop T_i64 (Binop_i (BOI_rem SX_U)) ::
        BI_local_set 5%N ::
        BI_local_get 0%N ::
        BI_local_get 2%N ::
        BI_binop T_i64 (Binop_i (BOI_div SX_U)) ::
        BI_local_set 0%N ::
        nil) (
        BI_local_get 2%N ::
        BI_const_num (Vi64 32) ::
        BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
        BI_testop T_i64 TO_eqz ::
        BI_if (BT_valtype None) (
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 5%N ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 5%N ::
          BI_local_get 2%N ::
          BI_binop T_i64 (Binop_i (BOI_div SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 0%N ::
          BI_local_get 5%N ::
          BI_local_get 2%N ::
          BI_binop T_i64 (Binop_i (BOI_rem SX_U)) ::
          BI_local_set 5%N ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 5%N ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 5%N ::
          BI_local_get 2%N ::
          BI_binop T_i64 (Binop_i (BOI_div SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 0%N ::
          BI_local_get 5%N ::
          BI_local_get 2%N ::
          BI_binop T_i64 (Binop_i (BOI_rem SX_U)) ::
          BI_local_set 5%N ::
          nil) (
          BI_local_get 2%N ::
          BI_unop T_i64 (Unop_i UOI_clz) ::
          BI_local_set 8%N ::
          BI_local_get 5%N ::
          BI_local_get 8%N ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 1) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_const_num (Vi64 63) ::
          BI_local_get 8%N ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 5%N ::
          BI_local_get 0%N ::
          BI_local_get 8%N ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_set 0%N ::
          BI_local_get 2%N ::
          BI_local_get 8%N ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_set 2%N ::
          BI_local_get 2%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_local_set 9%N ::
          BI_local_get 2%N ::
          BI_const_num (Vi64 4294967295) ::
          BI_binop T_i64 (Binop_i BOI_and) ::
          BI_local_set 10%N ::
          BI_local_get 5%N ::
          BI_local_get 9%N ::
          BI_binop T_i64 (Binop_i (BOI_div SX_U)) ::
          BI_local_set 11%N ::
          BI_local_get 5%N ::
          BI_local_get 9%N ::
          BI_binop T_i64 (Binop_i (BOI_rem SX_U)) ::
          BI_local_set 5%N ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_testop T_i64 TO_eqz ::
          BI_local_get 11%N ::
          BI_local_get 10%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_relop T_i64 (Relop_i (ROI_gt SX_U)) ::
          BI_binop T_i32 (Binop_i BOI_and) ::
          BI_cvtop T_i64 CVO_extend T_i32 (Some SX_U) ::
          BI_local_set 12%N ::
          BI_local_get 11%N ::
          BI_local_get 12%N ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_local_set 11%N ::
          BI_local_get 5%N ::
          BI_local_get 9%N ::
          BI_local_get 12%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 5%N ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_testop T_i64 TO_eqz ::
          BI_local_get 11%N ::
          BI_local_get 10%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_relop T_i64 (Relop_i (ROI_gt SX_U)) ::
          BI_binop T_i32 (Binop_i BOI_and) ::
          BI_cvtop T_i64 CVO_extend T_i32 (Some SX_U) ::
          BI_local_set 12%N ::
          BI_local_get 11%N ::
          BI_local_get 12%N ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_local_set 11%N ::
          BI_local_get 5%N ::
          BI_local_get 9%N ::
          BI_local_get 12%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 5%N ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_get 11%N ::
          BI_local_get 10%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_local_set 5%N ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 11%N ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 0%N ::
          BI_local_get 5%N ::
          BI_local_get 9%N ::
          BI_binop T_i64 (Binop_i (BOI_div SX_U)) ::
          BI_local_set 11%N ::
          BI_local_get 5%N ::
          BI_local_get 9%N ::
          BI_binop T_i64 (Binop_i (BOI_rem SX_U)) ::
          BI_local_set 5%N ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_testop T_i64 TO_eqz ::
          BI_local_get 11%N ::
          BI_local_get 10%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_relop T_i64 (Relop_i (ROI_gt SX_U)) ::
          BI_binop T_i32 (Binop_i BOI_and) ::
          BI_cvtop T_i64 CVO_extend T_i32 (Some SX_U) ::
          BI_local_set 12%N ::
          BI_local_get 11%N ::
          BI_local_get 12%N ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_local_set 11%N ::
          BI_local_get 5%N ::
          BI_local_get 9%N ::
          BI_local_get 12%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 5%N ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_testop T_i64 TO_eqz ::
          BI_local_get 11%N ::
          BI_local_get 10%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_relop T_i64 (Relop_i (ROI_gt SX_U)) ::
          BI_binop T_i32 (Binop_i BOI_and) ::
          BI_cvtop T_i64 CVO_extend T_i32 (Some SX_U) ::
          BI_local_set 12%N ::
          BI_local_get 11%N ::
          BI_local_get 12%N ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_local_set 11%N ::
          BI_local_get 5%N ::
          BI_local_get 9%N ::
          BI_local_get 12%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 5%N ::
          BI_local_get 5%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_get 11%N ::
          BI_local_get 10%N ::
          BI_binop T_i64 (Binop_i BOI_mul) ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_local_set 5%N ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 32) ::
          BI_binop T_i64 (Binop_i BOI_shl) ::
          BI_local_get 11%N ::
          BI_binop T_i64 (Binop_i BOI_add) ::
          BI_local_set 0%N ::
          BI_local_get 5%N ::
          BI_local_get 8%N ::
          BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
          BI_local_set 5%N ::
          nil) ::
        nil) ::
      nil) (
      BI_local_get 1%N ::
      BI_local_set 5%N ::
      BI_local_get 0%N ::
      BI_local_set 1%N ::
      BI_const_num (Vi64 0) ::
      BI_local_set 0%N ::
      BI_const_num (Vi32 64) ::
      BI_local_set 7%N ::
      BI_loop (BT_valtype None) (
        BI_local_get 6%N ::
        BI_const_num (Vi64 1) ::
        BI_binop T_i64 (Binop_i BOI_shl) ::
        BI_local_get 5%N ::
        BI_const_num (Vi64 63) ::
        BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
        BI_binop T_i64 (Binop_i BOI_or) ::
        BI_local_set 6%N ::
        BI_local_get 5%N ::
        BI_const_num (Vi64 1) ::
        BI_binop T_i64 (Binop_i BOI_shl) ::
        BI_local_get 1%N ::
        BI_const_num (Vi64 63) ::
        BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
        BI_binop T_i64 (Binop_i BOI_or) ::
        BI_local_set 5%N ::
        BI_local_get 1%N ::
        BI_const_num (Vi64 1) ::
        BI_binop T_i64 (Binop_i BOI_shl) ::
        BI_local_get 0%N ::
        BI_const_num (Vi64 63) ::
        BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
        BI_binop T_i64 (Binop_i BOI_or) ::
        BI_local_set 1%N ::
        BI_local_get 0%N ::
        BI_const_num (Vi64 1) ::
        BI_binop T_i64 (Binop_i BOI_shl) ::
        BI_local_set 0%N ::
        BI_local_get 6%N ::
        BI_local_get 3%N ::
        BI_relop T_i64 (Relop_i (ROI_gt SX_U)) ::
        BI_local_get 6%N ::
        BI_local_get 3%N ::
        BI_relop T_i64 (Relop_i ROI_eq) ::
        BI_local_get 5%N ::
        BI_local_get 2%N ::
        BI_relop T_i64 (Relop_i (ROI_ge SX_U)) ::
        BI_binop T_i32 (Binop_i BOI_and) ::
        BI_binop T_i32 (Binop_i BOI_or) ::
        BI_if (BT_valtype None) (
          BI_local_get 6%N ::
          BI_local_get 3%N ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_local_get 5%N ::
          BI_local_get 2%N ::
          BI_relop T_i64 (Relop_i (ROI_lt SX_U)) ::
          BI_cvtop T_i64 CVO_extend T_i32 (Some SX_U) ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_local_set 6%N ::
          BI_local_get 5%N ::
          BI_local_get 2%N ::
          BI_binop T_i64 (Binop_i BOI_sub) ::
          BI_local_set 5%N ::
          BI_local_get 0%N ::
          BI_const_num (Vi64 1) ::
          BI_binop T_i64 (Binop_i BOI_or) ::
          BI_local_set 0%N ::
          nil) (
          nil) ::
        BI_local_get 7%N ::
        BI_const_num (Vi32 1) ::
        BI_binop T_i32 (Binop_i BOI_sub) ::
        BI_local_tee 7%N ::
        BI_br_if 0%N ::
        nil) ::
      nil) ::
    BI_local_get 4%N ::
    BI_local_get 0%N ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 4%N ::
    BI_local_get 1%N ::
    BI_store T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 4%N ::
    BI_local_get 5%N ::
    BI_store T_i64 None (Ma 16%N 3%N) ::
    BI_local_get 4%N ::
    BI_local_get 6%N ::
    BI_store T_i64 None (Ma 24%N 3%N) ::
    nil;
|}.

Definition spec_wide_fast_path : module := {|
  mod_types :=
    Tf (nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i64 :: T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil) (nil) ::
    nil;
  mod_funcs :=
    main ::
    f_inf_mul128_u ::
    f_inf_divmod128_u ::
    nil;
  mod_tables :=
    nil;
  mod_mems :=
    Mm {|lim_min := 1%N; lim_max := Some(1%N)|} ::
    nil;
  mod_globals :=
    Mg MUT_var (T_num T_i32) (    BI_const_num (Vi32 65536) ::
    nil) ::
    nil;
  mod_elems :=
    nil;
  mod_datas :=
    nil;
  mod_start := None;
  mod_imports :=
    nil;
  mod_exports :=
    Me "main" (MED_func 0%N) ::
    Me "memory" (MED_mem 0%N) ::
    Me "__stack_pointer" (MED_global 0%N) ::
    nil;
|}.

Definition spec_wide_fast_path__Repricing_hspec1 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i64)) (HA_and (HA_has_type (T_local 2%N) T_i64) (HA_and (HA_has_type (T_local 3%N) T_i64) (HA_and (HA_has_type (T_local 4%N) T_i64) (HA_and (HA_not (term_eq (T_relop T_i64 (Relop_i (ROI_le SX_U)) (T_local 3%N) (T_local 4%N)) (T_const (Vi32 0)))) (HA_and (HA_not (term_eq (T_relop T_i64 (Relop_i (ROI_le SX_U)) (T_binop T_i64 (Binop_i BOI_sub) (T_local 4%N) (T_local 3%N)) (T_const (Vi64 604800))) (T_const (Vi32 0)))) (HA_and (HA_not (term_eq (T_relop T_i64 (Relop_i (ROI_lt SX_U)) (T_local 2%N) (T_const (Vi64 4294967296))) (T_const (Vi32 0)))) (HA_and (W_true (W_rel WR_ltu (T_local 0%N, T_local 1%N) (W_const 79228162514264337593543950336))) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_mul (W_const 9) (W_ext SX_U (T_local 2%N)) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_mul (T_lvar 3, T_lvar 2) (W_ext SX_U (T_binop T_i64 (Binop_i BOI_sub) (T_local 4%N) (T_local 3%N))) (T_lvar 1, T_lvar 0)) (W_true (W_rel WR_leu (T_lvar 1, T_lvar 0) (T_local 0%N, T_local 1%N))))))))))))))))))))) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_mul (W_const 9) (W_ext SX_U (T_local 2%N)) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_mul (T_lvar 3, T_lvar 2) (W_ext SX_U (T_binop T_i64 (Binop_i BOI_sub) (T_local 4%N) (T_local 3%N))) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_sub (T_local 0%N, T_local 1%N) (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_div_u (T_lvar 3, T_lvar 2) (W_const 4294967296) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_rem_u (T_lvar 7, T_lvar 6) (W_const 4294967296) (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar 0)) (HA_and (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_mul (W_ext SX_U (T_lvar 7)) (W_const 4294967296) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_add (T_lvar 3, T_lvar 2) (W_ext32 SX_U (T_cvtop T_i32 CVO_wrap T_i64 None (T_lvar 5))) (T_lvar 1, T_lvar 0)) (W_true (W_rel WR_eq (T_lvar 1, T_lvar 0) (T_lvar 11, T_lvar 10))))))))))))) (W_true (W_rel WR_leu (T_lvar 7, T_lvar 6) (T_local 0%N, T_local 1%N))))))))))))))))))))))))))))))))).
Definition spec_wide_fast_path__Repricing_hspec2 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i64)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_div_u (T_local 0%N, T_local 1%N) (W_const 4294967296) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_mul (W_const 4294967296) (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_rem_u (T_local 0%N, T_local 1%N) (W_const 4294967296) (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_add (T_lvar 7, T_lvar 6) (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar 0)) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_true (W_rel WR_eq (T_lvar 5, T_lvar 4) (T_local 0%N, T_local 1%N))) (HA_and (W_rem_u (T_local 0%N, T_local 1%N) (W_const 4294967296) (T_lvar 3, T_lvar 2) (T_lvar 1, T_lvar 0)) (W_true (W_rel WR_ltu (T_lvar 1, T_lvar 0) (W_const 4294967296))))))))))))))))))))))))))))))))))))).
Definition spec_wide_fast_path__Repricing_specs : list hassert := (spec_wide_fast_path__Repricing_hspec1 :: spec_wide_fast_path__Repricing_hspec2 :: nil).

Section Host.
Context `{ho: host}.

Theorem valid_spec_wide_fast_path : ValidModule spec_wide_fast_path.
Proof.
  (* TODO: fill the proof *)
Admitted.

Theorem valid_spec_wide_fast_path__Repricing : ValidSpec spec_wide_fast_path spec_wide_fast_path__Repricing_specs.
Proof.
  (* TODO: fill the proof *)
Admitted.

End Host.
