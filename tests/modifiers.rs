use lootwright::{
    Condition, Entry, LootRegistry, LootTable, Quantity, RollError, RollOptions, SimpleContext,
    seeded_rng,
};

fn tiered() -> LootRegistry<&'static str> {
    LootRegistry::builder()
        .tier("common", 0)
        .tier("uncommon", 1)
        .tier("rare", 2)
        .table(
            "t",
            LootTable::new()
                .entry(Entry::item("c").weight(4.0).tier("common"))
                .entry(Entry::item("u").weight(2.0).tier("uncommon"))
                .entry(Entry::item("r").weight(1.0).tier("rare")),
        )
        .build()
        .unwrap()
}

fn chance(reg: &LootRegistry<&'static str>, opts: RollOptions, item: &'static str) -> f64 {
    reg.roller::<()>()
        .with_options(opts)
        .analyze("t", &())
        .unwrap()
        .item(&item)
        .unwrap()
        .drop_chance
}

#[test]
fn luck_doubles_per_rank() {
    let reg = tiered();
    let luck = |l: f64| RollOptions {
        luck: l,
        ..Default::default()
    };
    // luck 0: 4/2/1 of 7.
    assert!((chance(&reg, luck(0.0), "r") - 1.0 / 7.0).abs() < 1e-12);
    // luck 1: 4 / 4 / 4 -> all equal.
    for i in ["c", "u", "r"] {
        assert!((chance(&reg, luck(1.0), i) - 1.0 / 3.0).abs() < 1e-12);
    }
    // luck -1: 4 / 1 / 0.25.
    assert!((chance(&reg, luck(-1.0), "r") - 0.25 / 5.25).abs() < 1e-12);
}

#[test]
fn tier_multiplier_applies_to_tier_only() {
    let reg = tiered();
    let mut opts = RollOptions::default();
    opts.tier_multipliers.insert("rare".into(), 3.0);
    assert!((chance(&reg, opts, "r") - 3.0 / 9.0).abs() < 1e-12);
}

#[test]
fn quantity_multiplier_scales_expectation() {
    let reg = LootRegistry::builder()
        .table(
            "t",
            LootTable::new().entry(Entry::item("coin").quantity(Quantity::Uniform(1, 4))),
        )
        .build()
        .unwrap();
    let mut roller = reg.roller::<()>().quantity_multiplier(0.5);
    let a = roller.analyze("t", &()).unwrap();
    // E = 2.5 * 0.5; P(0) = P(q=1) * (1 - 0.5) = 0.125.
    assert!((a.items[0].expected_quantity - 1.25).abs() < 1e-12);
    assert!((a.items[0].drop_chance - 0.875).abs() < 1e-12);
    assert!((a.empty_chance - 0.125).abs() < 1e-12);
    let sim = roller
        .simulate("t", &(), 100_000, None, &mut seeded_rng(9))
        .unwrap();
    assert!((sim.mean_quantity(&"coin") - 1.25).abs() < 0.02);

    let mut doubled = reg.roller::<()>().quantity_multiplier(2.0);
    let mut rng = seeded_rng(1);
    for _ in 0..100 {
        let d = doubled.roll("t", &(), &mut rng).unwrap();
        assert!(d[0].quantity % 2 == 0 && (2..=8).contains(&d[0].quantity));
    }
}

