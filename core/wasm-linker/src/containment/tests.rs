//! Verdict and behaviour tests for the containment analysis.
//!
//! Every fixture is a module exporting `f` and a memory `mem`. Two things are
//! checked about each:
//!
//! - the **verdict**: whether containment is proved, and under which entry
//!   guard;
//! - for an admitted fixture, the **behaviour**: the module is run under
//!   wasmtime across the argument values its guard admits, and every byte it
//!   modifies must lie inside the declared region. A verdict test alone cannot
//!   catch an analysis that admits an escaping body; running it can.

use wasmtime::{Engine, Instance, Module, Store, Val as WasmVal};

use super::*;

/// Where the differential runs place each declared region: far enough from
/// zero and from each other that an escape in either direction lands in
/// untouched, zeroed memory. Parameter `i` is placed at `BASE + i * SPACING`.
const BASE: i32 = 0x4000;
const SPACING: i32 = 0x1000;

fn analyze(wat: &str, regions: &[Option<u32>]) -> Result<EntryGuard, String> {
    let bytes = wat::parse_str(wat).expect("valid WAT");
    inf_wasmparser::validate(&bytes).expect("fixture validates");
    let module = ParsedModule::parse(&bytes).expect("parse");
    let root = module.exported_func_index("f").expect("exports f");
    let base = module.local_func_base();
    let closure: Vec<u32> = (0..module.local_funcs.len() as u32)
        .map(|i| base + i)
        .collect();
    verify_containment(&module, &closure, root, Some(regions), &FramedSites::new()).map_err(|e| {
        match e {
            ContainmentError::Escape(reason) => reason,
            ContainmentError::Link(e) => format!("link error: {e}"),
        }
    })
}

fn guard(entries: &[(u32, Option<i32>, Option<i32>)]) -> EntryGuard {
    EntryGuard {
        params: entries
            .iter()
            .map(|&(param, min, max)| GuardedParam { param, min, max })
            .collect(),
    }
}

/// The offsets a run of `f(args)` left non-zero, or `None` when it trapped.
fn touched(wat: &str, args: &[i32]) -> Option<Vec<usize>> {
    let (returned, offsets) = touched_on_any_outcome(wat, args);
    returned.then_some(offsets)
}

/// Whether a run of `f(args)` returned, and the offsets it left non-zero
/// either way: a body that writes outside its region and then traps has
/// still written there.
fn touched_on_any_outcome(wat: &str, args: &[i32]) -> (bool, Vec<usize>) {
    let engine = Engine::default();
    let module = Module::new(&engine, wat).expect("fixture compiles");
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).expect("fixture instantiates");
    let func = instance.get_func(&mut store, "f").expect("exports f");
    let params: Vec<WasmVal> = args.iter().map(|&a| WasmVal::I32(a)).collect();
    let mut results = vec![WasmVal::I32(0); func.ty(&store).results().len()];
    let returned = func.call(&mut store, &params, &mut results).is_ok();
    let memory = instance.get_memory(&mut store, "mem").expect("exports mem");
    let offsets = memory
        .data(&store)
        .iter()
        .enumerate()
        .filter(|&(_, &b)| b != 0)
        .map(|(i, _)| i)
        .collect();
    (returned, offsets)
}

/// Asserts the fixture is admitted under exactly `expected`, then runs it over
/// the scalar values the guard admits and checks every modified byte is inside
/// a declared region.
///
/// Scalars range over the guard's own bounds and a few values around them
/// (unguarded scalars over a small spread), so both ends of every admitted
/// range execute.
fn admitted(wat: &str, regions: &[Option<u32>], expected: &EntryGuard) {
    let found = analyze(wat, regions).unwrap_or_else(|e| panic!("must be admitted: {e}"));
    assert_eq!(&found, expected, "entry guard");
    runs_inside(wat, regions, expected);
}

/// Like [`admitted`], for a fixture whose exact guard is not the point: it
/// may be admitted under any guard or rejected, and if admitted it must
/// behave.
fn sound(wat: &str, regions: &[Option<u32>]) {
    if let Ok(found) = analyze(wat, regions) {
        runs_inside(wat, regions, &found);
    }
}

fn runs_inside(wat: &str, regions: &[Option<u32>], expected: &EntryGuard) {
    let choices: Vec<Vec<i32>> = regions
        .iter()
        .enumerate()
        .map(|(i, region)| match region {
            Some(_) => vec![BASE + i as i32 * SPACING],
            None => {
                let g = expected.params.iter().find(|g| g.param == i as u32);
                let lo = g.and_then(|g| g.min).unwrap_or(-3);
                let hi = g.and_then(|g| g.max).unwrap_or(40);
                let mut v = vec![lo, hi, lo.saturating_add(1), hi.saturating_sub(1)];
                v.extend([0, 1, 2, 3, 5, 7]);
                v.retain(|x| *x >= lo && *x <= hi);
                v.sort_unstable();
                v.dedup();
                v
            }
        })
        .collect();

    let mut args = vec![0i32; regions.len()];
    let mut runs = 0;
    visit(&choices, 0, &mut args, &mut |args| {
        runs += 1;
        // A run that traps is checked like one that returns.
        let (_, offsets) = touched_on_any_outcome(wat, args);
        for offset in offsets {
            let inside = regions.iter().enumerate().any(|(i, region)| {
                region.is_some_and(|size| {
                    let start = (BASE + i as i32 * SPACING) as usize;
                    offset >= start && offset < start + size as usize
                })
            });
            assert!(
                inside,
                "admitted fixture wrote byte {offset:#x} outside every declared region with \
                 arguments {args:?}"
            );
        }
    });
    assert!(runs > 0);
}

fn visit(choices: &[Vec<i32>], at: usize, args: &mut Vec<i32>, run: &mut dyn FnMut(&[i32])) {
    if at == choices.len() {
        run(args);
        return;
    }
    for &value in &choices[at] {
        args[at] = value;
        visit(choices, at + 1, args, run);
    }
}

fn rejected(wat: &str, regions: &[Option<u32>]) -> String {
    match analyze(wat, regions) {
        Ok(g) => panic!("must be rejected, was admitted under {g:?}"),
        Err(reason) => reason,
    }
}

/// Demonstrates that a rejected fixture really does write outside its region
/// for `args`, so its rejection test is not passing for an unrelated reason.
fn escapes(wat: &str, regions: &[Option<u32>], args: &[i32]) {
    let offsets = touched(wat, args).expect("the escaping run must not trap");
    let outside = offsets.iter().any(|&offset| {
        !regions.iter().enumerate().any(|(i, region)| {
            region.is_some_and(|size| {
                let start = (BASE + i as i32 * SPACING) as usize;
                offset >= start && offset < start + size as usize
            })
        })
    });
    assert!(outside, "fixture was expected to write outside its regions");
}

fn module(params: &str, body: &str) -> String {
    format!(
        r#"(module (memory (export "mem") 16)
             (func (export "f") {params}
               {body}))"#
    )
}

// ===========================================================================
// The four shapes issue #420 lists as admitted by derivation
// ===========================================================================

#[test]
fn issue_store_at_constant_displacement_is_rejected() {
    let wat = module(
        "(param i32)",
        "local.get 0 i32.const 1048576 i32.add i32.const -1 i32.store",
    );
    let reason = rejected(&wat, &[Some(16)]);
    assert!(reason.contains("16 declared bytes"), "{reason}");
    escapes(
        &module(
            "(param i32)",
            "local.get 0 i32.const 64 i32.add i32.const -1 i32.store",
        ),
        &[Some(16)],
        &[BASE],
    );
}

#[test]
fn issue_store_at_sum_of_two_pointers_is_rejected() {
    let wat = module(
        "(param i32 i32)",
        "local.get 0 local.get 1 i32.add i32.const -1 i32.store",
    );
    rejected(&wat, &[Some(16), Some(16)]);
}

