//! Replays `tests/golden/gameplay_status_golden.c` in Rust. The C driver includes
//! `src/engine/gameplay/combat/status_effects.c`, runs one scenario and prints
//! every observation; this module runs the same calls in the same order and
//! must print the same bytes.

use core::fmt::{Display, Write};

use crate::status::{
    ActiveEffectInfo, EFFECT_BURNING, EFFECT_HEALING, EFFECT_POISON, StatusEffectType,
    status_sys_apply_effect, status_sys_apply_effect_with_source, status_sys_clear_all_effects,
    status_sys_get_active_effects, status_sys_get_effect_magnitude,
    status_sys_get_effect_remaining_time, status_sys_get_effect_stack_count,
    status_sys_get_statistics, status_sys_has_effect, status_sys_init, status_sys_is_initialized,
    status_sys_remove_effect, status_sys_shutdown, status_sys_update,
};
use crate::test_stubs::{serial, stubs};

/// The C golden: `tests/golden/gameplay_status.golden`, produced by the C driver.
const GOLDEN: &str = include_str!("../../../tests/golden/gameplay_status.golden");

fn kv(out: &mut String, key: &str, value: impl Display) {
    writeln!(out, "{key} {value}").unwrap();
}

fn kb(out: &mut String, key: &str, value: bool) {
    kv(out, key, u8::from(value));
}

/// A float as its `%08x` bit pattern, as the C driver prints it.
fn kf(out: &mut String, key: &str, value: f32) {
    kv(out, key, format_args!("{:08x}", value.to_bits()));
}

fn print_effect(out: &mut String, tag: &str, entity: u64, effect: StatusEffectType) {
    kb(
        out,
        &format!("{tag}_has"),
        status_sys_has_effect(entity, effect),
    );
    kf(
        out,
        &format!("{tag}_magnitude"),
        status_sys_get_effect_magnitude(entity, effect),
    );
    kf(
        out,
        &format!("{tag}_remaining"),
        status_sys_get_effect_remaining_time(entity, effect),
    );
    kv(
        out,
        &format!("{tag}_stacks"),
        status_sys_get_effect_stack_count(entity, effect),
    );
}

fn print_active(out: &mut String, tag: &str, entity: u64) {
    let mut infos = [ActiveEffectInfo {
        effect_type: 0,
        duration_remaining: 0.0,
        magnitude: 0.0,
    }; 16];
    // SAFETY: `infos` is writable for 16 entries, as max_count says.
    let n = unsafe { status_sys_get_active_effects(entity, infos.as_mut_ptr(), 16) };
    kv(out, &format!("{tag}_active_count"), n);
    for (i, info) in infos.iter().take(n as usize).enumerate() {
        kv(out, &format!("{tag}_active_{i}_type"), info.effect_type);
        kf(
            out,
            &format!("{tag}_active_{i}_remaining"),
            info.duration_remaining,
        );
        kf(out, &format!("{tag}_active_{i}_magnitude"), info.magnitude);
    }
}

fn print_stats(out: &mut String, tag: &str) {
    let (mut entities, mut effects, mut active) = (0u32, 0u32, 0u32);
    // SAFETY: all three out-pointers are live locals of the right type.
    unsafe {
        status_sys_get_statistics(&mut entities, &mut effects, &mut active);
    }
    kv(out, &format!("{tag}_entities"), entities);
    kv(out, &format!("{tag}_effects"), effects);
    kv(out, &format!("{tag}_active"), active);
}

fn run_scenario() -> String {
    let mut out = String::new();
    {
        let mut s = stubs();
        s.damage.clear();
        s.events.clear();
    }

    // The C golden comes from a fresh process. Another test may have left the
    // process-wide system initialised (init then keeps its entities), so
    // start from a shut-down system.
    status_sys_shutdown();
    status_sys_init();
    kb(&mut out, "init", status_sys_is_initialized());

    status_sys_apply_effect(1, EFFECT_BURNING, 1.0, 2.0);
    status_sys_apply_effect_with_source(1, EFFECT_POISON, 3.0, 1.5, 9);
    status_sys_apply_effect(2, EFFECT_HEALING, 0.5, 4.0);
    print_effect(&mut out, "burn1", 1, EFFECT_BURNING);
    print_effect(&mut out, "poison1", 1, EFFECT_POISON);
    print_effect(&mut out, "heal2", 2, EFFECT_HEALING);
    print_stats(&mut out, "stats_a");

    status_sys_update(0.25);
    kv(&mut out, "damage_after_tick", stubs().damage.len());
    print_effect(&mut out, "burn1_tick", 1, EFFECT_BURNING);
    print_effect(&mut out, "poison1_tick", 1, EFFECT_POISON);

    status_sys_apply_effect(1, EFFECT_BURNING, 1.0, 2.0);
    print_effect(&mut out, "burn1_stacked", 1, EFFECT_BURNING);
    print_active(&mut out, "entity1", 1);

    status_sys_update(0.5);
    kv(&mut out, "damage_after_update", stubs().damage.len());
    print_effect(&mut out, "burn1_late", 1, EFFECT_BURNING);
    print_effect(&mut out, "heal2_late", 2, EFFECT_HEALING);

    status_sys_remove_effect(1, EFFECT_POISON);
    print_effect(&mut out, "poison1_removed", 1, EFFECT_POISON);
    status_sys_clear_all_effects(1);
    print_active(&mut out, "entity1_cleared", 1);

    status_sys_update(2.0);
    print_active(&mut out, "entity2_expired", 2);
    print_stats(&mut out, "stats_b");

    {
        let s = stubs();
        for (i, (record, event)) in s.damage.iter().zip(s.events.iter()).enumerate() {
            writeln!(
                out,
                "damage {i} source {} target {} amount {:08x} type {} flags {}",
                record.source,
                record.target,
                record.amount.to_bits(),
                record.damage_type,
                event.flags
            )
            .unwrap();
        }
    }

    status_sys_shutdown();
    kb(&mut out, "after_shutdown", status_sys_is_initialized());
    writeln!(out, "end 0").unwrap();
    out
}

/// Regression: leftover state from an earlier test (seen on macOS, where
/// the test order differs) must not leak into the transcript.
#[test]
fn golden_ignores_leftover_state() {
    let _guard = serial();
    status_sys_init();
    status_sys_apply_effect(99, EFFECT_POISON, 1.0, 5.0);
    assert_eq!(run_scenario(), GOLDEN);
}

#[test]
fn golden_matches_c_driver() {
    let _guard = serial();
    let actual = run_scenario();
    if actual != GOLDEN {
        let first = actual
            .lines()
            .zip(GOLDEN.lines())
            .enumerate()
            .find(|(_, (a, g))| a != g);
        match first {
            Some((i, (a, g))) => panic!("golden line {} differs: rust `{a}` vs C `{g}`", i + 1),
            None => panic!(
                "golden length differs: rust {} lines, C {} lines",
                actual.lines().count(),
                GOLDEN.lines().count()
            ),
        }
    }
}
