(* The two 128-bit multiply routines as proof mode prints them: the bodies the
   wasm-verifier specifications of `__inf_mul128_u` and `__inf_mul128_s` are
   stated over (its `theories/WideMulRoutines.v`). Everything from
   `modfunc_locals` on must stay equal to what the compiler prints; the
   `modfunc_type` index is the module's own and is not compared.
   Checked by `tests/src/codegen/wasm/wide_runtime.rs`. *)

Definition f_inf_mul128_u : module_func := {|
  modfunc_type := 2%N;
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

Definition f_inf_mul128_s : module_func := {|
  modfunc_type := 2%N;
  modfunc_locals := T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: T_num T_i32 :: nil;
  modfunc_body :=
    BI_local_get 1%N ::
    BI_local_get 3%N ::
    BI_binop T_i64 (Binop_i BOI_xor) ::
    BI_const_num (Vi64 0) ::
    BI_relop T_i64 (Relop_i (ROI_lt SX_S)) ::
    BI_local_set 10%N ::
    BI_local_get 1%N ::
    BI_const_num (Vi64 0) ::
    BI_relop T_i64 (Relop_i (ROI_lt SX_S)) ::
    BI_if (BT_valtype None) (
      BI_const_num (Vi64 0) ::
      BI_local_get 1%N ::
      BI_binop T_i64 (Binop_i BOI_sub) ::
      BI_local_get 0%N ::
      BI_const_num (Vi64 0) ::
      BI_relop T_i64 (Relop_i ROI_ne) ::
      BI_cvtop T_i64 CVO_extend T_i32 (Some SX_U) ::
      BI_binop T_i64 (Binop_i BOI_sub) ::
      BI_local_set 1%N ::
      BI_const_num (Vi64 0) ::
      BI_local_get 0%N ::
      BI_binop T_i64 (Binop_i BOI_sub) ::
      BI_local_set 0%N ::
      nil) (
      nil) ::
    BI_local_get 3%N ::
    BI_const_num (Vi64 0) ::
    BI_relop T_i64 (Relop_i (ROI_lt SX_S)) ::
    BI_if (BT_valtype None) (
      BI_const_num (Vi64 0) ::
      BI_local_get 3%N ::
      BI_binop T_i64 (Binop_i BOI_sub) ::
      BI_local_get 2%N ::
      BI_const_num (Vi64 0) ::
      BI_relop T_i64 (Relop_i ROI_ne) ::
      BI_cvtop T_i64 CVO_extend T_i32 (Some SX_U) ::
      BI_binop T_i64 (Binop_i BOI_sub) ::
      BI_local_set 3%N ::
      BI_const_num (Vi64 0) ::
      BI_local_get 2%N ::
      BI_binop T_i64 (Binop_i BOI_sub) ::
      BI_local_set 2%N ::
      nil) (
      nil) ::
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
    BI_local_get 5%N ::
    BI_const_num (Vi64 0) ::
    BI_relop T_i64 (Relop_i (ROI_lt SX_S)) ::
    BI_local_get 10%N ::
    BI_local_get 8%N ::
    BI_local_get 5%N ::
    BI_const_num (Vi64 (-9223372036854775808)) ::
    BI_binop T_i64 (Binop_i BOI_xor) ::
    BI_binop T_i64 (Binop_i BOI_or) ::
    BI_testop T_i64 TO_eqz ::
    BI_binop T_i32 (Binop_i BOI_and) ::
    BI_testop T_i32 TO_eqz ::
    BI_binop T_i32 (Binop_i BOI_and) ::
    BI_local_get 9%N ::
    BI_binop T_i32 (Binop_i BOI_or) ::
    BI_local_set 9%N ::
    BI_local_get 10%N ::
    BI_if (BT_valtype None) (
      BI_const_num (Vi64 0) ::
      BI_local_get 5%N ::
      BI_binop T_i64 (Binop_i BOI_sub) ::
      BI_local_get 8%N ::
      BI_const_num (Vi64 0) ::
      BI_relop T_i64 (Relop_i ROI_ne) ::
      BI_cvtop T_i64 CVO_extend T_i32 (Some SX_U) ::
      BI_binop T_i64 (Binop_i BOI_sub) ::
      BI_local_set 5%N ::
      BI_const_num (Vi64 0) ::
      BI_local_get 8%N ::
      BI_binop T_i64 (Binop_i BOI_sub) ::
      BI_local_set 8%N ::
      nil) (
      nil) ::
    BI_local_get 4%N ::
    BI_local_get 8%N ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 4%N ::
    BI_local_get 5%N ::
    BI_store T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 9%N ::
    nil;
|}.