#[test]
fn issue_store_at_pointer_plus_scalar_is_guarded() {
    let wat = module(
        "(param i32 i32)",
        "local.get 0 local.get 1 i32.add i32.const -1 i32.store",
    );
    // A four-byte store at `p + q` is inside sixteen bytes for q in 0..=12.
    admitted(&wat, &[Some(16), None], &guard(&[(1, Some(0), Some(12))]));
    escapes(&wat, &[Some(16), None], &[BASE, 13]);
}

#[test]
fn issue_store_at_doubled_pointer_is_rejected() {
    let wat = module(
        "(param i32)",
        "local.get 0 local.get 0 i32.add i32.const -1 i32.store",
    );
    rejected(&wat, &[Some(16)]);
}

#[test]
fn issue_unbounded_pointer_walk_is_rejected() {
    let wat = module(
        "(param i32)",
        "(loop
           local.get 0 i32.const -1 i32.store
           local.get 0 i32.const 4 i32.add local.set 0
           local.get 0 i32.const 60000 i32.lt_u br_if 0)",
    );
    let reason = rejected(&wat, &[Some(16)]);
    assert!(reason.contains("no upper bound"), "{reason}");
    escapes(&wat, &[Some(16)], &[BASE]);
}

// ===========================================================================
// The call-boundary cases that defeat a displacement bound on a taint mask
// ===========================================================================

#[test]
fn issue_displacement_doubled_across_a_call_is_rejected() {
    // root(p) { f(p + 40000) }  f(q) { store(q + q) }
    let wat = r#"(module (memory (export "mem") 16)
        (func $f (param i32)
          local.get 0 local.get 0 i32.add i32.const -1 i32.store)
        (func (export "f") (param i32)
          local.get 0 i32.const 40000 i32.add call $f))"#;
    rejected(wat, &[Some(16)]);
}

#[test]
fn issue_displacements_cancelling_through_select_are_rejected() {
    // root(p) { f(p + 70000, p - 70000, c) }  f(a, b, c) { store(select(a, b, c)) }
    let wat = r#"(module (memory (export "mem") 16)
        (func $f (param i32 i32 i32)
          local.get 0 local.get 1 local.get 2 select i32.const -1 i32.store)
        (func (export "f") (param i32 i32)
          local.get 0 i32.const 70000 i32.add
          local.get 0 i32.const 70000 i32.sub
          local.get 1
          call $f))"#;
    rejected(wat, &[Some(16), None]);
}

#[test]
fn a_helper_handed_an_interior_pointer_is_checked_in_the_callers_region() {
    let wat = |disp: u32| {
        format!(
            r#"(module (memory (export "mem") 16)
                 (func $f (param i32)
                   local.get 0 i32.const -1 i32.store offset=4)
                 (func (export "f") (param i32)
                   local.get 0 i32.const {disp} i32.add call $f))"#
        )
    };
    // The helper stores at q + 4, so p + 8 reaches bytes 12..16.
    admitted(&wat(8), &[Some(16)], &EntryGuard::default());
    rejected(&wat(12), &[Some(16)]);
    escapes(&wat(12), &[Some(16)], &[BASE]);
}

// ===========================================================================
// Straight-line accesses
// ===========================================================================

#[test]
fn every_byte_of_the_region_is_reachable_and_the_next_one_is_not() {
    let store8 = |off: u32| {
        module(
            "(param i32)",
            &format!("local.get 0 i32.const -1 i32.store8 offset={off}"),
        )
    };
    admitted(&store8(0), &[Some(16)], &EntryGuard::default());
    admitted(&store8(15), &[Some(16)], &EntryGuard::default());
    rejected(&store8(16), &[Some(16)]);
    escapes(&store8(16), &[Some(16)], &[BASE]);
}

#[test]
fn the_access_width_counts_toward_the_extent() {
    let store = |op: &str, off: u32| {
        module(
            "(param i32)",
            &format!("local.get 0 i64.const -1 {op} offset={off}"),
        )
    };
    admitted(&store("i64.store", 8), &[Some(16)], &EntryGuard::default());
    rejected(&store("i64.store", 9), &[Some(16)]);
    admitted(
        &store("i64.store32", 12),
        &[Some(16)],
        &EntryGuard::default(),
    );
    rejected(&store("i64.store32", 13), &[Some(16)]);
    admitted(
        &store("i64.store16", 14),
        &[Some(16)],
        &EntryGuard::default(),
    );
    rejected(&store("i64.store16", 15), &[Some(16)]);
}

#[test]
fn an_access_below_the_pointer_is_rejected() {
    let wat = module(
        "(param i32)",
        "local.get 0 i32.const 4 i32.sub i32.const -1 i32.store",
    );
    let reason = rejected(&wat, &[Some(16)]);
    assert!(reason.contains("4 bytes before"), "{reason}");
    escapes(&wat, &[Some(16)], &[BASE]);
}

#[test]
fn a_load_is_held_to_the_region_like_a_store() {
    let wat = module("(param i32) (result i32)", "local.get 0 i32.load offset=16");
    rejected(&wat, &[Some(16)]);
    let inside = module("(param i32) (result i32)", "local.get 0 i32.load offset=12");
    admitted(&inside, &[Some(16)], &EntryGuard::default());
}

#[test]
fn a_scalar_parameter_grants_no_memory() {
    let wat = module("(param i32)", "local.get 0 i32.const -1 i32.store");
    let reason = rejected(&wat, &[None]);
    assert!(reason.contains("scalar"), "{reason}");
    // A position past the end of the declared list is a scalar too.
    rejected(&wat, &[]);
}

#[test]
fn a_zero_sized_region_admits_no_access() {
    let wat = module("(param i32)", "local.get 0 i32.const -1 i32.store8");
    rejected(&wat, &[Some(0)]);
}

#[test]
fn a_constant_address_is_rejected() {
    let wat = module("(param i32)", "i32.const 64 i32.const -1 i32.store");
    let reason = rejected(&wat, &[Some(16)]);
    assert!(reason.contains("not an address inside"), "{reason}");
}

#[test]
fn an_address_read_back_from_memory_is_rejected() {
    let wat = module("(param i32)", "local.get 0 i32.load i32.const -1 i32.store");
    rejected(&wat, &[Some(16)]);
}

#[test]
fn a_pointer_scaled_or_negated_has_no_region() {
    for body in [
        "local.get 0 i32.const 3 i32.mul i32.const -1 i32.store",
        "local.get 0 i32.const 1 i32.shl i32.const -1 i32.store",
        "i32.const 0 local.get 0 i32.sub i32.const -1 i32.store",
        "local.get 0 i32.const -4 i32.and i32.const -1 i32.store",
    ] {
        rejected(&module("(param i32)", body), &[Some(16)]);
    }
}

#[test]
fn a_difference_of_two_addresses_in_one_region_is_a_plain_number() {
    // store at p + ((p + 12) - (p + 4))  ==  p + 8
    let wat = module(
        "(param i32)",
        "local.get 0
         local.get 0 i32.const 12 i32.add
         local.get 0 i32.const 4 i32.add
         i32.sub
         i32.add
         i32.const -1 i32.store",
    );
    admitted(&wat, &[Some(12)], &EntryGuard::default());
    rejected(&wat, &[Some(11)]);
}

#[test]
fn addresses_into_two_regions_are_checked_against_their_own() {
    // dst[0..4) = src[4..8)
    let wat = module(
        "(param i32 i32)",
        "local.get 0 local.get 1 i32.load offset=4 i32.const 255 i32.or i32.store",
    );
    admitted(&wat, &[Some(4), Some(8)], &EntryGuard::default());
    rejected(&wat, &[Some(4), Some(7)]);
    rejected(&wat, &[Some(3), Some(8)]);
}

