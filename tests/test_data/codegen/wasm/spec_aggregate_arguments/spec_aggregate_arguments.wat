(module $output
  (type (;0;) (func (param i32 i64) (result i32)))
  (type (;1;) (func (param i32 i32) (result i32)))
  (type (;2;) (func (param i32)))
  (type (;3;) (func (param i32) (result i32)))
  (type (;4;) (func (param i32) (result i32)))
  (type (;5;) (func (param i32 i32) (result i32)))
  (type (;6;) (func (param i64 i32)))
  (type (;7;) (func (param i32)))
  (type (;8;) (func (param i64)))
  (type (;9;) (func (param i32 i32 i32 i32)))
  (type (;10;) (func))
  (type (;11;) (func (param i32 i32 i32)))
  (type (;12;) (func))
  (type (;13;) (func (param i32 i32 i32)))
  (type (;14;) (func (param i32 i32 i32 i32)))
  (type (;15;) (func))
  (type (;16;) (func (param i32 i32)))
  (type (;17;) (func (param i64 i32 i64) (result i32)))
  (type (;18;) (func (param i32 i32 i32 i32) (result i32)))
  (type (;19;) (func (param i32 i32 i32) (result i32)))
  (type (;20;) (func (param i64 i32 i64 i32) (result i32)))
  (memory (;0;) 1 1)
  (global (;0;) (mut i32) i32.const 65488)
  (export "memory" (memory 0))
  (export "__stack_pointer" (global 0))
  (func $older (;0;) (type 0) (param $h i32) (param $now i64) (result i32)
    local.get $h
    i64.load
    local.get $now
    i64.lt_u
    return
    unreachable
  )
  (func $usable (;1;) (type 1) (param $limit i32) (param $r i32) (result i32)
    local.get $r
    i32.const 4
    i32.add
    i32.load8_u
    if (result i32) ;; label = @1
      local.get $r
      i32.const 2
      i32.add
      i32.load16_s
      local.get $limit
      i32.lt_s
    else
      i32.const 0
    end
    if (result i32) ;; label = @1
      local.get $r
      i32.load8_u
      i32.const 0
      i32.ne
    else
      i32.const 0
    end
    return
    unreachable
  )
  (func $note (;2;) (type 2) (param $r i32)
    local.get $r
    i32.const 4
    i32.add
    i32.load8_u
    if ;; label = @1
      return
    end
  )
  (func $largest (;3;) (type 3) (param $a i32) (result i32)
    (local $m i32)
    local.get $a
    i32.load
    local.set $m
    local.get $a
    i32.const 4
    i32.add
    i32.load
    local.get $m
    i32.gt_s
    if ;; label = @1
      local.get $a
      i32.const 4
      i32.add
      i32.load
      local.set $m
    end
    local.get $a
    i32.const 8
    i32.add
    i32.load
    local.get $m
    i32.gt_s
    if ;; label = @1
      local.get $a
      i32.const 8
      i32.add
      i32.load
      local.set $m
    end
    local.get $m
    return
    unreachable
  )
  (func $width (;4;) (type 4) (param $ends i32) (result i32)
    (local i32 i32 i32)
    local.get $ends
    i32.const 4
    i32.add
    i32.load
    local.get $ends
    i32.load
    local.set 2
    local.tee 1
    local.get 2
    i32.sub
    local.tee 3
    local.get 1
    i32.lt_s
    local.get 2
    i32.const 0
    i32.gt_s
    i32.ne
    if ;; label = @1
      unreachable
    end
    local.get 3
    return
    unreachable
  )
  (func $Head.same (;5;) (type 5) (param $a i32) (param $b i32) (result i32)
    local.get $a
    i64.load
    local.get $b
    i64.load
    i64.eq
    if (result i32) ;; label = @1
      local.get $a
      i32.const 8
      i32.add
      i32.load
      local.get $b
      i32.const 8
      i32.add
      i32.load
      i32.eq
    else
      i32.const 0
    end
    return
    unreachable
  )
  (func $a_head_is_not_older_than_its_own_second (;6;) (type 6) (param $__choice0 i64) (param $__choice1 i32)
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
    i32.const 0
    i32.add
    local.get $__choice0
    i64.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $__choice1
    i32.store
    local.get $__frame_ptr
    local.set $h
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
  (func $a_head_is_the_same_as_itself (;7;) (type 7) (param $h i32)
    local.get $h
    local.get $h
    call $Head.same
    i32.eqz
    if ;; label = @1
      unreachable
    end
  )
  (func $the_start_is_older_than_anything_after_it (;8;) (type 8) (param $now i64)
    local.get $now
    local.set $now
    local.get $now
    i64.const 10
    i64.gt_u
    i32.eqz
    if ;; label = @1
      unreachable
    end
    i32.const 65488
    local.get $now
    call $older
    i32.eqz
    if ;; label = @1
      unreachable
    end
  )
  (func $a_dead_reading_is_not_usable (;9;) (type 9) (param $__choice0 i32) (param $__choice1 i32) (param $__choice2 i32) (param $limit i32)
    (local $r i32) (local $__frame_ptr i32)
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
    i32.store8
    local.get $__frame_ptr
    i32.const 2
    i32.add
    local.get $__choice1
    i32.store16
    local.get $__frame_ptr
    i32.const 4
    i32.add
    local.get $__choice2
    i32.const 1
    i32.and
    i32.store8
    local.get $__frame_ptr
    local.set $r
    local.get $limit
    i32.const 16
    i32.shl
    i32.const 16
    i32.shr_s
    local.set $limit
    local.get $r
    i32.const 4
    i32.add
    i32.load8_u
    i32.eqz
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $limit
    local.get $r
    call $usable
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
  (func $a_live_reading_below_the_limit_is_usable (;10;) (type 10)
    (local $r i32) (local $__frame_ptr i32)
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
    i32.const 200
    i32.store8
    local.get $__frame_ptr
    i32.const 2
    i32.add
    i32.const -7
    i32.store16
    local.get $__frame_ptr
    i32.const 4
    i32.add
    i32.const 1
    i32.store8
    local.get $__frame_ptr
    local.set $r
    i32.const 0
    local.get $r
    call $usable
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $noting_a_reading_finishes (;11;) (type 11) (param $__choice0 i32) (param $__choice1 i32) (param $__choice2 i32)
    (local $r i32) (local $__frame_ptr i32)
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
    i32.store8
    local.get $__frame_ptr
    i32.const 2
    i32.add
    local.get $__choice1
    i32.store16
    local.get $__frame_ptr
    i32.const 4
    i32.add
    local.get $__choice2
    i32.const 1
    i32.and
    i32.store8
    local.get $__frame_ptr
    local.set $r
    local.get $r
    call $note
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $a_literal_head_is_older (;12;) (type 12)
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
    i64.const 1
    i64.store
    local.get $__frame_ptr
    local.set $h
    local.get $h
    i64.const 2
    call $older
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $the_largest_level_is_no_smaller_than_any (;13;) (type 13) (param $__choice0 i32) (param $__choice1 i32) (param $__choice2 i32)
    (local $a i32) (local $__frame_ptr i32)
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
    i32.store
    local.get $__frame_ptr
    i32.const 4
    i32.add
    local.get $__choice1
    i32.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $__choice2
    i32.store
    local.get $__frame_ptr
    local.set $a
    local.get $a
    call $largest
    local.get $a
    i32.load
    i32.ge_s
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $a
    call $largest
    local.get $a
    i32.const 4
    i32.add
    i32.load
    i32.ge_s
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $a
    call $largest
    local.get $a
    i32.const 8
    i32.add
    i32.load
    i32.ge_s
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $the_largest_level_of_a_panel_is_no_smaller_than_its_last (;14;) (type 14) (param $__choice0 i32) (param $__choice1 i32) (param $__choice2 i32) (param $__choice3 i32)
    (local $p i32) (local $__frame_ptr i32)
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
    i32.store8
    local.get $__frame_ptr
    i32.const 4
    i32.add
    local.get $__choice1
    i32.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $__choice2
    i32.store
    local.get $__frame_ptr
    i32.const 12
    i32.add
    local.get $__choice3
    i32.store
    local.get $__frame_ptr
    local.set $p
    local.get $p
    i32.const 4
    i32.add
    call $largest
    local.get $p
    i32.const 4
    i32.add
    i32.const 8
    i32.add
    i32.load
    i32.ge_s
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $the_largest_of_the_second_row_is_nine (;15;) (type 15)
    i32.const 65504
    i32.const 12
    i32.add
    call $largest
    i32.const 9
    i32.eq
    i32.eqz
    if ;; label = @1
      unreachable
    end
  )
  (func $ordered_ends_have_a_width (;16;) (type 16) (param $__choice0 i32) (param $__choice1 i32)
    (local $ends i32) (local $__frame_ptr i32)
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
    i32.store
    local.get $__frame_ptr
    i32.const 4
    i32.add
    local.get $__choice1
    i32.store
    local.get $__frame_ptr
    local.set $ends
    local.get $ends
    i32.load
    i32.const 0
    i32.ge_s
    if (result i32) ;; label = @1
      local.get $ends
      i32.load
      local.get $ends
      i32.const 4
      i32.add
      i32.load
      i32.le_s
    else
      i32.const 0
    end
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $ends
    call $width
    i32.const 0
    i32.ge_s
    i32.eqz
    if ;; label = @1
      unreachable
    end
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $older$result (;17;) (type 17) (param $h.whole i64) (param $h.rem i32) (param $now i64) (result i32)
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
  (func $usable$result (;18;) (type 18) (param $limit i32) (param $r.channel i32) (param $r.offset i32) (param $r.live i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $r.channel
    i32.store8
    local.get $__frame_ptr
    local.get $r.offset
    i32.store16 offset=2
    local.get $__frame_ptr
    local.get $r.live
    i32.store8 offset=4
    local.get $limit
    local.get $__frame_ptr
    i32.const 0
    i32.add
    call $usable
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $note$call (;19;) (type 11) (param $r.channel i32) (param $r.offset i32) (param $r.live i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $r.channel
    i32.store8
    local.get $__frame_ptr
    local.get $r.offset
    i32.store16 offset=2
    local.get $__frame_ptr
    local.get $r.live
    i32.store8 offset=4
    local.get $__frame_ptr
    i32.const 0
    i32.add
    call $note
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $largest$result (;20;) (type 19) (param $a.0 i32) (param $a.1 i32) (param $a.2 i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $a.0
    i32.store
    local.get $__frame_ptr
    local.get $a.1
    i32.store offset=4
    local.get $__frame_ptr
    local.get $a.2
    i32.store offset=8
    local.get $__frame_ptr
    i32.const 0
    i32.add
    call $largest
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $width$result (;21;) (type 1) (param $ends.0 i32) (param $ends.1 i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 16
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $ends.0
    i32.store
    local.get $__frame_ptr
    local.get $ends.1
    i32.store offset=4
    local.get $__frame_ptr
    i32.const 0
    i32.add
    call $width
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
  )
  (func $Head.same$result (;22;) (type 20) (param $a.whole i64) (param $a.rem i32) (param $b.whole i64) (param $b.rem i32) (result i32)
    (local $__frame_ptr i32)
    global.get 0
    i32.const 32
    i32.sub
    local.tee $__frame_ptr
    global.set 0
    local.get $__frame_ptr
    local.get $a.whole
    i64.store
    local.get $__frame_ptr
    local.get $a.rem
    i32.store offset=8
    local.get $__frame_ptr
    local.get $b.whole
    i64.store offset=16
    local.get $__frame_ptr
    local.get $b.rem
    i32.store offset=24
    local.get $__frame_ptr
    i32.const 0
    i32.add
    local.get $__frame_ptr
    i32.const 16
    i32.add
    call $Head.same
    local.get $__frame_ptr
    i32.const 32
    i32.add
    global.set 0
  )
  (data (;0;) (i32.const 65488) "\0a\00\00\00\00\00\00\00\03\00\00\00\00\00\00\00\01\00\00\00\02\00\00\00\03\00\00\00\04\00\00\00\09\00\00\00\05\00\00\00")
  (@custom "inference.spec_funcs" (after data) "\01\03\05Heads\03\06\07\08\06Levels\04\0d\0e\0f\10\08Readings\04\09\0a\0b\0c")
  (@custom "inference.hspecs" (after data) "\02\11\10Head.same$result-Heads.a_head_is_not_older_than_its_own_second\22Heads.a_head_is_the_same_as_itself/Heads.the_start_is_older_than_anything_after_it Levels.ordered_ends_have_a_width/Levels.the_largest_level_is_no_smaller_than_any?Levels.the_largest_level_of_a_panel_is_no_smaller_than_its_last,Levels.the_largest_of_the_second_row_is_nine%Readings.a_dead_reading_is_not_usable Readings.a_literal_head_is_older1Readings.a_live_reading_below_the_limit_is_usable\22Readings.noting_a_reading_finishes\0elargest$result\09note$call\0colder$result\0dusable$result\0cwidth$result\03\05Heads\03\01\00\04\03\08\02\00\01\08\02\01\00\07\03\0e\03\02\00\02\01\02\00\00\00\00\02\00\04\03\08\02\00\01\08\02\01\00\02\07\03\00\04\02\00\02\01\02\00\02\01\00\00\00\03\00\04\03\08\02\00\01\02\07\05\01\05\02\00\00\01\0a\00\00\00\02\07\03\0e\03\00\01\0a\00\00\03\02\00\00\00\00\06Levels\04\05\00\04\03\08\02\00\00\03\08\02\01\00\08\02\02\00\03\02\07\05\00\08\03\0c\03\02\00\02\01\02\02\02\00\00\00\00\03\02\07\05\00\08\03\0c\03\02\00\02\01\02\02\02\01\00\00\00\02\07\05\00\08\03\0c\03\02\00\02\01\02\02\02\02\00\00\00\06\00\04\03\03\08\02\00\00\02\07\05\00\03\02\00\00\00\80\02\00\00\00\03\08\02\01\00\03\08\02\02\00\08\02\03\00\02\07\05\00\08\03\0c\03\02\01\02\02\02\03\02\03\00\00\00\07\00\02\07\05\00\00\03\0c\03\00\00\04\00\00\09\00\00\05\00\00\09\00\00\00\04\00\04\03\08\02\00\00\03\08\02\01\00\03\02\07\05\00\08\02\00\00\00\00\00\00\00\02\07\05\00\06\02\00\02\01\00\00\00\02\07\05\00\08\03\10\02\02\00\02\01\00\00\00\00\00\00\08Readings\04\08\00\04\03\03\08\02\00\00\02\07\05\00\03\02\00\00\00\80\02\00\00\00\03\03\08\02\01\00\03\02\07\05\00\06\00\00\80\80~\02\01\00\00\00\02\07\05\00\02\02\01\00\00\80\80\02\00\00\00\03\03\08\02\02\00\02\07\05\00\03\02\02\00\00\02\00\00\00\03\03\08\02\03\00\03\02\07\05\00\06\00\00\80\80~\02\03\00\00\00\02\07\05\00\02\02\03\00\00\80\80\02\00\00\00\07\02\02\00\00\00\07\03\0f\04\02\03\02\00\02\01\02\02\00\00\00\0a\00\02\07\03\0f\04\00\00\00\00\00\c8\01\00\00y\00\00\01\00\00\00\0b\00\04\03\03\08\02\00\00\02\07\05\00\03\02\00\00\00\80\02\00\00\00\03\03\08\02\01\00\03\02\07\05\00\06\00\00\80\80~\02\01\00\00\00\02\07\05\00\02\02\01\00\00\80\80\02\00\00\00\03\08\02\02\00\02\07\05\00\03\02\02\00\00\02\00\00\00\0a\0d\03\02\00\02\01\02\02\09\00\02\07\03\0e\03\00\01\01\00\00\00\00\01\02\00\00\00")
  (@custom "inference.checked" (after data) "\01\01\04")
)
