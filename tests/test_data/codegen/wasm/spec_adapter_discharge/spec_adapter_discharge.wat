(module $output
  (type (;0;) (func (param i32 i32 i32 i32)))
  (type (;1;) (func (param i32 i32) (result i32)))
  (type (;2;) (func (param i32)))
  (type (;3;) (func (param i32 i32 i32)))
  (type (;4;) (func (param i32)))
  (type (;5;) (func (param i32 i32)))
  (type (;6;) (func (param i32)))
  (type (;7;) (func (param i32 i64 i64 i32 i32 i32 i32) (result i64)))
  (type (;8;) (func (param i32 i64 i64 i32 i32 i32 i32) (result i32)))
  (type (;9;) (func (param i64 i64 i32 i32 i32 i64 i64 i32 i32 i32) (result i32)))
  (type (;10;) (func (param i64 i64 i32 i32 i32)))
  (memory (;0;) 1 1)
  (global (;0;) (mut i32) i32.const 65536)
  (export "memory" (memory 0))
  (export "__stack_pointer" (global 0))
  (func $revise (;0;) (type 0) (param $sret i32) (param $level i32) (param $e i32) (param $kind i32)
    (local i64 i64 i64 i64 i32)
    local.get $sret
    local.get $e
    local.tee 8
    i64.load
    local.get 8
    i64.load offset=8
    local.set 7
    local.set 6
    local.tee 8
    local.get 6
    i64.store
    local.get 8
    local.get 7
    i64.store offset=8
    local.get $sret
    i32.const 16
    i32.add
    local.get $e
    i32.const 16
    i32.add
    i32.load
    i32.store
    local.get $sret
    i32.const 20
    i32.add
    local.get $level
    i32.store16
    local.get $sret
    i32.const 22
    i32.add
    local.get $kind
    i32.store8
    return
    unreachable
  )
  (func $below (;1;) (type 1) (param $a i32) (param $b i32) (result i32)
    local.get $a
    i32.const 20
    i32.add
    i32.load16_s
    local.get $b
    i32.const 20
    i32.add
    i32.load16_s
    i32.lt_s
    return
    unreachable
  )
  (func $note (;2;) (type 2) (param $e i32)
    return
  )
  (func $revising_replaces_the_level_and_the_kind (;3;) (type 3) (param $level i32) (param $e i32) (param $kind i32)
    (local $next i32) (local $__frame_ptr i32) (local i64 i64 i64 i64 i32)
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
    local.get $level
    local.get $e
    local.get $kind
    call $revise
    local.get $__frame_ptr
    local.set $next
    local.get $next
    local.tee 9
    i64.load
    local.get 9
    i64.load offset=8
    local.get $e
    local.tee 9
    i64.load
    local.get 9
    i64.load offset=8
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
    local.get $next
    i32.const 16
    i32.add
    i32.load
    local.get $e
    i32.const 16
    i32.add
    i32.load
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $next
    i32.const 20
    i32.add
    i32.load16_s
    local.get $level
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $next
    i32.const 22
    i32.add
    i32.load8_u
    local.get $kind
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
  (func $an_entry_is_not_below_itself (;4;) (type 4) (param $e i32)
    local.get $e
    local.get $e
    call $below
    i32.eqz
    i32.eqz
    if ;; label = @1
      unreachable
    end
  )
  (func $an_entry_is_below_its_revision_to_a_higher_level (;5;) (type 5) (param $e i32) (param $level i32)
    (local $next i32) (local $__frame_ptr i32)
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
    local.get $level
    local.get $e
    local.get $e
    i32.const 22
    i32.add
    i32.load8_u
    call $revise
    local.get $__frame_ptr
    local.set $next
    local.get $e
    local.get $next
    call $below
    local.get $e
    i32.const 20
    i32.add
    i32.load16_s
    local.get $level
    i32.lt_s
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
  (func $noting_an_entry_finishes (;6;) (type 6) (param $e i32)
    local.get $e
    call $note
  )
  (func $revise$result.amount.lo (;7;) (type 7) (param $level i32) (param $e.amount.lo i64) (param $e.amount.hi i64) (param $e.delta i32) (param $e.level i32) (param $e.kind i32) (param $kind i32) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $e.amount.lo
    i64.store offset=24
    local.get $__frame_ptr
    local.get $e.amount.hi
    i64.store offset=32
    local.get $__frame_ptr
    local.get $e.delta
    i32.store offset=40
    local.get $__frame_ptr
    local.get $e.level
    i32.store16 offset=44
    local.get $__frame_ptr
    local.get $e.kind
    i32.store8 offset=46
    local.get $__frame_ptr
    local.get $level
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $kind
    call $revise
    local.get $__frame_ptr
    i64.load
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $revise$result.amount.hi (;8;) (type 7) (param $level i32) (param $e.amount.lo i64) (param $e.amount.hi i64) (param $e.delta i32) (param $e.level i32) (param $e.kind i32) (param $kind i32) (result i64)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $e.amount.lo
    i64.store offset=24
    local.get $__frame_ptr
    local.get $e.amount.hi
    i64.store offset=32
    local.get $__frame_ptr
    local.get $e.delta
    i32.store offset=40
    local.get $__frame_ptr
    local.get $e.level
    i32.store16 offset=44
    local.get $__frame_ptr
    local.get $e.kind
    i32.store8 offset=46
    local.get $__frame_ptr
    local.get $level
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $kind
    call $revise
    local.get $__frame_ptr
    i64.load offset=8
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $revise$result.delta (;9;) (type 8) (param $level i32) (param $e.amount.lo i64) (param $e.amount.hi i64) (param $e.delta i32) (param $e.level i32) (param $e.kind i32) (param $kind i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $e.amount.lo
    i64.store offset=24
    local.get $__frame_ptr
    local.get $e.amount.hi
    i64.store offset=32
    local.get $__frame_ptr
    local.get $e.delta
    i32.store offset=40
    local.get $__frame_ptr
    local.get $e.level
    i32.store16 offset=44
    local.get $__frame_ptr
    local.get $e.kind
    i32.store8 offset=46
    local.get $__frame_ptr
    local.get $level
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $kind
    call $revise
    local.get $__frame_ptr
    i32.load offset=16
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $revise$result.level (;10;) (type 8) (param $level i32) (param $e.amount.lo i64) (param $e.amount.hi i64) (param $e.delta i32) (param $e.level i32) (param $e.kind i32) (param $kind i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $e.amount.lo
    i64.store offset=24
    local.get $__frame_ptr
    local.get $e.amount.hi
    i64.store offset=32
    local.get $__frame_ptr
    local.get $e.delta
    i32.store offset=40
    local.get $__frame_ptr
    local.get $e.level
    i32.store16 offset=44
    local.get $__frame_ptr
    local.get $e.kind
    i32.store8 offset=46
    local.get $__frame_ptr
    local.get $level
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $kind
    call $revise
    local.get $__frame_ptr
    i32.load16_s offset=20
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $revise$result.kind (;11;) (type 8) (param $level i32) (param $e.amount.lo i64) (param $e.amount.hi i64) (param $e.delta i32) (param $e.level i32) (param $e.kind i32) (param $kind i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $e.amount.lo
    i64.store offset=24
    local.get $__frame_ptr
    local.get $e.amount.hi
    i64.store offset=32
    local.get $__frame_ptr
    local.get $e.delta
    i32.store offset=40
    local.get $__frame_ptr
    local.get $e.level
    i32.store16 offset=44
    local.get $__frame_ptr
    local.get $e.kind
    i32.store8 offset=46
    local.get $__frame_ptr
    local.get $level
    local.get $__frame_ptr
    i32.const 24
    i32.add
    local.get $kind
    call $revise
    local.get $__frame_ptr
    i32.load8_u offset=22
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $below$result (;12;) (type 9) (param $a.amount.lo i64) (param $a.amount.hi i64) (param $a.delta i32) (param $a.level i32) (param $a.kind i32) (param $b.amount.lo i64) (param $b.amount.hi i64) (param $b.delta i32) (param $b.level i32) (param $b.kind i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 48
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $a.amount.lo
    i64.store
    local.get $__frame_ptr
    local.get $a.amount.hi
    i64.store offset=8
    local.get $__frame_ptr
    local.get $a.delta
    i32.store offset=16
    local.get $__frame_ptr
    local.get $a.level
    i32.store16 offset=20
    local.get $__frame_ptr
    local.get $a.kind
    i32.store8 offset=22
    local.get $__frame_ptr
    local.get $b.amount.lo
    i64.store offset=24
    local.get $__frame_ptr
    local.get $b.amount.hi
    i64.store offset=32
    local.get $__frame_ptr
    local.get $b.delta
    i32.store offset=40
    local.get $__frame_ptr
    local.get $b.level
    i32.store16 offset=44
    local.get $__frame_ptr
    local.get $b.kind
    i32.store8 offset=46
    local.get $__frame_ptr
    i32.const 0
    i32.add
    local.get $__frame_ptr
    i32.const 24
    i32.add
    call $below
    local.get $__frame_ptr
    i32.const 48
    i32.add
    global.set 0
  )
  (func $note$call (;13;) (type 10) (param $e.amount.lo i64) (param $e.amount.hi i64) (param $e.delta i32) (param $e.level i32) (param $e.kind i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 32
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $e.amount.lo
    i64.store
    local.get $__frame_ptr
    local.get $e.amount.hi
    i64.store offset=8
    local.get $__frame_ptr
    local.get $e.delta
    i32.store offset=16
    local.get $__frame_ptr
    local.get $e.level
    i32.store16 offset=20
    local.get $__frame_ptr
    local.get $e.kind
    i32.store8 offset=22
    local.get $__frame_ptr
    i32.const 0
    i32.add
    call $note
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
  )
  (@custom "inference.spec_funcs" (after code) "\01\01\10AdapterDischarge\04\03\04\05\06")
  (@custom "inference.hspecs" (after code) "\02\0bAAdapterDischarge.an_entry_is_below_its_revision_to_a_higher_level-AdapterDischarge.an_entry_is_not_below_itself)AdapterDischarge.noting_an_entry_finishes9AdapterDischarge.revising_replaces_the_level_and_the_kind\0cbelow$result\09note$call\17revise$result.amount.hi\17revise$result.amount.lo\13revise$result.delta\12revise$result.kind\13revise$result.level\01\10AdapterDischarge\04\03\00\04\03\03\08\02\00\00\03\02\07\05\00\06\00\00\80\80~\02\00\00\00\00\02\07\05\00\02\02\00\00\00\80\80\02\00\00\00\03\03\08\02\01\01\08\02\02\01\03\08\02\03\00\03\03\08\02\04\00\03\02\07\05\00\06\00\00\80\80~\02\04\00\00\00\02\07\05\00\02\02\04\00\00\80\80\02\00\00\00\03\03\08\02\05\00\02\07\05\00\03\02\05\00\00\80\02\00\00\00\03\08\02\06\00\02\07\05\00\03\02\06\00\00\80\02\00\00\00\03\02\07\07\00\00\03\07\07\02\00\02\01\02\02\02\03\02\04\02\05\02\06\03\06\07\02\00\02\01\02\02\02\03\02\04\02\05\02\06\00\02\01\02\02\00\00\00\03\02\07\05\00\00\03\08\07\02\00\02\01\02\02\02\03\02\04\02\05\02\06\02\03\00\00\00\03\02\07\05\00\00\03\0a\07\02\00\02\01\02\02\02\03\02\04\02\05\02\06\02\00\00\00\00\02\07\05\00\00\03\09\07\02\00\02\01\02\02\02\03\02\04\02\05\02\06\02\06\00\00\00\01\00\04\03\03\08\02\00\01\08\02\01\01\03\08\02\02\00\03\03\08\02\03\00\03\02\07\05\00\06\00\00\80\80~\02\03\00\00\00\02\07\05\00\02\02\03\00\00\80\80\02\00\00\00\03\08\02\04\00\02\07\05\00\03\02\04\00\00\80\02\00\00\00\07\03\04\0a\02\00\02\01\02\02\02\03\02\04\02\00\02\01\02\02\02\03\02\04\00\00\00\00\00\04\03\03\08\02\00\01\08\02\01\01\03\08\02\02\00\03\03\08\02\03\00\03\02\07\05\00\06\00\00\80\80~\02\03\00\00\00\02\07\05\00\02\02\03\00\00\80\80\02\00\00\00\03\03\08\02\04\00\02\07\05\00\03\02\04\00\00\80\02\00\00\00\03\08\02\05\00\03\02\07\05\00\06\00\00\80\80~\02\05\00\00\00\02\07\05\00\02\02\05\00\00\80\80\02\00\00\00\02\07\05\00\00\03\04\0a\02\00\02\01\02\02\02\03\02\04\03\07\07\02\05\02\00\02\01\02\02\02\03\02\04\02\04\03\06\07\02\05\02\00\02\01\02\02\02\03\02\04\02\04\03\08\07\02\05\02\00\02\01\02\02\02\03\02\04\02\04\03\0a\07\02\05\02\00\02\01\02\02\02\03\02\04\02\04\03\09\07\02\05\02\00\02\01\02\02\02\03\02\04\02\04\05\00\02\02\03\02\05\00\00\00\02\00\04\03\03\08\02\00\01\08\02\01\01\03\08\02\02\00\03\03\08\02\03\00\03\02\07\05\00\06\00\00\80\80~\02\03\00\00\00\02\07\05\00\02\02\03\00\00\80\80\02\00\00\00\03\08\02\04\00\02\07\05\00\03\02\04\00\00\80\02\00\00\00\0a\05\05\02\00\02\01\02\02\02\03\02\04")
)
