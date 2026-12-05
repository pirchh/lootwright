#![cfg(feature = "bevy")]

use bevy::prelude::*;
use lootwright::bevy::{LootPity, LootRolled, LootwrightPlugin, RollLoot};
use lootwright::{Entry, LootRegistry, LootTable, PityRule, PityTarget};

#[derive(Resource, Default)]
struct Collected(Vec<(Option<Entity>, Vec<&'static str>)>);

fn collect(mut reader: MessageReader<LootRolled<&'static str>>, mut out: ResMut<Collected>) {
    for msg in reader.read() {
        let items = msg
            .result
            .as_ref()
            .unwrap()
            .iter()
            .map(|d| d.item)
            .collect();
        out.0.push((msg.requester, items));
    }
}

#[test]
fn plugin_rolls_requests_and_applies_pity() {
    let registry = LootRegistry::builder()
        .table(
            "chest",
            LootTable::new()
                .entry(Entry::item("junk").weight(1e9))
                .entry(Entry::item("relic").label("relic"))
                .pity(PityRule::new(PityTarget::Labels(vec!["relic".into()])).hard(3)),
        )
        .build()
        .unwrap();

    let mut app = App::new();
    app.add_plugins(LootwrightPlugin::new(registry, 42))
        .init_resource::<Collected>()
        .add_systems(
            Update,
            collect.after(lootwright::bevy::roll_loot_system::<&'static str>),
        );

    let player = app.world_mut().spawn(LootPity::default()).id();
    for _ in 0..3 {
        app.world_mut()
            .write_message(RollLoot::new("chest").by(player));
    }
    app.update();

    let collected = &app.world().resource::<Collected>().0;
    assert_eq!(collected.len(), 3);
    assert_eq!(collected[0], (Some(player), vec!["junk"]));
    assert_eq!(collected[1], (Some(player), vec!["junk"]));
    assert_eq!(
        collected[2],
        (Some(player), vec!["relic"]),
        "hard pity at 3"
    );
    assert_eq!(
        app.world()
            .get::<LootPity>(player)
            .unwrap()
            .0
            .misses("chest"),
        0
    );
}
