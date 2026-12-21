(module $output
  (type (;0;) (func (param i32 i64 i64 i64 i64)))
  (type (;1;) (func (param i32 i64 i64)))
  (type (;2;) (func (param i32 i32)))
  (type (;3;) (func (param i32 i32)))
  (type (;4;) (func (param i32 i64 i64 i64 i64)))
  (type (;5;) (func (param i32 i64 i64 i64 i64)))
  (type (;6;) (func (param i32 i64 i64 i64 i64)))
  (type (;7;) (func (param i32 i64 i64 i64 i64)))
  (type (;8;) (func (param i32 i64 i64)))
  (type (;9;) (func (param i32 i64 i64)))
  (type (;10;) (func (param i32 i64 i64 i64 i64)))
  (type (;11;) (func (param i32 i64 i64 i64 i64)))
  (type (;12;) (func (param i64 i64) (result i64)))
  (type (;13;) (func (param i64 i64) (result i64)))
  (type (;14;) (func (param i64 i64 i64 i64) (result i64)))
  (type (;15;) (func (param i32 i64 i64)))
  (type (;16;) (func (param i32 i64 i64)))
  (type (;17;) (func (param i32 i64 i64)))
  (type (;18;) (func (param i32 i64 i64)))
  (type (;19;) (func (param i32 i64 i64)))
  (type (;20;) (func (param i32 i64 i64 i64 i64)))
  (type (;21;) (func (param i32 i64 i64)))
  (type (;22;) (func (param i32 i64 i64 i64 i64)))
  (type (;23;) (func (param i32 i64 i64 i64 i64 i64 i64 i64 i64)))
  (type (;24;) (func (param i32 i64 i64 i64 i64)))
  (type (;25;) (func (param i32 i64 i64 i64 i64)))
  (type (;26;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;27;) (func (param i32 i64 i64 i64 i64)))
  (type (;28;) (func (param i64 i64 i64 i64) (result i32)))
  (type (;29;) (func (param i64 i64) (result i32)))
  (type (;30;) (func (param i32 i64 i64 i64 i64)))
  (type (;31;) (func (param i32 i64 i64 i64 i64)))
  (type (;32;) (func (param i32 i64 i64 i64 i64)))
  (type (;33;) (func (param i32 i64 i64 i64 i64)))
  (type (;34;) (func (param i32 i64 i64 i64 i64)))
  (type (;35;) (func (param i32 i64 i64 i64 i64 i64 i64 i32)))
  (type (;36;) (func (param i32 i64 i64 i32)))
  (type (;37;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;38;) (func (param i32 i64 i64 i64 i64)))
  (type (;39;) (func (param i32 i64 i64 i64 i64)))
  (type (;40;) (func (param i32 i64 i64 i64 i64 i32)))
  (type (;41;) (func (param i32 i32)))
  (type (;42;) (func (param i32 i32)))
  (memory (;0;) 1 1)
  (global (;0;) (mut i32) i32.const 65536)
  (export "add" (func $add))
  (export "add_wrapping" (func $add_wrapping))
  (export "sub" (func $sub))
  (export "sub_wrapping" (func $sub_wrapping))
  (export "neg" (func $neg))
  (export "neg_wrapping" (func $neg_wrapping))
  (export "shl" (func $shl))
  (export "shr" (func $shr))
  (export "neg_low" (func $neg_low))
  (export "neg_high" (func $neg_high))
  (export "sub_high" (func $sub_high))
  (export "shl_100" (func $shl_100))
  (export "shr_70" (func $shr_70))
  (export "add_negative_literal" (func $add_negative_literal))
  (export "sub_from_min" (func $sub_from_min))
  (export "add_max" (func $add_max))
  (export "neg_of_sum" (func $neg_of_sum))
  (export "double_neg" (func $double_neg))
  (export "neg_minus" (func $neg_minus))
  (export "nested_both" (func $nested_both))
  (export "wrapping_inside_checked" (func $wrapping_inside_checked))
  (export "checked_inside_wrapping" (func $checked_inside_wrapping))
  (export "shifted_difference" (func $shifted_difference))
  (export "with_bitwise" (func $with_bitwise))
  (export "sum_negative" (func $sum_negative))
  (export "discarded" (func $discarded))
  (export "field_balance" (func $field_balance))
  (export "field_methods" (func $field_methods))
  (export "field_update" (func $field_update))
  (export "field_by_value" (func $field_by_value))
  (export "nested_fields" (func $nested_fields))
  (export "element_difference" (func $element_difference))
  (export "element_negate" (func $element_negate))
  (export "array_by_value" (func $array_by_value))
  (export "call_results" (func $call_results))
  (export "call_arguments" (func $call_arguments))
  (export "countdown" (func $countdown))
  (export "memory" (memory 0))
  (export "__stack_pointer" (global 0))
  (func $sum (;0;) (type 0) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.set 6
    local.get 7
    i64.add
    local.tee 5
    local.get 6
    local.get 8
    i64.add
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 7
    local.get 6
    local.get 7
    i64.xor
    local.get 8
    local.get 7
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $negated (;1;) (type 1) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.set 6
    local.set 5
    i64.const 0
    local.get 5
    i64.sub
    i64.const 0
    local.get 6
    i64.sub
    i64.const 0
    local.get 5
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 6
    local.tee 5
    local.get 6
    local.get 5
    local.get 6
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    return
    unreachable
  )
  (func $total3 (;2;) (type 2) (param $sret i32) (param $arr i32)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $arr
    local.tee 6
    i64.load
    local.get 6
    i64.load offset=8
    local.get $arr
    i32.const 16
    i32.add
    local.tee 6
    i64.load
    local.get 6
    i64.load offset=8
    local.set 5
    local.set 4
    local.set 3
    local.get 4
    i64.add
    local.tee 2
    local.get 3
    local.get 5
    i64.add
    local.get 2
    local.get 4
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 4
    local.get 3
    local.get 4
    i64.xor
    local.get 5
    local.get 4
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.get $arr
    i32.const 32
    i32.add
    local.tee 6
    i64.load
    local.get 6
    i64.load offset=8
    local.set 5
    local.set 4
    local.set 3
    local.get 4
    i64.add
    local.tee 2
    local.get 3
    local.get 5
    i64.add
    local.get 2
    local.get 4
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 4
    local.get 3
    local.get 4
    i64.xor
    local.get 5
    local.get 4
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 5
    local.set 4
    local.tee 6
    local.get 4
    i64.store
    local.get 6
    local.get 5
    i64.store offset=8
    return
    unreachable
  )
  (func $settle (;3;) (type 3) (param $sret i32) (param $l i32)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=16
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=24
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=32
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=40
    local.get $__frame_ptr
    local.get $l
    i64.load align=1
    i64.store align=1
    local.get $__frame_ptr
    local.get $l
    i64.load offset=8 align=1
    i64.store offset=8 align=1
    local.get $__frame_ptr
    local.get $l
    i64.load offset=16 align=1
    i64.store offset=16 align=1
    local.get $__frame_ptr
    local.get $l
    i64.load offset=24 align=1
    i64.store offset=24 align=1
    local.get $__frame_ptr
    local.get $l
    i64.load offset=32 align=1
    i64.store offset=32 align=1
    local.get $__frame_ptr
    local.set $l
    local.get $l
    i32.const 8
    i32.add
    local.get $l
    i32.const 8
    i32.add
    local.tee 7
    i64.load
    local.get 7
    i64.load offset=8
    local.get $l
    i32.const 24
    i32.add
    local.tee 7
    i64.load
    local.get 7
    i64.load offset=8
    local.set 6
    local.set 5
    local.set 4
    local.tee 3
    local.get 5
    i64.sub
    local.get 4
    local.get 6
    i64.sub
    local.get 3
    local.get 5
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 3
    local.get 4
    local.get 6
    i64.xor
    local.get 4
    local.get 3
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    local.get $l
    i32.const 24
    i32.add
    i64.const 0
    i64.const 0
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    local.get $sret
    local.get $l
    i32.const 8
    i32.add
    local.tee 7
    i64.load
    local.get 7
    i64.load offset=8
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $add (;4;) (type 4) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.set 6
    local.get 7
    i64.add
    local.tee 5
    local.get 6
    local.get 8
    i64.add
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 7
    local.get 6
    local.get 7
    i64.xor
    local.get 8
    local.get 7
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $add_wrapping (;5;) (type 5) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.set 6
    local.get 7
    i64.add
    local.tee 5
    local.get 6
    local.get 8
    i64.add
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $sub (;6;) (type 6) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.set 6
    local.tee 5
    local.get 7
    i64.sub
    local.get 6
    local.get 8
    i64.sub
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 5
    local.get 6
    local.get 8
    i64.xor
    local.get 6
    local.get 5
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $sub_wrapping (;7;) (type 7) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.set 6
    local.tee 5
    local.get 7
    i64.sub
    local.get 6
    local.get 8
    i64.sub
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $neg (;8;) (type 8) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.set 6
    local.set 5
    i64.const 0
    local.get 5
    i64.sub
    i64.const 0
    local.get 6
    i64.sub
    i64.const 0
    local.get 5
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 6
    local.tee 5
    local.get 6
    local.get 5
    local.get 6
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    return
    unreachable
  )
  (func $neg_wrapping (;9;) (type 9) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.set 6
    local.set 5
    i64.const 0
    local.get 5
    i64.sub
    i64.const 0
    local.get 6
    i64.sub
    i64.const 0
    local.get 5
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    return
    unreachable
  )
  (func $shl (;10;) (type 10) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $n.lo i64) (param $n.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $n.lo
    local.get $n.hi
    drop
    local.set 7
    local.set 6
    local.set 5
    local.get 5
    local.get 7
    i64.shl
    i64.const 0
    local.get 7
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 6
    local.get 7
    i64.shl
    local.get 5
    i64.const 1
    i64.shr_u
    local.get 7
    i64.const 63
    i64.xor
    i64.shr_u
    i64.or
    local.get 5
    local.get 7
    i64.shl
    local.get 7
    i64.const 64
    i64.and
    i64.eqz
    select
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $shr (;11;) (type 11) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $n.lo i64) (param $n.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $n.lo
    local.get $n.hi
    drop
    local.set 7
    local.set 6
    local.set 5
    local.get 5
    local.get 7
    i64.shr_u
    local.get 6
    i64.const 1
    i64.shl
    local.get 7
    i64.const 63
    i64.xor
    i64.shl
    i64.or
    local.get 6
    local.get 7
    i64.shr_s
    local.get 7
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 6
    local.get 7
    i64.shr_s
    local.get 6
    i64.const 63
    i64.shr_s
    local.get 7
    i64.const 64
    i64.and
    i64.eqz
    select
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $neg_low (;12;) (type 12) (param $a.lo i64) (param $a.hi i64) (result i64)
    (local $r.lo i64) (local $r.hi i64) (local i64 i64 i64 i64 i32)
    local.get $a.lo
    local.get $a.hi
    local.set 7
    local.set 6
    i64.const 0
    local.get 6
    i64.sub
    i64.const 0
    local.get 7
    i64.sub
    i64.const 0
    local.get 6
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 7
    local.tee 6
    local.get 7
    local.get 6
    local.get 7
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set $r.hi
    local.set $r.lo
    local.get $r.lo
    local.get $r.hi
    drop
    return
    unreachable
  )
  (func $neg_high (;13;) (type 13) (param $a.lo i64) (param $a.hi i64) (result i64)
    (local $r.lo i64) (local $r.hi i64) (local i64 i64 i64 i64 i32)
    local.get $a.lo
    local.get $a.hi
    local.set 7
    local.set 6
    i64.const 0
    local.get 6
    i64.sub
    i64.const 0
    local.get 7
    i64.sub
    i64.const 0
    local.get 6
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 7
    local.tee 6
    local.get 7
    local.get 6
    local.get 7
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set $r.hi
    local.set $r.lo
    local.get $r.lo
    local.get $r.hi
    i64.const 64
    i64.const 0
    drop
    local.set 6
    local.set 5
    local.set 4
    local.get 4
    local.get 6
    i64.shr_u
    local.get 5
    i64.const 1
    i64.shl
    local.get 6
    i64.const 63
    i64.xor
    i64.shl
    i64.or
    local.get 5
    local.get 6
    i64.shr_s
    local.get 6
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 5
    local.get 6
    i64.shr_s
    local.get 5
    i64.const 63
    i64.shr_s
    local.get 6
    i64.const 64
    i64.and
    i64.eqz
    select
    drop
    return
    unreachable
  )
  (func $sub_high (;14;) (type 14) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (result i64)
    (local $r.lo i64) (local $r.hi i64) (local i64 i64 i64 i64 i32)
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 9
    local.set 8
    local.set 7
    local.tee 6
    local.get 8
    i64.sub
    local.get 7
    local.get 9
    i64.sub
    local.get 6
    local.get 8
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 6
    local.get 7
    local.get 9
    i64.xor
    local.get 7
    local.get 6
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set $r.hi
    local.set $r.lo
    local.get $r.lo
    local.get $r.hi
    i64.const 64
    i64.const 0
    drop
    local.set 8
    local.set 7
    local.set 6
    local.get 6
    local.get 8
    i64.shr_u
    local.get 7
    i64.const 1
    i64.shl
    local.get 8
    i64.const 63
    i64.xor
    i64.shl
    i64.or
    local.get 7
    local.get 8
    i64.shr_s
    local.get 8
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 7
    local.get 8
    i64.shr_s
    local.get 7
    i64.const 63
    i64.shr_s
    local.get 8
    i64.const 64
    i64.and
    i64.eqz
    select
    drop
    return
    unreachable
  )
  (func $shl_100 (;15;) (type 15) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    i64.const 100
    i64.const 0
    drop
    local.set 5
    local.set 4
    local.set 3
    local.get 3
    local.get 5
    i64.shl
    i64.const 0
    local.get 5
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 4
    local.get 5
    i64.shl
    local.get 3
    i64.const 1
    i64.shr_u
    local.get 5
    i64.const 63
    i64.xor
    i64.shr_u
    i64.or
    local.get 3
    local.get 5
    i64.shl
    local.get 5
    i64.const 64
    i64.and
    i64.eqz
    select
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    return
    unreachable
  )
  (func $shr_70 (;16;) (type 16) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    i64.const 70
    i64.const 0
    drop
    local.set 5
    local.set 4
    local.set 3
    local.get 3
    local.get 5
    i64.shr_u
    local.get 4
    i64.const 1
    i64.shl
    local.get 5
    i64.const 63
    i64.xor
    i64.shl
    i64.or
    local.get 4
    local.get 5
    i64.shr_s
    local.get 5
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 4
    local.get 5
    i64.shr_s
    local.get 4
    i64.const 63
    i64.shr_s
    local.get 5
    i64.const 64
    i64.and
    i64.eqz
    select
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    return
    unreachable
  )
  (func $add_negative_literal (;17;) (type 17) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    i64.const 0
    i64.const -1
    local.set 6
    local.set 5
    local.set 4
    local.get 5
    i64.add
    local.tee 3
    local.get 4
    local.get 6
    i64.add
    local.get 3
    local.get 5
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 5
    local.get 4
    local.get 5
    i64.xor
    local.get 6
    local.get 5
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    return
    unreachable
  )
  (func $sub_from_min (;18;) (type 18) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    i64.const 0
    i64.const -9223372036854775808
    local.get $a.lo
    local.get $a.hi
    local.set 6
    local.set 5
    local.set 4
    local.tee 3
    local.get 5
    i64.sub
    local.get 4
    local.get 6
    i64.sub
    local.get 3
    local.get 5
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 3
    local.get 4
    local.get 6
    i64.xor
    local.get 4
    local.get 3
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    return
    unreachable
  )
  (func $add_max (;19;) (type 19) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    i64.const -1
    i64.const 9223372036854775807
    local.set 6
    local.set 5
    local.set 4
    local.get 5
    i64.add
    local.tee 3
    local.get 4
    local.get 6
    i64.add
    local.get 3
    local.get 5
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 5
    local.get 4
    local.get 5
    i64.xor
    local.get 6
    local.get 5
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    return
    unreachable
  )
  (func $neg_of_sum (;20;) (type 20) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.set 6
    local.get 7
    i64.add
    local.tee 5
    local.get 6
    local.get 8
    i64.add
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 7
    local.get 6
    local.get 7
    i64.xor
    local.get 8
    local.get 7
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    i64.const 0
    local.get 7
    i64.sub
    i64.const 0
    local.get 8
    i64.sub
    i64.const 0
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 8
    local.tee 7
    local.get 8
    local.get 7
    local.get 8
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $double_neg (;21;) (type 21) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local $n.lo i64) (local $n.hi i64) (local i64 i64 i64 i64 i32)
    local.get $a.lo
    local.get $a.hi
    local.set 8
    local.set 7
    i64.const 0
    local.get 7
    i64.sub
    i64.const 0
    local.get 8
    i64.sub
    i64.const 0
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 8
    local.tee 7
    local.get 8
    local.get 7
    local.get 8
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set $n.hi
    local.set $n.lo
    local.get $sret
    local.get $n.lo
    local.get $n.hi
    local.set 8
    local.set 7
    i64.const 0
    local.get 7
    i64.sub
    i64.const 0
    local.get 8
    i64.sub
    i64.const 0
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 8
    local.tee 7
    local.get 8
    local.get 7
    local.get 8
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $neg_minus (;22;) (type 22) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.set 8
    local.set 7
    i64.const 0
    local.get 7
    i64.sub
    i64.const 0
    local.get 8
    i64.sub
    i64.const 0
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 8
    local.tee 7
    local.get 8
    local.get 7
    local.get 8
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.set 6
    local.tee 5
    local.get 7
    i64.sub
    local.get 6
    local.get 8
    i64.sub
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 5
    local.get 6
    local.get 8
    i64.xor
    local.get 6
    local.get 5
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $nested_both (;23;) (type 23) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64) (param $d.lo i64) (param $d.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 12
    local.set 11
    local.set 10
    local.tee 9
    local.get 11
    i64.sub
    local.get 10
    local.get 12
    i64.sub
    local.get 9
    local.get 11
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 9
    local.get 10
    local.get 12
    i64.xor
    local.get 10
    local.get 9
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.get $c.lo
    local.get $c.hi
    local.get $d.lo
    local.get $d.hi
    local.set 12
    local.set 11
    local.set 10
    local.tee 9
    local.get 11
    i64.sub
    local.get 10
    local.get 12
    i64.sub
    local.get 9
    local.get 11
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 9
    local.get 10
    local.get 12
    i64.xor
    local.get 10
    local.get 9
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 12
    local.set 11
    local.set 10
    local.get 11
    i64.add
    local.tee 9
    local.get 10
    local.get 12
    i64.add
    local.get 9
    local.get 11
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 11
    local.get 10
    local.get 11
    i64.xor
    local.get 12
    local.get 11
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 12
    local.set 11
    local.tee 13
    local.get 11
    i64.store
    local.get 13
    local.get 12
    i64.store offset=8
    return
    unreachable
  )
  (func $wrapping_inside_checked (;24;) (type 24) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.set 6
    local.get 7
    i64.add
    local.tee 5
    local.get 6
    local.get 8
    i64.add
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.set 8
    local.set 7
    i64.const 0
    local.get 7
    i64.sub
    i64.const 0
    local.get 8
    i64.sub
    i64.const 0
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 8
    local.tee 7
    local.get 8
    local.get 7
    local.get 8
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $checked_inside_wrapping (;25;) (type 25) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.set 6
    local.tee 5
    local.get 7
    i64.sub
    local.get 6
    local.get 8
    i64.sub
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 5
    local.get 6
    local.get 8
    i64.xor
    local.get 6
    local.get 5
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    i64.const 0
    local.get 7
    i64.sub
    i64.const 0
    local.get 8
    i64.sub
    i64.const 0
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $shifted_difference (;26;) (type 26) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $n.lo i64) (param $n.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 10
    local.set 9
    local.set 8
    local.tee 7
    local.get 9
    i64.sub
    local.get 8
    local.get 10
    i64.sub
    local.get 7
    local.get 9
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 7
    local.get 8
    local.get 10
    i64.xor
    local.get 8
    local.get 7
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.get $n.lo
    local.get $n.hi
    drop
    local.set 9
    local.set 8
    local.set 7
    local.get 7
    local.get 9
    i64.shr_u
    local.get 8
    i64.const 1
    i64.shl
    local.get 9
    i64.const 63
    i64.xor
    i64.shl
    i64.or
    local.get 8
    local.get 9
    i64.shr_s
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 8
    local.get 9
    i64.shr_s
    local.get 8
    i64.const 63
    i64.shr_s
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    return
    unreachable
  )
  (func $with_bitwise (;27;) (type 27) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.get 8
    i64.xor
    local.set 6
    local.get 7
    i64.xor
    local.get 6
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 8
    local.set 7
    local.get 8
    i64.and
    local.set 6
    local.get 7
    i64.and
    local.get 6
    i64.const -1
    i64.xor
    local.set 6
    i64.const -1
    i64.xor
    local.get 6
    local.set 8
    local.set 7
    local.set 6
    local.get 7
    i64.add
    local.tee 5
    local.get 6
    local.get 8
    i64.add
    local.get 5
    local.get 7
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 7
    local.get 6
    local.get 7
    i64.xor
    local.get 8
    local.get 7
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
    i64.store offset=8
    return
    unreachable
  )
  (func $sum_negative (;28;) (type 28) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (result i32)
    (local i64 i64 i64 i64 i32)
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 7
    local.set 6
    local.set 5
    local.get 6
    i64.add
    local.tee 4
    local.get 5
    local.get 7
    i64.add
    local.get 4
    local.get 6
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 6
    local.get 5
    local.get 6
    i64.xor
    local.get 7
    local.get 6
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    i64.const 0
    i64.const 0
    local.set 7
    local.set 6
    local.set 5
    local.set 4
    local.get 5
    local.get 7
    i64.lt_s
    local.get 5
    local.get 7
    i64.eq
    local.get 4
    local.get 6
    i64.lt_u
    i32.and
    i32.or
    return
    unreachable
  )
  (func $discarded (;29;) (type 29) (param $a.lo i64) (param $a.hi i64) (result i32)
    (local i64 i64 i64 i64 i32)
    local.get $a.lo
    local.get $a.hi
    local.set 5
    local.set 4
    i64.const 0
    local.get 4
    i64.sub
    i64.const 0
    local.get 5
    i64.sub
    i64.const 0
    local.get 4
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 5
    local.tee 4
    local.get 5
    local.get 4
    local.get 5
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    drop
    drop
    i32.const 7
    return
    unreachable
  )
  (func $field_balance (;30;) (type 30) (param $sret i32) (param $c.lo i64) (param $c.hi i64) (param $d.lo i64) (param $d.hi i64)
    (local $l i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=16
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=24
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=32
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=40
    local.get $__frame_ptr
    i32.const 1
    i32.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $c.lo
    local.get $c.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $d.lo
    local.get $d.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    local.set $l
    local.get $sret
    local.get $l
    i32.const 8
    i32.add
    local.tee 11
    i64.load
    local.get 11
    i64.load offset=8
    local.get $l
    i32.const 24
    i32.add
    local.tee 11
    i64.load
    local.get 11
    i64.load offset=8
    local.set 10
    local.set 9
    local.set 8
    local.tee 7
    local.get 9
    i64.sub
    local.get 8
    local.get 10
    i64.sub
    local.get 7
    local.get 9
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 7
    local.get 8
    local.get 10
    i64.xor
    local.get 8
    local.get 7
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $field_methods (;31;) (type 31) (param $sret i32) (param $c.lo i64) (param $c.hi i64) (param $d.lo i64) (param $d.hi i64)
    (local $l i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
    global.get 0
    i32.const 64
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=16
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=24
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=32
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=40
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=48
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=56
    local.get $__frame_ptr
    i32.const 1
    i32.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $c.lo
    local.get $c.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $d.lo
    local.get $d.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    local.set $l
    local.get $sret
    local.get $__frame_ptr
    i32.const 40
    i32.add
    local.get $l
    call $Ledger.flipped
    local.get $__frame_ptr
    i64.load offset=40
    local.get $__frame_ptr
    i64.load offset=48
    local.get $__frame_ptr
    i32.const 40
    i32.add
    local.get $l
    call $Ledger.balance
    local.get $__frame_ptr
    i64.load offset=40
    local.get $__frame_ptr
    i64.load offset=48
    local.set 10
    local.set 9
    local.set 8
    local.get 9
    i64.add
    local.tee 7
    local.get 8
    local.get 10
    i64.add
    local.get 7
    local.get 9
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 9
    local.get 8
    local.get 9
    i64.xor
    local.get 10
    local.get 9
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 64
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $field_update (;32;) (type 32) (param $sret i32) (param $c.lo i64) (param $c.hi i64) (param $d.lo i64) (param $d.hi i64)
    (local $l i32) (local $copy i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32 i32 i32)
    global.get 0
    i32.const 80
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=16
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=24
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=32
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=40
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=48
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=56
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=64
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=72
    local.get $__frame_ptr
    i32.const 2
    i32.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $c.lo
    local.get $c.hi
    local.set 11
    local.set 10
    local.tee 12
    local.get 10
    i64.store
    local.get 12
    local.get 11
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $d.lo
    local.get $d.hi
    local.set 11
    local.set 10
    local.tee 12
    local.get 10
    i64.store
    local.get 12
    local.get 11
    i64.store offset=8
    local.get $__frame_ptr
    local.set $l
    local.get $l
    i32.const 24
    i32.add
    local.get $l
    i32.const 24
    i32.add
    local.tee 12
    i64.load
    local.get 12
    i64.load offset=8
    local.set 11
    local.set 10
    i64.const 0
    local.get 10
    i64.sub
    i64.const 0
    local.get 11
    i64.sub
    i64.const 0
    local.get 10
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 11
    local.tee 10
    local.get 11
    local.get 10
    local.get 11
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 11
    local.set 10
    local.tee 12
    local.get 10
    i64.store
    local.get 12
    local.get 11
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 40
    i32.add
    local.get $l
    local.set 14
    local.set 13
    local.get 13
    local.get 14
    i64.load align=1
    i64.store align=1
    local.get 13
    local.get 14
    i64.load offset=8 align=1
    i64.store offset=8 align=1
    local.get 13
    local.get 14
    i64.load offset=16 align=1
    i64.store offset=16 align=1
    local.get 13
    local.get 14
    i64.load offset=24 align=1
    i64.store offset=24 align=1
    local.get 13
    local.get 14
    i64.load offset=32 align=1
    i64.store offset=32 align=1
    local.get $__frame_ptr
    i32.const 40
    i32.add
    local.set $copy
    local.get $sret
    local.get $copy
    i32.const 8
    i32.add
    local.tee 12
    i64.load
    local.get 12
    i64.load offset=8
    local.get $copy
    i32.const 24
    i32.add
    local.tee 12
    i64.load
    local.get 12
    i64.load offset=8
    local.set 11
    local.set 10
    local.set 9
    local.get 10
    i64.add
    local.tee 8
    local.get 9
    local.get 11
    i64.add
    local.get 8
    local.get 10
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 10
    local.get 9
    local.get 10
    i64.xor
    local.get 11
    local.get 10
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 11
    local.set 10
    local.tee 12
    local.get 10
    i64.store
    local.get 12
    local.get 11
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 80
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $field_by_value (;33;) (type 33) (param $sret i32) (param $c.lo i64) (param $c.hi i64) (param $d.lo i64) (param $d.hi i64)
    (local $l i32) (local $settled.lo i64) (local $settled.hi i64) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
    global.get 0
    i32.const 64
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=16
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=24
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=32
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=40
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=48
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=56
    local.get $__frame_ptr
    i32.const 3
    i32.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $c.lo
    local.get $c.hi
    local.set 12
    local.set 11
    local.tee 13
    local.get 11
    i64.store
    local.get 13
    local.get 12
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $d.lo
    local.get $d.hi
    local.set 12
    local.set 11
    local.tee 13
    local.get 11
    i64.store
    local.get 13
    local.get 12
    i64.store offset=8
    local.get $__frame_ptr
    local.set $l
    local.get $__frame_ptr
    i32.const 40
    i32.add
    local.get $l
    call $settle
    local.get $__frame_ptr
    i64.load offset=40
    local.get $__frame_ptr
    i64.load offset=48
    local.set $settled.hi
    local.set $settled.lo
    local.get $sret
    local.get $settled.lo
    local.get $settled.hi
    local.get $l
    i32.const 8
    i32.add
    local.tee 13
    i64.load
    local.get 13
    i64.load offset=8
    local.set 12
    local.set 11
    local.set 10
    local.tee 9
    local.get 11
    i64.sub
    local.get 10
    local.get 12
    i64.sub
    local.get 9
    local.get 11
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 9
    local.get 10
    local.get 12
    i64.xor
    local.get 10
    local.get 9
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 12
    local.set 11
    local.tee 13
    local.get 11
    i64.store
    local.get 13
    local.get 12
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 64
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $nested_fields (;34;) (type 34) (param $sret i32) (param $c.lo i64) (param $c.hi i64) (param $d.lo i64) (param $d.hi i64)
    (local $j i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
    global.get 0
    i32.const 96
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=16
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=24
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=32
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=40
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=48
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=56
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=64
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=72
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=80
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=88
    local.get $__frame_ptr
    i32.const -1
    i32.store8
    local.get $__frame_ptr
    i32.const 8
    i32.add
    i32.const 4
    i32.store
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $c.lo
    local.get $c.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 32
    i32.add
    local.get $d.lo
    local.get $d.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 48
    i32.add
    local.get $c.lo
    local.get $c.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 64
    i32.add
    local.get $d.lo
    local.get $d.hi
    local.set 10
    local.set 9
    i64.const 0
    local.get 9
    i64.sub
    i64.const 0
    local.get 10
    i64.sub
    i64.const 0
    local.get 9
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 10
    local.tee 9
    local.get 10
    local.get 9
    local.get 10
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 80
    i32.add
    local.get $c.lo
    local.get $c.hi
    local.get $d.lo
    local.get $d.hi
    local.set 10
    local.set 9
    local.set 8
    local.tee 7
    local.get 9
    i64.sub
    local.get 8
    local.get 10
    i64.sub
    local.get 7
    local.get 9
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 7
    local.get 8
    local.get 10
    i64.xor
    local.get 8
    local.get 7
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    local.set $j
    local.get $sret
    local.get $j
    i32.const 48
    i32.add
    i32.const 32
    i32.add
    local.tee 11
    i64.load
    local.get 11
    i64.load offset=8
    local.get $j
    i32.const 8
    i32.add
    i32.const 8
    i32.add
    local.tee 11
    i64.load
    local.get 11
    i64.load offset=8
    local.set 10
    local.set 9
    local.set 8
    local.tee 7
    local.get 9
    i64.sub
    local.get 8
    local.get 10
    i64.sub
    local.get 7
    local.get 9
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 7
    local.get 8
    local.get 10
    i64.xor
    local.get 8
    local.get 7
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 96
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $element_difference (;35;) (type 35) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64) (param $z.lo i64) (param $z.hi i64) (param $i i32)
    (local $arr i32) (local $__frame_ptr i32) (local i32 i64 i64 i64 i64 i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=16
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=24
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=32
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=40
    local.get $__frame_ptr
    i32.const 0
    i32.add
    local.get $x.lo
    local.get $x.hi
    local.set 14
    local.set 13
    local.tee 15
    local.get 13
    i64.store
    local.get 15
    local.get 14
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $y.lo
    local.get $y.hi
    local.set 14
    local.set 13
    local.tee 15
    local.get 13
    i64.store
    local.get 15
    local.get 14
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 32
    i32.add
    local.get $z.lo
    local.get $z.hi
    local.set 14
    local.set 13
    local.tee 15
    local.get 13
    i64.store
    local.get 15
    local.get 14
    i64.store offset=8
    local.get $__frame_ptr
    local.set $arr
    local.get $i
    i32.const 3
    i32.lt_u
    if ;; label = @1
      local.get $sret
      local.get $arr
      local.get $i
      local.tee 10
      local.get 10
      i32.const 3
      i32.ge_u
      if ;; label = @2
        unreachable
      end
      i32.const 16
      i32.mul
      i32.add
      local.tee 15
      i64.load
      local.get 15
      i64.load offset=8
      local.get $arr
      local.tee 15
      i64.load
      local.get 15
      i64.load offset=8
      local.set 14
      local.set 13
      local.set 12
      local.tee 11
      local.get 13
      i64.sub
      local.get 12
      local.get 14
      i64.sub
      local.get 11
      local.get 13
      i64.lt_u
      i64.extend_i32_u
      i64.sub
      local.tee 11
      local.get 12
      local.get 14
      i64.xor
      local.get 12
      local.get 11
      i64.xor
      i64.and
      i64.const 0
      i64.lt_s
      if ;; label = @2
        unreachable
      end
      local.set 14
      local.set 13
      local.tee 15
      local.get 13
      i64.store
      local.get 15
      local.get 14
      i64.store offset=8
      local.get $__frame_ptr
      i32.const 48
      i32.add
      global.set 0
      return
    end
    local.get $sret
    i64.const 0
    i64.const 0
    local.set 14
    local.set 13
    local.tee 15
    local.get 13
    i64.store
    local.get 15
    local.get 14
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $element_negate (;36;) (type 36) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $i i32)
    (local $arr i32) (local $__frame_ptr i32) (local i32 i64 i64 i64 i64 i32)
    global.get 0
    i32.const 32
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=16
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=24
    local.get $__frame_ptr
    i32.const 0
    i32.add
    local.get $x.lo
    local.get $x.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $x.lo
    local.get $x.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    local.set $arr
    local.get $i
    i32.const 2
    i32.lt_u
    if ;; label = @1
      local.get $arr
      local.get $i
      local.tee 6
      local.get 6
      i32.const 2
      i32.ge_u
      if ;; label = @2
        unreachable
      end
      i32.const 16
      i32.mul
      i32.add
      local.get $arr
      local.get $i
      local.tee 6
      local.get 6
      i32.const 2
      i32.ge_u
      if ;; label = @2
        unreachable
      end
      i32.const 16
      i32.mul
      i32.add
      local.tee 11
      i64.load
      local.get 11
      i64.load offset=8
      local.set 10
      local.set 9
      i64.const 0
      local.get 9
      i64.sub
      i64.const 0
      local.get 10
      i64.sub
      i64.const 0
      local.get 9
      i64.lt_u
      i64.extend_i32_u
      i64.sub
      local.set 10
      local.tee 9
      local.get 10
      local.get 9
      local.get 10
      i64.const -9223372036854775808
      i64.xor
      i64.or
      i64.eqz
      if ;; label = @2
        unreachable
      end
      local.set 10
      local.set 9
      local.tee 11
      local.get 9
      i64.store
      local.get 11
      local.get 10
      i64.store offset=8
    end
    local.get $sret
    local.get $arr
    local.tee 11
    i64.load
    local.get 11
    i64.load offset=8
    local.get $arr
    i32.const 16
    i32.add
    local.tee 11
    i64.load
    local.get 11
    i64.load offset=8
    i64.const 1
    i64.const 0
    drop
    local.set 9
    local.set 8
    local.set 7
    local.get 7
    local.get 9
    i64.shr_u
    local.get 8
    i64.const 1
    i64.shl
    local.get 9
    i64.const 63
    i64.xor
    i64.shl
    i64.or
    local.get 8
    local.get 9
    i64.shr_s
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 8
    local.get 9
    i64.shr_s
    local.get 8
    i64.const 63
    i64.shr_s
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.set 10
    local.set 9
    local.set 8
    local.get 9
    i64.add
    local.tee 7
    local.get 8
    local.get 10
    i64.add
    local.get 7
    local.get 9
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 9
    local.get 8
    local.get 9
    i64.xor
    local.get 10
    local.get 9
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $array_by_value (;37;) (type 37) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64) (param $z.lo i64) (param $z.hi i64)
    (local $arr i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
    global.get 0
    i32.const 64
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=16
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=24
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=32
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=40
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=48
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=56
    local.get $__frame_ptr
    i32.const 0
    i32.add
    local.get $x.lo
    local.get $x.hi
    local.set 12
    local.set 11
    local.tee 13
    local.get 11
    i64.store
    local.get 13
    local.get 12
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $y.lo
    local.get $y.hi
    local.set 12
    local.set 11
    local.tee 13
    local.get 11
    i64.store
    local.get 13
    local.get 12
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 32
    i32.add
    local.get $z.lo
    local.get $z.hi
    local.set 12
    local.set 11
    local.tee 13
    local.get 11
    i64.store
    local.get 13
    local.get 12
    i64.store offset=8
    local.get $__frame_ptr
    local.set $arr
    local.get $sret
    local.get $__frame_ptr
    i32.const 48
    i32.add
    local.get $arr
    call $total3
    local.get $__frame_ptr
    i64.load offset=48
    local.get $__frame_ptr
    i64.load offset=56
    local.set 12
    local.set 11
    local.tee 13
    local.get 11
    i64.store
    local.get 13
    local.get 12
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 64
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $call_results (;38;) (type 38) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $sret
    local.get $__frame_ptr
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    call $sum
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.get $__frame_ptr
    local.get $a.lo
    local.get $a.hi
    call $negated
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.set 9
    local.set 8
    local.set 7
    local.tee 6
    local.get 8
    i64.sub
    local.get 7
    local.get 9
    i64.sub
    local.get 6
    local.get 8
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 6
    local.get 7
    local.get 9
    i64.xor
    local.get 7
    local.get 6
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 9
    local.set 8
    local.tee 10
    local.get 8
    i64.store
    local.get 10
    local.get 9
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $call_arguments (;39;) (type 39) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $sret
    local.get $__frame_ptr
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 9
    local.set 8
    local.set 7
    local.tee 6
    local.get 8
    i64.sub
    local.get 7
    local.get 9
    i64.sub
    local.get 6
    local.get 8
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 6
    local.get 7
    local.get 9
    i64.xor
    local.get 7
    local.get 6
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    call $negated
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.set 9
    local.set 8
    local.tee 10
    local.get 8
    i64.store
    local.get 10
    local.get 9
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $countdown (;40;) (type 40) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $step.lo i64) (param $step.hi i64) (param $n i32)
    (local $acc.lo i64) (local $acc.hi i64) (local $i i32) (local i32 i32 i32 i64 i64 i64 i64 i32)
    local.get $x.lo
    local.get $x.hi
    local.set $acc.hi
    local.set $acc.lo
    i32.const 0
    local.set $i
    block ;; label = @1
      loop ;; label = @2
        local.get $i
        local.get $n
        i32.lt_s
        i32.eqz
        br_if 1 (;@1;)
        local.get $acc.lo
        local.get $acc.hi
        local.get $step.lo
        local.get $step.hi
        local.set 15
        local.set 14
        local.set 13
        local.tee 12
        local.get 14
        i64.sub
        local.get 13
        local.get 15
        i64.sub
        local.get 12
        local.get 14
        i64.lt_u
        i64.extend_i32_u
        i64.sub
        local.tee 12
        local.get 13
        local.get 15
        i64.xor
        local.get 13
        local.get 12
        i64.xor
        i64.and
        i64.const 0
        i64.lt_s
        if ;; label = @3
          unreachable
        end
        local.set $acc.hi
        local.set $acc.lo
        local.get $i
        i32.const 1
        local.set 10
        local.tee 9
        local.get 10
        i32.add
        local.tee 11
        local.get 9
        i32.lt_s
        local.get 10
        i32.const 0
        i32.lt_s
        i32.ne
        if ;; label = @3
          unreachable
        end
        local.get 11
        local.set $i
        br 0 (;@2;)
      end
    end
    local.get $sret
    local.get $acc.lo
    local.get $acc.hi
    local.set 15
    local.set 14
    local.tee 16
    local.get 14
    i64.store
    local.get 16
    local.get 15
    i64.store offset=8
    return
    unreachable
  )
  (func $Ledger.balance (;41;) (type 41) (param $sret i32) (param $self i32)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $self
    i32.const 8
    i32.add
    local.tee 6
    i64.load
    local.get 6
    i64.load offset=8
    local.get $self
    i32.const 24
    i32.add
    local.tee 6
    i64.load
    local.get 6
    i64.load offset=8
    local.set 5
    local.set 4
    local.set 3
    local.tee 2
    local.get 4
    i64.sub
    local.get 3
    local.get 5
    i64.sub
    local.get 2
    local.get 4
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.tee 2
    local.get 3
    local.get 5
    i64.xor
    local.get 3
    local.get 2
    i64.xor
    i64.and
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.set 5
    local.set 4
    local.tee 6
    local.get 4
    i64.store
    local.get 6
    local.get 5
    i64.store offset=8
    return
    unreachable
  )
  (func $Ledger.flipped (;42;) (type 42) (param $sret i32) (param $self i32)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    i64.const 0
    i64.store
    local.get $__frame_ptr
    i64.const 0
    i64.store offset=8
    local.get $sret
    local.get $__frame_ptr
    local.get $self
    call $Ledger.balance
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.set 6
    local.set 5
    i64.const 0
    local.get 5
    i64.sub
    i64.const 0
    local.get 6
    i64.sub
    i64.const 0
    local.get 5
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.set 6
    local.tee 5
    local.get 6
    local.get 5
    local.get 6
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 6
    local.set 5
    local.tee 7
    local.get 5
    i64.store
    local.get 7
    local.get 6
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
    return
    unreachable
  )
  (@custom "inference.checked" (after code) "\01#\00\01\02\03\04\06\08\0c\0d\0e\11\12\13\14\15\16\17\18\19\1a\1b\1c\1d\1e\1f !\22#$&'()*")
)
