Require Import List.
Require Import String.
Require Import BinNat.
Require Import ZArith.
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

Definition decode : module_func := {|
  modfunc_type := 0%N;
  modfunc_locals := T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil;
  modfunc_body :=
    BI_local_get 0%N (*sret*) ::
    BI_local_get 1%N (*h*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_const_num (Vi64 0) ::
    BI_const_num (Vi64 64) ::
    BI_const_num (Vi64 0) ::
    BI_drop ::
    BI_local_set 4%N ::
    BI_local_set 3%N ::
    BI_local_set 2%N ::
    BI_local_get 2%N ::
    BI_local_get 4%N ::
    BI_binop T_i64 (Binop_i BOI_shl) ::
    BI_const_num (Vi64 0) ::
    BI_local_get 4%N ::
    BI_const_num (Vi64 64) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_testop T_i64 TO_eqz ::
    BI_select None ::
    BI_local_get 3%N ::
    BI_local_get 4%N ::
    BI_binop T_i64 (Binop_i BOI_shl) ::
    BI_local_get 2%N ::
    BI_const_num (Vi64 1) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 4%N ::
    BI_const_num (Vi64 63) ::
    BI_binop T_i64 (Binop_i BOI_xor) ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_binop T_i64 (Binop_i BOI_or) ::
    BI_local_get 2%N ::
    BI_local_get 4%N ::
    BI_binop T_i64 (Binop_i BOI_shl) ::
    BI_local_get 4%N ::
    BI_const_num (Vi64 64) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_testop T_i64 TO_eqz ::
    BI_select None ::
    BI_local_get 1%N (*h*) ::
    BI_const_num (Vi32 8) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_const_num (Vi64 0) ::
    BI_local_set 5%N ::
    BI_local_set 4%N ::
    BI_local_get 5%N ::
    BI_binop T_i64 (Binop_i BOI_or) ::
    BI_local_set 3%N ::
    BI_local_get 4%N ::
    BI_binop T_i64 (Binop_i BOI_or) ::
    BI_local_get 3%N ::
    BI_local_set 5%N ::
    BI_local_set 4%N ::
    BI_local_tee 6%N ::
    BI_local_get 4%N ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 6%N ::
    BI_local_get 5%N ::
    BI_store T_i64 None (Ma 8%N 3%N) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition encode_ : module_func := {|
  modfunc_type := 1%N;
  modfunc_locals := T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil;
  modfunc_body :=
    BI_local_get 0%N (*sret*) ::
    BI_local_get 1%N (*n.lo*) ::
    BI_local_get 2%N (*n.hi*) ::
    BI_const_num (Vi64 64) ::
    BI_const_num (Vi64 0) ::
    BI_drop ::
    BI_local_set 5%N ::
    BI_local_set 4%N ::
    BI_local_set 3%N ::
    BI_local_get 3%N ::
    BI_local_get 5%N ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 4%N ::
    BI_const_num (Vi64 1) ::
    BI_binop T_i64 (Binop_i BOI_shl) ::
    BI_local_get 5%N ::
    BI_const_num (Vi64 63) ::
    BI_binop T_i64 (Binop_i BOI_xor) ::
    BI_binop T_i64 (Binop_i BOI_shl) ::
    BI_binop T_i64 (Binop_i BOI_or) ::
    BI_local_get 4%N ::
    BI_local_get 5%N ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_local_get 5%N ::
    BI_const_num (Vi64 64) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_testop T_i64 TO_eqz ::
    BI_select None ::
    BI_local_get 4%N ::
    BI_local_get 5%N ::
    BI_binop T_i64 (Binop_i (BOI_shr SX_U)) ::
    BI_const_num (Vi64 0) ::
    BI_local_get 5%N ::
    BI_const_num (Vi64 64) ::
    BI_binop T_i64 (Binop_i BOI_and) ::
    BI_testop T_i64 TO_eqz ::
    BI_select None ::
    BI_drop ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 0%N (*sret*) ::
    BI_const_num (Vi32 8) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 1%N (*n.lo*) ::
    BI_local_get 2%N (*n.hi*) ::
    BI_drop ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition mirror : module_func := {|
  modfunc_type := 2%N;
  modfunc_locals := T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil;
  modfunc_body :=
    BI_local_get 0%N (*sret*) ::
    BI_local_get 1%N (*n.lo*) ::
    BI_local_get 2%N (*n.hi*) ::
    BI_const_num (Vi64 (-1)) ::
    BI_binop T_i64 (Binop_i BOI_xor) ::
    BI_local_set 4%N ::
    BI_const_num (Vi64 (-1)) ::
    BI_binop T_i64 (Binop_i BOI_xor) ::
    BI_local_get 4%N ::
    BI_local_set 6%N ::
    BI_local_set 5%N ::
    BI_local_tee 7%N ::
    BI_local_get 5%N ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 7%N ::
    BI_local_get 6%N ::
    BI_store T_i64 None (Ma 8%N 3%N) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition renumber : module_func := {|
  modfunc_type := 3%N;
  modfunc_locals := T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil;
  modfunc_body :=
    BI_local_get 0%N (*sret*) ::
    BI_local_get 2%N (*seq*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 0%N 1%N) ::
    BI_local_get 0%N (*sret*) ::
    BI_const_num (Vi32 8) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 1%N (*e*) ::
    BI_const_num (Vi32 8) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_tee 7%N ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 7%N ::
    BI_load T_i64 None (Ma 8%N 3%N) ::
    BI_local_set 6%N ::
    BI_local_set 5%N ::
    BI_local_tee 7%N ::
    BI_local_get 5%N ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 7%N ::
    BI_local_get 6%N ::
    BI_store T_i64 None (Ma 8%N 3%N) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition decode_result_lo : module_func := {|
  modfunc_type := 8%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*h.whole*) ::
    BI_store T_i64 None (Ma 16%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 1%N (*h.rem*) ::
    BI_store T_i64 None (Ma 24%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition decode_result_hi : module_func := {|
  modfunc_type := 8%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*h.whole*) ::
    BI_store T_i64 None (Ma 16%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 1%N (*h.rem*) ::
    BI_store T_i64 None (Ma 24%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition encode_result_whole : module_func := {|
  modfunc_type := 8%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*n.lo*) ::
    BI_local_get 1%N (*n.hi*) ::
    BI_call 1%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition encode_result_rem : module_func := {|
  modfunc_type := 8%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*n.lo*) ::
    BI_local_get 1%N (*n.hi*) ::
    BI_call 1%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition mirror_result_lo : module_func := {|
  modfunc_type := 8%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*n.lo*) ::
    BI_local_get 1%N (*n.hi*) ::
    BI_call 2%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition mirror_result_hi : module_func := {|
  modfunc_type := 8%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*n.lo*) ::
    BI_local_get 1%N (*n.hi*) ::
    BI_call 2%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition renumber_result_seq : module_func := {|
  modfunc_type := 9%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 4%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 0%N (*e.seq*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 24%N 1%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 1%N (*e.amount.lo*) ::
    BI_store T_i64 None (Ma 32%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 2%N (*e.amount.hi*) ::
    BI_store T_i64 None (Ma 40%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 24) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 3%N (*seq*) ::
    BI_call 3%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_load T_i32 (Some (Tp_i16, SX_U)) (Ma 0%N 1%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition renumber_result_amount_lo : module_func := {|
  modfunc_type := 10%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 4%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 0%N (*e.seq*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 24%N 1%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 1%N (*e.amount.lo*) ::
    BI_store T_i64 None (Ma 32%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 2%N (*e.amount.hi*) ::
    BI_store T_i64 None (Ma 40%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 24) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 3%N (*seq*) ::
    BI_call 3%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition renumber_result_amount_hi : module_func := {|
  modfunc_type := 10%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 4%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 0%N (*e.seq*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 24%N 1%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 1%N (*e.amount.lo*) ::
    BI_store T_i64 None (Ma 32%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 2%N (*e.amount.hi*) ::
    BI_store T_i64 None (Ma 40%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 24) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 3%N (*seq*) ::
    BI_call 3%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 16%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition spec_wide_results : module := {|
  mod_types :=
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i64 :: T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i64 :: T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i64 :: T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i64 :: T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i64 :: T_num T_i64 :: nil) (T_num T_i64 :: nil) ::
    Tf (T_num T_i32 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil) (T_num T_i64 :: nil) ::
    nil;
  mod_funcs :=
    decode ::
    encode_ ::
    mirror ::
    renumber ::
    decode_result_lo ::
    decode_result_hi ::
    encode_result_whole ::
    encode_result_rem ::
    mirror_result_lo ::
    mirror_result_hi ::
    renumber_result_seq ::
    renumber_result_amount_lo ::
    renumber_result_amount_hi ::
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
    Me "memory" (MED_mem 0%N) ::
    Me "__stack_pointer" (MED_global 0%N) ::
    nil;
|}.

Definition spec_wide_results__Entries_hspec1 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i64)) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (W_rel WR_lts (T_app 8 ((T_local 0%N) :: (T_local 1%N) :: nil), T_app 9 ((T_local 0%N) :: (T_local 1%N) :: nil)) (W_const 0)) (W_rel WR_ges (T_local 0%N, T_local 1%N) (W_const 0))) (T_const (Vi32 0)))) (HA_and (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_ex (HA_and (HA_has_type (T_lvar 0) T_i64) (HA_and (W_def WB_add (T_app 8 ((T_local 0%N) :: (T_local 1%N) :: nil), T_app 9 ((T_local 0%N) :: (T_local 1%N) :: nil)) (T_local 0%N, T_local 1%N) (T_lvar 1, T_lvar 0)) (W_true (W_rel WR_eq (T_lvar 1, T_lvar 0) (W_const 340282366920938463463374607431768211455)))))))) (W_true (W_rel WR_eq (T_app 8 ((T_app 8 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 9 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil), T_app 9 ((T_app 8 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 9 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil)) (T_local 0%N, T_local 1%N))))).
Definition spec_wide_results__Entries_hspec2 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 0%N) (T_const (Vi32 65536))) (T_const (Vi32 0))))) (HA_and (HA_and (HA_has_type (T_local 1%N) T_i64) (HA_has_type (T_local 2%N) T_i64)) (HA_and (HA_has_type (T_local 3%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 3%N) (T_const (Vi32 65536))) (T_const (Vi32 0))))))) (HA_and (W_true (W_rel WR_eq (T_app 11 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: nil), T_app 12 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: nil)) (T_local 1%N, T_local 2%N))) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_app 10 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: nil)) (T_local 3%N)) (T_const (Vi32 0)))) (W_true (W_rel WR_eq (T_app 8 ((T_app 11 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: nil)) :: (T_app 12 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: nil)) :: nil), T_app 9 ((T_app 11 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: nil)) :: (T_app 12 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: nil)) :: nil)) (T_app 8 ((T_local 1%N) :: (T_local 2%N) :: nil), T_app 9 ((T_local 1%N) :: (T_local 2%N) :: nil)))))).
Definition spec_wide_results__Entries_specs : list hassert := (spec_wide_results__Entries_hspec1 :: spec_wide_results__Entries_hspec2 :: nil).

