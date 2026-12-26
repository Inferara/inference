Require Import List.
Require Import String.
Require Import BinNat.
Require Import ZArith.
From Wasm Require Import bytes numerics datatypes host.
From WasmVerifier Require Import Assertions Verifier.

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

Definition encode_ : module_func := {|
  modfunc_type := 0%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_local_get 0%N (*sret*) ::
    BI_local_get 1%N (*whole*) ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 0%N (*sret*) ::
    BI_const_num (Vi32 8) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 2%N (*rem*) ::
    BI_store T_i32 None (Ma 0%N 2%N) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition advance : module_func := {|
  modfunc_type := 1%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_local_get 0%N (*sret*) ::
    BI_local_get 1%N (*h*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 2%N (*x*) ::
    BI_binop T_i64 (Binop_i BOI_add) ::
    BI_store T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 0%N (*sret*) ::
    BI_const_num (Vi32 8) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 1%N (*h*) ::
    BI_const_num (Vi32 8) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 None (Ma 0%N 2%N) ::
    BI_store T_i32 None (Ma 0%N 2%N) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition swap : module_func := {|
  modfunc_type := 2%N;
  modfunc_locals := nil;
  modfunc_body :=
    BI_local_get 0%N (*sret*) ::
    BI_local_get 1%N (*a*) ::
    BI_const_num (Vi32 2) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_load T_i32 (Some (Tp_i16, SX_S)) (Ma 0%N 1%N) ::
    BI_store T_i32 (Some Tp_i16) (Ma 0%N 1%N) ::
    BI_local_get 0%N (*sret*) ::
    BI_const_num (Vi32 2) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 1%N (*a*) ::
    BI_load T_i32 (Some (Tp_i16, SX_S)) (Ma 0%N 1%N) ::
    BI_store T_i32 (Some Tp_i16) (Ma 0%N 1%N) ::
    BI_return ::
    BI_unreachable ::
    nil;
|}.

Definition older : module_func := {|
  modfunc_type := 3%N;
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
    BI_local_get 0%N (*whole*) ::
    BI_local_get 1%N (*rem*) ::
    BI_call 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition encode_result_rem : module_func := {|
  modfunc_type := 9%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*whole*) ::
    BI_local_get 1%N (*rem*) ::
    BI_call 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i32 None (Ma 8%N 2%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition advance_result_whole : module_func := {|
  modfunc_type := 10%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 3%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 0%N (*h.whole*) ::
    BI_store T_i64 None (Ma 16%N 3%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 1%N (*h.rem*) ::
    BI_store T_i32 None (Ma 24%N 2%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 2%N (*x*) ::
    BI_call 1%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_load T_i64 None (Ma 0%N 3%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition advance_result_rem : module_func := {|
  modfunc_type := 11%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 3%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 0%N (*h.whole*) ::
    BI_store T_i64 None (Ma 16%N 3%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 1%N (*h.rem*) ::
    BI_store T_i32 None (Ma 24%N 2%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_local_get 2%N (*x*) ::
    BI_call 1%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_load T_i32 None (Ma 8%N 2%N) ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 32) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition swap_result_0 : module_func := {|
  modfunc_type := 12%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*a.0*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 4%N 1%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 1%N (*a.1*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 6%N 1%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 4) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 2%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i32 (Some (Tp_i16, SX_S)) (Ma 0%N 1%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition swap_result_1 : module_func := {|
  modfunc_type := 12%N;
  modfunc_locals := T_num T_i32 :: nil;
  modfunc_body :=
    BI_global_get 0%N ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_sub) ::
    BI_local_tee 2%N (*__frame_ptr*) ::
    BI_global_set 0%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 0%N (*a.0*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 4%N 1%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 1%N (*a.1*) ::
    BI_store T_i32 (Some Tp_i16) (Ma 6%N 1%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 4) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_call 2%N ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_load T_i32 (Some (Tp_i16, SX_S)) (Ma 2%N 1%N) ::
    BI_local_get 2%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition older_result : module_func := {|
  modfunc_type := 11%N;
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
    BI_call 3%N ::
    BI_local_get 3%N (*__frame_ptr*) ::
    BI_const_num (Vi32 16) ::
    BI_binop T_i32 (Binop_i BOI_add) ::
    BI_global_set 0%N ::
    nil;
|}.

Definition spec_aggregate_results : module := {|
  mod_types :=
    Tf (T_num T_i32 :: T_num T_i64 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i64 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: T_num T_i64 :: T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i64 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (nil) ::
    Tf (T_num T_i64 :: nil) (nil) ::
    Tf (T_num T_i64 :: T_num T_i32 :: nil) (T_num T_i64 :: nil) ::
    Tf (T_num T_i64 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i64 :: T_num T_i32 :: T_num T_i64 :: nil) (T_num T_i64 :: nil) ::
    Tf (T_num T_i64 :: T_num T_i32 :: T_num T_i64 :: nil) (T_num T_i32 :: nil) ::
    Tf (T_num T_i32 :: T_num T_i32 :: nil) (T_num T_i32 :: nil) ::
    nil;
  mod_funcs :=
    encode_ ::
    advance ::
    swap ::
    older ::
    encode_result_whole ::
    encode_result_rem ::
    advance_result_whole ::
    advance_result_rem ::
    swap_result_0 ::
    swap_result_1 ::
    older_result ::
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

Definition spec_aggregate_results__Heads_hspec1 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_and (HA_has_type (T_local 1%N) T_i32) (HA_and (HA_has_type (T_local 2%N) T_i64) (HA_has_type (T_local 3%N) T_i64)))) (HA_and (term_eq (T_app 6 ((T_app 6 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: nil)) :: (T_app 7 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: nil)) :: (T_local 3%N) :: nil)) (T_app 6 ((T_local 0%N) :: (T_local 1%N) :: (T_binop T_i64 (Binop_i BOI_add) (T_local 2%N) (T_local 3%N)) :: nil))) (term_eq (T_app 7 ((T_app 6 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: nil)) :: (T_app 7 ((T_local 0%N) :: (T_local 1%N) :: (T_local 2%N) :: nil)) :: (T_local 3%N) :: nil)) (T_app 7 ((T_local 0%N) :: (T_local 1%N) :: (T_binop T_i64 (Binop_i BOI_add) (T_local 2%N) (T_local 3%N)) :: nil)))).
Definition spec_aggregate_results__Heads_hspec2 : hassert :=
  Himpl (HA_and (HA_has_type (T_local 0%N) T_i64) (HA_has_type (T_local 1%N) T_i32)) (HA_and (HA_not (term_eq (T_relop T_i64 (Relop_i ROI_eq) (T_app 4 ((T_local 0%N) :: (T_local 1%N) :: nil)) (T_local 0%N)) (T_const (Vi32 0)))) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_app 5 ((T_local 0%N) :: (T_local 1%N) :: nil)) (T_local 1%N)) (T_const (Vi32 0)))) (HA_and (HA_not (term_eq (T_relop T_i64 (Relop_i ROI_eq) (T_app 6 ((T_app 4 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 5 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_const (Vi64 1)) :: nil)) (T_binop T_i64 (Binop_i BOI_add) (T_local 0%N) (T_const (Vi64 1)))) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_app 7 ((T_app 4 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 5 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_const (Vi64 1)) :: nil)) (T_local 1%N)) (T_const (Vi32 0))))))).
Definition spec_aggregate_results__Heads_specs : list hassert := (spec_aggregate_results__Heads_hspec1 :: spec_aggregate_results__Heads_hspec2 :: nil).

Definition spec_aggregate_results__Shapes_hspec1 : hassert :=
  Himpl (HA_and (HA_and (HA_has_type (T_local 0%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 0%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 0%N) (T_const (Vi32 32768))) (T_const (Vi32 0)))))) (HA_and (HA_has_type (T_local 1%N) T_i32) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_le SX_S)) (T_const (Vi32 (-32768))) (T_local 1%N)) (T_const (Vi32 0)))) (HA_not (term_eq (T_relop T_i32 (Relop_i (ROI_lt SX_S)) (T_local 1%N) (T_const (Vi32 32768))) (T_const (Vi32 0))))))) (HA_and (HA_not (term_eq (T_relop T_i32 (Relop_i ROI_eq) (T_app 8 ((T_local 0%N) :: (T_local 1%N) :: nil)) (T_local 1%N)) (T_const (Vi32 0)))) (HA_and (term_eq (T_app 8 ((T_app 8 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 9 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil)) (T_local 0%N)) (term_eq (T_app 9 ((T_app 8 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: (T_app 9 ((T_local 0%N) :: (T_local 1%N) :: nil)) :: nil)) (T_local 1%N)))).
Definition spec_aggregate_results__Shapes_hspec2 : hassert :=
  Himpl (HA_has_type (T_local 0%N) T_i64) (HA_and (HA_app_ok 10 ((T_app 4 ((T_local 0%N) :: (T_const (Vi32 5)) :: nil)) :: (T_app 5 ((T_local 0%N) :: (T_const (Vi32 5)) :: nil)) :: (T_const (Vi64 0)) :: nil)) (term_eq (T_app 10 ((T_app 4 ((T_local 0%N) :: (T_const (Vi32 5)) :: nil)) :: (T_app 5 ((T_local 0%N) :: (T_const (Vi32 5)) :: nil)) :: (T_app 4 ((T_local 0%N) :: (T_const (Vi32 5)) :: nil)) :: nil)) (T_const (Vi32 0)))).
Definition spec_aggregate_results__Shapes_specs : list hassert := (spec_aggregate_results__Shapes_hspec1 :: spec_aggregate_results__Shapes_hspec2 :: nil).

Section Host.
Context `{ho: host}.

Theorem valid_spec_aggregate_results : ValidModule spec_aggregate_results.
Proof.
  (* TODO: fill the proof *)
Admitted.

Theorem valid_spec_aggregate_results__Heads : ValidSpec spec_aggregate_results spec_aggregate_results__Heads_specs.
Proof.
  (* TODO: fill the proof *)
Admitted.

Theorem valid_spec_aggregate_results__Shapes : ValidSpec spec_aggregate_results spec_aggregate_results__Shapes_specs.
Proof.
  (* TODO: fill the proof *)
Admitted.

End Host.
