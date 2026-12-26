Require Import List.
Require Import String.
Require Import BinNat.
Require Import ZArith.
From Wasm Require Import bytes numerics datatypes host.
From WasmVerifier Require Import Assertions Verifier.
Local Delimit Scope Z_scope with Zst.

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

Definition older : module_func := {|
  modfunc_type := 0%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_local_get 0%N (*h*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 1%N (*now*) ::
    BI_relop T_i64 (Relop_i (ROI_lt SX_U)) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition usable : module_func := {|
  modfunc_type := 1%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_local_get 1%N (*r*) ::
    BI_const_num (Vi32 4) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 (Some (Tp_i8, SX_U)) (Ma 0%N 0%N) ::
    BI_if (BT_valtype (Some (T_num T_i32))) (
      BI_local_get 1%N ::
      BI_const_num (Vi32 2) ::
      BI_binop T_i32 (Binop_i BOI_add) ::
      BI_load T_i32 (Some (Tp_i16, SX_S)) (Ma 0%N 1%N) ::
      BI_local_get 0%N ::
      BI_relop T_i32 (Relop_i (ROI_lt SX_S)) ::
      nil) (
      BI_const_num (Vi32 0) ::
      nil) ::
    BI_if (BT_valtype (Some (T_num T_i32))) (
      BI_local_get 1%N ::
      BI_load T_i32 (Some (Tp_i8, SX_U)) (Ma 0%N 0%N) ::
      BI_const_num (Vi32 0) ::
      BI_relop T_i32 (Relop_i ROI_ne) ::
      nil) (
      BI_const_num (Vi32 0) ::
      nil) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition note : module_func := {|
  modfunc_type := 2%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_local_get 0%N (*r*) ::
    BI_const_num (Vi32 4) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 (Some (Tp_i8, SX_U)) (Ma 0%N 0%N) ::
    BI_if (BT_valtype None) (
      BI_return ::
      nil) (
      nil) ::
    nil;
|}.

Definition largest : module_func := {|
  modfunc_type := 3%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_local_get 0%N (*a*) ::
    BI_load T_i32 None (Ma 0%N 2%N) ::
    BI_local_set 1%N (*m*) ::
    BI_local_get 0%N (*a*) ::
    BI_const_num (Vi32 4) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 None (Ma 0%N 2%N) ::
    BI_local_get 1%N (*m*) ::
    BI_relop T_i32 (Relop_i (ROI_gt SX_S)) ::
    BI_if (BT_valtype None) (
      BI_local_get 0%N ::
      BI_const_num (Vi32 4) ::
      BI_binop T_i32 (Binop_i BOI_add) ::
      BI_load T_i32 None (Ma 0%N 2%N) ::
      BI_local_set 1%N ::
      nil) (
      nil) ::
    BI_local_get 0%N (*a*) ::
    BI_const_num (Vi32 8) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 None (Ma 0%N 2%N) ::
    BI_local_get 1%N (*m*) ::
    BI_relop T_i32 (Relop_i (ROI_gt SX_S)) ::
    BI_if (BT_valtype None) (
      BI_local_get 0%N ::
      BI_const_num (Vi32 8) ::
      BI_binop T_i32 (Binop_i BOI_add) ::
      BI_load T_i32 None (Ma 0%N 2%N) ::
      BI_local_set 1%N ::
      nil) (
      nil) ::
    BI_local_get 1%N (*m*) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition width : module_func := {|
  modfunc_type := 4%N;
  modfunc_locals := T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil;
  modfunc_body :=
    BI_local_get 0%N (*ends*) ::
    BI_const_num (Vi32 4) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 None (Ma 0%N 2%N) ::
    BI_local_get 0%N (*ends*) ::
    BI_load T_i32 None (Ma 0%N 2%N) ::
    BI_local_set 2%N ::
    BI_local_tee 1%N ::
    BI_local_get 2%N ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 3%N ::
    BI_local_get 1%N ::
    BI_relop T_i32 (Relop_i (ROI_lt SX_S)) ::
    BI_local_get 2%N ::
    BI_const_num (Vi32 0) ::
    BI_relop T_i32 (Relop_i (ROI_gt SX_S)) ::
    BI_relop T_i32 (Relop_i ROI_ne) ::
    BI_if (BT_valtype None) (
      BI_unreachable ::
      nil) (
      nil) ::
    BI_local_get 3%N ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition Head_same : module_func := {|
  modfunc_type := 5%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_local_get 0%N (*a*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 1%N (*b*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_relop T_i64 (Relop_i ROI_eq) ::
    BI_if (BT_valtype (Some (T_num T_i32))) (
      BI_local_get 0%N ::
      BI_const_num (Vi32 8) ::
      BI_binop T_i32 (Binop_i BOI_add) ::
      BI_load T_i32 None (Ma 0%N 2%N) ::
      BI_local_get 1%N ::
      BI_const_num (Vi32 8) ::
      BI_binop T_i32 (Binop_i BOI_add) ::
      BI_load T_i32 None (Ma 0%N 2%N) ::
      BI_relop T_i32 (Relop_i ROI_eq) ::
      nil) (
      BI_const_num (Vi32 0) ::
      nil) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition older_result : module_func := {|
  modfunc_type := 17%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 3%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 0%N (*h.whole*) ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 1%N (*h.rem*) ::
    BI_store T_i32 None (Ma 8%N 2%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 0) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 2%N (*now*) ::
    BI_call 0%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition usable_result : module_func := {|
  modfunc_type := 18%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 4%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 1%N (*r.channel*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 0%N 0%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 2%N (*r.offset*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 2%N 1%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 3%N (*r.live*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 4%N 0%N) ::
    BI_local_get 0%N (*limit*) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 0) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 1%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition note_call : module_func := {|
  modfunc_type := 11%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 3%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 0%N (*r.channel*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 0%N 0%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 1%N (*r.offset*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 2%N 1%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 2%N (*r.live*) ::
    BI_store T_i32 (Some Tp_i8) (Ma 4%N 0%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 0) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 2%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition largest_result : module_func := {|
  modfunc_type := 19%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 3%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 0%N (*a.0*) ::
    BI_store T_i32 None (Ma 0%N 2%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 1%N (*a.1*) ::
    BI_store T_i32 None (Ma 4%N 2%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 2%N (*a.2*) ::
    BI_store T_i32 None (Ma 8%N 2%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 0) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 3%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition width_result : module_func := {|
  modfunc_type := 1%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*ends.0*) ::
    BI_store T_i32 None (Ma 0%N 2%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 1%N (*ends.1*) ::
    BI_store T_i32 None (Ma 4%N 2%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 0) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 4%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition Head_same_result : module_func := {|
  modfunc_type := 20%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 4%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 0%N (*a.whole*) ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 1%N (*a.rem*) ::
    BI_store T_i32 None (Ma 8%N 2%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 2%N (*b.whole*) ::
    BI_store T_i64 None (Ma 16%N 3%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_local_get 3%N (*b.rem*) ::
    BI_store T_i32 None (Ma 24%N 2%N) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 0) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 5%N ::
    BI_local_get 4%N (*__frame_ptr*) ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition spec_aggregate_arguments : module := {|
  mod_types :=
    Tf (T_num T_i32 :: T_num T_i64 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i64 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i64 :: T_num T_i32 :: T_num T_i64 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i64 :: T_num T_i32 :: T_num T_i64 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    nil;
  mod_funcs :=
    older ::
    usable ::
    note ::
    largest ::
    width ::
    Head_same ::
    older_result ::
    usable_result ::
    note_call ::
    largest_result ::
    width_result ::
    Head_same_result ::
    nil;
  mod_tables :=
    nil;
  mod_mems :=
    Mm {|lim_min := 1%N; lim_max := Some(1%N)|} ::
    nil;
  mod_globals :=
    Mg MUT_var (T_num T_i32) (    BI_const_num (Vi32 65488) ::
    nil) ::
    nil;
  mod_elems :=
    nil;
  mod_datas :=
    {|
    moddata_init := (encode 10%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 3%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 1%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 2%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 3%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 4%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 9%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 5%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: (encode 0%Zst) :: nil;
    moddata_mode := MD_active 0%N (    BI_const_num (Vi32 65488) ::
    nil);
|} ::
    nil;
  mod_start := None;
  mod_imports :=
    nil;
  mod_exports :=
    Me "memory" (MED_mem 0%N) ::
    Me "__stack_pointer" (MED_global 0%N) ::
    nil;
|}.

Definition spec_aggregate_arguments__Heads_hspec1 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i32)) (term_eq (T_app 6 ((T_local 0%N) :: (T_local 1%N) :: (T_local 0%N) :: nil)) (T_const (Vi32 0))).
Definition spec_aggregate_arguments__Heads_hspec2 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i32)) (HA_not (term_eq (T_app 11 ((T_local 0%N) :: (T_local 1%N) :: (T_local 0%N) :: (T_local 1%N) :: nil)) (T_const (Vi32 0)))).
Definition spec_aggregate_arguments__Heads_hspec3 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_not (term_eq (T_relop T_i64 (Relop_i (ROI_gt SX_U)) (T_local 0%N) (T_const (Vi64 10))) (T_const (Vi32 0))))) (HA_not (term_eq (T_app 6 ((T_const (Vi64 10)) :: (T_const (Vi32 3)) :: (T_local 0%N) :: nil)) (T_const (Vi32 0)))).
Definition spec_aggregate_arguments__Heads_specs : list hassert := (spec_aggregate_arguments__Heads_hspec1 :: spec_aggregate_arguments__Heads_hspec2 :: spec_aggregate_arguments__Heads_hspec3 :: nil).

Definition spec_aggregate_arguments__Levels_hspec1 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_and (HA_has_type (T_local 1%N) T_i32) (HA_has_type (T_local 2%N) T_i32))) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_ge SX_S)) (T_app 9 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: nil)) (T_local 0%N)) (T_const (Vi32 0)))) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_ge SX_S)) (T_app 9 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: nil)) (T_local 1%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_ge SX_S)) (T_app 9 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: nil)) (T_local 2%N)) (T_const (Vi32 0)))))).
Definition spec_aggregate_arguments__Levels_hspec2 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 0%N) (T_const (Vi32 256))) (T_const (Vi32 0))))) (HA_and (HA_has_type (T_local 1%N) T_i32) (HA_and (HA_has_type (T_local 2%N) T_i32) (HA_has_type (T_local 3%N) T_i32)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_ge SX_S)) (T_app 9 ((T_local 1%N) :: (T_local 2%N) :: (T_local 3%N) :: nil)) (T_local 3%N)) (T_const (Vi32 0)))).
Definition spec_aggregate_arguments__Levels_hspec3 : hassert :=
  HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_app 9 ((T_const (Vi32 4)) :: (T_const (Vi32 9)) :: (T_const (Vi32 5)) :: nil)) (T_const (Vi32 9))) (T_const (Vi32 0))).