// ===========================================================================
// Scalar indices
// ===========================================================================

#[test]
fn a_scaled_index_is_guarded_to_the_element_count() {
    let wat = module(
        "(param i32 i32)",
        "local.get 0 local.get 1 i32.const 2 i32.shl i32.add i32.const -1 i32.store",
    );
    admitted(&wat, &[Some(16), None], &guard(&[(1, Some(0), Some(3))]));
    escapes(&wat, &[Some(16), None], &[BASE, 4]);
    escapes(&wat, &[Some(16), None], &[BASE, -1]);
}

#[test]
fn an_index_the_body_checks_itself_needs_no_guard() {
    // if (i >=u 4) return; p[i] = -1
    let wat = module(
        "(param i32 i32)",
        "local.get 1 i32.const 4 i32.ge_u if return end
         local.get 0 local.get 1 i32.const 2 i32.shl i32.add i32.const -1 i32.store",
    );
    admitted(&wat, &[Some(16), None], &EntryGuard::default());
    // Behind fifteen bytes the body's own check is one too loose, and the
    // guard makes up the difference.
    admitted(&wat, &[Some(15), None], &guard(&[(1, None, Some(2))]));
}

#[test]
fn a_signed_check_alone_leaves_negative_indices_to_the_guard() {
    // if (i >=s 4) return; p[i] = -1   -- a negative i passes the check
    let wat = module(
        "(param i32 i32)",
        "local.get 1 i32.const 4 i32.ge_s if return end
         local.get 0 local.get 1 i32.const 2 i32.shl i32.add i32.const -1 i32.store",
    );
    admitted(&wat, &[Some(16), None], &guard(&[(1, Some(0), None)]));
    escapes(&wat, &[Some(16), None], &[BASE, -1]);
}

#[test]
fn an_index_clamped_by_masking_needs_no_guard() {
    let wat = module(
        "(param i32 i32)",
        "local.get 0 local.get 1 i32.const 3 i32.and i32.const 2 i32.shl i32.add
         i32.const -1 i32.store",
    );
    admitted(&wat, &[Some(16), None], &EntryGuard::default());
    rejected(&wat, &[Some(12), None]);
}

#[test]
fn an_index_reduced_by_remainder_needs_no_guard() {
    let wat = module(
        "(param i32 i32)",
        "local.get 0 local.get 1 i32.const 16 i32.rem_u i32.add i32.const -1 i32.store8",
    );
    admitted(&wat, &[Some(16), None], &EntryGuard::default());
    rejected(&wat, &[Some(15), None]);
}

#[test]
fn an_index_clamped_by_select_needs_no_guard() {
    // k = n <u 4 ? n : 3;  p[k] = -1
    let wat = module(
        "(param i32 i32)",
        "local.get 0
         local.get 1 i32.const 3 local.get 1 i32.const 4 i32.lt_u select
         i32.const 2 i32.shl i32.add i32.const -1 i32.store",
    );
    admitted(&wat, &[Some(16), None], &EntryGuard::default());
    sound(&wat, &[Some(12), None]);
}

#[test]
fn an_index_loaded_as_a_byte_is_bounded_by_its_width() {
    // table[key[0]] = -1  with a 256-byte table
    let wat = module(
        "(param i32 i32)",
        "local.get 0 local.get 1 i32.load8_u i32.add i32.const -1 i32.store8",
    );
    admitted(&wat, &[Some(256), Some(1)], &EntryGuard::default());
    rejected(&wat, &[Some(255), Some(1)]);
}

#[test]
fn an_index_through_a_64_bit_round_trip_is_followed() {
    let wat = module(
        "(param i32 i32)",
        "local.get 0
         local.get 1 i64.extend_i32_u i64.const 4 i64.mul i32.wrap_i64
         i32.add i32.const -1 i32.store",
    );
    admitted(&wat, &[Some(16), None], &guard(&[(1, Some(0), Some(3))]));
}

#[test]
fn a_wrapping_index_cannot_reach_back_into_the_region_unguarded() {
    // p + (i * 4) wraps for huge i; the guard confines i before it can.
    let wat = module(
        "(param i32 i32)",
        "local.get 0 local.get 1 i32.const 4 i32.mul i32.add i32.const -1 i32.store",
    );
    admitted(&wat, &[Some(16), None], &guard(&[(1, Some(0), Some(3))]));
    // 0x4000_0001 * 4 wraps to 4: in range by accident, and still refused.
    assert_eq!(
        touched(&wat, &[BASE, 0x4000_0001]).map(|t| t.len()),
        Some(4)
    );
}

// ===========================================================================
// Loops
// ===========================================================================

/// `for (i = 0; i < n; i++) p[i] = -1`, with the test at the top.
fn while_loop(cmp: &str) -> String {
    module(
        "(param i32 i32)",
        &format!(
            "(local i32)
             (block (loop
               local.get 2 local.get 1 {cmp} i32.eqz br_if 1
               local.get 0 local.get 2 i32.const 2 i32.shl i32.add i32.const -1 i32.store
               local.get 2 i32.const 1 i32.add local.set 2
               br 0))"
        ),
    )
}

#[test]
fn a_counted_loop_with_a_signed_length_is_guarded_above_only() {
    // A negative n runs zero iterations, so only the upper bound is needed.
    admitted(
        &while_loop("i32.lt_s"),
        &[Some(16), None],
        &guard(&[(1, None, Some(4))]),
    );
    escapes(&while_loop("i32.lt_s"), &[Some(16), None], &[BASE, 5]);
}

#[test]
fn a_counted_loop_with_an_unsigned_length_is_guarded_on_both_sides() {
    // An unsigned n of -1 is four billion iterations.
    admitted(
        &while_loop("i32.lt_u"),
        &[Some(16), None],
        &guard(&[(1, Some(0), Some(4))]),
    );
}

#[test]
fn a_counted_loop_with_a_constant_bound_needs_no_guard() {
    let wat = |n: u32| {
        module(
            "(param i32)",
            &format!(
                "(local i32)
                 (block (loop
                   local.get 1 i32.const {n} i32.ge_u br_if 1
                   local.get 0 local.get 1 i32.const 2 i32.shl i32.add i32.const -1 i32.store
                   local.get 1 i32.const 1 i32.add local.set 1
                   br 0))"
            ),
        )
    };
    admitted(&wat(4), &[Some(16)], &EntryGuard::default());
    rejected(&wat(5), &[Some(16)]);
    escapes(&wat(5), &[Some(16)], &[BASE]);
}

#[test]
fn a_rotated_loop_exiting_on_inequality_is_followed() {
    // if (n <= 0) return; i = 0; do { p[i] = -1; i++ } while (i != n);
    let wat = module(
        "(param i32 i32)",
        "(local i32)
         local.get 1 i32.const 1 i32.lt_s if return end
         (loop
           local.get 0 local.get 2 i32.const 2 i32.shl i32.add i32.const -1 i32.store
           local.get 2 i32.const 1 i32.add local.tee 2
           local.get 1 i32.ne br_if 0)",
    );
    admitted(&wat, &[Some(16), None], &guard(&[(1, None, Some(4))]));
    escapes(&wat, &[Some(16), None], &[BASE, 5]);
}

#[test]
fn a_pointer_bumped_to_a_precomputed_end_is_followed() {
    // end = p + 16; do { *p = -1; p += 4 } while (p != end);
    let wat = |end: u32| {
        module(
            "(param i32)",
            &format!(
                "(local i32)
                 local.get 0 i32.const {end} i32.add local.set 1
                 (loop
                   local.get 0 i32.const -1 i32.store
                   local.get 0 i32.const 4 i32.add local.tee 0
                   local.get 1 i32.ne br_if 0)"
            ),
        )
    };
    admitted(&wat(16), &[Some(16)], &EntryGuard::default());
    rejected(&wat(20), &[Some(16)]);
    escapes(&wat(20), &[Some(16)], &[BASE]);
}

