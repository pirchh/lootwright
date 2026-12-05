#![cfg(all(feature = "ron", feature = "json", feature = "toml"))]

mod common;

use lootwright::{EntryKind, LootRegistry, Quantity, RegistryDef, seeded_rng};

const RON: &str = r#"(
    tiers: { "common": 0, "rare": 2 },
    tables: {
        "gems": (entries: [(item: "ruby", tier: "rare"), (item: "opal", weight: 3)]),
        "chest": (
            picks: Uniform(1, 2),
            replacement: false,
            entries: [
                (item: "gold", guaranteed: true, quantity: Uniform(5, 15)),
                (table: "gems", weight: 2.5, conditions: [Min("level", 3), Not(HasTag("cursed"))]),
                (item: "potion", quantity: Weighted([(1, 3.0), (2, 1.0)]), label: "pot"),
                (weight: 4),
            ],
            pity: (target: Labels(["pot"]), soft_start: 2, soft_step: 0.5, hard: 6),
        ),
    },
)"#;

const JSON: &str = r#"{
  "tiers": { "common": 0, "rare": 2 },
  "tables": {
    "gems": { "entries": [ { "item": "ruby", "tier": "rare" }, { "item": "opal", "weight": 3 } ] },
    "chest": {
      "picks": { "Uniform": [1, 2] },
      "replacement": false,
      "entries": [
        { "item": "gold", "guaranteed": true, "quantity": { "Uniform": [5, 15] } },
        { "table": "gems", "weight": 2.5, "conditions": [ { "Min": ["level", 3] }, { "Not": { "HasTag": "cursed" } } ] },
        { "item": "potion", "quantity": { "Weighted": [[1, 3.0], [2, 1.0]] }, "label": "pot" },
        { "weight": 4 }
      ],
      "pity": { "target": { "Labels": ["pot"] }, "soft_start": 2, "soft_step": 0.5, "hard": 6 }
    }
  }
}"#;

const TOML: &str = r#"
[tiers]
common = 0
rare = 2

[[tables.gems.entries]]
item = "ruby"
tier = "rare"

[[tables.gems.entries]]
item = "opal"
weight = 3

[tables.chest]
picks = { Uniform = [1, 2] }
replacement = false
pity = { target = { Labels = ["pot"] }, soft_start = 2, soft_step = 0.5, hard = 6 }

[[tables.chest.entries]]
item = "gold"
guaranteed = true
quantity = { Uniform = [5, 15] }

[[tables.chest.entries]]
table = "gems"
weight = 2.5
conditions = [ { Min = ["level", 3] }, { Not = { HasTag = "cursed" } } ]

[[tables.chest.entries]]
item = "potion"
quantity = { Weighted = [[1, 3.0], [2, 1.0]] }
label = "pot"

[[tables.chest.entries]]
weight = 4
"#;

fn defs(r: &LootRegistry<String>) -> RegistryDef<String> {
    RegistryDef::from(r)
}

#[test]
fn all_formats_load_the_same_registry() {
    let ron = LootRegistry::<String>::from_ron_str(RON).unwrap();
    let json = LootRegistry::<String>::from_json_str(JSON).unwrap();
    let toml = LootRegistry::<String>::from_toml_str(TOML).unwrap();
    assert_eq!(defs(&ron), defs(&json));
    assert_eq!(defs(&ron), defs(&toml));

    let chest = ron.table("chest").unwrap();
    assert_eq!(chest.picks, Quantity::Uniform(1, 2));
    assert!(!chest.replacement);
    assert_eq!(chest.entries[3].kind, EntryKind::Nothing);
    assert_eq!(chest.entries[3].weight, 4.0);
    assert_eq!(chest.entries[0].weight, 1.0);

    // Same definitions + same seed = same drops, whatever the format.
    let mut a = seeded_rng(3);
    let mut b = seeded_rng(3);
    let ctx = lootwright::SimpleContext::new().with_stat("level", 5.0);
    for _ in 0..100 {
        assert_eq!(
            ron.roll("chest", &ctx, &mut a).unwrap(),
            toml.roll("chest", &ctx, &mut b).unwrap()
        );
    }
}

#[test]
fn round_trips_through_every_format() {
    let original = LootRegistry::<String>::from_ron_str(RON).unwrap();
    let via_ron = LootRegistry::<String>::from_ron_str(&original.to_ron_string().unwrap()).unwrap();
    let via_json =
        LootRegistry::<String>::from_json_str(&original.to_json_string().unwrap()).unwrap();
    let via_toml =
        LootRegistry::<String>::from_toml_str(&original.to_toml_string().unwrap()).unwrap();
    assert_eq!(defs(&original), defs(&via_ron));
    assert_eq!(defs(&original), defs(&via_json));
    assert_eq!(defs(&original), defs(&via_toml));
}

#[test]
fn example_file_loads_via_path() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/loot.ron");
    let reg = LootRegistry::<String>::from_path(path).unwrap();
    let names: Vec<_> = reg.table_names().collect();
    assert_eq!(names, ["boss_chest", "gems", "iron_chest", "wooden_chest"]);
    assert_eq!(reg.tier_rank("legendary"), Some(4));
}

#[test]
fn custom_item_types_deserialize() {
    #[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Deserialize)]
    enum Item {
        Sword,
        Potion { strength: u8 },
    }
    let reg = LootRegistry::<Item>::from_ron_str(
        r#"(tables: { "t": (entries: [(item: Sword), (item: Potion(strength: 3))]) })"#,
    )
    .unwrap();
    let a = reg.roller::<()>().analyze("t", &()).unwrap();
    assert_eq!(a.items[1].item, Item::Potion { strength: 3 });
    assert_eq!(a.items[0].drop_chance, 0.5);
}
