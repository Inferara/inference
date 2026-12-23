(module $output
  (type (;0;) (func (param i32 i64 i64 i64 i64)))
  (type (;1;) (func (param i32 i64 i64 i64 i64)))
  (type (;2;) (func (param i32 i32)))
  (type (;3;) (func (param i32 i32 i64 i64)))
  (type (;4;) (func (param i32 i64 i64 i64 i64)))
  (type (;5;) (func (param i32 i64 i64 i64 i64)))
  (type (;6;) (func (param i32 i64 i64 i64 i64)))
  (type (;7;) (func (param i32 i64 i64 i64 i64)))
  (type (;8;) (func (param i32 i64 i64 i64 i64)))
  (type (;9;) (func (param i32 i64 i64 i64 i64)))
  (type (;10;) (func (param i64 i64 i64 i64) (result i64)))
  (type (;11;) (func (param i64 i64 i64 i64) (result i64)))
  (type (;12;) (func (param i64 i64 i64 i64) (result i64)))
  (type (;13;) (func (param i32 i64 i64)))
  (type (;14;) (func (param i32 i64 i64)))
  (type (;15;) (func (param i32 i64 i64)))
  (type (;16;) (func (param i32 i64 i64)))
  (type (;17;) (func (param i32 i64 i64)))
  (type (;18;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;19;) (func (param i32 i64 i64 i64 i64 i64 i64 i64 i64)))
  (type (;20;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;21;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;22;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;23;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;24;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;25;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;26;) (func (param i64 i64 i64 i64 i64 i64) (result i32)))
  (type (;27;) (func (param i64 i64 i64 i64 i64 i64) (result i32)))
  (type (;28;) (func (param i64 i64 i64 i64) (result i32)))
  (type (;29;) (func (param i32 i64 i64 i64 i64)))
  (type (;30;) (func (param i32 i64 i64 i64 i64)))
  (type (;31;) (func (param i32 i64 i64 i64 i64)))
  (type (;32;) (func (param i32 i64 i64 i64 i64)))
  (type (;33;) (func (param i32 i64 i64 i64 i64)))
  (type (;34;) (func (param i32 i64 i64 i64 i64 i64 i64 i32)))
  (type (;35;) (func (param i32 i64 i64 i64 i64 i32)))
  (type (;36;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;37;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;38;) (func (param i32 i64 i64 i64 i64)))
  (type (;39;) (func (param i32 i64 i64 i32)))
  (type (;40;) (func (param i32 i64 i64 i32)))
  (type (;41;) (func (param i32 i32)))
  (type (;42;) (func (param i32 i32)))
  (memory (;0;) 1 1)
  (global (;0;) (mut i32) i32.const 65536)
  (export "add" (func $add))
  (export "add_wrapping" (func $add_wrapping))
  (export "sub" (func $sub))
  (export "sub_wrapping" (func $sub_wrapping))
  (export "shl" (func $shl))
  (export "shr" (func $shr))
  (export "add_low" (func $add_low))
  (export "add_high" (func $add_high))
  (export "sub_wrapping_high" (func $sub_wrapping_high))
  (export "shl_65" (func $shl_65))
  (export "shr_3" (func $shr_3))
  (export "add_literal" (func $add_literal))
  (export "sub_from_constant" (func $sub_from_constant))
  (export "add_constant" (func $add_constant))
  (export "nested" (func $nested))
  (export "nested_both" (func $nested_both))
  (export "nested_right" (func $nested_right))
  (export "wrapping_inside_checked" (func $wrapping_inside_checked))
  (export "checked_inside_wrapping" (func $checked_inside_wrapping))
  (export "with_shifts" (func $with_shifts))
  (export "shift_by_sum" (func $shift_by_sum))
  (export "with_bitwise" (func $with_bitwise))
  (export "sum_equals" (func $sum_equals))
  (export "difference_below" (func $difference_below))
  (export "discarded" (func $discarded))
  (export "field_sum" (func $field_sum))
  (export "field_methods" (func $field_methods))
  (export "field_update" (func $field_update))
  (export "field_by_value" (func $field_by_value))
  (export "nested_fields" (func $nested_fields))
  (export "element_sum" (func $element_sum))
  (export "element_write" (func $element_write))
  (export "array_by_value" (func $array_by_value))
  (export "call_results" (func $call_results))
  (export "call_arguments" (func $call_arguments))
  (export "accumulate" (func $accumulate))
  (export "doublings" (func $doublings))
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
    local.tee 8
    local.get 8
    local.get 6
    i64.lt_u
    local.get 8
    local.get 6
    i64.eq
    local.get 5
    local.get 7
    i64.lt_u
    i32.and
    i32.or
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
  (func $diff (;1;) (type 1) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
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
    local.get 6
    local.get 8
    i64.lt_u
    local.get 6
    local.get 8
    i64.eq
    local.get 5
    local.get 7
    i64.lt_u
    i32.and
    i32.or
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
    local.tee 5
    local.get 5
    local.get 3
    i64.lt_u
    local.get 5
    local.get 3
    i64.eq
    local.get 2
    local.get 4
    i64.lt_u
    i32.and
    i32.or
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
    local.tee 5
    local.get 5
    local.get 3
    i64.lt_u
    local.get 5
    local.get 3
    i64.eq
    local.get 2
    local.get 4
    i64.lt_u
    i32.and
    i32.or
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
  (func $drain (;3;) (type 3) (param $sret i32) (param $w i32) (param $y.lo i64) (param $y.hi i64)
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
    local.get $w
    i64.load align=1
    i64.store align=1
    local.get $__frame_ptr
    local.get $w
    i64.load offset=8 align=1
    i64.store offset=8 align=1
    local.get $__frame_ptr
    local.get $w
    i64.load offset=16 align=1
    i64.store offset=16 align=1
    local.get $__frame_ptr
    local.get $w
    i64.load offset=24 align=1
    i64.store offset=24 align=1
    local.get $__frame_ptr
    local.get $w
    i64.load offset=32 align=1
    i64.store offset=32 align=1
    local.get $__frame_ptr
    local.set $w
    local.get $w
    i32.const 8
    i32.add
    local.get $w
    i32.const 8
    i32.add
    local.tee 9
    i64.load
    local.get 9
    i64.load offset=8
    local.get $y.lo
    local.get $y.hi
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
    local.get 6
    local.get 8
    i64.lt_u
    local.get 6
    local.get 8
    i64.eq
    local.get 5
    local.get 7
    i64.lt_u
    i32.and
    i32.or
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
    local.get $sret
    local.get $w
    i32.const 8
    i32.add
    local.tee 9
    i64.load
    local.get 9
    i64.load offset=8
    local.set 8
    local.set 7
    local.tee 9
    local.get 7
    i64.store
    local.get 9
    local.get 8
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
    local.tee 8
    local.get 8
    local.get 6
    i64.lt_u
    local.get 8
    local.get 6
    i64.eq
    local.get 5
    local.get 7
    i64.lt_u
    i32.and
    i32.or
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
    local.get 6
    local.get 8
    i64.lt_u
    local.get 6
    local.get 8
    i64.eq
    local.get 5
    local.get 7
    i64.lt_u
    i32.and
    i32.or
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
  (func $shl (;8;) (type 8) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $n.lo i64) (param $n.hi i64)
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
  (func $shr (;9;) (type 9) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $n.lo i64) (param $n.hi i64)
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
    i64.shr_u
    local.get 7
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 6
    local.get 7
    i64.shr_u
    i64.const 0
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
  (func $add_low (;10;) (type 10) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (result i64)
    (local $r.lo i64) (local $r.hi i64) (local i64 i64 i64 i64 i32)
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 9
    local.set 8
    local.set 7
    local.get 8
    i64.add
    local.tee 6
    local.get 7
    local.get 9
    i64.add
    local.get 6
    local.get 8
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 9
    local.get 9
    local.get 7
    i64.lt_u
    local.get 9
    local.get 7
    i64.eq
    local.get 6
    local.get 8
    i64.lt_u
    i32.and
    i32.or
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
  (func $add_high (;11;) (type 11) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (result i64)
    (local $r.lo i64) (local $r.hi i64) (local i64 i64 i64 i64 i32)
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 9
    local.set 8
    local.set 7
    local.get 8
    i64.add
    local.tee 6
    local.get 7
    local.get 9
    i64.add
    local.get 6
    local.get 8
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 9
    local.get 9
    local.get 7
    i64.lt_u
    local.get 9
    local.get 7
    i64.eq
    local.get 6
    local.get 8
    i64.lt_u
    i32.and
    i32.or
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
    i64.shr_u
    local.get 8
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 7
    local.get 8
    i64.shr_u
    i64.const 0
    local.get 8
    i64.const 64
    i64.and
    i64.eqz
    select
    drop
    return
    unreachable
  )
  (func $sub_wrapping_high (;12;) (type 12) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (result i64)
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
    i64.shr_u
    local.get 8
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 7
    local.get 8
    i64.shr_u
    i64.const 0
    local.get 8
    i64.const 64
    i64.and
    i64.eqz
    select
    drop
    return
    unreachable
  )
  (func $shl_65 (;13;) (type 13) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    i64.const 65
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
  (func $shr_3 (;14;) (type 14) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    i64.const 3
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
    i64.shr_u
    local.get 5
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 4
    local.get 5
    i64.shr_u
    i64.const 0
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
  (func $add_literal (;15;) (type 15) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    i64.const -1
    i64.const 0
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
    local.tee 6
    local.get 6
    local.get 4
    i64.lt_u
    local.get 6
    local.get 4
    i64.eq
    local.get 3
    local.get 5
    i64.lt_u
    i32.and
    i32.or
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
  (func $sub_from_constant (;16;) (type 16) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    i64.const -1
    i64.const -1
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
    local.get 4
    local.get 6
    i64.lt_u
    local.get 4
    local.get 6
    i64.eq
    local.get 3
    local.get 5
    i64.lt_u
    i32.and
    i32.or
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
  (func $add_constant (;17;) (type 17) (param $sret i32) (param $a.lo i64) (param $a.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    i64.const 0
    i64.const 1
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
    local.tee 6
    local.get 6
    local.get 4
    i64.lt_u
    local.get 6
    local.get 4
    i64.eq
    local.get 3
    local.get 5
    i64.lt_u
    i32.and
    i32.or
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
  (func $nested (;18;) (type 18) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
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
    local.tee 10
    local.get 10
    local.get 8
    i64.lt_u
    local.get 10
    local.get 8
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get $c.lo
    local.get $c.hi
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
    local.get 8
    local.get 10
    i64.lt_u
    local.get 8
    local.get 10
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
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
    return
    unreachable
  )
  (func $nested_both (;19;) (type 19) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64) (param $d.lo i64) (param $d.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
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
    local.tee 12
    local.get 12
    local.get 10
    i64.lt_u
    local.get 12
    local.get 10
    i64.eq
    local.get 9
    local.get 11
    i64.lt_u
    i32.and
    i32.or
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
    local.get 10
    local.get 12
    i64.lt_u
    local.get 10
    local.get 12
    i64.eq
    local.get 9
    local.get 11
    i64.lt_u
    i32.and
    i32.or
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
    local.tee 12
    local.get 12
    local.get 10
    i64.lt_u
    local.get 12
    local.get 10
    i64.eq
    local.get 9
    local.get 11
    i64.lt_u
    i32.and
    i32.or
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
  (func $nested_right (;20;) (type 20) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.get $c.lo
    local.get $c.hi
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
    local.get 8
    local.get 10
    i64.lt_u
    local.get 8
    local.get 10
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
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
    local.get 8
    local.get 10
    i64.lt_u
    local.get 8
    local.get 10
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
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
    return
    unreachable
  )
  (func $wrapping_inside_checked (;21;) (type 21) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64)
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
    local.get $c.lo
    local.get $c.hi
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
    local.tee 10
    local.get 10
    local.get 8
    i64.lt_u
    local.get 10
    local.get 8
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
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
    return
    unreachable
  )
  (func $checked_inside_wrapping (;22;) (type 22) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.get $c.lo
    local.get $c.hi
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
    local.get 8
    local.get 10
    i64.lt_u
    local.get 8
    local.get 10
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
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
  (func $with_shifts (;23;) (type 23) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $n.lo i64) (param $n.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $n.lo
    local.get $n.hi
    drop
    local.set 9
    local.set 8
    local.set 7
    local.get 7
    local.get 9
    i64.shl
    i64.const 0
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 8
    local.get 9
    i64.shl
    local.get 7
    i64.const 1
    i64.shr_u
    local.get 9
    i64.const 63
    i64.xor
    i64.shr_u
    i64.or
    local.get 7
    local.get 9
    i64.shl
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get $b.lo
    local.get $b.hi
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
    i64.shr_u
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 8
    local.get 9
    i64.shr_u
    i64.const 0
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
    local.tee 10
    local.get 10
    local.get 8
    i64.lt_u
    local.get 10
    local.get 8
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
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
    return
    unreachable
  )
  (func $shift_by_sum (;24;) (type 24) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.get $c.lo
    local.get $c.hi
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
    local.tee 10
    local.get 10
    local.get 8
    i64.lt_u
    local.get 10
    local.get 8
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
    drop
    local.set 9
    local.set 8
    local.set 7
    local.get 7
    local.get 9
    i64.shl
    i64.const 0
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 8
    local.get 9
    i64.shl
    local.get 7
    i64.const 1
    i64.shr_u
    local.get 9
    i64.const 63
    i64.xor
    i64.shr_u
    i64.or
    local.get 7
    local.get 9
    i64.shl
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
  (func $with_bitwise (;25;) (type 25) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 10
    local.set 9
    local.get 10
    i64.and
    local.set 8
    local.get 9
    i64.and
    local.get 8
    local.get $a.lo
    local.get $a.hi
    local.get $c.lo
    local.get $c.hi
    local.set 10
    local.set 9
    local.get 10
    i64.or
    local.set 8
    local.get 9
    i64.or
    local.get 8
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
    local.tee 10
    local.get 10
    local.get 8
    i64.lt_u
    local.get 10
    local.get 8
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get $b.lo
    local.get $b.hi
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
    i64.shr_u
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 8
    local.get 9
    i64.shr_u
    i64.const 0
    local.get 9
    i64.const 64
    i64.and
    i64.eqz
    select
    local.set 10
    local.set 9
    local.get 10
    i64.xor
    local.set 8
    local.get 9
    i64.xor
    local.get 8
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
  (func $sum_equals (;26;) (type 26) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $e.lo i64) (param $e.hi i64) (result i32)
    (local i64 i64 i64 i64 i32)
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 9
    local.set 8
    local.set 7
    local.get 8
    i64.add
    local.tee 6
    local.get 7
    local.get 9
    i64.add
    local.get 6
    local.get 8
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 9
    local.get 9
    local.get 7
    i64.lt_u
    local.get 9
    local.get 7
    i64.eq
    local.get 6
    local.get 8
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get $e.lo
    local.get $e.hi
    local.set 9
    local.set 8
    local.get 9
    i64.xor
    local.set 7
    local.get 8
    i64.xor
    local.get 7
    i64.or
    i64.eqz
    return
    unreachable
  )
  (func $difference_below (;27;) (type 27) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64) (result i32)
    (local i64 i64 i64 i64 i32)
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
    local.get 7
    local.get 9
    i64.lt_u
    local.get 7
    local.get 9
    i64.eq
    local.get 6
    local.get 8
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get $c.lo
    local.get $c.hi
    local.set 9
    local.set 8
    local.set 7
    local.set 6
    local.get 7
    local.get 9
    i64.lt_u
    local.get 7
    local.get 9
    i64.eq
    local.get 6
    local.get 8
    i64.lt_u
    i32.and
    i32.or
    return
    unreachable
  )
  (func $discarded (;28;) (type 28) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (result i32)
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
    local.tee 7
    local.get 7
    local.get 5
    i64.lt_u
    local.get 7
    local.get 5
    i64.eq
    local.get 4
    local.get 6
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
    drop
    drop
    i32.const 7
    return
    unreachable
  )
  (func $field_sum (;29;) (type 29) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64)
    (local $w i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    i32.const 24
    i32.add
    local.get $y.lo
    local.get $y.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    local.set $w
    local.get $sret
    local.get $w
    i32.const 8
    i32.add
    local.tee 11
    i64.load
    local.get 11
    i64.load offset=8
    local.get $w
    i32.const 24
    i32.add
    local.tee 11
    i64.load
    local.get 11
    i64.load offset=8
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
    local.tee 10
    local.get 10
    local.get 8
    i64.lt_u
    local.get 10
    local.get 8
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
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
  (func $field_methods (;30;) (type 30) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64)
    (local $w i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    i32.const 24
    i32.add
    local.get $y.lo
    local.get $y.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    local.set $w
    local.get $sret
    local.get $__frame_ptr
    i32.const 40
    i32.add
    local.get $w
    call $Wallet.total
    local.get $__frame_ptr
    i64.load offset=40
    local.get $__frame_ptr
    i64.load offset=48
    local.get $__frame_ptr
    i32.const 40
    i32.add
    local.get $w
    call $Wallet.net
    local.get $__frame_ptr
    i64.load offset=40
    local.get $__frame_ptr
    i64.load offset=48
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
    local.get 8
    local.get 10
    i64.lt_u
    local.get 8
    local.get 10
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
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
  (func $field_update (;31;) (type 31) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64)
    (local $w i32) (local $copy i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32 i32 i32)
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
    local.get $x.lo
    local.get $x.hi
    local.set 11
    local.set 10
    local.tee 12
    local.get 10
    i64.store
    local.get 12
    local.get 11
    i64.store offset=8
    local.get $__frame_ptr
    local.set $w
    local.get $w
    i32.const 8
    i32.add
    local.get $w
    i32.const 8
    i32.add
    local.tee 12
    i64.load
    local.get 12
    i64.load offset=8
    local.get $y.lo
    local.get $y.hi
    local.set 11
    local.set 10
    local.set 9
    local.tee 8
    local.get 10
    i64.sub
    local.get 9
    local.get 11
    i64.sub
    local.get 8
    local.get 10
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.get 9
    local.get 11
    i64.lt_u
    local.get 9
    local.get 11
    i64.eq
    local.get 8
    local.get 10
    i64.lt_u
    i32.and
    i32.or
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
    local.get $w
    i32.const 24
    i32.add
    local.get $w
    i32.const 24
    i32.add
    local.tee 12
    i64.load
    local.get 12
    i64.load offset=8
    local.get $y.lo
    local.get $y.hi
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
    local.tee 11
    local.get 11
    local.get 9
    i64.lt_u
    local.get 11
    local.get 9
    i64.eq
    local.get 8
    local.get 10
    i64.lt_u
    i32.and
    i32.or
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
    local.get $w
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
    local.tee 11
    local.get 11
    local.get 9
    i64.lt_u
    local.get 11
    local.get 9
    i64.eq
    local.get 8
    local.get 10
    i64.lt_u
    i32.and
    i32.or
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
  (func $field_by_value (;32;) (type 32) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64)
    (local $w i32) (local $left.lo i64) (local $left.hi i64) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    i32.const 24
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
    local.set $w
    local.get $__frame_ptr
    i32.const 40
    i32.add
    local.get $w
    local.get $y.lo
    local.get $y.hi
    call $drain
    local.get $__frame_ptr
    i64.load offset=40
    local.get $__frame_ptr
    i64.load offset=48
    local.set $left.hi
    local.set $left.lo
    local.get $sret
    local.get $left.lo
    local.get $left.hi
    local.get $w
    i32.const 8
    i32.add
    local.tee 13
    i64.load
    local.get 13
    i64.load offset=8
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
    local.tee 12
    local.get 12
    local.get 10
    i64.lt_u
    local.get 12
    local.get 10
    i64.eq
    local.get 9
    local.get 11
    i64.lt_u
    i32.and
    i32.or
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
  (func $nested_fields (;33;) (type 33) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64)
    (local $b i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    i32.const 1
    i32.store8
    local.get $__frame_ptr
    i32.const 8
    i32.add
    i32.const 4
    i32.store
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
    i32.const 32
    i32.add
    local.get $y.lo
    local.get $y.hi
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
    i32.const 64
    i32.add
    local.get $y.lo
    local.get $y.hi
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
    local.get $x.lo
    local.get $x.hi
    local.get $y.lo
    local.get $y.hi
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
    local.tee 10
    local.get 10
    local.get 8
    i64.lt_u
    local.get 10
    local.get 8
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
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
    local.set $b
    local.get $sret
    local.get $b
    i32.const 48
    i32.add
    i32.const 32
    i32.add
    local.tee 11
    i64.load
    local.get 11
    i64.load offset=8
    local.get $b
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
    local.get 8
    local.get 10
    i64.lt_u
    local.get 8
    local.get 10
    i64.eq
    local.get 7
    local.get 9
    i64.lt_u
    i32.and
    i32.or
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
  (func $element_sum (;34;) (type 34) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64) (param $z.lo i64) (param $z.hi i64) (param $i i32)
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
      local.get 13
      i64.add
      local.tee 11
      local.get 12
      local.get 14
      i64.add
      local.get 11
      local.get 13
      i64.lt_u
      i64.extend_i32_u
      i64.add
      local.tee 14
      local.get 14
      local.get 12
      i64.lt_u
      local.get 14
      local.get 12
      i64.eq
      local.get 11
      local.get 13
      i64.lt_u
      i32.and
      i32.or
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
  (func $element_write (;35;) (type 35) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64) (param $i i32)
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
    i32.const 32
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
    local.set $arr
    local.get $i
    i32.const 3
    i32.lt_u
    if ;; label = @1
      local.get $arr
      local.get $i
      local.tee 8
      local.get 8
      i32.const 3
      i32.ge_u
      if ;; label = @2
        unreachable
      end
      i32.const 16
      i32.mul
      i32.add
      local.get $arr
      local.get $i
      local.tee 8
      local.get 8
      i32.const 3
      i32.ge_u
      if ;; label = @2
        unreachable
      end
      i32.const 16
      i32.mul
      i32.add
      local.tee 13
      i64.load
      local.get 13
      i64.load offset=8
      local.get $y.lo
      local.get $y.hi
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
      local.get 10
      local.get 12
      i64.lt_u
      local.get 10
      local.get 12
      i64.eq
      local.get 9
      local.get 11
      i64.lt_u
      i32.and
      i32.or
      if ;; label = @2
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
    end
    local.get $sret
    local.get $arr
    local.tee 13
    i64.load
    local.get 13
    i64.load offset=8
    local.get $arr
    i32.const 16
    i32.add
    local.tee 13
    i64.load
    local.get 13
    i64.load offset=8
    i64.const 1
    i64.const 0
    drop
    local.set 11
    local.set 10
    local.set 9
    local.get 9
    local.get 11
    i64.shr_u
    local.get 10
    i64.const 1
    i64.shl
    local.get 11
    i64.const 63
    i64.xor
    i64.shl
    i64.or
    local.get 10
    local.get 11
    i64.shr_u
    local.get 11
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 10
    local.get 11
    i64.shr_u
    i64.const 0
    local.get 11
    i64.const 64
    i64.and
    i64.eqz
    select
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
    local.tee 12
    local.get 12
    local.get 10
    i64.lt_u
    local.get 12
    local.get 10
    i64.eq
    local.get 9
    local.get 11
    i64.lt_u
    i32.and
    i32.or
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
    i32.const 48
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $array_by_value (;36;) (type 36) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $y.lo i64) (param $y.hi i64) (param $z.lo i64) (param $z.hi i64)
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
  (func $call_results (;37;) (type 37) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64)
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
    local.get $c.lo
    local.get $c.hi
    local.get $a.lo
    local.get $a.hi
    call $diff
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.set 11
    local.set 10
    local.set 9
    local.tee 8
    local.get 10
    i64.sub
    local.get 9
    local.get 11
    i64.sub
    local.get 8
    local.get 10
    i64.lt_u
    i64.extend_i32_u
    i64.sub
    local.get 9
    local.get 11
    i64.lt_u
    local.get 9
    local.get 11
    i64.eq
    local.get 8
    local.get 10
    i64.lt_u
    i32.and
    i32.or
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
    i32.const 16
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $call_arguments (;38;) (type 38) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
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
    local.get 8
    i64.add
    local.tee 6
    local.get 7
    local.get 9
    i64.add
    local.get 6
    local.get 8
    i64.lt_u
    i64.extend_i32_u
    i64.add
    local.tee 9
    local.get 9
    local.get 7
    i64.lt_u
    local.get 9
    local.get 7
    i64.eq
    local.get 6
    local.get 8
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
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
    local.get 7
    local.get 9
    i64.lt_u
    local.get 7
    local.get 9
    i64.eq
    local.get 6
    local.get 8
    i64.lt_u
    i32.and
    i32.or
    if ;; label = @1
      unreachable
    end
    call $sum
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
  (func $accumulate (;39;) (type 39) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $n i32)
    (local $acc.lo i64) (local $acc.hi i64) (local $i i32) (local i32 i32 i32 i64 i64 i64 i64 i32)
    i64.const 0
    i64.const 0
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
        local.get $x.lo
        local.get $x.hi
        local.set 13
        local.set 12
        local.set 11
        local.get 12
        i64.add
        local.tee 10
        local.get 11
        local.get 13
        i64.add
        local.get 10
        local.get 12
        i64.lt_u
        i64.extend_i32_u
        i64.add
        local.tee 13
        local.get 13
        local.get 11
        i64.lt_u
        local.get 13
        local.get 11
        i64.eq
        local.get 10
        local.get 12
        i64.lt_u
        i32.and
        i32.or
        if ;; label = @3
          unreachable
        end
        local.set $acc.hi
        local.set $acc.lo
        local.get $i
        i32.const 1
        local.set 8
        local.tee 7
        local.get 8
        i32.add
        local.tee 9
        local.get 7
        i32.lt_s
        local.get 8
        i32.const 0
        i32.lt_s
        i32.ne
        if ;; label = @3
          unreachable
        end
        local.get 9
        local.set $i
        br 0 (;@2;)
      end
    end
    local.get $sret
    local.get $acc.lo
    local.get $acc.hi
    local.set 13
    local.set 12
    local.tee 14
    local.get 12
    i64.store
    local.get 14
    local.get 13
    i64.store offset=8
    return
    unreachable
  )
  (func $doublings (;40;) (type 40) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $n i32)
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
        local.get $acc.lo
        local.get $acc.hi
        local.set 13
        local.set 12
        local.set 11
        local.get 12
        i64.add
        local.tee 10
        local.get 11
        local.get 13
        i64.add
        local.get 10
        local.get 12
        i64.lt_u
        i64.extend_i32_u
        i64.add
        local.get $acc.lo
        local.get $acc.hi
        i64.const 1
        i64.const 0
        drop
        local.set 12
        local.set 11
        local.set 10
        local.get 10
        local.get 12
        i64.shl
        i64.const 0
        local.get 12
        i64.const 64
        i64.and
        i64.eqz
        select
        local.get 11
        local.get 12
        i64.shl
        local.get 10
        i64.const 1
        i64.shr_u
        local.get 12
        i64.const 63
        i64.xor
        i64.shr_u
        i64.or
        local.get 10
        local.get 12
        i64.shl
        local.get 12
        i64.const 64
        i64.and
        i64.eqz
        select
        local.set 13
        local.set 12
        local.set 11
        local.tee 10
        local.get 12
        i64.sub
        local.get 11
        local.get 13
        i64.sub
        local.get 10
        local.get 12
        i64.lt_u
        i64.extend_i32_u
        i64.sub
        local.get 11
        local.get 13
        i64.lt_u
        local.get 11
        local.get 13
        i64.eq
        local.get 10
        local.get 12
        i64.lt_u
        i32.and
        i32.or
        if ;; label = @3
          unreachable
        end
        local.set $acc.hi
        local.set $acc.lo
        local.get $acc.lo
        local.get $acc.hi
        local.get $x.lo
        local.get $x.hi
        local.set 13
        local.set 12
        local.set 11
        local.get 12
        i64.add
        local.tee 10
        local.get 11
        local.get 13
        i64.add
        local.get 10
        local.get 12
        i64.lt_u
        i64.extend_i32_u
        i64.add
        local.tee 13
        local.get 13
        local.get 11
        i64.lt_u
        local.get 13
        local.get 11
        i64.eq
        local.get 10
        local.get 12
        i64.lt_u
        i32.and
        i32.or
        if ;; label = @3
          unreachable
        end
        local.set $acc.hi
        local.set $acc.lo
        local.get $i
        i32.const 1
        local.set 8
        local.tee 7
        local.get 8
        i32.add
        local.tee 9
        local.get 7
        i32.lt_s
        local.get 8
        i32.const 0
        i32.lt_s
        i32.ne
        if ;; label = @3
          unreachable
        end
        local.get 9
        local.set $i
        br 0 (;@2;)
      end
    end
    local.get $sret
    local.get $acc.lo
    local.get $acc.hi
    local.set 13
    local.set 12
    local.tee 14
    local.get 12
    i64.store
    local.get 14
    local.get 13
    i64.store offset=8
    return
    unreachable
  )
  (func $Wallet.total (;41;) (type 41) (param $sret i32) (param $self i32)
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
    local.tee 5
    local.get 5
    local.get 3
    i64.lt_u
    local.get 5
    local.get 3
    i64.eq
    local.get 2
    local.get 4
    i64.lt_u
    i32.and
    i32.or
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
  (func $Wallet.net (;42;) (type 42) (param $sret i32) (param $self i32)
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
    local.get 3
    local.get 5
    i64.lt_u
    local.get 3
    local.get 5
    i64.eq
    local.get 2
    local.get 4
    i64.lt_u
    i32.and
    i32.or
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
  (@custom "inference.checked" (after code) "\01#\00\01\02\03\04\06\0a\0b\0f\10\11\12\13\14\15\16\17\18\19\1a\1b\1c\1d\1e\1f !\22#%&'()*")
)