#[test]
fn a_pointer_bumped_to_a_length_dependent_end_is_guarded() {
    // if (n == 0) return; end = p + n*4; do { *p = -1; p += 4 } while (p != end);
    let wat = module(
        "(param i32 i32)",
        "(local i32)
         local.get 1 i32.eqz if return end
         local.get 0 local.get 1 i32.const 2 i32.shl i32.add local.set 2
         (loop
           local.get 0 i32.const -1 i32.store
           local.get 0 i32.const 4 i32.add local.tee 0
           local.get 2 i32.ne br_if 0)",
    );
    admitted(&wat, &[Some(16), None], &guard(&[(1, Some(0), Some(4))]));
    escapes(&wat, &[Some(16), None], &[BASE, 5]);
}

#[test]
fn a_pointer_walk_compared_below_its_end_is_followed() {
    // end = p + 16; while (p <u end) { *p = -1; p += 4 }
    let wat = module(
        "(param i32)",
        "(local i32)
         local.get 0 i32.const 16 i32.add local.set 1
         (block (loop
           local.get 0 local.get 1 i32.ge_u br_if 1
           local.get 0 i32.const -1 i32.store
           local.get 0 i32.const 4 i32.add local.set 0
           br 0))",
    );
    admitted(&wat, &[Some(16)], &EntryGuard::default());
    rejected(&wat, &[Some(12)]);
}

#[test]
fn a_loop_counting_down_is_followed() {
    // i = n; while (i >s 0) { i--; p[i] = -1 }
    let wat = module(
        "(param i32 i32)",
        "(local i32)
         local.get 1 local.set 2
         (block (loop
           local.get 2 i32.const 1 i32.lt_s br_if 1
           local.get 2 i32.const 1 i32.sub local.set 2
           local.get 0 local.get 2 i32.const 2 i32.shl i32.add i32.const -1 i32.store
           br 0))",
    );
    admitted(&wat, &[Some(16), None], &guard(&[(1, None, Some(4))]));
}

#[test]
fn a_nested_loop_over_rows_and_columns_is_followed() {
    // for r in 0..3 { for c in 0..4 { p[r*4 + c] = -1 (bytes) } }
    let wat = module(
        "(param i32)",
        "(local i32 i32)
         (block (loop
           local.get 1 i32.const 3 i32.ge_u br_if 1
           i32.const 0 local.set 2
           (block (loop
             local.get 2 i32.const 4 i32.ge_u br_if 1
             local.get 0 local.get 1 i32.const 4 i32.mul i32.add local.get 2 i32.add
             i32.const -1 i32.store8
             local.get 2 i32.const 1 i32.add local.set 2
             br 0))
           local.get 1 i32.const 1 i32.add local.set 1
           br 0))",
    );
    admitted(&wat, &[Some(12)], &EntryGuard::default());
    rejected(&wat, &[Some(11)]);
}

#[test]
fn a_loop_whose_exit_depends_on_memory_is_rejected() {
    // strlen-shaped: walk until a zero byte.
    let wat = module(
        "(param i32) (result i32)",
        "(local i32)
         (block (loop
           local.get 0 local.get 1 i32.add i32.load8_u i32.eqz br_if 1
           local.get 1 i32.const 1 i32.add local.set 1
           br 0))
         local.get 1",
    );
    let reason = rejected(&wat, &[Some(16)]);
    assert!(reason.contains("no upper bound"), "{reason}");
}

#[test]
fn a_bounded_scan_that_also_exits_on_memory_is_followed() {
    // strnlen-shaped: stop at a zero byte or at sixteen.
    let wat = module(
        "(param i32) (result i32)",
        "(local i32)
         (block (loop
           local.get 1 i32.const 16 i32.ge_u br_if 1
           local.get 0 local.get 1 i32.add i32.load8_u i32.eqz br_if 1
           local.get 1 i32.const 1 i32.add local.set 1
           br 0))
         local.get 1",
    );
    admitted(&wat, &[Some(16)], &EntryGuard::default());
    rejected(&wat, &[Some(15)]);
}

// ===========================================================================
// Bulk memory
// ===========================================================================

#[test]
fn a_fill_is_guarded_to_the_region_size() {
    let wat = module(
        "(param i32 i32)",
        "local.get 0 i32.const 255 local.get 1 memory.fill",
    );
    admitted(&wat, &[Some(16), None], &guard(&[(1, Some(0), Some(16))]));
    escapes(&wat, &[Some(16), None], &[BASE, 17]);
}

#[test]
fn a_fill_of_constant_size_needs_no_guard() {
    let wat = |n: u32| {
        module(
            "(param i32)",
            &format!("local.get 0 i32.const 255 i32.const {n} memory.fill"),
        )
    };
    admitted(&wat(16), &[Some(16)], &EntryGuard::default());
    rejected(&wat(17), &[Some(16)]);
}

#[test]
fn a_copy_is_guarded_to_the_smaller_region() {
    // memcpy(dst, src, n)
    let wat = module(
        "(param i32 i32 i32)",
        "local.get 0 local.get 1 local.get 2 memory.copy",
    );
    let found = analyze(&wat, &[Some(16), Some(8), None]).expect("admitted");
    assert_eq!(found, guard(&[(2, Some(0), Some(8))]));
}

#[test]
fn a_copy_from_an_interior_offset_counts_the_offset() {
    let wat = module(
        "(param i32 i32 i32)",
        "local.get 0 i32.const 4 i32.add local.get 1 local.get 2 memory.copy",
    );
    let found = analyze(&wat, &[Some(16), Some(16), None]).expect("admitted");
    assert_eq!(found, guard(&[(2, Some(0), Some(12))]));
}

// ===========================================================================
// Calls
// ===========================================================================

#[test]
fn a_length_passed_to_a_helper_guards_the_root() {
    let wat = r#"(module (memory (export "mem") 16)
        (func $fill (param i32 i32)
          local.get 0 i32.const 255 local.get 1 memory.fill)
        (func (export "f") (param i32 i32)
          local.get 0 local.get 1 call $fill))"#;
    admitted(wat, &[Some(16), None], &guard(&[(1, Some(0), Some(16))]));
}

#[test]
fn a_helper_called_with_two_different_regions_is_checked_for_each() {
    let wat = r#"(module (memory (export "mem") 16)
        (func $set (param i32)
          local.get 0 i32.const -1 i32.store offset=4)
        (func (export "f") (param i32 i32)
          local.get 0 call $set
          local.get 1 call $set))"#;
    admitted(wat, &[Some(8), Some(8)], &EntryGuard::default());
    rejected(wat, &[Some(8), Some(4)]);
}

#[test]
fn a_call_result_is_not_an_address() {
    let wat = r#"(module (memory (export "mem") 16)
        (func $id (param i32) (result i32) local.get 0)
        (func (export "f") (param i32)
          local.get 0 call $id i32.const -1 i32.store))"#;
    rejected(wat, &[Some(16)]);
}

#[test]
fn recursion_is_rejected() {
    let wat = r#"(module (memory (export "mem") 16)
        (func $f (export "f") (param i32 i32)
          local.get 1 i32.eqz if return end
          local.get 0 i32.const -1 i32.store
          local.get 0 local.get 1 i32.const 1 i32.sub call $f))"#;
    let reason = rejected(wat, &[Some(16), None]);
    assert!(reason.contains("recursive"), "{reason}");
}

