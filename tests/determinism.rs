#![cfg(all(feature = "ron", feature = "json"))]

mod common;

use common::{LOOT_RON, render};
use lootwright::{LootRegistry, LootRng, PityState, SimpleContext, seeded_rng};

fn registry() -> LootRegistry<String> {
    LootRegistry::from_ron_str(LOOT_RON).unwrap()
}

fn ctx() -> SimpleContext {
    SimpleContext::new()
        .with_stat("level", 35.0)
        .with_tag("biome:desert")
}

fn sequence(seed: u64) -> Vec<String> {
    let reg = registry();
    let mut roller = reg.roller::<SimpleContext>().luck(0.5);
    let mut pity = PityState::new();
    let mut rng = seeded_rng(seed);
    let mut out = Vec::new();
    for table in ["wooden_chest", "iron_chest", "boss_chest", "gems"] {
        for _ in 0..3 {
            let drops = roller
                .roll_with_pity(table, &ctx(), &mut pity, &mut rng)
                .unwrap();
            out.push(format!("{table}: {}", render(&drops)));
        }
    }
    out
}

/// The exact drops for a fixed seed. If this test fails, the sampling
/// algorithm changed, which is a breaking change (see README, "Determinism").
#[test]
fn fixed_seed_snapshot() {
    let got = sequence(12345);
    let expected: Vec<&str> = vec![
        "wooden_chest: copper_coinx6",
        "wooden_chest: copper_coinx6,amethystx1",
        "wooden_chest: copper_coinx5,breadx2,breadx2",
        "iron_chest: silver_coinx6,iron_shieldx1,health_potionx1",
        "iron_chest: silver_coinx3,desert_scarabx1,iron_shieldx1",
        "iron_chest: silver_coinx4,health_potionx2,desert_scarabx1",
        "boss_chest: gold_coinx100,enchanted_ringx1,boss_trophyx1,amethystx1",
        "boss_chest: gold_coinx69,enchanted_ringx1,quartzx1,void_bladex1",
        "boss_chest: gold_coinx66,enchanted_ringx1,dragon_scalex1,boss_trophyx1",
        "gems: quartzx1",
        "gems: diamondx1",
        "gems: sapphirex1",
    ];
    assert_eq!(got, expected);
}

#[test]
fn same_seed_same_drops_different_seed_different_drops() {
    assert_eq!(sequence(1), sequence(1));
    assert_ne!(sequence(1), sequence(2));
}

#[test]
fn reused_roller_matches_fresh_rollers() {
    // A long-lived Roller caches alias tables; that must never change results.
    let reg = registry();
    let c = ctx();
    let mut a = seeded_rng(99);
    let mut b = seeded_rng(99);
    let mut reused = reg.roller::<SimpleContext>().luck(0.75);
    for i in 0..500 {
        let table = ["wooden_chest", "iron_chest", "boss_chest"][i % 3];
        let x = reused.roll(table, &c, &mut a).unwrap();
        let y = reg
            .roller::<SimpleContext>()
            .luck(0.75)
            .roll(table, &c, &mut b)
            .unwrap();
        assert_eq!(x, y);
    }
}

#[test]
fn saved_state_resumes_identically() {
    let reg = registry();
    let c = ctx();
    let mut roller = reg.roller::<SimpleContext>();
    let mut rng = seeded_rng(5);
    let mut pity = PityState::new();
    for _ in 0..7 {
        roller
            .roll_with_pity("boss_chest", &c, &mut pity, &mut rng)
            .unwrap();
    }

    // "Save" RNG and pity state, then continue in two copies.
    let rng_json = serde_json::to_string(&rng).unwrap();
    let pity_ron = ron::to_string(&pity).unwrap();
    let mut rng2: LootRng = serde_json::from_str(&rng_json).unwrap();
    let mut pity2: PityState = ron::from_str(&pity_ron).unwrap();
    assert_eq!(pity, pity2);

    for _ in 0..50 {
        let a = roller
            .roll_with_pity("boss_chest", &c, &mut pity, &mut rng)
            .unwrap();
        let b = roller
            .roll_with_pity("boss_chest", &c, &mut pity2, &mut rng2)
            .unwrap();
        assert_eq!(a, b);
    }
    assert_eq!(pity, pity2);
}
