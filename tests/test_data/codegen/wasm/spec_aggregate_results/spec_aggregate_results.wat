(module $output
  (type (;0;) (func (param i32 i64 i32)))
  (type (;1;) (func (param i32 i32 i64)))
  (type (;2;) (func (param i32 i32)))
  (type (;3;) (func (param i32 i64) (result i32)))
  (type (;4;) (func (param i32 i64 i64)))
  (type (;5;) (func (param i64 i32)))
  (type (;6;) (func (param i32 i32)))
  (type (;7;) (func (param i64)))
  (type (;8;) (func (param i64 i32) (result i64)))
  (type (;9;) (func (param i64 i32) (result i32)))
  (type (;10;) (func (param i64 i32 i64) (result i64)))
  (type (;11;) (func (param i64 i32 i64) (result i32)))
  (type (;12;) (func (param i32 i32) (result i32)))
  (memory (;0;) 1 1)
  (global (;0;) (mut i32) i32.const 65536)
  (export "memory" (memory 0))
  (export "__stack_pointer" (global 0))
  (func $encode (;0;) (type 0) (param $sret i32) (param $whole i64) (param $rem i32)
    local.get $sret
    local.get $whole
    i64.store
    local.get $sret
    i32.const 8
    i32.add
    local.get $rem
    i32.store
    return
    unreachable
  )
  (func $advance (;1;) (type 1) (param $sret i32) (param $h i32) (param $x i64)
    local.get $sret
    local.get $h
    i64.load
    local.get $x
    i64.add
    i64.store
    local.get $sret
    i32.const 8
    i32.add
    local.get $h
    i32.const 8
    i32.add
    i32.load
    i32.store
    return
    unreachable
  )
  (func $swap (;2;) (type 2) (param $sret i32) (param $a i32)
    local.get $sret
    local.get $a
    i32.const 2
    i32.add
    i32.load16_s
    i32.store16
    local.get $sret
    i32.const 2
    i32.add
    local.get $a
    i32.load16_s
    i32.store16
    return
    unreachable
  )
  (func $older (;3;) (type 3) (param $h i32) (param $now i64) (result i32)
    local.get $h
    i64.load
    local.get $now
    i64.lt_u
    return
    unreachable
  )
  (func $two_advances_equal_one (;4;) (type 4) (param $h i32) (param $x i64) (param $y i64)
    (local $mid i32) (local $twice i32) (local $once i32) (local $__frame_ptr i32) (local i64 i64 i64)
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
    local.get $h
    local.get $x
    call $advance
    local.get $__frame_ptr
    local.set $mid
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $mid
    local.get $y
    call $advance
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.set $twice
    local.get $__frame_ptr
    i32.const 32
    i32.add
    local.get $h
    local.get $x
    local.get $y
    local.tee 8
    i64.add
    local.tee 9
    local.get 8
    i64.lt_u
    if ;; label = @1
      unreachable
    end
    local.get 9
    call $advance
    local.get $__frame_ptr
    i32.const 32
    i32.add
    local.set $once
    local.get $twice
    local.get $once
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $an_encoded_head_keeps_its_parts_and_advances (;5;) (type 5) (param $whole i64) (param $rem i32)
    (local $start i32) (local $next i32) (local $__frame_ptr i32) (local i64 i64 i64)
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
    local.get $whole
    local.set $whole
    local.get $rem
    local.set $rem
    local.get $__frame_ptr
    local.get $whole
    local.get $rem
    call $encode
    local.get $__frame_ptr
    local.set $start
    local.get $start
    i64.load
    local.get $whole
    i64.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $start
    i32.const 8
    i32.add
    i32.load
    local.get $rem
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $start
    i64.const 1
    call $advance
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.set $next
    local.get $next
    i64.load
    local.get $whole
    i64.const 1
    local.tee 6
    i64.add
    local.tee 7
    local.get 6
    i64.lt_u
    if ;; label = @1
      unreachable
    end
    local.get 7
    i64.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $next
    i32.const 8
    i32.add
    i32.load
    local.get $rem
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
  (func $swapping_twice_changes_nothing (;6;) (type 6) (param $__choice0 i32) (param $__choice1 i32)
    (local $a i32) (local $once i32) (local $twice i32) (local $__frame_ptr i32)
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
    i32.const 0
    i32.add
    local.get $__choice0
    i32.store16
    local.get $__frame_ptr
    i32.const 2
    i32.add
    local.get $__choice1
    i32.store16
    local.get $__frame_ptr
    local.set $a
    local.get $__frame_ptr
    i32.const 4
    i32.add
    local.get $a
    call $swap
    local.get $__frame_ptr
    i32.const 4
    i32.add
    local.set $once
    local.get $once
    i32.load16_s
    local.get $a
    i32.const 2
    i32.add
    i32.load16_s
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $once
    call $swap
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.set $twice
    local.get $twice
    local.get $a
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $an_encoded_head_is_not_older_than_itself (;7;) (type 7) (param $whole i64)
    (local $h i32) (local $__frame_ptr i32)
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
    local.get $whole
    i32.const 5
    call $encode
    local.get $__frame_ptr
    local.set $h
    local.get $h
    i64.const 0
    call $older
    drop
    local.get $h
    local.get $h
    i64.load
    call $older
    i32.eqz
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $encode$result.whole (;8;) (type 8) (param $whole i64) (param $rem i32) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $whole
    local.get $rem
    call $encode
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $encode$result.rem (;9;) (type 9) (param $whole i64) (param $rem i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $whole
    local.get $rem
    call $encode
    local.get $__frame_ptr
    i32.load offset=8
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $advance$result.whole (;10;) (type 10) (param $h.whole i64) (param $h.rem i32) (param $x i64) (result i64)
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
    i32.store offset=24
    local.get $__frame_ptr
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $x
    call $advance
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
  )
  (func $advance$result.rem (;11;) (type 11) (param $h.whole i64) (param $h.rem i32) (param $x i64) (result i32)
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
    i32.store offset=24
    local.get $__frame_ptr
    local.get $__frame_ptr
    i32.const 16
    i32.add
    local.get $x
    call $advance
    local.get $__frame_ptr
    i32.load offset=8
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
  )
  (func $swap$result.0 (;12;) (type 12) (param $a.0 i32) (param $a.1 i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $a.0
    i32.store16 offset=4
    local.get $__frame_ptr
    local.get $a.1
    i32.store16 offset=6
    local.get $__frame_ptr
    local.get $__frame_ptr
    i32.const 4
    i32.add
    call $swap
    local.get $__frame_ptr
    i32.load16_s
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $swap$result.1 (;13;) (type 12) (param $a.0 i32) (param $a.1 i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $a.0
    i32.store16 offset=4
    local.get $__frame_ptr
    local.get $a.1
    i32.store16 offset=6
    local.get $__frame_ptr
    local.get $__frame_ptr
    i32.const 4
    i32.add
    call $swap
    local.get $__frame_ptr
    i32.load16_s offset=2
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $older$result (;14;) (type 11) (param $h.whole i64) (param $h.rem i32) (param $now i64) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $h.whole
    i64.store
    local.get $__frame_ptr
    local.get $h.rem
    i32.store offset=8
    local.get $__frame_ptr
    i32.const 0
    i32.add
    local.get $now
    call $older
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (@custom "inference.spec_funcs" (after code) "\01\02\05Heads\02\04\05\06Shapes\02\06\07")
  (@custom "inference.hspecs" (after code) "\02\0b2Heads.an_encoded_head_keeps_its_parts_and_advances\1cHeads.two_advances_equal_one/Shapes.an_encoded_head_is_not_older_than_itself%Shapes.swapping_twice_changes_nothing\12advance$result.rem\14advance$result.whole\11encode$result.rem\13encode$result.whole\0colder$result\0dswap$result.0\0dswap$result.1\02\05Heads\02\01\00\04\03\08\02\00\01\03\08\02\01\00\03\08\02\02\01\08\02\03\01\03\07\03\05\03\03\05\03\02\00\02\01\02\02\03\04\03\02\00\02\01\02\02\02\03\03\05\03\02\00\02\01\04\01\00\02\02\02\03\07\03\04\03\03\05\03\02\00\02\01\02\02\03\04\03\02\00\02\01\02\02\02\03\03\04\03\02\00\02\01\04\01\00\02\02\02\03\00\00\04\03\08\02\00\01\08\02\01\00\03\02\07\05\01\00\03\07\02\02\00\02\01\02\00\00\00\00\03\02\07\05\00\00\03\06\02\02\00\02\01\02\01\00\00\00\03\02\07\05\01\00\03\05\03\03\07\02\02\00\02\01\03\06\02\02\00\02\01\00\01\01\04\01\00\02\00\00\01\01\00\00\00\02\07\05\00\00\03\04\03\03\07\02\02\00\02\01\03\06\02\02\00\02\01\00\01\01\02\01\00\00\00\06Shapes\02\03\00\04\03\03\08\02\00\00\03\02\07\05\00\06\00\00\80\80~\02\00\00\00\00\02\07\05\00\02\02\00\00\00\80\80\02\00\00\00\03\08\02\01\00\03\02\07\05\00\06\00\00\80\80~\02\01\00\00\00\02\07\05\00\02\02\01\00\00\80\80\02\00\00\00\03\02\07\05\00\00\03\09\02\02\00\02\01\02\01\00\00\00\03\07\03\09\02\03\09\02\02\00\02\01\03\0a\02\02\00\02\01\02\00\07\03\0a\02\03\09\02\02\00\02\01\03\0a\02\02\00\02\01\02\01\02\00\04\08\02\00\01\03\0a\08\03\03\07\02\02\00\00\00\05\03\06\02\02\00\00\00\05\00\01\00\07\03\08\03\03\07\02\02\00\00\00\05\03\06\02\02\00\00\00\05\03\07\02\02\00\00\00\05\00\00\00")
  (@custom "inference.checked" (after code) "\01\02\04\05")
)