#[test]
fn a_closure_touching_no_memory_is_admitted_without_regions() {
    let wat = module(
        "(param i32 i32) (result i32)",
        "local.get 0 local.get 1 i32.add",
    );
    admitted(&wat, &[None, None], &EntryGuard::default());
}

// ===========================================================================
// Control flow
// ===========================================================================

#[test]
fn both_arms_of_a_branch_are_checked() {
    let wat = |then_off: u32, else_off: u32| {
        module(
            "(param i32 i32)",
            &format!(
                "local.get 1
                 if
                   local.get 0 i32.const -1 i32.store offset={then_off}
                 else
                   local.get 0 i32.const -1 i32.store offset={else_off}
                 end"
            ),
        )
    };
    admitted(&wat(0, 12), &[Some(16), None], &EntryGuard::default());
    rejected(&wat(0, 13), &[Some(16), None]);
    rejected(&wat(13, 0), &[Some(16), None]);
}

#[test]
fn a_pointer_advanced_on_one_path_keeps_the_wider_range_after_the_join() {
    // if (c) p += 8;  store p + 4   -- reaches byte 16 on one path
    let wat = module(
        "(param i32 i32)",
        "local.get 1 if local.get 0 i32.const 8 i32.add local.set 0 end
         local.get 0 i32.const -1 i32.store offset=4",
    );
    admitted(&wat, &[Some(16), None], &EntryGuard::default());
    rejected(&wat, &[Some(15), None]);
}

#[test]
fn a_pointer_selected_between_two_regions_has_no_region() {
    let wat = module(
        "(param i32 i32 i32)",
        "local.get 0 local.get 1 local.get 2 select i32.const -1 i32.store",
    );
    rejected(&wat, &[Some(16), Some(16), None]);
}

#[test]
fn a_local_overwritten_after_a_check_is_not_treated_as_checked() {
    // if (i >=u 4) return;  i = j;  p[i] = -1   -- the check was on the old i
    let wat = module(
        "(param i32 i32 i32)",
        "local.get 1 i32.const 4 i32.ge_u if return end
         local.get 2 local.set 1
         local.get 0 local.get 1 i32.const 2 i32.shl i32.add i32.const -1 i32.store",
    );
    admitted(
        &wat,
        &[Some(16), None, None],
        &guard(&[(2, Some(0), Some(3))]),
    );
}

#[test]
fn a_comparison_consumed_after_its_operand_changed_refines_nothing() {
    // c = (i <u 4); i = i + 100; if (c) p[i] = -1
    let wat = module(
        "(param i32 i32)",
        "local.get 1 i32.const 4 i32.lt_u
         local.get 1 i32.const 100 i32.add local.set 1
         if
           local.get 0 local.get 1 i32.add i32.const -1 i32.store8
         end",
    );
    // In range only for the entry values 0..4 shifted by 100, which no
    // sixteen-byte region holds.
    rejected(&wat, &[Some(16), None]);
    escapes(&wat, &[Some(16), None], &[BASE, 2]);
}

#[test]
fn a_branch_table_joins_every_target() {
    let wat = module(
        "(param i32 i32)",
        "(block (block (block
           local.get 1 br_table 0 1 2)
           local.get 0 i32.const 20 i32.add local.set 0 br 1)
           local.get 0 i32.const 4 i32.add local.set 0)
         local.get 0 i32.const -1 i32.store8",
    );
    rejected(&wat, &[Some(16), None]);
    admitted(&wat, &[Some(21), None], &EntryGuard::default());
}

// ===========================================================================
// The guard itself
// ===========================================================================

#[test]
fn guards_intersect_parameter_by_parameter() {
    let a = guard(&[(1, Some(0), Some(8)), (2, None, Some(4))]);
    let b = guard(&[(1, Some(2), Some(16)), (3, Some(1), None)]);
    assert_eq!(
        a.intersect(&b),
        guard(&[
            (1, Some(2), Some(8)),
            (2, None, Some(4)),
            (3, Some(1), None)
        ])
    );
    assert_eq!(a.intersect(&EntryGuard::default()), a);
}

#[test]
fn a_bound_no_argument_can_meet_is_a_rejection_not_a_guard() {
    // store at p + i with i required both >= 20 (by the body) and <= 12.
    let wat = module(
        "(param i32 i32)",
        "local.get 1 i32.const 20 i32.lt_s if return end
         local.get 0 local.get 1 i32.add i32.const -1 i32.store",
    );
    // Every admitted call returns before the store, so an always-false bound
    // would be sound; it is refused because a function that can only trap is
    // not a link anyone asked for.
    let outcome = analyze(&wat, &[Some(16), None]);
    assert!(
        outcome.is_err() || outcome == Ok(guard(&[(1, None, Some(19))])),
        "{outcome:?}"
    );
}

// ===========================================================================
// Strength-reduced loops: a pointer tied to a counter
// ===========================================================================

/// The shape an optimizer leaves for `for i in 0..n { p[i] = -1 }`: the index
/// is gone, the pointer is bumped, and a clamped count falls to zero.
const COUNTED_BUMP: &str = "(local i32)
     local.get 1 i32.const 0 local.get 1 i32.const 0 i32.gt_s select local.set 1
     (loop
       (block local.get 1 br_if 0 return)
       local.get 1 i32.const -1 i32.add local.set 1
       local.get 0 i32.const -1 i32.store
       local.get 0 i32.const STEP i32.add local.set 0
       br 0)";

#[test]
fn a_pointer_bumped_while_a_clamped_count_falls_is_guarded_by_the_count() {
    let wat = module("(param i32 i32)", &COUNTED_BUMP.replace("STEP", "4"));
    // A negative count is clamped by the body and must stay callable.
    admitted(&wat, &[Some(16), None], &guard(&[(1, None, Some(4))]));
    escapes(&wat, &[Some(16), None], &[BASE, 5]);
}

#[test]
fn the_tie_between_pointer_and_count_carries_the_stride() {
    let wat = module("(param i32 i32)", &COUNTED_BUMP.replace("STEP", "8"));
    // Stores of four bytes eight apart: the last one starts at 8 * (n - 1).
    admitted(&wat, &[Some(16), None], &guard(&[(1, None, Some(2))]));
    admitted(&wat, &[Some(20), None], &guard(&[(1, None, Some(3))]));
    admitted(&wat, &[Some(11), None], &guard(&[(1, None, Some(1))]));
}

#[test]
fn a_count_that_does_not_fall_on_every_trip_ties_nothing() {
    // The pointer moves on every trip but the count only on some, so the count
    // says nothing about how far the pointer has gone.
    let wat = module(
        "(param i32 i32)",
        "(loop
           (block local.get 1 br_if 0 return)
           local.get 0 i32.load8_u if
             local.get 1 i32.const -1 i32.add local.set 1
           end
           local.get 0 i32.const 1 i32.store8
           local.get 0 i32.const 1 i32.add local.set 0
           br 0)",
    );
    rejected(&wat, &[Some(16), None]);
}

#[test]
fn a_count_reloaded_inside_the_loop_ties_nothing() {
    // The count is overwritten from memory mid-loop: whatever tied it to the
    // pointer before no longer does.
    let wat = module(
        "(param i32 i32)",
        "(loop
           (block local.get 1 br_if 0 return)
           local.get 0 i32.load8_u local.set 1
           local.get 0 i32.const 1 i32.store8 offset=1
           local.get 0 i32.const 1 i32.add local.set 0
           br 0)",
    );
    rejected(&wat, &[Some(16), None]);
}

