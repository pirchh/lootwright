use lootwright::{
    Condition, Entry, LootRegistry, LootTable, PityRule, PityTarget, Quantity, ValidationErrorKind,
    ValidationErrors,
};

fn errors(b: lootwright::RegistryBuilder<&'static str>) -> ValidationErrors {
    b.build().expect_err("should fail validation")
}

fn ok_table() -> LootTable<&'static str> {
    LootTable::new().entry(Entry::item("x"))
}

#[test]
fn missing_nested_table_has_path() {
    let e = errors(
        LootRegistry::builder().table(
            "chest",
            LootTable::new()
                .entry(Entry::item("a"))
                .entry(Entry::table("gemz")),
        ),
    );
    assert_eq!(e.0.len(), 1);
    assert_eq!(e.0[0].path, r#"chest.entries[1] (table "gemz")"#);
    assert_eq!(
        e.0[0].kind,
        ValidationErrorKind::MissingTable {
            name: "gemz".into()
        }
    );
    assert_eq!(
        e.to_string(),
        "1 loot table validation error:\n  - chest.entries[1] (table \"gemz\"): references unknown table `gemz`"
    );
}

#[test]
fn cycles_are_reported_once_with_their_path() {
    let e = errors(
        LootRegistry::builder()
            .table("a", LootTable::new().entry(Entry::table("b")))
            .table("b", LootTable::new().entry(Entry::table("c")))
            .table("c", LootTable::new().entry(Entry::table("a")))
            .table("self", LootTable::new().entry(Entry::table("self"))),
    );
    let cycles: Vec<_> = e
        .iter()
        .filter_map(|e| match &e.kind {
            ValidationErrorKind::Cycle { cycle } => Some(cycle.join(" -> ")),
            _ => None,
        })
        .collect();
    assert_eq!(cycles, vec!["a -> b -> c -> a", "self -> self"]);
}

#[test]
fn zero_total_weight_and_empty_tables() {
    let e = errors(
        LootRegistry::builder()
            .table(
                "zero",
                LootTable::new()
                    .entry(Entry::item("a").weight(0.0))
                    .entry(Entry::nothing().weight(0.0)),
            )
            .table("empty", LootTable::new()),
    );
    let paths: Vec<_> = e.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, vec!["empty", "zero"]);
    assert!(
        e.iter()
            .all(|e| matches!(e.kind, ValidationErrorKind::ZeroTotalWeight(_)))
    );

    // Only guaranteed entries is fine: there is simply nothing to pick.
    LootRegistry::builder()
        .table("g", LootTable::new().entry(Entry::item("a").guaranteed()))
        .build()
        .unwrap();
}