Definition spec_wide_results__Heads_hspec1 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i64)) (HA_and (term_eq (T_app 6 ((T_app 4 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 5 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil)) (T_local 0%N)) (term_eq (T_app 7 ((T_app 4 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 5 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil)) (T_local 1%N))).
Definition spec_wide_results__Heads_hspec2 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i64)) (HA_and (HA_app_ok 4 ((T_app 6 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 7 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil)) (HA_and (W_true (W_rel WR_eq (T_app 4 ((T_app 6 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 7 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil), T_app 5 ((T_app 6 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 7 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil)) (T_local 0%N, T_local 1%N))) (HA_not (term_eq (T_relop T_i64 (Relop_i ROI_eq) (T_app 4 ((T_app 6 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 7 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil)) (T_app 7 ((T_local 0%N) :: (T_local 1%N) :: nil))) (T_const (Vi32 0)))))).
Definition spec_wide_results__Heads_specs : list hassert := (spec_wide_results__Heads_hspec1 :: spec_wide_results__Heads_hspec2 :: nil).

Section Host.
Context `{ho: host}.

Theorem valid_spec_wide_results : ValidModule spec_wide_results.
Proof.
  (* TODO: fill the proof *)
Admitted.

Theorem valid_spec_wide_results__Entries : ValidSpec spec_wide_results spec_wide_results__Entries_specs.
Proof.
  (* TODO: fill the proof *)
Admitted.

Theorem valid_spec_wide_results__Heads : ValidSpec spec_wide_results spec_wide_results__Heads_specs.
Proof.
  (* TODO: fill the proof *)
Admitted.

End Host.