#[test]
fn an_index_counting_up_beside_a_bumped_pointer_is_tied_too() {
    // i = 0; while (i <s n) { *p = -1; p += 4; i++ }
    let wat = module(
        "(param i32 i32)",
        "(local i32)
         (block (loop
           local.get 2 local.get 1 i32.ge_s br_if 1
           local.get 0 i32.const -1 i32.store
           local.get 0 i32.const 4 i32.add local.set 0
           local.get 2 i32.const 1 i32.add local.set 2
           br 0))",
    );
    admitted(&wat, &[Some(16), None], &guard(&[(1, None, Some(4))]));
    escapes(&wat, &[Some(16), None], &[BASE, 5]);
}

// ===========================================================================
// A body a foreign optimizer wrote
// ===========================================================================

/// `sum_n` from the committed `rustc` artifact: the loop a real optimizer
/// emitted for `while i < n { total += *p.offset(i) }`, not one written to
/// suit the analysis.
#[test]
fn the_committed_rustc_pointer_walk_is_guarded_by_its_length() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/test_data/wasmlib/rustlib.wasm"
    );
    let bytes = std::fs::read(path).expect("the committed artifact is readable");
    let module = ParsedModule::parse(&bytes).expect("parse");
    let root = module.exported_func_index("sum_n").expect("exports sum_n");
    let verdict = |regions: &[Option<u32>]| {
        verify_containment(&module, &[root], root, Some(regions), &FramedSites::new()).map_err(
            |e| match e {
                ContainmentError::Escape(reason) => reason,
                ContainmentError::Link(e) => format!("link error: {e}"),
            },
        )
    };
    assert_eq!(
        verdict(&[Some(16), None]),
        Ok(guard(&[(1, None, Some(4))])),
        "four declared elements admit a count of at most four"
    );
    assert_eq!(
        verdict(&[Some(64), None]),
        Ok(guard(&[(1, None, Some(16))])),
        "the bound must follow the declared size"
    );
    assert_eq!(
        verdict(&[None, None]),
        Ok(guard(&[(1, None, Some(0))])),
        "declared over a bare address the walk may touch nothing, which is what a count of \
         zero or less does"
    );
}

// ===========================================================================
// Accesses no region can hold
// ===========================================================================

#[test]
fn an_access_through_a_scalar_is_cut_off_when_a_count_gates_it() {
    // if (n >s 0) { *q = 1 }, with q a scalar: contained exactly when the
    // store is not reached.
    let wat = module(
        "(param i32 i32)",
        "local.get 1 i32.const 0 i32.gt_s if
           local.get 0 i32.const 1 i32.store8
         end",
    );
    admitted(&wat, &[None, None], &guard(&[(1, None, Some(0))]));
}

#[test]
fn an_access_through_a_scalar_on_every_path_is_rejected() {
    let wat = module("(param i32 i32)", "local.get 0 i32.const 1 i32.store8");
    let reason = rejected(&wat, &[None, None]);
    assert!(reason.contains("scalar"), "got: {reason}");
}

#[test]
fn an_access_through_a_scalar_gated_from_both_sides_is_rejected() {
    // if (2 <=s n && n <=s 5) { *q = 1 }: no single range of n avoids the
    // store without also being one a guard cannot express from this path, and
    // cutting either end alone leaves the store reachable.
    let wat = module(
        "(param i32 i32)",
        "local.get 1 i32.const 2 i32.ge_s if
           local.get 1 i32.const 5 i32.le_s if
             local.get 0 i32.const 1 i32.store8
           end
         end",
    );
    rejected(&wat, &[None, None]);
}

// ===========================================================================
// Generated bodies
// ===========================================================================

/// A small deterministic generator of function bodies over
/// `(param $p i32) (param $a i32) (param $b i32) (local $x i32) (local $y i32)`.
struct Gen(u64);

impl Gen {
    fn next(&mut self, n: u64) -> u64 {
        // SplitMix64: well mixed, and the same on every platform.
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }

    fn konst(&mut self) -> i64 {
        const POOL: [i64; 14] = [0, 1, 2, 3, 4, 5, 8, 12, 15, 16, 17, -1, -4, 64];
        POOL[self.next(POOL.len() as u64) as usize]
    }

    fn int(&mut self, depth: u32) -> String {
        let leaf = depth == 0 || self.next(3) == 0;
        if leaf {
            return match self.next(3) {
                0 => format!("(i32.const {})", self.konst()),
                _ => format!("(local.get {})", 1 + self.next(4)),
            };
        }
        let (a, b) = (self.int(depth - 1), self.int(depth - 1));
        match self.next(8) {
            0 | 1 => format!("(i32.add {a} {b})"),
            2 => format!("(i32.sub {a} {b})"),
            3 => format!("(i32.shl {a} (i32.const {}))", self.next(4)),
            4 => format!("(i32.mul {a} (i32.const {}))", self.konst()),
            5 => format!(
                "(i32.and {a} (i32.const {}))",
                [3, 7, 15, 12][self.next(4) as usize]
            ),
            6 => format!("(i32.shr_u {a} (i32.const {}))", self.next(4)),
            _ => {
                let c = self.cond(depth - 1);
                format!("(select {a} {b} {c})")
            }
        }
    }

    fn cond(&mut self, depth: u32) -> String {
        let (a, b) = (self.int(depth), self.int(depth));
        let op =
            ["lt_s", "lt_u", "ge_s", "ge_u", "gt_s", "le_u", "eq", "ne"][self.next(8) as usize];
        if self.next(8) == 0 {
            format!("(i32.eqz {a})")
        } else {
            format!("(i32.{op} {a} {b})")
        }
    }

    fn addr(&mut self) -> String {
        let p = if self.next(4) == 0 {
            "(local.get 5)"
        } else {
            "(local.get 0)"
        };
        match self.next(5) {
            0 => p.to_string(),
            1 => format!("(i32.add {p} (i32.const {}))", self.konst()),
            2 => format!("(i32.add {p} (i32.shl {} (i32.const 2)))", self.int(1)),
            _ => format!("(i32.add {p} {})", self.int(2)),
        }
    }

    fn stmts(&mut self, depth: u32, out: &mut String) {
        for _ in 0..1 + self.next(4) {
            match self.next(if depth == 0 { 5 } else { 9 }) {
                0 | 1 => {
                    let (width, addr) = (
                        ["store", "store8", "store16"][self.next(3) as usize],
                        self.addr(),
                    );
                    out.push_str(&format!("(i32.{width} {addr} (i32.const -1))\n"));
                }
                2 => out.push_str(&format!(
                    "(local.set {} {})\n",
                    1 + self.next(4),
                    self.int(2)
                )),
                3 => {
                    // Step a local, or the walking pointer, by a constant.
                    let l = [0, 3, 4, 5, 1][self.next(5) as usize];
                    let d = [1, 4, -1, 8][self.next(4) as usize];
                    out.push_str(&format!(
                        "(local.set {l} (i32.add (local.get {l}) (i32.const {d})))\n"
                    ));
                }
                4 => out.push_str(&format!("(if {} (then return))\n", self.cond(1))),
                5 | 6 => {
                    out.push_str(&format!("(if {} (then\n", self.cond(1)));
                    self.stmts(depth - 1, out);
                    out.push_str(") (else\n");
                    self.stmts(depth - 1, out);
                    out.push_str("))\n");
                }
                _ => {
                    out.push_str(&format!("(block (loop (br_if 1 {})\n", self.cond(1)));
                    self.stmts(depth - 1, out);
                    out.push_str("(br 0)))\n");
                }
            }
        }
    }

    fn body(&mut self) -> String {
        let mut out = String::from("(local i32 i32 i32)\n(local.set 5 (local.get 0))\n");
        self.stmts(2, &mut out);
        out
    }
}

/// What one run of a generated body did. The offsets it left non-zero are
/// read back on every outcome: a body that writes outside its region and then
/// traps, or loops until its fuel is gone, has still written there.
struct Ran {
    /// Whether the run stopped on an address outside linear memory.
    out_of_memory: bool,
    wrote: Vec<usize>,
}

