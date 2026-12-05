//! The simulator's frequencies must match the exact computed probabilities.
//!
//! Every test uses a fixed seed, so results are reproducible and never flaky;
//! the bounds are still chosen so that a correct implementation would pass
//! for the overwhelming majority of seeds (p = 0.001 chi-square critical
//! values, |z| < 4.5 for per-item checks).

mod common;

use common::{chi2, chi2_critical_001};
use lootwright::{Condition, Entry, LootRegistry, LootTable, Quantity, SimpleContext, seeded_rng};

/// Single pick, mutually exclusive outcomes: a proper multinomial
/// goodness-of-fit test over items + "nothing".
#[test]
fn single_pick_chi_square() {
    let weights = [50.0, 25.0, 12.0, 8.0, 4.0, 1.0];
    let mut table = LootTable::new();
    for (i, w) in weights.iter().enumerate() {
        table = table.entry(Entry::item(i as u32).weight(*w));
    }
    table = table.entry(Entry::nothing().weight(20.0));
    let reg = LootRegistry::builder().table("t", table).build().unwrap();
    let mut roller = reg.roller::<()>();

    let exact = roller.analyze("t", &()).unwrap();
    let mut probs: Vec<f64> = exact.items.iter().map(|o| o.drop_chance).collect();
    probs.push(exact.empty_chance);
    assert!((probs.iter().sum::<f64>() - 1.0).abs() < 1e-12);

    let n = 200_000;
    let sim = roller
        .simulate("t", &(), n, None, &mut seeded_rng(2024))
        .unwrap();
    let mut observed: Vec<u64> = exact
        .items
        .iter()
        .map(|o| sim.item(&o.item).map_or(0, |s| s.rolls_with_item))
        .collect();
    observed.push(sim.empty_rolls);

    let stat = chi2(&observed, &probs, n);
    let crit = chi2_critical_001(probs.len() - 1);
    assert!(stat < crit, "chi2 {stat} >= {crit}");
}

/// Same multinomial test, with luck and a tier multiplier changing the odds.
#[test]
fn luck_chi_square() {
    let reg = LootRegistry::builder()
        .tier("common", 0)
        .tier("rare", 2)
        .tier("legendary", 4)
        .table(
            "t",
            LootTable::new()
                .entry(Entry::item("c").weight(80.0).tier("common"))
                .entry(Entry::item("r").weight(15.0).tier("rare"))
                .entry(Entry::item("l").weight(1.0).tier("legendary"))
                .entry(Entry::nothing().weight(30.0)),
        )
        .build()
        .unwrap();
    let mut roller = reg.roller::<()>().luck(0.6).tier_multiplier("rare", 1.5);
    let exact = roller.analyze("t", &()).unwrap();

    // Check the documented math directly: w * 2^(luck * rank) * multiplier.
    let w = [80.0, 15.0 * 2f64.powf(1.2) * 1.5, 2f64.powf(2.4), 30.0];
    let total: f64 = w.iter().sum();
    for (o, wi) in exact.items.iter().zip(&w) {
        assert!((o.drop_chance - wi / total).abs() < 1e-12);
    }

    let n = 200_000;
    let sim = roller
        .simulate("t", &(), n, None, &mut seeded_rng(77))
        .unwrap();
    let mut observed: Vec<u64> = exact
        .items
        .iter()
        .map(|o| sim.item(&o.item).map_or(0, |s| s.rolls_with_item))
        .collect();
    observed.push(sim.empty_rolls);
    let probs: Vec<f64> = w.iter().map(|x| x / total).collect();
    let stat = chi2(&observed, &probs, n);
    assert!(stat < chi2_critical_001(3), "chi2 {stat}");
}