#[test]
fn bad_weights_quantities_and_picks() {
    let e = errors(
        LootRegistry::builder().table(
            "t",
            LootTable::new()
                .picks(Quantity::Uniform(3, 1))
                .entry(Entry::item("a").weight(-1.0))
                .entry(Entry::item("b").weight(f64::NAN))
                .entry(Entry::item("c").quantity(Quantity::Binomial(5, 2.0)))
                .entry(Entry::item("d")),
        ),
    );
    let rendered: Vec<String> = e.iter().map(ToString::to_string).collect();
    assert_eq!(rendered.len(), 4, "{rendered:#?}");
    assert!(rendered[0].starts_with("t.picks: invalid quantity: Uniform(3, 1)"));
    assert!(rendered[1].starts_with(r#"t.entries[0] (item "a"): weight -1"#));
    assert!(rendered[2].starts_with(r#"t.entries[1] (item "b"): weight NaN"#));
    assert!(rendered[3].starts_with(r#"t.entries[2] (item "c"): invalid quantity: Binomial"#));

    let e = errors(LootRegistry::builder().table("t", ok_table().picks(5000)));
    assert!(e.0[0].to_string().contains("picks may not exceed 1024"));
}

#[test]
fn unknown_tiers() {
    let e = errors(
        LootRegistry::builder()
            .tier("rare", 2)
            .table("t", LootTable::new().entry(Entry::item("a").tier("mythic"))),
    );
    assert_eq!(
        e.0[0].kind,
        ValidationErrorKind::UnknownTier {
            tier: "mythic".into()
        }
    );
}

#[test]
fn impossible_conditions() {
    let e = errors(
        LootRegistry::builder().table(
            "t",
            LootTable::new()
                .entry(Entry::item("ok").when(Condition::min("level", 5.0)))
                .entry(
                    Entry::item("never")
                        .label("contradiction")
                        .when(Condition::min("level", 50.0))
                        .when(Condition::max("level", 10.0)),
                )
                .entry(
                    Entry::item("tags")
                        .when(Condition::has_tag("night"))
                        .when(Condition::not(Condition::has_tag("night"))),
                ),
        ),
    );
    let rendered: Vec<String> = e.iter().map(ToString::to_string).collect();
    assert_eq!(
        rendered,
        vec![
            "t.entries[1] (contradiction): conditions can never be satisfied: stat `level` must be >= 50 and <= 10",
            "t.entries[2] (item \"tags\"): conditions can never be satisfied: tag `night` is both required and forbidden",
        ]
    );
}

#[test]
fn pity_rules_are_checked() {
    let e = errors(
        LootRegistry::builder()
            .tier("common", 0)
            .tier("legendary", 4)
            .table(
                "no_target",
                LootTable::new()
                    .entry(Entry::item("a").tier("common"))
                    .pity(PityRule::new(PityTarget::MinTier("legendary".into())).hard(10)),
            )
            .table(
                "bad_label",
                ok_table().pity(PityRule::new(PityTarget::Labels(vec!["nope".into()]))),
            )
            .table(
                "bad_hard",
                LootTable::new()
                    .entry(Entry::item("a").label("x"))
                    .pity(PityRule::new(PityTarget::Labels(vec!["x".into()])).hard(0)),
            )
            .table(
                "bad_tier",
                ok_table().pity(PityRule::new(PityTarget::MinTier("mythic".into()))),
            ),
    );
    let rendered: Vec<String> = e.iter().map(ToString::to_string).collect();
    assert!(
        rendered
            .contains(&"bad_hard.pity: invalid pity rule: `hard` must be at least 1".to_string()),
        "{rendered:#?}"
    );
    assert!(
        rendered.contains(
            &"bad_label.pity: invalid pity rule: target label `nope` does not match any entry"
                .to_string()
        )
    );
    assert!(rendered.contains(&"bad_tier.pity: unknown tier `mythic`".to_string()));
    assert!(rendered.contains(&"no_target.pity: invalid pity rule: no non-guaranteed entry with positive weight matches the target".to_string()));
}

#[test]
fn duplicate_labels() {
    let e = errors(
        LootRegistry::builder().table(
            "t",
            LootTable::new()
                .entry(Entry::item("a").label("x"))
                .entry(Entry::item("b").label("x")),
        ),
    );
    assert_eq!(e.0[0].kind, ValidationErrorKind::DuplicateLabel("x".into()));
}

#[test]
fn all_errors_are_collected() {
    let e = errors(
        LootRegistry::builder()
            .table("a", LootTable::new().entry(Entry::table("missing1")))
            .table(
                "b",
                LootTable::new().entry(Entry::table("missing2").tier("nope")),
            ),
    );
    assert_eq!(e.0.len(), 3);
    assert!(e.to_string().starts_with("3 loot table validation errors:"));
}

#[cfg(feature = "ron")]
mod files {
    use lootwright::{LoadError, LootRegistry};

    #[test]
    fn parse_errors_are_descriptive() {
        let err = LootRegistry::<String>::from_ron_str(
            r#"(tables: { "t": (entries: [(item: "a", table: "b")]) })"#,
        )
        .unwrap_err();
        assert!(matches!(err, LoadError::Parse { format: "RON", .. }));
        assert!(err.to_string().contains("not both"), "{err}");

        let err = LootRegistry::<String>::from_ron_str(
            r#"(tables: { "t": (entries: [(item: "a", wieght: 3)]) })"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("wieght"), "{err}");
    }

    #[test]
    fn validation_errors_surface_through_loading() {
        let err = LootRegistry::<String>::from_ron_str(
            r#"(tables: { "t": (entries: [(table: "ghost")]) })"#,
        )
        .unwrap_err();
        match err {
            LoadError::Invalid(e) => assert_eq!(e.0[0].path, r#"t.entries[0] (table "ghost")"#),
            other => panic!("unexpected: {other}"),
        }
    }

    #[test]
    fn unknown_extension_and_missing_file() {
        let err = LootRegistry::<String>::from_path("tables.yaml").unwrap_err();
        assert!(matches!(err, LoadError::Io { .. }));
        let dir = std::env::temp_dir().join("lootwright-test-unknown-ext.yaml");
        std::fs::write(&dir, "x").unwrap();
        let err = LootRegistry::<String>::from_path(&dir).unwrap_err();
        assert!(matches!(err, LoadError::UnknownFormat { .. }));
        let _ = std::fs::remove_file(dir);
    }
}
