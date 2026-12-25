(module $output
  (type (;0;) (func (param i32 i64 i64 i64 i64)))
  (type (;1;) (func (param i32 i64 i64 i64 i64)))
  (type (;2;) (func (param i32 i64 i64 i64 i64)))
  (type (;3;) (func (param i32 i64 i64 i64 i64)))
  (type (;4;) (func (param i32 i64 i64 i64 i64)))
  (type (;5;) (func (param i32 i64 i64 i64 i64)))
  (type (;6;) (func (param i32 i64 i64 i64 i64)))
  (type (;7;) (func (param i32 i64 i64 i64 i64)))
  (type (;8;) (func (param i32 i64 i64 i64 i64)))
  (type (;9;) (func (param i64 i64) (result i64)))
  (type (;10;) (func (param i64 i64) (result i32)))
  (type (;11;) (func (param i64 i64) (result i32)))
  (type (;12;) (func (param i32 i64 i64 i64 i64 i64 i64)))
  (type (;13;) (func (param i32 i64 i64 i64 i64)))
  (type (;14;) (func (param i32 i64 i64 i32)))
  (type (;15;) (func (param i32 i64 i64 i64 i64)))
  (type (;16;) (func (param i32 i32 i64 i64)))
  (type (;17;) (func (param i64 i64 i64 i64 i32) (result i32)))
  (type (;18;) (func (param i64 i64 i64 i64 i32) (result i32)))
  (type (;19;) (func (param i64 i64 i64 i64 i32)))
  (type (;20;) (func (param i64 i64 i64 i64 i32)))
  (memory (;0;) 1 1)
  (global (;0;) (mut i32) i32.const 65536)
  (export "mul_u" (func $mul_u))
  (export "mul_u_wrapping" (func $mul_u_wrapping))
  (export "mul_i" (func $mul_i))
  (export "mul_i_wrapping" (func $mul_i_wrapping))
  (export "div_u" (func $div_u))
  (export "rem_u" (func $rem_u))
  (export "div_i" (func $div_i))
  (export "rem_i" (func $rem_i))
  (export "whole_weeks" (func $whole_weeks))
  (export "seconds_left" (func $seconds_left))
  (export "round_trip" (func $round_trip))
  (export "scaled_quotient" (func $scaled_quotient))
  (export "ledger_share" (func $ledger_share))
  (export "power" (func $power))
  (export "mean" (func $mean))
  (export "memory" (memory 0))
  (export "__stack_pointer" (global 0))
  (func $scale (;0;) (type 0) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $k.lo i64) (param $k.hi i64)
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
    local.get $a.lo
    local.get $a.hi
    local.get $k.lo
    local.get $k.hi
    local.get $__frame_ptr
    call $__inf_mul128_u
    if ;; label = @1
      unreachable
    end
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
  (func $mul_u (;1;) (type 1) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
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
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.get $__frame_ptr
    call $__inf_mul128_u
    if ;; label = @1
      unreachable
    end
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
  (func $mul_u_wrapping (;2;) (type 2) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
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
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.get $__frame_ptr
    call $__inf_mul128_u
    drop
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
  (func $mul_i (;3;) (type 3) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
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
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.get $__frame_ptr
    call $__inf_mul128_s
    if ;; label = @1
      unreachable
    end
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
  (func $mul_i_wrapping (;4;) (type 4) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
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
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.get $__frame_ptr
    call $__inf_mul128_s
    drop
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
  (func $div_u (;5;) (type 5) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 9
    local.tee 8
    local.get 9
    local.get 8
    local.get 9
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_u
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
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $rem_u (;6;) (type 6) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 9
    local.tee 8
    local.get 9
    local.get 8
    local.get 9
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_u
    local.get $__frame_ptr
    i64.load offset=16
    local.get $__frame_ptr
    i64.load offset=24
    local.set 9
    local.set 8
    local.tee 10
    local.get 8
    i64.store
    local.get 10
    local.get 9
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $div_i (;7;) (type 7) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 9
    local.tee 8
    local.get 9
    local.get 8
    local.get 9
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 9
    local.set 8
    local.set 7
    local.tee 6
    local.get 7
    local.get 8
    local.get 9
    local.get 6
    local.get 7
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    local.get 8
    local.get 9
    i64.and
    i64.const -1
    i64.eq
    i32.and
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_s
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
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $rem_i (;8;) (type 8) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $sret
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    local.set 9
    local.tee 8
    local.get 9
    local.get 8
    local.get 9
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_s
    local.get $__frame_ptr
    i64.load offset=16
    local.get $__frame_ptr
    i64.load offset=24
    local.set 9
    local.set 8
    local.tee 10
    local.get 8
    i64.store
    local.get 10
    local.get 9
    i64.store offset=8
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $whole_weeks (;9;) (type 9) (param $n.lo i64) (param $n.hi i64) (result i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i64 i64 i64 i32)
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
    local.get $n.lo
    local.get $n.hi
    i64.const 604800
    i64.const 0
    local.set 9
    local.tee 8
    local.get 9
    local.get 8
    local.get 9
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_u
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.set 4
    local.set 3
    local.get 4
    i64.const 0
    i64.ne
    if ;; label = @1
      unreachable
    end
    local.get 3
    local.get 4
    drop
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $seconds_left (;10;) (type 10) (param $n.lo i64) (param $n.hi i64) (result i32)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i64 i64 i64 i32)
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
    local.get $n.lo
    local.get $n.hi
    i64.const 604800
    i64.const 0
    local.set 9
    local.tee 8
    local.get 9
    local.get 8
    local.get 9
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_u
    local.get $__frame_ptr
    i64.load offset=16
    local.get $__frame_ptr
    i64.load offset=24
    local.set 4
    local.set 3
    local.get 4
    i64.const 0
    i64.ne
    local.get 3
    i64.const 4294967295
    i64.gt_u
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 3
    local.get 4
    drop
    i32.wrap_i64
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $round_trip (;11;) (type 11) (param $n.lo i64) (param $n.hi i64) (result i32)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    i64.const 604800
    i64.const 0
    local.get $n.lo
    local.get $n.hi
    i64.const 604800
    i64.const 0
    local.set 6
    local.tee 5
    local.get 6
    local.get 5
    local.get 6
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_u
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.get $__frame_ptr
    call $__inf_mul128_u
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.get $n.lo
    local.get $n.hi
    i64.const 604800
    i64.const 0
    local.set 6
    local.tee 5
    local.get 6
    local.get 5
    local.get 6
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_u
    local.get $__frame_ptr
    i64.load offset=16
    local.get $__frame_ptr
    i64.load offset=24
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
    local.get $n.lo
    local.get $n.hi
    local.set 6
    local.set 5
    local.get 6
    i64.xor
    local.set 4
    local.get 5
    i64.xor
    local.get 4
    i64.or
    i64.eqz
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $scaled_quotient (;12;) (type 12) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64) (param $c.lo i64) (param $c.hi i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $sret
    local.get $__frame_ptr
    local.get $a.lo
    local.get $a.hi
    local.get $b.lo
    local.get $b.hi
    call $scale
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.get $c.lo
    local.get $c.hi
    local.set 11
    local.tee 10
    local.get 11
    local.get 10
    local.get 11
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_u
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.get $a.lo
    local.get $a.hi
    local.get $c.lo
    local.get $c.hi
    local.set 11
    local.tee 10
    local.get 11
    local.get 10
    local.get 11
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_u
    local.get $__frame_ptr
    i64.load offset=16
    local.get $__frame_ptr
    i64.load offset=24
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
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $ledger_share (;13;) (type 13) (param $sret i32) (param $funds.lo i64) (param $funds.hi i64) (param $parts.lo i64) (param $parts.hi i64)
    (local $ledger i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $funds.lo
    local.get $funds.hi
    local.set 10
    local.set 9
    local.tee 11
    local.get 9
    i64.store
    local.get 11
    local.get 10
    i64.store offset=8
    local.get $__frame_ptr
    local.set $ledger
    local.get $sret
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $ledger
    local.get $parts.lo
    local.get $parts.hi
    call $Ledger.share
    local.get $__frame_ptr
    i64.load offset=24
    local.get $__frame_ptr
    i64.load offset=32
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
  (func $power (;14;) (type 14) (param $sret i32) (param $x.lo i64) (param $x.hi i64) (param $n i32)
    (local $r.lo i64) (local $r.hi i64) (local $k i32) (local $__frame_ptr i32) (local i32 i32 i32 i64 i64 i64 i64 i32)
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
    i64.const 1
    i64.const 0
    local.set $r.hi
    local.set $r.lo
    i32.const 0
    local.set $k
    block ;; label = @1
      loop ;; label = @2
        local.get $k
        local.get $n
        i32.lt_s
        i32.eqz
        br_if 1 (;@1;)
        local.get $r.lo
        local.get $r.hi
        local.get $x.lo
        local.get $x.hi
        local.get $__frame_ptr
        call $__inf_mul128_s
        if ;; label = @3
          unreachable
        end
        local.get $__frame_ptr
        i64.load
        local.get $__frame_ptr
        i64.load offset=8
        local.set $r.hi
        local.set $r.lo
        local.get $k
        i32.const 1
        local.set 9
        local.tee 8
        local.get 9
        i32.add
        local.tee 10
        local.get 8
        i32.lt_s
        local.get 9
        i32.const 0
        i32.lt_s
        i32.ne
        if ;; label = @3
          unreachable
        end
        local.get 10
        local.set $k
        br 0 (;@2;)
      end
    end
    local.get $sret
    local.get $r.lo
    local.get $r.hi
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
    global.set 0
    return
    unreachable
  )
  (func $mean (;15;) (type 15) (param $sret i32) (param $a.lo i64) (param $a.hi i64) (param $b.lo i64) (param $b.hi i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $sret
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
    i64.const 2
    i64.const 0
    local.set 9
    local.tee 8
    local.get 9
    local.get 8
    local.get 9
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.set 9
    local.set 8
    local.set 7
    local.tee 6
    local.get 7
    local.get 8
    local.get 9
    local.get 6
    local.get 7
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    local.get 8
    local.get 9
    i64.and
    i64.const -1
    i64.eq
    i32.and
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_s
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
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $Ledger.share (;16;) (type 16) (param $sret i32) (param $self i32) (param $parts.lo i64) (param $parts.hi i64)
    (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $sret
    local.get $self
    i32.const 8
    i32.add
    local.tee 9
    i64.load
    local.get 9
    i64.load offset=8
    local.get $parts.lo
    local.get $parts.hi
    local.set 8
    local.tee 7
    local.get 8
    local.get 7
    local.get 8
    i64.or
    i64.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    call $__inf_divmod128_u
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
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
    i32.const 32
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $__inf_mul128_u (;17;) (type 17) (param i64 i64 i64 i64 i32) (result i32)
    (local i64 i64 i64 i64 i32)
    local.get 1
    i64.const 0
    i64.ne
    local.get 3
    i64.const 0
    i64.ne
    i32.and
    local.set 9
    local.get 0
    i64.const 4294967295
    i64.and
    local.get 2
    i64.const 32
    i64.shr_u
    i64.mul
    local.set 6
    local.get 0
    i64.const 32
    i64.shr_u
    local.get 2
    i64.const 4294967295
    i64.and
    i64.mul
    local.set 7
    local.get 0
    i64.const 32
    i64.shr_u
    local.get 2
    i64.const 32
    i64.shr_u
    i64.mul
    local.get 6
    i64.const 32
    i64.shr_u
    i64.add
    local.get 7
    i64.const 32
    i64.shr_u
    i64.add
    local.get 0
    i64.const 4294967295
    i64.and
    local.get 2
    i64.const 4294967295
    i64.and
    i64.mul
    i64.const 32
    i64.shr_u
    local.get 6
    i64.const 4294967295
    i64.and
    i64.add
    local.get 7
    i64.const 4294967295
    i64.and
    i64.add
    i64.const 32
    i64.shr_u
    i64.add
    local.set 5
    local.get 0
    i64.const 4294967295
    i64.and
    local.get 3
    i64.const 32
    i64.shr_u
    i64.mul
    local.set 6
    local.get 0
    i64.const 32
    i64.shr_u
    local.get 3
    i64.const 4294967295
    i64.and
    i64.mul
    local.set 7
    local.get 0
    i64.const 32
    i64.shr_u
    local.get 3
    i64.const 32
    i64.shr_u
    i64.mul
    local.get 6
    i64.const 32
    i64.shr_u
    i64.add
    local.get 7
    i64.const 32
    i64.shr_u
    i64.add
    local.get 0
    i64.const 4294967295
    i64.and
    local.get 3
    i64.const 4294967295
    i64.and
    i64.mul
    i64.const 32
    i64.shr_u
    local.get 6
    i64.const 4294967295
    i64.and
    i64.add
    local.get 7
    i64.const 4294967295
    i64.and
    i64.add
    i64.const 32
    i64.shr_u
    i64.add
    i64.const 0
    i64.ne
    local.get 9
    i32.or
    local.set 9
    local.get 5
    local.get 0
    local.get 3
    i64.mul
    local.tee 8
    i64.add
    local.tee 5
    local.get 8
    i64.lt_u
    local.get 9
    i32.or
    local.set 9
    local.get 1
    i64.const 4294967295
    i64.and
    local.get 2
    i64.const 32
    i64.shr_u
    i64.mul
    local.set 6
    local.get 1
    i64.const 32
    i64.shr_u
    local.get 2
    i64.const 4294967295
    i64.and
    i64.mul
    local.set 7
    local.get 1
    i64.const 32
    i64.shr_u
    local.get 2
    i64.const 32
    i64.shr_u
    i64.mul
    local.get 6
    i64.const 32
    i64.shr_u
    i64.add
    local.get 7
    i64.const 32
    i64.shr_u
    i64.add
    local.get 1
    i64.const 4294967295
    i64.and
    local.get 2
    i64.const 4294967295
    i64.and
    i64.mul
    i64.const 32
    i64.shr_u
    local.get 6
    i64.const 4294967295
    i64.and
    i64.add
    local.get 7
    i64.const 4294967295
    i64.and
    i64.add
    i64.const 32
    i64.shr_u
    i64.add
    i64.const 0
    i64.ne
    local.get 9
    i32.or
    local.set 9
    local.get 5
    local.get 1
    local.get 2
    i64.mul
    local.tee 8
    i64.add
    local.tee 5
    local.get 8
    i64.lt_u
    local.get 9
    i32.or
    local.set 9
    local.get 0
    local.get 2
    i64.mul
    local.set 8
    local.get 4
    local.get 8
    i64.store
    local.get 4
    local.get 5
    i64.store offset=8
    local.get 9
  )
  (func $__inf_mul128_s (;18;) (type 18) (param i64 i64 i64 i64 i32) (result i32)
    (local i64 i64 i64 i64 i32 i32)
    local.get 1
    local.get 3
    i64.xor
    i64.const 0
    i64.lt_s
    local.set 10
    local.get 1
    i64.const 0
    i64.lt_s
    if ;; label = @1
      i64.const 0
      local.get 1
      i64.sub
      local.get 0
      i64.const 0
      i64.ne
      i64.extend_i32_u
      i64.sub
      local.set 1
      i64.const 0
      local.get 0
      i64.sub
      local.set 0
    end
    local.get 3
    i64.const 0
    i64.lt_s
    if ;; label = @1
      i64.const 0
      local.get 3
      i64.sub
      local.get 2
      i64.const 0
      i64.ne
      i64.extend_i32_u
      i64.sub
      local.set 3
      i64.const 0
      local.get 2
      i64.sub
      local.set 2
    end
    local.get 1
    i64.const 0
    i64.ne
    local.get 3
    i64.const 0
    i64.ne
    i32.and
    local.set 9
    local.get 0
    i64.const 4294967295
    i64.and
    local.get 2
    i64.const 32
    i64.shr_u
    i64.mul
    local.set 6
    local.get 0
    i64.const 32
    i64.shr_u
    local.get 2
    i64.const 4294967295
    i64.and
    i64.mul
    local.set 7
    local.get 0
    i64.const 32
    i64.shr_u
    local.get 2
    i64.const 32
    i64.shr_u
    i64.mul
    local.get 6
    i64.const 32
    i64.shr_u
    i64.add
    local.get 7
    i64.const 32
    i64.shr_u
    i64.add
    local.get 0
    i64.const 4294967295
    i64.and
    local.get 2
    i64.const 4294967295
    i64.and
    i64.mul
    i64.const 32
    i64.shr_u
    local.get 6
    i64.const 4294967295
    i64.and
    i64.add
    local.get 7
    i64.const 4294967295
    i64.and
    i64.add
    i64.const 32
    i64.shr_u
    i64.add
    local.set 5
    local.get 0
    i64.const 4294967295
    i64.and
    local.get 3
    i64.const 32
    i64.shr_u
    i64.mul
    local.set 6
    local.get 0
    i64.const 32
    i64.shr_u
    local.get 3
    i64.const 4294967295
    i64.and
    i64.mul
    local.set 7
    local.get 0
    i64.const 32
    i64.shr_u
    local.get 3
    i64.const 32
    i64.shr_u
    i64.mul
    local.get 6
    i64.const 32
    i64.shr_u
    i64.add
    local.get 7
    i64.const 32
    i64.shr_u
    i64.add
    local.get 0
    i64.const 4294967295
    i64.and
    local.get 3
    i64.const 4294967295
    i64.and
    i64.mul
    i64.const 32
    i64.shr_u
    local.get 6
    i64.const 4294967295
    i64.and
    i64.add
    local.get 7
    i64.const 4294967295
    i64.and
    i64.add
    i64.const 32
    i64.shr_u
    i64.add
    i64.const 0
    i64.ne
    local.get 9
    i32.or
    local.set 9
    local.get 5
    local.get 0
    local.get 3
    i64.mul
    local.tee 8
    i64.add
    local.tee 5
    local.get 8
    i64.lt_u
    local.get 9
    i32.or
    local.set 9
    local.get 1
    i64.const 4294967295
    i64.and
    local.get 2
    i64.const 32
    i64.shr_u
    i64.mul
    local.set 6
    local.get 1
    i64.const 32
    i64.shr_u
    local.get 2
    i64.const 4294967295
    i64.and
    i64.mul
    local.set 7
    local.get 1
    i64.const 32
    i64.shr_u
    local.get 2
    i64.const 32
    i64.shr_u
    i64.mul
    local.get 6
    i64.const 32
    i64.shr_u
    i64.add
    local.get 7
    i64.const 32
    i64.shr_u
    i64.add
    local.get 1
    i64.const 4294967295
    i64.and
    local.get 2
    i64.const 4294967295
    i64.and
    i64.mul
    i64.const 32
    i64.shr_u
    local.get 6
    i64.const 4294967295
    i64.and
    i64.add
    local.get 7
    i64.const 4294967295
    i64.and
    i64.add
    i64.const 32
    i64.shr_u
    i64.add
    i64.const 0
    i64.ne
    local.get 9
    i32.or
    local.set 9
    local.get 5
    local.get 1
    local.get 2
    i64.mul
    local.tee 8
    i64.add
    local.tee 5
    local.get 8
    i64.lt_u
    local.get 9
    i32.or
    local.set 9
    local.get 0
    local.get 2
    i64.mul
    local.set 8
    local.get 5
    i64.const 0
    i64.lt_s
    local.get 10
    local.get 8
    local.get 5
    i64.const -9223372036854775808
    i64.xor
    i64.or
    i64.eqz
    i32.and
    i32.eqz
    i32.and
    local.get 9
    i32.or
    local.set 9
    local.get 10
    if ;; label = @1
      i64.const 0
      local.get 5
      i64.sub
      local.get 8
      i64.const 0
      i64.ne
      i64.extend_i32_u
      i64.sub
      local.set 5
      i64.const 0
      local.get 8
      i64.sub
      local.set 8
    end
    local.get 4
    local.get 8
    i64.store
    local.get 4
    local.get 5
    i64.store offset=8
    local.get 9
  )
  (func $__inf_divmod128_u (;19;) (type 19) (param i64 i64 i64 i64 i32)
    (local i64 i64 i32 i64 i64 i64 i64 i64)
    local.get 3
    i64.eqz
    local.get 2
    i64.const 0
    i64.ne
    i32.and
    if ;; label = @1
      local.get 1
      local.get 2
      i64.rem_u
      local.set 5
      local.get 1
      local.get 2
      i64.div_u
      local.set 1
      local.get 5
      i64.eqz
      if ;; label = @2
        local.get 0
        local.get 2
        i64.rem_u
        local.set 5
        local.get 0
        local.get 2
        i64.div_u
        local.set 0
      else
        local.get 2
        i64.const 32
        i64.shr_u
        i64.eqz
        if ;; label = @3
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          local.set 5
          local.get 0
          i64.const 32
          i64.shl
          local.get 5
          local.get 2
          i64.div_u
          i64.add
          local.set 0
          local.get 5
          local.get 2
          i64.rem_u
          local.set 5
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          local.set 5
          local.get 0
          i64.const 32
          i64.shl
          local.get 5
          local.get 2
          i64.div_u
          i64.add
          local.set 0
          local.get 5
          local.get 2
          i64.rem_u
          local.set 5
        else
          local.get 2
          i64.clz
          local.set 8
          local.get 5
          local.get 8
          i64.shl
          local.get 0
          i64.const 1
          i64.shr_u
          i64.const 63
          local.get 8
          i64.sub
          i64.shr_u
          i64.add
          local.set 5
          local.get 0
          local.get 8
          i64.shl
          local.set 0
          local.get 2
          local.get 8
          i64.shl
          local.set 2
          local.get 2
          i64.const 32
          i64.shr_u
          local.set 9
          local.get 2
          i64.const 4294967295
          i64.and
          local.set 10
          local.get 5
          local.get 9
          i64.div_u
          local.set 11
          local.get 5
          local.get 9
          i64.rem_u
          local.set 5
          local.get 5
          i64.const 32
          i64.shr_u
          i64.eqz
          local.get 11
          local.get 10
          i64.mul
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          i64.gt_u
          i32.and
          i64.extend_i32_u
          local.set 12
          local.get 11
          local.get 12
          i64.sub
          local.set 11
          local.get 5
          local.get 9
          local.get 12
          i64.mul
          i64.add
          local.set 5
          local.get 5
          i64.const 32
          i64.shr_u
          i64.eqz
          local.get 11
          local.get 10
          i64.mul
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          i64.gt_u
          i32.and
          i64.extend_i32_u
          local.set 12
          local.get 11
          local.get 12
          i64.sub
          local.set 11
          local.get 5
          local.get 9
          local.get 12
          i64.mul
          i64.add
          local.set 5
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          local.get 11
          local.get 10
          i64.mul
          i64.sub
          local.set 5
          local.get 0
          i64.const 32
          i64.shl
          local.get 11
          i64.add
          local.set 0
          local.get 5
          local.get 9
          i64.div_u
          local.set 11
          local.get 5
          local.get 9
          i64.rem_u
          local.set 5
          local.get 5
          i64.const 32
          i64.shr_u
          i64.eqz
          local.get 11
          local.get 10
          i64.mul
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          i64.gt_u
          i32.and
          i64.extend_i32_u
          local.set 12
          local.get 11
          local.get 12
          i64.sub
          local.set 11
          local.get 5
          local.get 9
          local.get 12
          i64.mul
          i64.add
          local.set 5
          local.get 5
          i64.const 32
          i64.shr_u
          i64.eqz
          local.get 11
          local.get 10
          i64.mul
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          i64.gt_u
          i32.and
          i64.extend_i32_u
          local.set 12
          local.get 11
          local.get 12
          i64.sub
          local.set 11
          local.get 5
          local.get 9
          local.get 12
          i64.mul
          i64.add
          local.set 5
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          local.get 11
          local.get 10
          i64.mul
          i64.sub
          local.set 5
          local.get 0
          i64.const 32
          i64.shl
          local.get 11
          i64.add
          local.set 0
          local.get 5
          local.get 8
          i64.shr_u
          local.set 5
        end
      end
    else
      local.get 1
      local.set 5
      local.get 0
      local.set 1
      i64.const 0
      local.set 0
      i32.const 64
      local.set 7
      loop ;; label = @2
        local.get 6
        i64.const 1
        i64.shl
        local.get 5
        i64.const 63
        i64.shr_u
        i64.or
        local.set 6
        local.get 5
        i64.const 1
        i64.shl
        local.get 1
        i64.const 63
        i64.shr_u
        i64.or
        local.set 5
        local.get 1
        i64.const 1
        i64.shl
        local.get 0
        i64.const 63
        i64.shr_u
        i64.or
        local.set 1
        local.get 0
        i64.const 1
        i64.shl
        local.set 0
        local.get 6
        local.get 3
        i64.gt_u
        local.get 6
        local.get 3
        i64.eq
        local.get 5
        local.get 2
        i64.ge_u
        i32.and
        i32.or
        if ;; label = @3
          local.get 6
          local.get 3
          i64.sub
          local.get 5
          local.get 2
          i64.lt_u
          i64.extend_i32_u
          i64.sub
          local.set 6
          local.get 5
          local.get 2
          i64.sub
          local.set 5
          local.get 0
          i64.const 1
          i64.or
          local.set 0
        end
        local.get 7
        i32.const 1
        i32.sub
        local.tee 7
        br_if 0 (;@2;)
      end
    end
    local.get 4
    local.get 0
    i64.store
    local.get 4
    local.get 1
    i64.store offset=8
    local.get 4
    local.get 5
    i64.store offset=16
    local.get 4
    local.get 6
    i64.store offset=24
  )
  (func $__inf_divmod128_s (;20;) (type 20) (param i64 i64 i64 i64 i32)
    (local i64 i64 i32 i64 i64 i64 i64 i64 i32 i32)
    local.get 1
    i64.const 0
    i64.lt_s
    local.set 14
    local.get 1
    local.get 3
    i64.xor
    i64.const 0
    i64.lt_s
    local.set 13
    local.get 1
    i64.const 0
    i64.lt_s
    if ;; label = @1
      i64.const 0
      local.get 1
      i64.sub
      local.get 0
      i64.const 0
      i64.ne
      i64.extend_i32_u
      i64.sub
      local.set 1
      i64.const 0
      local.get 0
      i64.sub
      local.set 0
    end
    local.get 3
    i64.const 0
    i64.lt_s
    if ;; label = @1
      i64.const 0
      local.get 3
      i64.sub
      local.get 2
      i64.const 0
      i64.ne
      i64.extend_i32_u
      i64.sub
      local.set 3
      i64.const 0
      local.get 2
      i64.sub
      local.set 2
    end
    local.get 3
    i64.eqz
    local.get 2
    i64.const 0
    i64.ne
    i32.and
    if ;; label = @1
      local.get 1
      local.get 2
      i64.rem_u
      local.set 5
      local.get 1
      local.get 2
      i64.div_u
      local.set 1
      local.get 5
      i64.eqz
      if ;; label = @2
        local.get 0
        local.get 2
        i64.rem_u
        local.set 5
        local.get 0
        local.get 2
        i64.div_u
        local.set 0
      else
        local.get 2
        i64.const 32
        i64.shr_u
        i64.eqz
        if ;; label = @3
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          local.set 5
          local.get 0
          i64.const 32
          i64.shl
          local.get 5
          local.get 2
          i64.div_u
          i64.add
          local.set 0
          local.get 5
          local.get 2
          i64.rem_u
          local.set 5
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          local.set 5
          local.get 0
          i64.const 32
          i64.shl
          local.get 5
          local.get 2
          i64.div_u
          i64.add
          local.set 0
          local.get 5
          local.get 2
          i64.rem_u
          local.set 5
        else
          local.get 2
          i64.clz
          local.set 8
          local.get 5
          local.get 8
          i64.shl
          local.get 0
          i64.const 1
          i64.shr_u
          i64.const 63
          local.get 8
          i64.sub
          i64.shr_u
          i64.add
          local.set 5
          local.get 0
          local.get 8
          i64.shl
          local.set 0
          local.get 2
          local.get 8
          i64.shl
          local.set 2
          local.get 2
          i64.const 32
          i64.shr_u
          local.set 9
          local.get 2
          i64.const 4294967295
          i64.and
          local.set 10
          local.get 5
          local.get 9
          i64.div_u
          local.set 11
          local.get 5
          local.get 9
          i64.rem_u
          local.set 5
          local.get 5
          i64.const 32
          i64.shr_u
          i64.eqz
          local.get 11
          local.get 10
          i64.mul
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          i64.gt_u
          i32.and
          i64.extend_i32_u
          local.set 12
          local.get 11
          local.get 12
          i64.sub
          local.set 11
          local.get 5
          local.get 9
          local.get 12
          i64.mul
          i64.add
          local.set 5
          local.get 5
          i64.const 32
          i64.shr_u
          i64.eqz
          local.get 11
          local.get 10
          i64.mul
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          i64.gt_u
          i32.and
          i64.extend_i32_u
          local.set 12
          local.get 11
          local.get 12
          i64.sub
          local.set 11
          local.get 5
          local.get 9
          local.get 12
          i64.mul
          i64.add
          local.set 5
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          local.get 11
          local.get 10
          i64.mul
          i64.sub
          local.set 5
          local.get 0
          i64.const 32
          i64.shl
          local.get 11
          i64.add
          local.set 0
          local.get 5
          local.get 9
          i64.div_u
          local.set 11
          local.get 5
          local.get 9
          i64.rem_u
          local.set 5
          local.get 5
          i64.const 32
          i64.shr_u
          i64.eqz
          local.get 11
          local.get 10
          i64.mul
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          i64.gt_u
          i32.and
          i64.extend_i32_u
          local.set 12
          local.get 11
          local.get 12
          i64.sub
          local.set 11
          local.get 5
          local.get 9
          local.get 12
          i64.mul
          i64.add
          local.set 5
          local.get 5
          i64.const 32
          i64.shr_u
          i64.eqz
          local.get 11
          local.get 10
          i64.mul
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          i64.gt_u
          i32.and
          i64.extend_i32_u
          local.set 12
          local.get 11
          local.get 12
          i64.sub
          local.set 11
          local.get 5
          local.get 9
          local.get 12
          i64.mul
          i64.add
          local.set 5
          local.get 5
          i64.const 32
          i64.shl
          local.get 0
          i64.const 32
          i64.shr_u
          i64.add
          local.get 11
          local.get 10
          i64.mul
          i64.sub
          local.set 5
          local.get 0
          i64.const 32
          i64.shl
          local.get 11
          i64.add
          local.set 0
          local.get 5
          local.get 8
          i64.shr_u
          local.set 5
        end
      end
    else
      local.get 1
      local.set 5
      local.get 0
      local.set 1
      i64.const 0
      local.set 0
      i32.const 64
      local.set 7
      loop ;; label = @2
        local.get 6
        i64.const 1
        i64.shl
        local.get 5
        i64.const 63
        i64.shr_u
        i64.or
        local.set 6
        local.get 5
        i64.const 1
        i64.shl
        local.get 1
        i64.const 63
        i64.shr_u
        i64.or
        local.set 5
        local.get 1
        i64.const 1
        i64.shl
        local.get 0
        i64.const 63
        i64.shr_u
        i64.or
        local.set 1
        local.get 0
        i64.const 1
        i64.shl
        local.set 0
        local.get 6
        local.get 3
        i64.gt_u
        local.get 6
        local.get 3
        i64.eq
        local.get 5
        local.get 2
        i64.ge_u
        i32.and
        i32.or
        if ;; label = @3
          local.get 6
          local.get 3
          i64.sub
          local.get 5
          local.get 2
          i64.lt_u
          i64.extend_i32_u
          i64.sub
          local.set 6
          local.get 5
          local.get 2
          i64.sub
          local.set 5
          local.get 0
          i64.const 1
          i64.or
          local.set 0
        end
        local.get 7
        i32.const 1
        i32.sub
        local.tee 7
        br_if 0 (;@2;)
      end
    end
    local.get 13
    if ;; label = @1
      i64.const 0
      local.get 1
      i64.sub
      local.get 0
      i64.const 0
      i64.ne
      i64.extend_i32_u
      i64.sub
      local.set 1
      i64.const 0
      local.get 0
      i64.sub
      local.set 0
    end
    local.get 14
    if ;; label = @1
      i64.const 0
      local.get 6
      i64.sub
      local.get 5
      i64.const 0
      i64.ne
      i64.extend_i32_u
      i64.sub
      local.set 6
      i64.const 0
      local.get 5
      i64.sub
      local.set 5
    end
    local.get 4
    local.get 0
    i64.store
    local.get 4
    local.get 1
    i64.store offset=8
    local.get 4
    local.get 5
    i64.store offset=16
    local.get 4
    local.get 6
    i64.store offset=24
  )
  (@custom "inference.checked" (after code) "\01\08\00\01\03\09\0a\0b\0c\0e")
)