/// Multi-pick nested tables (with and without replacement), conditions,
/// guaranteed drops and quantity multipliers: per-item binomial z-tests on
/// "dropped at least once" and a check on mean quantities.
#[test]
fn nested_multi_pick_matches_exact() {
    let reg = LootRegistry::builder()
        .tier("rare", 2)
        .table(
            "gems",
            LootTable::new()
                .picks(Quantity::Binomial(2, 0.5))
                .entry(Entry::item("ruby").weight(1.0).tier("rare"))
                .entry(
                    Entry::item("opal")
                        .weight(3.0)
                        .quantity(Quantity::Uniform(0, 2)),
                )
                .entry(Entry::nothing().weight(2.0)),
        )
        .table(
            "chest",
            LootTable::new()
                .picks(Quantity::Weighted(vec![(1, 1.0), (2, 2.0), (3, 1.0)]))
                .without_replacement()
                .entry(Entry::item("gold").guaranteed().quantity(5..=10))
                .entry(Entry::table("gems").weight(3.0))
                .entry(Entry::item("sword").weight(2.0))
                .entry(
                    Entry::item("bow")
                        .weight(2.0)
                        .when(Condition::has_tag("ranger")),
                )
                .entry(
                    Entry::item("shield")
                        .weight(1.0)
                        .when(Condition::min("level", 99.0)),
                )
                .entry(Entry::nothing().weight(2.0)),
        )
        .build()
        .unwrap();
    let ctx = SimpleContext::new()
        .with_tag("ranger")
        .with_stat("level", 10.0);
    let mut roller = reg
        .roller::<SimpleContext>()
        .luck(0.3)
        .quantity_multiplier(1.5);
    let exact = roller.analyze("chest", &ctx).unwrap();
    assert_eq!(exact.item(&"shield").unwrap().drop_chance, 0.0);

    let n = 200_000u64;
    let sim = roller
        .simulate("chest", &ctx, n, None, &mut seeded_rng(31337))
        .unwrap();
    for o in &exact.items {
        let observed = sim.drop_rate(&o.item);
        let p = o.drop_chance;
        if p == 0.0 || p == 1.0 {
            assert_eq!(observed, p, "{}", o.item);
            continue;
        }
        let z = (observed - p) / (p * (1.0 - p) / n as f64).sqrt();
        assert!(z.abs() < 4.5, "{}: p={p} observed={observed} z={z}", o.item);

        let mean = sim.mean_quantity(&o.item);
        let rel = (mean - o.expected_quantity).abs() / o.expected_quantity;
        assert!(
            rel < 0.03,
            "{}: mean {mean} vs {}",
            o.item,
            o.expected_quantity
        );
    }
    let p = exact.empty_chance;
    assert_eq!(p, 0.0, "gold is guaranteed");
    assert_eq!(sim.empty_rolls, 0);
}

/// The bundled example file: every table, per-item z-tests.
#[cfg(feature = "ron")]
#[test]
fn example_file_matches_exact() {
    let reg: LootRegistry<String> = LootRegistry::from_ron_str(common::LOOT_RON).unwrap();
    let ctx = SimpleContext::new()
        .with_stat("level", 25.0)
        .with_tag("biome:desert");
    let mut roller = reg.roller::<SimpleContext>();
    let n = 100_000u64;
    for (i, table) in ["gems", "wooden_chest", "iron_chest", "boss_chest"]
        .into_iter()
        .enumerate()
    {
        let exact = roller.analyze(table, &ctx).unwrap();
        let sim = roller
            .simulate(table, &ctx, n, None, &mut seeded_rng(1000 + i as u64))
            .unwrap();
        for o in &exact.items {
            let p = o.drop_chance;
            let observed = sim.drop_rate(&o.item);
            if p == 0.0 || p == 1.0 {
                assert_eq!(observed, p, "{table}/{}", o.item);
                continue;
            }
            let z = (observed - p) / (p * (1.0 - p) / n as f64).sqrt();
            assert!(z.abs() < 4.5, "{table}/{}: z={z}", o.item);
        }
    }
}

/// Analysis of picks without replacement against a hand-computed value.
#[test]
fn without_replacement_exact_value() {
    // Weights a=1, b=2, c=3; two picks without replacement.
    // P(a in set) = 1/6 + (2/6)(1/4) + (3/6)(1/3) = 1/6 + 1/12 + 1/6 = 5/12.
    let reg = LootRegistry::builder()
        .table(
            "t",
            LootTable::new()
                .picks(2)
                .without_replacement()
                .entry(Entry::item("a").weight(1.0))
                .entry(Entry::item("b").weight(2.0))
                .entry(Entry::item("c").weight(3.0)),
        )
        .build()
        .unwrap();
    let a = reg.roller::<()>().analyze("t", &()).unwrap();
    assert!((a.item(&"a").unwrap().drop_chance - 5.0 / 12.0).abs() < 1e-12);
    // Exactly two distinct items each roll.
    let total: f64 = a.items.iter().map(|o| o.expected_quantity).sum();
    assert!((total - 2.0).abs() < 1e-12);

    // More picks than entries: everything drops once.
    let reg = LootRegistry::builder()
        .table(
            "t",
            LootTable::new()
                .picks(5)
                .without_replacement()
                .entry(Entry::item("a").weight(1.0))
                .entry(Entry::item("b").weight(9.0)),
        )
        .build()
        .unwrap();
    let a = reg.roller::<()>().analyze("t", &()).unwrap();
    for o in &a.items {
        assert!((o.drop_chance - 1.0).abs() < 1e-12);
        assert!((o.expected_quantity - 1.0).abs() < 1e-12);
    }
    let drops = reg.roll("t", &(), &mut seeded_rng(1)).unwrap();
    assert_eq!(drops.len(), 2);
}

#[test]
fn analysis_reports_too_complex_instead_of_hanging() {
    let mut t = LootTable::new().picks(10).without_replacement();
    for i in 0..60u32 {
        t = t.entry(Entry::item(i));
    }
    let reg = LootRegistry::builder().table("big", t).build().unwrap();
    let err = reg.roller::<()>().analyze("big", &()).unwrap_err();
    assert!(err.to_string().contains("too expensive"), "{err}");
    // Rolling still works fine.
    assert_eq!(reg.roll("big", &(), &mut seeded_rng(0)).unwrap().len(), 10);
}