Definition spec_aggregate_arguments__Levels_hspec4 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_and (HA_has_type (T_local 1%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_ge SX_S)) (T_local 0%N) (T_const (Vi32 0))) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_local 0%N) (T_local 1%N)) (T_const (Vi32 0))))))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_ge SX_S)) (T_app 10 ((T_local 0%N) :: (T_local 1%N) :: nil)) (T_const (Vi32 0))) (T_const (Vi32 0)))).
Definition spec_aggregate_arguments__Levels_specs : list hassert := (spec_aggregate_arguments__Levels_hspec1 :: spec_aggregate_arguments__Levels_hspec2 :: spec_aggregate_arguments__Levels_hspec3 :: spec_aggregate_arguments__Levels_hspec4 :: nil).

Definition spec_aggregate_arguments__Readings_hspec1 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 0%N) (T_const (Vi32 256))) (T_const (Vi32 0))))) (HA_and (HA_and (HA_has_type (T_local 1%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 1%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 1%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))) (HA_and (HA_and (HA_has_type (T_local 2%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 2%N) (T_const (Vi32 2))) (T_const (Vi32 0))))) (HA_and (HA_and (HA_has_type (T_local 3%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 3%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 3%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))) (term_eq (T_local 2%N) (T_const (Vi32 0))))))) (term_eq (T_app 7 ((T_local 3%N) :: (T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: nil)) (T_const (Vi32 0))).
Definition spec_aggregate_arguments__Readings_hspec2 : hassert :=
  HA_not (term_eq (T_app 7 ((T_const (Vi32 0)) :: (T_const (Vi32 200)) :: (T_const (Vi32 (-7))) :: (T_const (Vi32 1)) :: nil)) (T_const (Vi32 0))).
Definition spec_aggregate_arguments__Readings_hspec3 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 0%N) (T_const (Vi32 256))) (T_const (Vi32 0))))) (HA_and (HA_and (HA_has_type (T_local 1%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 1%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 1%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))) (HA_and (HA_has_type (T_local 2%N) T_i32) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_U)) (T_local 2%N) (T_const (Vi32 2))) (T_const (Vi32 0))))))) (HA_app_ok 8 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: nil)).
Definition spec_aggregate_arguments__Readings_hspec4 : hassert :=
  HA_not (term_eq (T_app 6 ((T_const (Vi64 1)) :: (T_const (Vi32 0)) :: (T_const (Vi64 2)) :: nil)) (T_const (Vi32 0))).
Definition spec_aggregate_arguments__Readings_specs : list hassert := (spec_aggregate_arguments__Readings_hspec1 :: spec_aggregate_arguments__Readings_hspec2 :: spec_aggregate_arguments__Readings_hspec3 :: spec_aggregate_arguments__Readings_hspec4 :: nil).

Section Host.
Context `{ho: host}.

Theorem valid_spec_aggregate_arguments : ValidModule spec_aggregate_arguments.
Proof.
  (* TODO: fill the proof *)
Admitted.

Theorem valid_spec_aggregate_arguments__Heads : ValidSpec spec_aggregate_arguments spec_aggregate_arguments__Heads_specs.
Proof.
  (* TODO: fill the proof *)
Admitted.

Theorem valid_spec_aggregate_arguments__Levels : ValidSpec spec_aggregate_arguments spec_aggregate_arguments__Levels_specs.
Proof.
  (* TODO: fill the proof *)
Admitted.

Theorem valid_spec_aggregate_arguments__Readings : ValidSpec spec_aggregate_arguments spec_aggregate_arguments__Readings_specs.
Proof.
  (* TODO: fill the proof *)
Admitted.

End Host.