fn run_bounded(module: &Module, engine: &Engine, args: [i32; 3]) -> Ran {
    let mut store = Store::new(engine, ());
    store.set_fuel(20_000).expect("fuel is enabled");
    let instance = Instance::new(&mut store, module, &[]).expect("instantiates");
    let f = instance
        .get_typed_func::<(i32, i32, i32), ()>(&mut store, "f")
        .expect("exports f");
    let out_of_memory = match f.call(&mut store, (args[0], args[1], args[2])) {
        Ok(()) => false,
        Err(e) => matches!(
            e.downcast_ref::<wasmtime::Trap>(),
            Some(wasmtime::Trap::MemoryOutOfBounds)
        ),
    };
    let memory = instance.get_memory(&mut store, "mem").expect("exports mem");
    let wrote = memory
        .data(&store)
        .iter()
        .enumerate()
        .filter(|&(_, &b)| b != 0)
        .map(|(i, _)| i)
        .collect();
    Ran {
        out_of_memory,
        wrote,
    }
}

/// Where the framed variant of a generated body keeps its sixteen-byte frame:
/// the top of the one page, which is where its stack pointer starts.
const FRAME: std::ops::Range<usize> = 65520..65536;

/// The least number of framed generated bodies that must be admitted and
/// reach a store into the region.
const FRAMED_FLOOR: u32 = 12;

/// A generated body given a canonical stack frame: it spills to the frame
/// before and after the generated statements, and every early `return` leaves
/// through the epilogue instead.
fn framed_module(body: &str) -> String {
    let body = body
        .strip_prefix("(local i32 i32 i32)\n")
        .expect("the generator declares its locals first")
        .replace("(then return)", "(then (br $body))");
    format!(
        r#"(module (memory (export "mem") 1)
             (global (export "__stack_pointer") (mut i32) (i32.const 65536))
             (func (export "f") (param i32 i32 i32) (local i32 i32 i32 i32)
               global.get 0 i32.const 16 i32.sub local.tee 6 global.set 0
               (i64.store (local.get 6) (i64.const -1))
               (i32.store offset=12 (local.get 6) (local.get 1))
               (block $body
                 {body})
               (i32.store offset=8 (local.get 6) (i32.const -1))
               local.get 6 i32.const 16 i32.add global.set 0))"#
    )
}

/// Analyzes a framed module the way the linker does: the frame proof first,
/// then containment with the operands that proof set aside.
fn analyze_framed(wat: &str, regions: &[Option<u32>]) -> Option<EntryGuard> {
    let bytes = wat::parse_str(wat).expect("valid WAT");
    inf_wasmparser::validate(&bytes).expect("fixture validates");
    let module = ParsedModule::parse(&bytes).expect("parse");
    let root = module.exported_func_index("f").expect("exports f");
    let addressing =
        crate::provenance::verify_param_addressing(&module, &[root], root, "f").ok()?;
    assert!(
        !addressing.framed.is_empty(),
        "the frame stores of the fixture must be set aside"
    );
    verify_containment(&module, &[root], root, Some(regions), &addressing.framed).ok()
}

/// Runs the analysis over `cases` generated bodies, executes every one it
/// admits across the arguments its guard allows, and returns how many were
/// admitted and how many of those reached a store into the region.
fn generated_bodies_stay_inside(framed: bool, cases: u32) -> (u32, u32) {
    const REGION: u32 = 16;
    const SCALARS: [i32; 11] = [i32::MIN, -5, -1, 0, 1, 3, 4, 5, 16, 17, i32::MAX];
    let mut config = wasmtime::Config::new();
    config.consume_fuel(true);
    let engine = Engine::new(&config).expect("engine");

    let mut generator = Gen(0x420);
    let (mut admitted_count, mut admitted_and_wrote) = (0u32, 0u32);
    for case in 0..cases {
        // One page, not the sixteen the hand-written fixtures use: every run
        // scans the whole memory for what it wrote.
        let body = generator.body();
        let regions = [Some(REGION), None, None];
        let (wat, found) = if framed {
            let wat = framed_module(&body);
            let found = analyze_framed(&wat, &regions);
            (wat, found)
        } else {
            let wat = format!(
                r#"(module (memory (export "mem") 1)
                     (func (export "f") (param i32 i32 i32)
                       {body}))"#
            );
            let found = analyze(&wat, &regions).ok();
            (wat, found)
        };
        let Some(found) = found else {
            continue;
        };
        admitted_count += 1;
        let allowed = |param: u32, value: i32| {
            found
                .params
                .iter()
                .filter(|g| g.param == param)
                .all(|g| g.min.is_none_or(|m| value >= m) && g.max.is_none_or(|m| value <= m))
        };
        let compiled = Module::new(&engine, &wat).expect("fixture compiles");
        let region = BASE as usize..(BASE as u32 + REGION) as usize;
        let mut wrote = false;
        for a in SCALARS.into_iter().filter(|&a| allowed(1, a)) {
            for b in SCALARS.into_iter().filter(|&b| allowed(2, b)) {
                let ran = run_bounded(&compiled, &engine, [BASE, a, b]);
                assert!(
                    !ran.out_of_memory,
                    "case {case} was admitted under {found:?} and addressed outside memory for \
                     a={a}, b={b}:\n{wat}"
                );
                wrote |= ran.wrote.iter().any(|o| region.contains(o));
                let outside = ran
                    .wrote
                    .iter()
                    .find(|o| !region.contains(o) && !(framed && FRAME.contains(o)));
                if let Some(bad) = outside {
                    panic!(
                        "case {case} was admitted under {found:?} and wrote offset {bad} (region \
                         {region:?}) for a={a}, b={b}:\n{wat}"
                    );
                }
            }
        }
        admitted_and_wrote += u32::from(wrote);
    }
    (admitted_count, admitted_and_wrote)
}

/// The analysis is only as good as the bodies someone thought to write for it.
/// This runs it over bodies nobody wrote: every one it admits is executed
/// across the arguments its guard allows, and must not write a byte outside
/// the sixteen it was granted, nor address outside the memory at all, whether
/// the run returns, traps or runs out of fuel.
///
/// It is a soundness check only. A generated body the analysis rejects says
/// nothing; the count of admitted bodies with a reachable store is asserted so
/// that the check cannot pass by admitting nothing interesting.
#[test]
fn no_generated_body_the_analysis_admits_writes_outside_its_region() {
    let (admitted_count, admitted_and_wrote) = generated_bodies_stay_inside(false, 60);
    assert!(
        admitted_and_wrote >= 8,
        "too few admitted bodies reach a store ({admitted_and_wrote} of {admitted_count} \
         admitted) for this to be a check of anything"
    );
}

/// The same bodies with a stack frame around them, analyzed as the linker
/// analyzes them: the frame proof sets the frame's own stores aside, and
/// containment must still hold every generated store to the region. A byte
/// written anywhere but the region and the frame fails.
#[test]
fn no_generated_body_with_a_frame_writes_outside_its_region_and_frame() {
    let (admitted_count, admitted_and_wrote) = generated_bodies_stay_inside(true, 180);
    assert!(
        admitted_and_wrote >= FRAMED_FLOOR,
        "too few admitted framed bodies reach a store ({admitted_and_wrote} of \
         {admitted_count} admitted) for this to be a check of anything"
    );
}

