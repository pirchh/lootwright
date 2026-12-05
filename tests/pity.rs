use lootwright::{
    Condition, Entry, LootRegistry, LootTable, PityRule, PityState, PityTarget, SimpleContext,
    seeded_rng,
};

fn registry(rule: PityRule) -> LootRegistry<&'static str> {
    LootRegistry::builder()
        .tier("common", 0)
        .tier("legendary", 4)
        .table(
            "boss",
            LootTable::new()
                .entry(Entry::item("gold").guaranteed().tier("legendary"))
                .entry(Entry::item("junk").weight(999.0).tier("common"))
                .entry(
                    Entry::item("relic")
                        .weight(1.0)
                        .tier("legendary")
                        .label("relic"),
                )
                .pity(rule),
        )
        .build()
        .unwrap()
}

fn is_hit(drops: &[lootwright::LootDrop<&str>]) -> bool {
    drops.iter().any(|d| d.item == "relic")
}

#[test]
fn hard_pity_guarantees_within_n() {
    let reg = registry(PityRule::new(PityTarget::MinTier("legendary".into())).hard(20));
    let mut roller = reg.roller::<()>();
    let mut pity = PityState::new();
    let mut rng = seeded_rng(8);
    let mut gap = 0;
    let mut max_gap = 0;
    let mut hits = 0;
    for _ in 0..20_000 {
        gap += 1;
        let drops = roller
            .roll_with_pity("boss", &(), &mut pity, &mut rng)
            .unwrap();
        if is_hit(&drops) {
            max_gap = max_gap.max(gap);
            gap = 0;
            hits += 1;
            assert_eq!(pity.misses("boss"), 0);
        } else {
            assert_eq!(pity.misses("boss"), gap);
        }
    }
    assert_eq!(max_gap, 20);
    // Natural rate is 0.1%, so nearly every hit comes from pity.
    assert!(hits >= 20_000 / 20);
}

#[test]
fn guaranteed_entries_do_not_reset_pity() {
    // "gold" is guaranteed and legendary-tier, but it must not count.
    let reg = registry(PityRule::new(PityTarget::MinTier("legendary".into())).hard(1000));
    let mut roller = reg.roller::<()>();
    let mut pity = PityState::new();
    let mut rng = seeded_rng(1);
    let drops = roller
        .roll_with_pity("boss", &(), &mut pity, &mut rng)
        .unwrap();
    assert!(drops.iter().any(|d| d.item == "gold"));
    if !is_hit(&drops) {
        assert_eq!(pity.misses("boss"), 1);
    }
}

#[test]
fn soft_pity_boost_matches_formula() {
    // Weights junk 999, relic 1. soft_start 5, step 99:
    // after 5 misses boost = 1 + 99 * 1 = 100 -> P(relic) = 100 / 1099.
    // after 6 misses boost = 199          -> P(relic) = 199 / 1198.
    let reg = registry(PityRule::new(PityTarget::Labels(vec!["relic".into()])).soft(5, 99.0));
    let mut roller = reg.roller::<()>();
    let mut rng = seeded_rng(4242);
    for (misses, expected) in [
        (4u32, 1.0 / 1000.0),
        (5, 100.0 / 1099.0),
        (6, 199.0 / 1198.0),
    ] {
        let n = 100_000;
        let mut hits = 0u32;
        for _ in 0..n {
            let mut pity = PityState::new();
            pity.set_misses("boss", misses);
            if is_hit(
                &roller
                    .roll_with_pity("boss", &(), &mut pity, &mut rng)
                    .unwrap(),
            ) {
                hits += 1;
            }
        }
        let p = f64::from(hits) / f64::from(n);
        let sd = (expected * (1.0 - expected) / f64::from(n)).sqrt();
        assert!(
            ((p - expected) / sd).abs() < 4.5,
            "misses {misses}: observed {p}, expected {expected}"
        );
    }
}

#[test]
fn pity_is_ignored_without_state() {
    let reg = registry(PityRule::new(PityTarget::MinTier("legendary".into())).hard(1));
    let mut roller = reg.roller::<()>();
    let mut rng = seeded_rng(3);
    // hard(1) would force a relic every roll; without state it is ~0.1%.
    let hits = (0..2000)
        .filter(|_| is_hit(&roller.roll("boss", &(), &mut rng).unwrap()))
        .count();
    assert!(hits < 20, "{hits}");
}

#[test]
fn forced_pick_falls_back_when_no_target_is_eligible() {
    let reg = LootRegistry::builder()
        .table(
            "t",
            LootTable::new()
                .entry(Entry::item("common"))
                .entry(
                    Entry::item("rare")
                        .label("rare")
                        .weight(1.0)
                        .when(Condition::min("level", 50.0)),
                )
                .pity(PityRule::new(PityTarget::Labels(vec!["rare".into()])).hard(1)),
        )
        .build()
        .unwrap();
    let mut roller = reg.roller::<SimpleContext>();
    let mut pity = PityState::new();
    let low = SimpleContext::new().with_stat("level", 1.0);
    let high = SimpleContext::new().with_stat("level", 60.0);
    let mut rng = seeded_rng(0);
    for _ in 0..10 {
        let d = roller
            .roll_with_pity("t", &low, &mut pity, &mut rng)
            .unwrap();
        assert_eq!(d[0].item, "common");
    }
    assert_eq!(pity.misses("t"), 10);
    let d = roller
        .roll_with_pity("t", &high, &mut pity, &mut rng)
        .unwrap();
    assert_eq!(d[0].item, "rare");
    assert_eq!(pity.misses("t"), 0);
}

#[test]
fn shared_counters_and_nested_tables() {
    let rule = || {
        PityRule::new(PityTarget::Labels(vec!["big".into()]))
            .counter("shared")
            .hard(3)
    };
    let reg = LootRegistry::builder()
        .table(
            "inner",
            LootTable::new()
                .entry(Entry::item("small").weight(1e6))
                .entry(Entry::item("big").label("big"))
                .pity(rule()),
        )
        .table(
            "outer",
            LootTable::new()
                .entry(Entry::table("inner"))
                .entry(Entry::item("big2").label("big").weight(1e-9))
                .pity(rule()),
        )
        .build()
        .unwrap();
    let mut roller = reg.roller::<()>();
    let mut pity = PityState::new();
    let mut rng = seeded_rng(0);
    // Each roll of "outer" also rolls "inner", and both update "shared".
    roller
        .roll_with_pity("outer", &(), &mut pity, &mut rng)
        .unwrap();
    assert_eq!(pity.misses("shared"), 2);
    // Next roll: outer sees 2 misses, so hard(3) forces its own target "big2"
    // (despite its tiny weight), which resets the shared counter.
    let d = roller
        .roll_with_pity("outer", &(), &mut pity, &mut rng)
        .unwrap();
    assert_eq!(d[0].item, "big2");
    assert_eq!(pity.misses("shared"), 0);
}
