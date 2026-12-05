//! Roll throughput benchmarks. Run with `cargo bench`.

use std::hint::black_box;

use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use lootwright::{Condition, Entry, LootRegistry, LootTable, Quantity, SimpleContext, seeded_rng};

fn flat(n: u32) -> LootRegistry<u32> {
    let mut t = LootTable::new();
    for i in 0..n {
        let tier = ["common", "uncommon", "rare", "epic", "legendary"][(i % 5) as usize];
        t = t.entry(
            Entry::item(i)
                .weight(f64::from(1 + (i * 7919) % 1000))
                .tier(tier),
        );
    }
    tiers(LootRegistry::builder())
        .table("flat", t)
        .build()
        .unwrap()
}

fn tiers(b: lootwright::RegistryBuilder<u32>) -> lootwright::RegistryBuilder<u32> {
    b.tier("common", 0)
        .tier("uncommon", 1)
        .tier("rare", 2)
        .tier("epic", 3)
        .tier("legendary", 4)
}

/// Root picks 3 (without replacement) from 3 nested tables + items; each
/// nested table has 50 items and its own nested 20-item table.
fn nested() -> LootRegistry<u32> {
    let mut b = tiers(LootRegistry::builder());
    let mut root = LootTable::new().picks(3).without_replacement().entry(
        Entry::item(0)
            .guaranteed()
            .quantity(Quantity::Uniform(10, 50)),
    );
    for k in 0..3u32 {
        let mut leaf = LootTable::new();
        for i in 0..20 {
            leaf = leaf.entry(Entry::item(10_000 + k * 100 + i).weight(f64::from(i + 1)));
        }
        let mut mid = LootTable::new().picks(Quantity::Uniform(1, 2));
        for i in 0..50 {
            mid = mid.entry(
                Entry::item(1_000 + k * 100 + i)
                    .weight(f64::from(50 - i))
                    .tier(if i < 5 { "rare" } else { "common" }),
            );
        }
        mid = mid.entry(Entry::table(format!("leaf{k}")).weight(10.0));
        b = b
            .table(format!("leaf{k}"), leaf)
            .table(format!("mid{k}"), mid);
        root = root.entry(Entry::table(format!("mid{k}")).weight(f64::from(k + 1)));
    }
    root = root
        .entry(Entry::item(1).weight(2.0).tier("epic"))
        .entry(Entry::nothing().weight(3.0));
    b.table("root", root).build().unwrap()
}

fn conditional(n: u32) -> LootRegistry<u32> {
    let mut t = LootTable::new();
    for i in 0..n {
        t = t.entry(
            Entry::item(i)
                .weight(1.0)
                .when(Condition::min("level", f64::from(i % 50))),
        );
    }
    LootRegistry::builder().table("cond", t).build().unwrap()
}

fn bench(c: &mut Criterion) {
    let mut g = c.benchmark_group("roll");
    g.throughput(Throughput::Elements(1));

    let reg = flat(1000);
    let mut roller = reg.roller::<()>();
    let mut rng = seeded_rng(1);
    let mut out = Vec::new();
    g.bench_function("flat_1000", |b| {
        b.iter(|| {
            out.clear();
            roller
                .roll_into(black_box("flat"), &(), None, &mut rng, &mut out)
                .unwrap();
            black_box(&out);
        })
    });

    let mut lucky = reg.roller::<()>().luck(0.5);
    g.bench_function("flat_1000_luck", |b| {
        b.iter(|| {
            out.clear();
            lucky
                .roll_into(black_box("flat"), &(), None, &mut rng, &mut out)
                .unwrap();
            black_box(&out);
        })
    });

    let reg = nested();
    let mut roller = reg.roller::<()>();
    g.bench_function("nested_3_levels", |b| {
        b.iter(|| {
            out.clear();
            roller
                .roll_into(black_box("root"), &(), None, &mut rng, &mut out)
                .unwrap();
            black_box(&out);
        })
    });

    let reg = conditional(1000);
    let ctx = SimpleContext::new().with_stat("level", 25.0);
    let mut roller = reg.roller::<SimpleContext>();
    g.bench_function("conditional_1000", |b| {
        b.iter(|| {
            out.clear();
            roller
                .roll_into(black_box("cond"), &ctx, None, &mut rng, &mut out)
                .unwrap();
            black_box(&out);
        })
    });
    g.finish();
}

criterion_group!(benches, bench);
criterion_main!(benches);