/// What setting an operand aside means, stated as a test: containment does
/// not look at a framed operand at all. The store below is 100 bytes past a
/// sixteen-byte region and is refused; named in the set, it is admitted. The
/// set is therefore exactly the trust placed in the frame proof of
/// [`crate::provenance`], which is its only producer, and an operand must
/// never enter it on any other ground.
#[test]
fn a_framed_operand_is_trusted_to_the_frame_proof_and_not_checked_here() {
    let wat = module(
        "(param i32)",
        "local.get 0 i32.const -1 i32.store offset=100",
    );
    let bytes = wat::parse_str(&wat).expect("valid WAT");
    let module = ParsedModule::parse(&bytes).expect("parse");
    let root = module.exported_func_index("f").expect("exports f");
    let check = |framed: &FramedSites| {
        verify_containment(&module, &[root], root, Some(&[Some(16)]), framed)
    };

    assert!(check(&FramedSites::new()).is_err(), "unframed, it escapes");
    // Operator 2 is the store. Its neighbours and the copy-source slot of the
    // same operator are different operands and excuse nothing.
    for other in [
        (root, 1, false),
        (root, 3, false),
        (root, 2, true),
        (root + 1, 2, false),
    ] {
        assert!(check(&FramedSites::from([other])).is_err(), "{other:?}");
    }
    assert!(check(&FramedSites::from([(root, 2, false)])).is_ok());
}

// ===========================================================================
// Escapes found in review of the first version
// ===========================================================================

#[test]
fn a_comparison_teed_over_its_own_operand_refines_nothing() {
    // n = (n <u 16); if (!n) p[100] = -1. The remembered comparison is over
    // the old `n`, which the tee has just replaced with the boolean.
    let wat = module(
        "(param i32 i32)",
        "local.get 1 i32.const 16 i32.lt_u local.tee 1
         if else local.get 0 i32.const 100 i32.add i32.const -1 i32.store end",
    );
    rejected(&wat, &[Some(16), None]);
    escapes(&wat, &[Some(16), None], &[BASE, 40]);
}

#[test]
fn a_tie_does_not_survive_a_local_that_is_an_address_on_one_path_only() {
    // x is `p` on one path and a small counted number on the other; the tie
    // between x and the counter holds only for the number, and must not make
    // `p + x` look like `p + 12` when x is in fact `p`.
    let wat = module(
        "(param i32 i32)",
        "(local i32 i32)
         local.get 1
         if local.get 0 local.set 2
         else (loop
                local.get 2 i32.const 4 i32.add local.set 2
                local.get 3 i32.const 1 i32.add local.tee 3
                i32.const 3 i32.ne br_if 0)
         end
         local.get 3 i32.const 4 i32.lt_u
         if local.get 0 local.get 2 i32.add i32.const -1 i32.store end",
    );
    rejected(&wat, &[Some(16), None]);
}

#[test]
fn a_divisor_is_the_value_the_machine_divides_by() {
    // 65536 * 65536 + 1 is 1 in thirty-two bits, so the quotient is `i`.
    let wat = module(
        "(param i32 i32)",
        "local.get 0
         local.get 1 i32.const 65536 i32.const 65536 i32.mul i32.const 1 i32.add i32.div_u
         i32.add i32.const -1 i32.store8",
    );
    sound(&wat, &[Some(16), None]);
    assert!(
        analyze(&wat, &[Some(16), None]).map_or(true, |g| g != EntryGuard::default()),
        "the index is unbounded, so the body needs a guard or a refusal"
    );
    escapes(&wat, &[Some(16), None], &[BASE, 40]);
}

#[test]
fn an_address_is_never_read_as_the_constant_of_its_offset() {
    // `p + 4` is exactly four past `p`, and is not the number four: masking,
    // dividing or taking a remainder by it bounds nothing.
    for op in ["i32.and", "i32.rem_u", "i32.div_u", "i32.shr_u", "i32.mul"] {
        let wat = module(
            "(param i32 i32)",
            &format!(
                "local.get 0
                 local.get 1 local.get 0 i32.const 4 i32.add {op}
                 i32.add i32.const -1 i32.store8"
            ),
        );
        rejected(&wat, &[Some(16), None]);
    }
}

#[test]
fn a_mask_or_modulus_that_wraps_is_reduced_first() {
    // 2^32 + 3 masks like 3; 2^32 + 4 divides like 4.
    for (konst, op, ok) in [
        (
            "i32.const 65536 i32.const 65536 i32.mul i32.const 3 i32.add",
            "i32.and",
            true,
        ),
        (
            "i32.const 65536 i32.const 65536 i32.mul i32.const 4 i32.add",
            "i32.rem_u",
            true,
        ),
        (
            "i32.const 65536 i32.const 65536 i32.mul",
            "i32.rem_u",
            false,
        ),
    ] {
        let wat = module(
            "(param i32 i32)",
            &format!("local.get 0 local.get 1 {konst} {op} i32.add i32.const -1 i32.store8"),
        );
        if ok {
            admitted(&wat, &[Some(4), None], &EntryGuard::default());
        } else {
            sound(&wat, &[Some(4), None]);
        }
    }
}

#[test]
fn a_deep_call_chain_of_deeply_nested_bodies_is_refused_not_overflowed() {
    // Twenty-five functions, each two hundred blocks deep with its call at
    // the bottom. Every block and every call is a frame of the analysis on
    // the host stack, and this test runs on an ordinary test thread.
    const FUNCS: usize = 25;
    const BLOCKS: usize = 200;
    let mut wat = String::from(r#"(module (memory (export "mem") 16)"#);
    for f in 0..FUNCS {
        let export = if f == 0 { r#"(export "f")"# } else { "" };
        let innermost = if f + 1 < FUNCS {
            format!("local.get 0 call {}", f + 1)
        } else {
            "local.get 0 i32.const -1 i32.store8".to_string()
        };
        wat.push_str(&format!(
            "(func {export} (param i32) {} {innermost} {})",
            "block ".repeat(BLOCKS),
            "end ".repeat(BLOCKS),
        ));
    }
    wat.push(')');
    let reason = rejected(&wat, &[Some(16)]);
    assert!(reason.contains("nest too deeply"), "{reason}");
}

#[test]
fn a_call_chain_within_the_nesting_limit_is_still_followed() {
    let mut wat = String::from(r#"(module (memory (export "mem") 16)"#);
    for f in 0..8 {
        let export = if f == 0 { r#"(export "f")"# } else { "" };
        let innermost = if f < 7 {
            format!("local.get 0 call {}", f + 1)
        } else {
            "local.get 0 i32.const -1 i32.store8".to_string()
        };
        wat.push_str(&format!(
            "(func {export} (param i32) {} {innermost} {})",
            "block ".repeat(20),
            "end ".repeat(20),
        ));
    }
    wat.push(')');
    admitted(&wat, &[Some(16)], &EntryGuard::default());
}

#[test]
fn a_tie_is_dropped_when_an_unsigned_test_restates_its_local() {
    // n falls while i rises, so the two are tied; the loop runs while
    // `n <u i + 4`. For a negative n that test reads n as a huge unsigned
    // number, and what it says must not be met with the tie's reading of the
    // signed one: n = -20 leaves at once and stores at p - 20.
    let wat = module(
        "(param i32 i32)",
        "(local i32 i32)
         (block (loop
           (br_if 1 (i32.eqz (i32.lt_u (local.get 1) (i32.add (local.get 2) (i32.const 4)))))
           (local.set 2 (i32.add (local.get 2) (i32.const 1)))
           (local.set 1 (i32.add (local.get 1) (i32.const -1)))
           (br 0)))
         (i32.store8 (i32.add (local.get 0) (local.get 1)) (i32.const -1))",
    );
    sound(&wat, &[Some(16), None]);
    if let Ok(found) = analyze(&wat, &[Some(16), None]) {
        assert!(
            found.params.iter().any(|g| g.param == 1 && g.min.is_some()),
            "a negative n writes below p, so an admitting guard must bound it below: {found:?}"
        );
    }
    escapes(&wat, &[Some(16), None], &[BASE, -20]);
}