#[test]
fn conditions_gate_entries() {
    let reg = LootRegistry::builder()
        .table(
            "t",
            LootTable::new()
                .entry(Entry::item("low").when(Condition::max("level", 10.0)))
                .entry(Entry::item("high").when(Condition::min("level", 11.0)))
                .entry(
                    Entry::item("desert")
                        .when(Condition::has_tag("desert"))
                        .when(Condition::predicate("night")),
                )
                .entry(
                    Entry::item("bonus")
                        .guaranteed()
                        .when(Condition::has_tag("vip")),
                ),
        )
        .build()
        .unwrap();
    let mut roller = reg
        .roller::<SimpleContext>()
        .predicate("night", |c: &SimpleContext| {
            c.stats.get("hour").is_some_and(|h| *h >= 20.0)
        });
    assert!(roller.missing_predicates().is_empty());
    let mut rng = seeded_rng(0);

    let low = SimpleContext::new().with_stat("level", 5.0);
    for _ in 0..50 {
        assert_eq!(render(&roller.roll("t", &low, &mut rng).unwrap()), "low");
    }
    let desert_night = SimpleContext::new()
        .with_stat("level", 50.0)
        .with_stat("hour", 22.0)
        .with_tag("desert")
        .with_tag("vip");
    let a = roller.analyze("t", &desert_night).unwrap();
    assert_eq!(a.item(&"low").unwrap().drop_chance, 0.0);
    assert_eq!(a.item(&"high").unwrap().drop_chance, 0.5);
    assert_eq!(a.item(&"desert").unwrap().drop_chance, 0.5);
    assert_eq!(a.item(&"bonus").unwrap().drop_chance, 1.0);

    // No eligible entries at all: the pick yields nothing (no error).
    let nobody = SimpleContext::new();
    assert!(roller.roll("t", &nobody, &mut rng).unwrap().is_empty());
    assert_eq!(roller.analyze("t", &nobody).unwrap().empty_chance, 1.0);
}

fn render(d: &[lootwright::LootDrop<&str>]) -> String {
    d.iter().map(|d| d.item).collect::<Vec<_>>().join(",")
}

#[test]
fn unregistered_predicates_error_with_path() {
    let reg = LootRegistry::builder()
        .table(
            "t",
            LootTable::new().entry(
                Entry::item("x")
                    .label("moon")
                    .when(Condition::predicate("full_moon")),
            ),
        )
        .build()
        .unwrap();
    let roller = reg.roller::<()>();
    assert_eq!(roller.missing_predicates(), vec!["full_moon"]);
    let err = reg.roll("t", &(), &mut seeded_rng(0)).unwrap_err();
    assert_eq!(
        err,
        RollError::UnknownPredicate {
            name: "full_moon".into(),
            path: "t.entries[0] (moon)".into()
        }
    );
    assert!(matches!(
        reg.roll("nope", &(), &mut seeded_rng(0)),
        Err(RollError::UnknownTable(_))
    ));
}

#[test]
fn guaranteed_and_nested_drops_record_their_source() {
    let reg = LootRegistry::builder()
        .tier("rare", 2)
        .table(
            "inner",
            LootTable::new().entry(Entry::item("gem").tier("rare")),
        )
        .table(
            "outer",
            LootTable::new()
                .entry(Entry::item("coin").guaranteed().quantity(3))
                .entry(Entry::table("inner")),
        )
        .build()
        .unwrap();
    let d = reg.roll("outer", &(), &mut seeded_rng(0)).unwrap();
    assert_eq!(d.len(), 2);
    assert_eq!(
        (d[0].item, d[0].quantity, &*d[0].table),
        ("coin", 3, "outer")
    );
    assert_eq!(
        (d[1].item, d[1].tier.as_deref(), &*d[1].table),
        ("gem", Some("rare"), "inner")
    );
}

#[test]
fn picks_with_replacement_can_repeat() {
    let reg = LootRegistry::builder()
        .table(
            "t",
            LootTable::new()
                .picks(Quantity::Fixed(50))
                .entry(Entry::item("a"))
                .entry(Entry::item("b")),
        )
        .build()
        .unwrap();
    let d = reg.roll("t", &(), &mut seeded_rng(0)).unwrap();
    assert_eq!(d.len(), 50);
    let a = reg.roller::<()>().analyze("t", &()).unwrap();
    assert!((a.items[0].expected_quantity - 25.0).abs() < 1e-12);
    assert!((a.items[0].drop_chance - (1.0 - 0.5f64.powi(50))).abs() < 1e-12);
}

#[test]
#[should_panic(expected = "luck must be finite")]
fn invalid_luck_panics() {
    let reg = tiered();
    let _ = reg.roller::<()>().luck(f64::NAN);
}
