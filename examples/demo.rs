//! Load `examples/loot.ron`, roll some chests, use luck and pity, and compare
//! a simulation with the exact odds.
//!
//! Run with `cargo run --example demo`.

use lootwright::{LootRegistry, PityState, SimpleContext, seeded_rng};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/loot.ron");
    let registry: LootRegistry<String> = LootRegistry::from_path(path)?;
    println!("tables: {:?}", registry.table_names().collect::<Vec<_>>());

    let player = SimpleContext::new()
        .with_stat("level", 32.0)
        .with_tag("biome:desert");
    let mut rng = seeded_rng(7);
    let mut roller = registry.roller::<SimpleContext>();

    println!("\n== five wooden chests ==");
    for _ in 0..5 {
        let drops = roller.roll("wooden_chest", &player, &mut rng)?;
        let line: Vec<String> = drops
            .iter()
            .map(|d| format!("{} x{}", d.item, d.quantity))
            .collect();
        println!("  {}", line.join(", "));
    }

    println!("\n== boss chest with pity: rolls until each legendary ==");
    let mut pity = PityState::new();
    let mut since_last = 0;
    for _ in 0..200 {
        since_last += 1;
        let drops = roller.roll_with_pity("boss_chest", &player, &mut pity, &mut rng)?;
        if let Some(d) = drops
            .iter()
            .find(|d| d.tier.as_deref() == Some("legendary"))
        {
            println!("  {} after {since_last} rolls", d.item);
            since_last = 0;
        }
    }
    println!("  pity state to save: {pity:?}");

    println!("\n== luck vs. exact legendary odds per boss chest ==");
    for luck in [0.0, 0.5, 1.0] {
        let odds = registry
            .roller::<SimpleContext>()
            .luck(luck)
            .analyze("boss_chest", &player)?;
        let crown = odds.item(&"crown_of_ages".to_string()).unwrap();
        println!(
            "  luck {luck:>3}: crown_of_ages {:.3}%",
            crown.drop_chance * 100.0
        );
    }

    println!("\n== simulated vs exact (iron_chest, 100000 rolls) ==");
    let exact = roller.analyze("iron_chest", &player)?;
    let sim = roller.simulate("iron_chest", &player, 100_000, None, &mut rng)?;
    for odds in &exact.items {
        println!(
            "  {:<14} exact {:>7.3}%   simulated {:>7.3}%",
            odds.item,
            odds.drop_chance * 100.0,
            sim.drop_rate(&odds.item) * 100.0
        );
    }
    Ok(())
}
