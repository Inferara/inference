(module $output
  (type (;0;) (func (param i32) (result i32)))
  (type (;1;) (func (param i32) (result i32)))
  (type (;2;) (func (param i32) (result i32)))
  (type (;3;) (func (param i32) (result i32)))
  (type (;4;) (func (param i32) (result i32)))
  (type (;5;) (func (param i32) (result i32)))
  (type (;6;) (func (param i32) (result i32)))
  (type (;7;) (func (param i32) (result i32)))
  (type (;8;) (func (param i32) (result i32)))
  (type (;9;) (func (param i32) (result i32)))
  (type (;10;) (func (param i32) (result i32)))
  (type (;11;) (func (param i32) (result i32)))
  (type (;12;) (func (param i32) (result i32)))
  (type (;13;) (func (param i32) (result i32)))
  (type (;14;) (func (param i32) (result i32)))
  (type (;15;) (func (param i32) (result i32)))
  (type (;16;) (func (param i32) (result i32)))
  (type (;17;) (func (param i32) (result i32)))
  (type (;18;) (func (param i32) (result i32)))
  (type (;19;) (func (param i32) (result i32)))
  (type (;20;) (func (param i64) (result i32)))
  (type (;21;) (func (param i64) (result i32)))
  (type (;22;) (func (param i64) (result i64)))
  (type (;23;) (func (param i64) (result i64)))
  (type (;24;) (func (param i64) (result i32)))
  (type (;25;) (func (param i64) (result i32)))
  (type (;26;) (func (param i64) (result i64)))
  (type (;27;) (func (param i32) (result i64)))
  (type (;28;) (func (param i32) (result i64)))
  (type (;29;) (func (param i32) (result i64)))
  (type (;30;) (func (param i32) (result i64)))
  (type (;31;) (func (param i32) (result i64)))
  (type (;32;) (func (param i32) (result i64)))
  (type (;33;) (func (param i32) (result i64)))
  (type (;34;) (func (param i32 i32) (result i32)))
  (type (;35;) (func (param i32) (result i32)))
  (type (;36;) (func (param i64) (result i32)))
  (type (;37;) (func (param i64) (result i32)))
  (type (;38;) (func (param i32) (result i64)))
  (type (;39;) (func (param i64) (result i32)))
  (type (;40;) (func (param i32 i64) (result i64)))
  (type (;41;) (func (param i32) (result i32)))
  (type (;42;) (func (param i32 i32) (result i32)))
  (type (;43;) (func (param i64 i64) (result i32)))
  (type (;44;) (func (param i64 i32) (result i32)))
  (type (;45;) (func (param i64 i64 i32) (result i32)))
  (type (;46;) (func (param i32 i32) (result i32)))
  (type (;47;) (func (param i64 i32) (result i32)))
  (memory (;0;) 1 1)
  (global (;0;) (mut i32) i32.const 65536)
  (export "i8_to_u8" (func $i8_to_u8))
  (export "u8_to_i8" (func $u8_to_i8))
  (export "i16_to_i8" (func $i16_to_i8))
  (export "u16_to_i8" (func $u16_to_i8))
  (export "i8_to_i16" (func $i8_to_i16))
  (export "u8_to_i16" (func $u8_to_i16))
  (export "u8_to_i8_wrapping" (func $u8_to_i8_wrapping))
  (export "i16_to_u8_wrapping" (func $i16_to_u8_wrapping))
  (export "i32_to_u8" (func $i32_to_u8))
  (export "i32_to_i8" (func $i32_to_i8))
  (export "u32_to_u16" (func $u32_to_u16))
  (export "i32_to_u8_wrapping" (func $i32_to_u8_wrapping))
  (export "u32_to_i16_wrapping" (func $u32_to_i16_wrapping))
  (export "i8_to_u32" (func $i8_to_u32))
  (export "i8_to_u32_wrapping" (func $i8_to_u32_wrapping))
  (export "u16_to_i32" (func $u16_to_i32))
  (export "u32_to_i32" (func $u32_to_i32))
  (export "i32_to_u32" (func $i32_to_u32))
  (export "u32_to_i32_wrapping" (func $u32_to_i32_wrapping))
  (export "i64_to_i32" (func $i64_to_i32))
  (export "u64_to_u32" (func $u64_to_u32))
  (export "u64_to_i64" (func $u64_to_i64))
  (export "i64_to_u64" (func $i64_to_u64))
  (export "i64_to_u8" (func $i64_to_u8))
  (export "i64_to_i16_wrapping" (func $i64_to_i16_wrapping))
  (export "u64_to_i64_wrapping" (func $u64_to_i64_wrapping))
  (export "i8_to_i64" (func $i8_to_i64))
  (export "u16_to_i64" (func $u16_to_i64))
  (export "u32_to_i64" (func $u32_to_i64))
  (export "u32_to_u64" (func $u32_to_u64))
  (export "i8_to_u64" (func $i8_to_u64))
  (export "i8_to_u64_wrapping" (func $i8_to_u64_wrapping))
  (export "i32_to_u64_wrapping" (func $i32_to_u64_wrapping))
  (export "checked_inside_wrapping" (func $checked_inside_wrapping))
  (export "as_argument" (func $as_argument))
  (export "as_index" (func $as_index))
  (export "in_condition" (func $in_condition))
  (export "nested_lossless" (func $nested_lossless))
  (export "nested_guards" (func $nested_guards))
  (export "precedence" (func $precedence))
  (export "negate_then_convert" (func $negate_then_convert))
  (export "arithmetic_then_convert" (func $arithmetic_then_convert))
  (export "product_then_convert" (func $product_then_convert))
  (export "on_field" (func $on_field))
  (export "on_element" (func $on_element))
  (export "in_loop" (func $in_loop))
  (export "in_branch" (func $in_branch))
  (export "memory" (memory 0))
  (export "__stack_pointer" (global 0))
  (func $take_u8 (;0;) (type 0) (param $v i32) (result i32)
    local.get $v
    return
    unreachable
  )
  (func $i8_to_u8 (;1;) (type 1) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    local.set $x
    local.get $x
    local.tee 1
    i32.const 0
    i32.lt_s
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $u8_to_i8 (;2;) (type 2) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    i32.const 255
    i32.and
    local.set $x
    local.get $x
    local.tee 1
    i32.const 127
    i32.gt_u
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $i16_to_i8 (;3;) (type 3) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    i32.const 16
    i32.shl
    i32.const 16
    i32.shr_s
    local.set $x
    local.get $x
    local.tee 1
    i32.const -128
    i32.lt_s
    local.get 1
    i32.const 127
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $u16_to_i8 (;4;) (type 4) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    i32.const 65535
    i32.and
    local.set $x
    local.get $x
    local.tee 1
    i32.const 127
    i32.gt_u
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $i8_to_i16 (;5;) (type 5) (param $x i32) (result i32)
    local.get $x
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    local.set $x
    local.get $x
    return
    unreachable
  )
  (func $u8_to_i16 (;6;) (type 6) (param $x i32) (result i32)
    local.get $x
    i32.const 255
    i32.and
    local.set $x
    local.get $x
    return
    unreachable
  )
  (func $u8_to_i8_wrapping (;7;) (type 7) (param $x i32) (result i32)
    local.get $x
    i32.const 255
    i32.and
    local.set $x
    local.get $x
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    return
    unreachable
  )
  (func $i16_to_u8_wrapping (;8;) (type 8) (param $x i32) (result i32)
    local.get $x
    i32.const 16
    i32.shl
    i32.const 16
    i32.shr_s
    local.set $x
    local.get $x
    i32.const 255
    i32.and
    return
    unreachable
  )
  (func $i32_to_u8 (;9;) (type 9) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    local.tee 1
    i32.const 0
    i32.lt_s
    local.get 1
    i32.const 255
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $i32_to_i8 (;10;) (type 10) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    local.tee 1
    i32.const -128
    i32.lt_s
    local.get 1
    i32.const 127
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $u32_to_u16 (;11;) (type 11) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    local.tee 1
    i32.const 65535
    i32.gt_u
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $i32_to_u8_wrapping (;12;) (type 12) (param $x i32) (result i32)
    local.get $x
    i32.const 255
    i32.and
    return
    unreachable
  )
  (func $u32_to_i16_wrapping (;13;) (type 13) (param $x i32) (result i32)
    local.get $x
    i32.const 16
    i32.shl
    i32.const 16
    i32.shr_s
    return
    unreachable
  )
  (func $i8_to_u32 (;14;) (type 14) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    local.set $x
    local.get $x
    local.tee 1
    i32.const 0
    i32.lt_s
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $i8_to_u32_wrapping (;15;) (type 15) (param $x i32) (result i32)
    local.get $x
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    local.set $x
    local.get $x
    return
    unreachable
  )
  (func $u16_to_i32 (;16;) (type 16) (param $x i32) (result i32)
    local.get $x
    i32.const 65535
    i32.and
    local.set $x
    local.get $x
    return
    unreachable
  )
  (func $u32_to_i32 (;17;) (type 17) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    local.tee 1
    i32.const 2147483647
    i32.gt_u
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $i32_to_u32 (;18;) (type 18) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    local.tee 1
    i32.const 0
    i32.lt_s
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $u32_to_i32_wrapping (;19;) (type 19) (param $x i32) (result i32)
    local.get $x
    return
    unreachable
  )
  (func $i64_to_i32 (;20;) (type 20) (param $x i64) (result i32)
    (local i64 i64 i64)
    local.get $x
    local.tee 1
    i64.const -2147483648
    i64.lt_s
    local.get 1
    i64.const 2147483647
    i64.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    i32.wrap_i64
    return
    unreachable
  )
  (func $u64_to_u32 (;21;) (type 21) (param $x i64) (result i32)
    (local i64 i64 i64)
    local.get $x
    local.tee 1
    i64.const 4294967295
    i64.gt_u
    if ;; label = @1
      unreachable
    end
    local.get 1
    i32.wrap_i64
    return
    unreachable
  )
  (func $u64_to_i64 (;22;) (type 22) (param $x i64) (result i64)
    (local i64 i64 i64)
    local.get $x
    local.tee 1
    i64.const 9223372036854775807
    i64.gt_u
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $i64_to_u64 (;23;) (type 23) (param $x i64) (result i64)
    (local i64 i64 i64)
    local.get $x
    local.tee 1
    i64.const 0
    i64.lt_s
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $i64_to_u8 (;24;) (type 24) (param $x i64) (result i32)
    (local i64 i64 i64)
    local.get $x
    local.tee 1
    i64.const 0
    i64.lt_s
    local.get 1
    i64.const 255
    i64.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    i32.wrap_i64
    return
    unreachable
  )
  (func $i64_to_i16_wrapping (;25;) (type 25) (param $x i64) (result i32)
    local.get $x
    i32.wrap_i64
    i32.const 16
    i32.shl
    i32.const 16
    i32.shr_s
    return
    unreachable
  )
  (func $u64_to_i64_wrapping (;26;) (type 26) (param $x i64) (result i64)
    local.get $x
    return
    unreachable
  )
  (func $i8_to_i64 (;27;) (type 27) (param $x i32) (result i64)
    local.get $x
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    local.set $x
    local.get $x
    i64.extend_i32_s
    return
    unreachable
  )
  (func $u16_to_i64 (;28;) (type 28) (param $x i32) (result i64)
    local.get $x
    i32.const 65535
    i32.and
    local.set $x
    local.get $x
    i64.extend_i32_u
    return
    unreachable
  )
  (func $u32_to_i64 (;29;) (type 29) (param $x i32) (result i64)
    local.get $x
    i64.extend_i32_u
    return
    unreachable
  )
  (func $u32_to_u64 (;30;) (type 30) (param $x i32) (result i64)
    local.get $x
    i64.extend_i32_u
    return
    unreachable
  )
  (func $i8_to_u64 (;31;) (type 31) (param $x i32) (result i64)
    (local i32 i32 i32)
    local.get $x
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    local.set $x
    local.get $x
    local.tee 1
    i32.const 0
    i32.lt_s
    if ;; label = @1
      unreachable
    end
    local.get 1
    i64.extend_i32_s
    return
    unreachable
  )
  (func $i8_to_u64_wrapping (;32;) (type 32) (param $x i32) (result i64)
    local.get $x
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    local.set $x
    local.get $x
    i64.extend_i32_s
    return
    unreachable
  )
  (func $i32_to_u64_wrapping (;33;) (type 33) (param $x i32) (result i64)
    local.get $x
    i64.extend_i32_s
    return
    unreachable
  )
  (func $checked_inside_wrapping (;34;) (type 34) (param $a i32) (param $b i32) (result i32)
    (local i32 i32 i32)
    local.get $a
    local.get $b
    i32.add
    i32.const 255
    i32.and
    local.get $a
    local.tee 2
    i32.const 0
    i32.lt_s
    local.get 2
    i32.const 255
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 2
    i32.add
    i32.const 255
    i32.and
    return
    unreachable
  )
  (func $as_argument (;35;) (type 35) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    local.tee 1
    i32.const 0
    i32.lt_s
    local.get 1
    i32.const 255
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    call $take_u8
    return
    unreachable
  )
  (func $as_index (;36;) (type 36) (param $i i64) (result i32)
    (local $a i32) (local $__frame_ptr i32) (local i32 i64 i64 i64)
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
    i32.const 10
    i32.store
    local.get $__frame_ptr
    i32.const 4
    i32.add
    i32.const 20
    i32.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    i32.const 30
    i32.store
    local.get $__frame_ptr
    i32.const 12
    i32.add
    i32.const 40
    i32.store
    local.get $__frame_ptr
    local.set $a
    local.get $i
    i64.const 4
    i64.lt_u
    if ;; label = @1
      local.get $a
      local.get $i
      local.tee 4
      i64.const 4294967295
      i64.gt_u
      if ;; label = @2
        unreachable
      end
      local.get 4
      i32.wrap_i64
      local.tee 3
      local.get 3
      i32.const 4
      i32.ge_u
      if ;; label = @2
        unreachable
      end
      i32.const 4
      i32.mul
      i32.add
      i32.load
      local.get $__frame_ptr
      i32.const 16
      i32.add
      global.set 0
      return
    end
    i32.const -1
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $in_condition (;37;) (type 37) (param $x i64) (result i32)
    (local i64 i64 i64)
    local.get $x
    local.tee 1
    i64.const -2147483648
    i64.lt_s
    local.get 1
    i64.const 2147483647
    i64.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    i32.wrap_i64
    i32.const 0
    i32.gt_s
    if ;; label = @1
      i32.const 1
      return
    end
    i32.const 0
    return
    unreachable
  )
  (func $nested_lossless (;38;) (type 38) (param $x i32) (result i64)
    (local i32 i32 i32)
    local.get $x
    local.tee 1
    i32.const 0
    i32.lt_s
    local.get 1
    i32.const 255
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    i64.extend_i32_u
    return
    unreachable
  )
  (func $nested_guards (;39;) (type 39) (param $x i64) (result i32)
    (local i32 i32 i32 i64 i64 i64)
    local.get $x
    local.tee 4
    i64.const -2147483648
    i64.lt_s
    local.get 4
    i64.const 2147483647
    i64.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 4
    i32.wrap_i64
    local.tee 1
    i32.const -32768
    i32.lt_s
    local.get 1
    i32.const 32767
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    local.tee 1
    i32.const -128
    i32.lt_s
    local.get 1
    i32.const 127
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $precedence (;40;) (type 40) (param $a i32) (param $b i64) (result i64)
    (local i64 i64 i64)
    local.get $a
    i64.extend_i32_s
    i64.const 3
    local.set 3
    local.tee 2
    local.get 3
    i64.mul
    local.set 4
    local.get 3
    i64.const 0
    i64.ne
    if ;; label = @1
      local.get 3
      i64.const -1
      i64.eq
      if ;; label = @2
        local.get 2
        i64.const -9223372036854775808
        i64.eq
        if ;; label = @3
          unreachable
        end
      else
        local.get 4
        local.get 3
        i64.div_s
        local.get 2
        i64.ne
        if ;; label = @3
          unreachable
        end
      end
    end
    local.get 4
    local.get $b
    local.set 3
    local.tee 2
    local.get 3
    i64.add
    local.tee 4
    local.get 2
    i64.lt_s
    local.get 3
    i64.const 0
    i64.lt_s
    i32.ne
    if ;; label = @1
      unreachable
    end
    local.get 4
    return
    unreachable
  )
  (func $negate_then_convert (;41;) (type 41) (param $x i32) (result i32)
    (local i32 i32 i32)
    local.get $x
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    local.set $x
    i32.const 0
    local.get $x
    i32.sub
    local.tee 1
    i32.const 24
    i32.shl
    i32.const 24
    i32.shr_s
    local.tee 2
    local.get 1
    i32.ne
    if ;; label = @1
      unreachable
    end
    local.get 2
    local.tee 1
    i32.const 0
    i32.lt_s
    if ;; label = @1
      unreachable
    end
    local.get 1
    return
    unreachable
  )
  (func $arithmetic_then_convert (;42;) (type 42) (param $a i32) (param $b i32) (result i32)
    (local i32 i32 i32)
    local.get $a
    local.get $b
    local.set 3
    local.tee 2
    local.get 3
    i32.add
    local.tee 4
    local.get 2
    i32.lt_s
    local.get 3
    i32.const 0
    i32.lt_s
    i32.ne
    if ;; label = @1
      unreachable
    end
    local.get 4
    local.tee 2
    i32.const 0
    i32.lt_s
    local.get 2
    i32.const 255
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 2
    return
    unreachable
  )
  (func $product_then_convert (;43;) (type 43) (param $a i64) (param $b i64) (result i32)
    (local i64 i64 i64)
    local.get $a
    local.get $b
    local.set 3
    local.tee 2
    local.get 3
    i64.mul
    local.set 4
    local.get 3
    i64.const 0
    i64.ne
    if ;; label = @1
      local.get 3
      i64.const -1
      i64.eq
      if ;; label = @2
        local.get 2
        i64.const -9223372036854775808
        i64.eq
        if ;; label = @3
          unreachable
        end
      else
        local.get 4
        local.get 3
        i64.div_s
        local.get 2
        i64.ne
        if ;; label = @3
          unreachable
        end
      end
    end
    local.get 4
    local.tee 2
    i64.const -2147483648
    i64.lt_s
    local.get 2
    i64.const 2147483647
    i64.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 2
    i32.wrap_i64
    return
    unreachable
  )
  (func $on_field (;44;) (type 44) (param $lo i64) (param $hi i32) (result i32)
    (local $p i32) (local $__frame_ptr i32) (local i32 i32 i32 i64 i64 i64)
    local.get $hi
    i32.const 16
    i32.shl
    i32.const 16
    i32.shr_s
    local.set $hi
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
    local.get $lo
    i64.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $hi
    i32.store16
    local.get $__frame_ptr
    local.set $p
    local.get $p
    i64.load
    local.tee 7
    i64.const 255
    i64.gt_u
    if ;; label = @1
      unreachable
    end
    local.get 7
    i32.wrap_i64
    local.get $p
    i32.const 8
    i32.add
    i32.load16_s
    local.tee 4
    i32.const 0
    i32.lt_s
    local.get 4
    i32.const 255
    i32.gt_s
    i32.or
    if ;; label = @1
      unreachable
    end
    local.get 4
    i32.add
    local.tee 4
    i32.const 255
    i32.and
    local.tee 5
    local.get 4
    i32.ne
    if ;; label = @1
      unreachable
    end
    local.get 5
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $on_element (;45;) (type 45) (param $a0 i64) (param $a1 i64) (param $i i32) (result i32)
    (local $a i32) (local $__frame_ptr i32) (local i32 i64 i64 i64)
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
    local.get $a0
    i64.store
    local.get $__frame_ptr
    i32.const 8
    i32.add
    local.get $a1
    i64.store
    local.get $__frame_ptr
    local.set $a
    local.get $i
    i32.const 2
    i32.lt_u
    if ;; label = @1
      local.get $a
      local.get $i
      local.tee 5
      local.get 5
      i32.const 2
      i32.ge_u
      if ;; label = @2
        unreachable
      end
      i32.const 8
      i32.mul
      i32.add
      i64.load
      local.tee 6
      i64.const -2147483648
      i64.lt_s
      local.get 6
      i64.const 2147483647
      i64.gt_s
      i32.or
      if ;; label = @2
        unreachable
      end
      local.get 6
      i32.wrap_i64
      local.get $__frame_ptr
      i32.const 16
      i32.add
      global.set 0
      return
    end
    i32.const -1
    local.get $__frame_ptr
    i32.const 16
    i32.add
    global.set 0
    return
    unreachable
  )
  (func $in_loop (;46;) (type 46) (param $n i32) (param $stop i32) (result i32)
    (local $i i32) (local $s i32) (local $b i32) (local i32 i32 i32)
    i32.const 0
    local.set $i
    i32.const 0
    local.set $s
    block ;; label = @1
      loop ;; label = @2
        local.get $i
        local.get $n
        i32.lt_s
        i32.eqz
        br_if 1 (;@1;)
        local.get $i
        local.tee 5
        i32.const 0
        i32.lt_s
        local.get 5
        i32.const 255
        i32.gt_s
        i32.or
        if ;; label = @3
          unreachable
        end
        local.get 5
        local.set $b
        local.get $s
        local.get $b
        local.tee 6
        i32.add
        local.tee 7
        local.get 6
        i32.lt_u
        if ;; label = @3
          unreachable
        end
        local.get 7
        local.set $s
        local.get $i
        local.get $stop
        i32.eq
        if ;; label = @3
          br 2 (;@1;)
        end
        local.get $i
        i32.const 1
        local.set 6
        local.tee 5
        local.get 6
        i32.add
        local.tee 7
        local.get 5
        i32.lt_s
        local.get 6
        i32.const 0
        i32.lt_s
        i32.ne
        if ;; label = @3
          unreachable
        end
        local.get 7
        local.set $i
        br 0 (;@2;)
      end
    end
    local.get $s
    return
    unreachable
  )
  (func $in_branch (;47;) (type 47) (param $x i64) (param $guarded i32) (result i32)
    (local $r i32) (local i64 i64 i64)
    local.get $guarded
    i32.eqz
    i32.eqz
    local.set $guarded
    i32.const 0
    local.set $r
    local.get $guarded
    if ;; label = @1
      local.get $x
      local.tee 3
      i64.const -2147483648
      i64.lt_s
      local.get 3
      i64.const 2147483647
      i64.gt_s
      i32.or
      if ;; label = @2
        unreachable
      end
      local.get 3
      i32.wrap_i64
      local.set $r
    else
      local.get $x
      i32.wrap_i64
      local.set $r
    end
    local.get $r
    return
    unreachable
  )
  (@custom "inference.checked" (after code) "\01\1e\01\02\03\04\09\0a\0b\0e\11\12\14\15\16\17\18\1f\22#$%&'()*+,-./")
)
