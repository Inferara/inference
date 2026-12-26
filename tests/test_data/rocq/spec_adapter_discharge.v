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

Definition revise : module_func := {|
  modfunc_type := 0%N;
  modfunc_locals := T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: nil;
  modfunc_body :=
    BI_local_get 0%N (*sret*) ::
    BI_local_get 2%N (*e*) ::
    BI_local_tee 8%N ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 8%N ::
    BI_load T_i64 None (Ma 8%N 3%N) ::
    BI_local_set 7%N ::
    BI_local_set 6%N ::
    BI_local_tee 8%N ::
    BI_local_get 6%N ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 8%N ::
    BI_local_get 7%N ::
    BI_store T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 0%N (*sret*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 2%N (*e*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 None (Ma 0%N 2%N) ::
    BI_store T_i32 None (Ma 0%N 2%N) ::
    BI_local_get 0%N (*sret*) ::
    BI_const_num (Vi32 20) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 1%N (*level*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 0%N 1%N) ::
    BI_local_get 0%N (*sret*) ::
    BI_const_num (Vi32 22) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 3%N (*kind*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 0%N 0%N) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition below : module_func := {|
  modfunc_type := 1%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_local_get 0%N (*a*) ::
    BI_const_num (Vi32 20) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 (Some (Tp_i16, SX_S)) (Ma 0%N 1%N) ::
    BI_local_get 1%N (*b*) ::
    BI_const_num (Vi32 20) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 (Some (Tp_i16, SX_S)) (Ma 0%N 1%N) ::
    BI_relop T_i32 (Relop_i (ROI_lt SX_S)) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition note : module_func := {|
  modfunc_type := 2%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_return ::
    nil;
|}.

Definition revise_result_amount_lo : module_func := {|
  modfunc_type := 7%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 7%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 1%N (*e.amount.lo*) ::
    BI_store T_i64 None (Ma 24%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 2%N (*e.amount.hi*) ::
    BI_store T_i64 None (Ma 32%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 3%N (*e.delta*) ::
    BI_store T_i32 None (Ma 40%N 2%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 4%N (*e.level*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 44%N 1%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 5%N (*e.kind*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 46%N 0%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 0%N (*level*) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 24) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 6%N (*kind*) ::
    BI_call 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition revise_result_amount_hi : module_func := {|
  modfunc_type := 7%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 7%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 1%N (*e.amount.lo*) ::
    BI_store T_i64 None (Ma 24%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 2%N (*e.amount.hi*) ::
    BI_store T_i64 None (Ma 32%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 3%N (*e.delta*) ::
    BI_store T_i32 None (Ma 40%N 2%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 4%N (*e.level*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 44%N 1%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 5%N (*e.kind*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 46%N 0%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 0%N (*level*) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 24) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 6%N (*kind*) ::
    BI_call 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition revise_result_delta : module_func := {|
  modfunc_type := 8%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 7%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 1%N (*e.amount.lo*) ::
    BI_store T_i64 None (Ma 24%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 2%N (*e.amount.hi*) ::
    BI_store T_i64 None (Ma 32%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 3%N (*e.delta*) ::
    BI_store T_i32 None (Ma 40%N 2%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 4%N (*e.level*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 44%N 1%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 5%N (*e.kind*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 46%N 0%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 0%N (*level*) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 24) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 6%N (*kind*) ::
    BI_call 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_load T_i32 None (Ma 16%N 2%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition revise_result_level : module_func := {|
  modfunc_type := 8%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 7%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 1%N (*e.amount.lo*) ::
    BI_store T_i64 None (Ma 24%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 2%N (*e.amount.hi*) ::
    BI_store T_i64 None (Ma 32%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 3%N (*e.delta*) ::
    BI_store T_i32 None (Ma 40%N 2%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 4%N (*e.level*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 44%N 1%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 5%N (*e.kind*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 46%N 0%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 0%N (*level*) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 24) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 6%N (*kind*) ::
    BI_call 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_load T_i32 (Some (Tp_i16, SX_S)) (Ma 20%N 1%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition revise_result_kind : module_func := {|
  modfunc_type := 8%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 7%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 1%N (*e.amount.lo*) ::
    BI_store T_i64 None (Ma 24%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 2%N (*e.amount.hi*) ::
    BI_store T_i64 None (Ma 32%N 3%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 3%N (*e.delta*) ::
    BI_store T_i32 None (Ma 40%N 2%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 4%N (*e.level*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 44%N 1%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 5%N (*e.kind*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 46%N 0%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_local_get 0%N (*level*) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 24) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 6%N (*kind*) ::
    BI_call 0%N ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_load T_i32 (Some (Tp_i8, SX_U)) (Ma 22%N 0%N) ::
    BI_local_get 7%N (*__frame_ptr*) ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition below_result : module_func := {|
  modfunc_type := 9%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 10%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 0%N (*a.amount.lo*) ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 1%N (*a.amount.hi*) ::
    BI_store T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 2%N (*a.delta*) ::
    BI_store T_i32 None (Ma 16%N 2%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 3%N (*a.level*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 20%N 1%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 4%N (*a.kind*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 22%N 0%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 5%N (*b.amount.lo*) ::
    BI_store T_i64 None (Ma 24%N 3%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 6%N (*b.amount.hi*) ::
    BI_store T_i64 None (Ma 32%N 3%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 7%N (*b.delta*) ::
    BI_store T_i32 None (Ma 40%N 2%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 8%N (*b.level*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 44%N 1%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_local_get 9%N (*b.kind*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 46%N 0%N) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_const_num (Vi32 0) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_const_num (Vi32 24) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 1%N ::
    BI_local_get 10%N (*__frame_ptr*) ::
    BI_const_num (Vi32 48) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition note_call : module_func := {|
  modfunc_type := 10%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 5%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 5%N (*__frame_ptr*) ::
    BI_local_get 0%N (*e.amount.lo*) ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 5%N (*__frame_ptr*) ::
    BI_local_get 1%N (*e.amount.hi*) ::
    BI_store T_i64 None (Ma 8%N 3%N) ::
    BI_local_get 5%N (*__frame_ptr*) ::
    BI_local_get 2%N (*e.delta*) ::
    BI_store T_i32 None (Ma 16%N 2%N) ::
    BI_local_get 5%N (*__frame_ptr*) ::
    BI_local_get 3%N (*e.level*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 20%N 1%N) ::
    BI_local_get 5%N (*__frame_ptr*) ::
    BI_local_get 4%N (*e.kind*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 22%N 0%N) ::
    BI_local_get 5%N (*__frame_ptr*) ::
    BI_const_num (Vi32 0) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 2%N ::
    BI_local_get 5%N (*__frame_ptr*) ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition spec_adapter_discharge : module := {|
  mod_types :=
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (T_num T_i64 :: nil) ::
    Tf (T_num T_i32 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i64 :: T_num T_i64 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    nil;
  mod_funcs :=
    revise ::
    below ::
    note ::
    revise_result_amount_lo ::
    revise_result_amount_hi ::
    revise_result_delta ::
    revise_result_level ::
    revise_result_kind ::
    below_result ::
    note_call ::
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

Definition spec_adapter_discharge__AdapterDischarge_hspec1 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 0%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))) (HA_and (HA_and (HA_has_type (T_local 1%N) T_i64) (HA_has_type (T_local 2%N) T_i64)) (HA_and (HA_has_type (T_local 3%N) T_i32) (HA_and (HA_and (HA_has_type (T_local 4%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 4%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 4%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))) (HA_and (HA_and (HA_has_type (T_local 5%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 5%N) (T_const (Vi32 256))) (T_const (Vi32 0))))) (HA_and (HA_has_type (T_local 6%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 6%N) (T_const (Vi32 256))) (T_const (Vi32 0)))))))))) (HA_and (W_true (W_rel WR_eq (T_app 3 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 5%N) :: (T_local 6%N) :: nil), T_app 4 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 5%N) :: (T_local 6%N) :: nil)) (T_local 1%N, T_local 2%N))) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_app 5 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 5%N) :: (T_local 6%N) :: nil)) (T_local 3%N)) (T_const (Vi32 0)))) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_app 6 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 5%N) :: (T_local 6%N) :: nil)) (T_local 0%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_app 7 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 5%N) :: (T_local 6%N) :: nil)) (T_local 6%N)) (T_const (Vi32 0))))))).
Definition spec_adapter_discharge__AdapterDischarge_hspec2 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i64)) (HA_and (HA_has_type (T_local 2%N) T_i32) (HA_and (HA_and (HA_has_type (T_local 3%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 3%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 3%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))) (HA_and (HA_has_type (T_local 4%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 4%N) (T_const (Vi32 256))) (T_const (Vi32 0)))))))) (term_eq (T_app 8 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: nil)) (T_const (Vi32 0))).
Definition spec_adapter_discharge__AdapterDischarge_hspec3 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i64)) (HA_and (HA_has_type (T_local 2%N) T_i32) (HA_and (HA_and (HA_has_type (T_local 3%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 3%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 3%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))) (HA_and (HA_and (HA_has_type (T_local 4%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 4%N) (T_const (Vi32 256))) (T_const (Vi32 0))))) (HA_and (HA_has_type (T_local 5%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 5%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 5%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))))))) (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_app 8 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_app 3 ((T_local 5%N) :: (T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 4%N) :: nil)) :: (T_app 4 ((T_local 5%N) :: (T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 4%N) :: nil)) :: (T_app 5 ((T_local 5%N) :: (T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 4%N) :: nil)) :: (T_app 6 ((T_local 5%N) :: (T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 4%N) :: nil)) :: (T_app 7 ((T_local 5%N) :: (T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: (T_local 4%N) :: nil)) :: nil)) (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 3%N) (T_local 5%N))) (T_const (Vi32 0)))).
Definition spec_adapter_discharge__AdapterDischarge_hspec4 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i64)) (HA_and (HA_has_type (T_local 2%N) T_i32) (HA_and (HA_and (HA_has_type (T_local 3%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 3%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 3%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))) (HA_and (HA_has_type (T_local 4%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 4%N) (T_const (Vi32 256))) (T_const (Vi32 0)))))))) (HA_app_ok 9 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: (T_local 4%N) :: nil)).
Definition spec_adapter_discharge__AdapterDischarge_specs : list hassert := (spec_adapter_discharge__AdapterDischarge_hspec1 :: spec_adapter_discharge__AdapterDischarge_hspec2 :: spec_adapter_discharge__AdapterDischarge_hspec3 :: spec_adapter_discharge__AdapterDischarge_hspec4 :: nil).

Section Host.
Context `{ho: host}.

Theorem valid_spec_adapter_discharge : ValidModule spec_adapter_discharge.
Proof.
  (* TODO: fill the proof *)
Admitted.

Theorem valid_spec_adapter_discharge__AdapterDischarge : ValidSpec spec_adapter_discharge spec_adapter_discharge__AdapterDischarge_specs.
Proof.
  (* TODO: fill the proof *)
Admitted.

End Host.
