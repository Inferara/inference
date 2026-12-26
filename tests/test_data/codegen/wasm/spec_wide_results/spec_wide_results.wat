(module $output
  (type (;0;) (func (param i32 i32)))
  (type (;1;) (func (param i32 i64 i64)))
  (type (;2;) (func (param i32 i64 i64)))
  (type (;3;) (func (param i32 i32 i32)))
  (type (;4;) (func (param i32)))
  (type (;5;) (func (param i64 i64)))
  (type (;6;) (func (param i64 i64)))
  (type (;7;) (func (param i32 i32)))
  (type (;8;) (func (param i64 i64) (result i64)))
  (type (;9;) (func (param i32 i64 i64 i32) (result i32)))
  (type (;10;) (func (param i32 i64 i64 i32) (result i64)))
  (memory (;0;) 1 1)
  (global (;0;) (mut i32) i32.const 65536)
  (export "memory" (memory 0))
  (export "__stack_pointer" (global 0))
  (func $decode (;0;) (type 0) (param $sret i32) (param $h i32)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $h
    i64.load
    i64.const 0
    i64.const 64
    i64.const 0
    drop
    local.set 4
    local.set 3
    local.set 2
    local.get 2
    local.get 4
    i64.shl
    i64.const 0
    local.get 4
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get 3
    local.get 4
    i64.shl
    local.get 2
    i64.const 1
    i64.shr_u
    local.get 4
    i64.const 63
    i64.xor
    i64.shr_u
    i64.or
    local.get 2
    local.get 4
    i64.shl
    local.get 4
    i64.const 64
    i64.and
    i64.eqz
    select
    local.get $h
    i32.const 8
    i32.add
    i64.load
    i64.const 0
    local.set 5
    local.set 4
    local.get 5
    i64.or
    local.set 3
    local.get 4
    i64.or
    local.get 3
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
  (func $encode (;1;) (type 1) (param $sret i32) (param $n.lo i64) (param $n.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $n.lo
    local.get $n.hi
    i64.const 64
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
    drop
    i64.store
    local.get $sret
    i32.const 8
    i32.add
    local.get $n.lo
    local.get $n.hi
    drop
    i64.store
    return
    unreachable
  )
  (func $mirror (;2;) (type 2) (param $sret i32) (param $n.lo i64) (param $n.hi i64)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $n.lo
    local.get $n.hi
    i64.const -1
    i64.xor
    local.set 4
    i64.const -1
    i64.xor
    local.get 4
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
  (func $renumber (;3;) (type 3) (param $sret i32) (param $e i32) (param $seq i32)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $seq
    i32.store16
    local.get $sret
    i32.const 8
    i32.add
    local.get $e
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
    return
    unreachable
  )
  (func $a_head_survives_its_encoding (;4;) (type 4) (param $h i32)
    (local $back i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $h
    call $decode
    local.get $__frame_ptr
    i64.load offset=16
    local.get $__frame_ptr
    i64.load offset=24
    call $encode
    local.get $__frame_ptr
    local.set $back
    local.get $back
    local.get $h
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
  )
  (func $a_number_survives_its_split (;5;) (type 5) (param $n.lo i64) (param $n.hi i64)
    (local $h i32) (local $back.lo i64) (local $back.hi i64) (local $__frame_ptr i32) (local i64 i64 i64 i64 i64 i64 i64 i32)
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
    local.get $n.lo
    local.get $n.hi
    call $encode
    local.get $__frame_ptr
    local.set $h
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $h
    call $decode
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $h
    call $decode
    local.get $__frame_ptr
    i64.load offset=16
    local.get $__frame_ptr
    i64.load offset=24
    local.set $back.hi
    local.set $back.lo
    local.get $back.lo
    local.get $back.hi
    local.get $n.lo
    local.get $n.hi
    local.set 12
    local.set 11
    local.get 12
    i64.xor
    local.set 10
    local.get 11
    i64.xor
    local.get 10
    i64.or
    i64.eqz
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $back.lo
    local.get $back.hi
    local.set 7
    local.set 6
    local.get 7
    i64.const 0
    i64.ne
    if ;; label = @1
      unreachable
    end
    local.get 6
    local.get 7
    drop
    local.get $h
    i32.const 8
    i32.add
    i64.load
    i64.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
  )
  (func $a_mirrored_amount_changes_sides (;6;) (type 6) (param $n.lo i64) (param $n.hi i64)
    (local $m.lo i64) (local $m.hi i64) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $__frame_ptr
    local.get $n.lo
    local.get $n.hi
    call $mirror
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.set $m.hi
    local.set $m.lo
    local.get $m.lo
    local.get $m.hi
    i64.const 0
    i64.const 0
    local.set 8
    local.set 7
    local.set 6
    local.set 5
    local.get 6
    local.get 8
    i64.lt_s
    local.get 6
    local.get 8
    i64.eq
    local.get 5
    local.get 7
    i64.lt_u
    i32.and
    i32.or
    local.get $n.lo
    local.get $n.hi
    i64.const 0
    i64.const 0
    local.set 8
    local.set 7
    local.set 6
    local.set 5
    local.get 6
    local.get 8
    i64.gt_s
    local.get 6
    local.get 8
    i64.eq
    local.get 5
    local.get 7
    i64.ge_u
    i32.and
    i32.or
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $m.lo
    local.get $m.hi
    local.get $n.lo
    local.get $n.hi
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
    i64.const -1
    i64.const -1
    local.set 8
    local.set 7
    local.get 8
    i64.xor
    local.set 6
    local.get 7
    i64.xor
    local.get 6
    i64.or
    i64.eqz
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    local.get $m.lo
    local.get $m.hi
    call $mirror
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i64.load offset=8
    local.get $n.lo
    local.get $n.hi
    local.set 8
    local.set 7
    local.get 8
    i64.xor
    local.set 6
    local.get 7
    i64.xor
    local.get 6
    i64.or
    i64.eqz
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $renumbering_keeps_the_amount (;7;) (type 7) (param $e i32) (param $seq i32)
    (local $next i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $e
    local.get $seq
    call $renumber
    local.get $__frame_ptr
    local.set $next
    local.get $next
    i32.const 8
    i32.add
    local.tee 8
    i64.load
    local.get 8
    i64.load offset=8
    local.get $e
    i32.const 8
    i32.add
    local.tee 8
    i64.load
    local.get 8
    i64.load offset=8
    local.set 7
    local.set 6
    local.get 7
    i64.xor
    local.set 5
    local.get 6
    i64.xor
    local.get 5
    i64.or
    i64.eqz
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $next
    i32.load16_u
    local.get $seq
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $next
    i32.const 8
    i32.add
    local.tee 8
    i64.load
    local.get 8
    i64.load offset=8
    call $mirror
    local.get $__frame_ptr
    i64.load offset=24
    local.get $__frame_ptr
    i64.load offset=32
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $e
    i32.const 8
    i32.add
    local.tee 8
    i64.load
    local.get 8
    i64.load offset=8
    call $mirror
    local.get $__frame_ptr
    i64.load offset=24
    local.get $__frame_ptr
    i64.load offset=32
    local.set 7
    local.set 6
    local.get 7
    i64.xor
    local.set 5
    local.get 6
    i64.xor
    local.get 5
    i64.or
    i64.eqz
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $decode$result.lo (;8;) (type 8) (param $h.whole i64) (param $h.rem i64) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 32
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $h.whole
    i64.store offset=16
    local.get $__frame_ptr
    local.get $h.rem
    i64.store offset=24
    local.get $__frame_ptr
    local.get $__frame_ptr
    i32.const 16
    i32.add
    call $decode
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
  )
  (func $decode$result.hi (;9;) (type 8) (param $h.whole i64) (param $h.rem i64) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 32
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $h.whole
    i64.store offset=16
    local.get $__frame_ptr
    local.get $h.rem
    i64.store offset=24
    local.get $__frame_ptr
    local.get $__frame_ptr
    i32.const 16
    i32.add
    call $decode
    local.get $__frame_ptr
    i64.load offset=8
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
  )
  (func $encode$result.whole (;10;) (type 8) (param $n.lo i64) (param $n.hi i64) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $n.lo
    local.get $n.hi
    call $encode
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $encode$result.rem (;11;) (type 8) (param $n.lo i64) (param $n.hi i64) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $n.lo
    local.get $n.hi
    call $encode
    local.get $__frame_ptr
    i64.load offset=8
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $mirror$result.lo (;12;) (type 8) (param $n.lo i64) (param $n.hi i64) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $n.lo
    local.get $n.hi
    call $mirror
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $mirror$result.hi (;13;) (type 8) (param $n.lo i64) (param $n.hi i64) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $n.lo
    local.get $n.hi
    call $mirror
    local.get $__frame_ptr
    i64.load offset=8
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $renumber$result.seq (;14;) (type 9) (param $e.seq i32) (param $e.amount.lo i64) (param $e.amount.hi i64) (param $seq i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $e.seq
    i32.store16 offset=24
    local.get $__frame_ptr
    local.get $e.amount.lo
    i64.store offset=32
    local.get $__frame_ptr
    local.get $e.amount.hi
    i64.store offset=40
    local.get $__frame_ptr
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $seq
    call $renumber
    local.get $__frame_ptr
    i32.load16_u
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $renumber$result.amount.lo (;15;) (type 10) (param $e.seq i32) (param $e.amount.lo i64) (param $e.amount.hi i64) (param $seq i32) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $e.seq
    i32.store16 offset=24
    local.get $__frame_ptr
    local.get $e.amount.lo
    i64.store offset=32
    local.get $__frame_ptr
    local.get $e.amount.hi
    i64.store offset=40
    local.get $__frame_ptr
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $seq
    call $renumber
    local.get $__frame_ptr
    i64.load offset=8
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $renumber$result.amount.hi (;16;) (type 10) (param $e.seq i32) (param $e.amount.lo i64) (param $e.amount.hi i64) (param $seq i32) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $e.seq
    i32.store16 offset=24
    local.get $__frame_ptr
    local.get $e.amount.lo
    i64.store offset=32
    local.get $__frame_ptr
    local.get $e.amount.hi
    i64.store offset=40
    local.get $__frame_ptr
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $seq
    call $renumber
    local.get $__frame_ptr
    i64.load offset=16
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (@custom "inference.spec_funcs" (after code) "\01\02\07Entries\02\06\07\05Heads\02\04\05")
  (@custom "inference.hspecs" (after code) "\02\0d'Entries.a_mirrored_amount_changes_sides$Entries.renumbering_keeps_the_amount\22Heads.a_head_survives_its_encoding!Heads.a_number_survives_its_split\10decode$result.hi\10decode$result.lo\11encode$result.rem\13encode$result.whole\10mirror$result.hi\10mirror$result.lo\19renumber$result.amount.hi\19renumber$result.amount.lo\13renumber$result.seq\02\07Entries\02\00\00\04\03\08\02\00\01\08\02\01\01\03\02\07\05\00\00\07\06\00\03\09\02\02\00\02\01\03\08\02\02\00\02\01\01\00\00\07\09\00\02\00\02\01\01\00\00\00\00\00\03\06\03\08\01\00\01\06\03\08\01\00\01\03\0c\00\00\03\09\02\02\00\02\01\03\08\02\02\00\02\01\00\02\00\02\01\01\01\01\00\02\07\07\00\00\01\01\01\00\01\ff\ff\ff\ff\ff\ff\ff\ff\ff\01\ff\ff\ff\ff\ff\ff\ff\ff\ff\01\00\00\00\02\07\07\00\00\03\09\02\03\09\02\02\00\02\01\03\08\02\02\00\02\01\03\08\02\03\09\02\02\00\02\01\03\08\02\02\00\02\01\00\02\00\02\01\00\00\00\01\00\04\03\03\08\02\00\00\02\07\05\00\03\02\00\00\00\80\80\04\00\00\00\03\03\08\02\01\01\08\02\02\01\03\08\02\03\00\02\07\05\00\03\02\03\00\00\80\80\04\00\00\00\03\02\07\07\00\00\03\0b\04\02\00\02\01\02\02\02\03\03\0a\04\02\00\02\01\02\02\02\03\00\02\01\02\02\00\00\00\03\02\07\05\00\00\03\0c\04\02\00\02\01\02\02\02\03\02\03\00\00\00\02\07\07\00\00\03\09\02\03\0b\04\02\00\02\01\02\02\02\03\03\0a\04\02\00\02\01\02\02\02\03\03\08\02\03\0b\04\02\00\02\01\02\02\02\03\03\0a\04\02\00\02\01\02\02\02\03\00\03\09\02\02\01\02\02\03\08\02\02\01\02\02\00\00\00\05Heads\02\02\00\04\03\08\02\00\01\08\02\01\01\03\07\03\07\02\03\05\02\02\00\02\01\03\04\02\02\00\02\01\02\00\07\03\06\02\03\05\02\02\00\02\01\03\04\02\02\00\02\01\02\01\03\00\04\03\08\02\00\01\08\02\01\01\03\0a\05\02\03\07\02\02\00\02\01\03\06\02\02\00\02\01\03\02\07\07\00\00\03\05\02\03\07\02\02\00\02\01\03\06\02\02\00\02\01\03\04\02\03\07\02\02\00\02\01\03\06\02\02\00\02\01\00\02\00\02\01\00\00\00\02\07\05\01\00\03\05\02\03\07\02\02\00\02\01\03\06\02\02\00\02\01\03\06\02\02\00\02\01\00\00\00")
  (@custom "inference.checked" (after code) "\01\02\05\06")
)
