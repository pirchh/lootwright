# lootwright

Data-driven, deterministic loot tables for games.

[![CI](https://github.com/pirchh/lootwright/actions/workflows/ci.yml/badge.svg)](https://github.com/pirchh/lootwright/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/lootwright.svg)](https://crates.io/crates/lootwright)
[![docs.rs](https://docs.rs/lootwright/badge.svg)](https://docs.rs/lootwright)

Write your drop tables in RON, JSON or TOML (or build them in code), validate
them when you load them, roll them with a seeded RNG, and get exact drop
probabilities to check your balance numbers. Nothing here is tied to an
engine; there is an optional small Bevy plugin.

- **Entries**: items (any id type), nested tables, or "nothing"; weights,
  quantity distributions, rarity tiers, guaranteed drops, and N picks per roll
  with or without replacement.
- **Conditions**: gate entries on player level, stats, tags, or your own named
  predicates.
- **Modifiers**: luck that shifts weight toward rarer tiers (the formula is
  below), per-tier weight multipliers, quantity multipliers.
- **Pity**: soft and hard bad-luck protection with a serializable per-player
  state.
- **Deterministic**: the same seed and state give the same drops. Weighted
  picks use Vose's alias method (O(1)).
- **Validation**: missing tables, cycles, zero weights, impossible conditions
  and malformed pity rules are reported with the path to the problem.
- **Analysis**: exact expected quantities and drop chances (nested tables
  included), a Monte Carlo simulator, and a CLI that compares the two.

```toml
[dependencies]
lootwright = "0.1"
```

## Quick start

```rust
use lootwright::{LootRegistry, PityState, SimpleContext, seeded_rng};

let registry: LootRegistry<String> = LootRegistry::from_path("assets/loot.ron")?;

let player = SimpleContext::new().with_stat("level", 32.0).with_tag("biome:desert");
let mut rng = seeded_rng(world_seed);
let mut pity = PityState::new(); // or load it from your save file

let mut roller = registry.roller().luck(0.25);
for drop in roller.roll_with_pity("boss_chest", &player, &mut pity, &mut rng)? {
    println!("{} x{} ({:?})", drop.item, drop.quantity, drop.tier);
}
```

Or in code, with no file and no serde:

```rust
use lootwright::{Condition, Entry, LootRegistry, LootTable, Quantity};

let registry = LootRegistry::builder()
    .tier("common", 0)
    .tier("rare", 2)
    .table("gems", LootTable::new()
        .entry(Entry::item("ruby").weight(1.0).tier("rare"))
        .entry(Entry::item("quartz").weight(4.0).tier("common")))
    .table("chest", LootTable::new()
        .picks(Quantity::Uniform(1, 2))
        .entry(Entry::item("gold").guaranteed().quantity(10..=20))
        .entry(Entry::table("gems").weight(2.0))
        .entry(Entry::item("crown").weight(1.0).tier("rare")
            .when(Condition::min("level", 10.0)))
        .entry(Entry::nothing().weight(5.0)))
    .build()?;
```

`cargo run --example demo` loads [`examples/loot.ron`](examples/loot.ron), which
has chests, a boss table with pity, and a nested gem table. It rolls them, shows
pity and luck at work, and compares simulated and exact odds.

## Concepts

A **registry** holds named **tables** and named **tiers**. Rolling a table:

1. Every eligible **guaranteed** entry is resolved, in order.
2. `picks` is sampled to get `k`. Then `k` entries are drawn by weight from the
   eligible non-guaranteed entries, with or without replacement.
3. Each picked **item** entry drops its item with a sampled quantity. A
   **table** entry rolls that table once. A **nothing** entry drops nothing.

An entry is *eligible* when all its conditions hold for the context. If no
weighted entry is eligible, the picks drop nothing; this is not an error.

You supply the context by implementing `LootContext` (`stat(name) -> Option<f64>`
and `has_tag(tag) -> bool`, both optional), or you can use the provided
`SimpleContext`. Predicates are closures registered on a `Roller` by name, and
they receive your concrete context type:

```rust
let mut roller = registry
    .roller::<Player>()
    .predicate("is_night", |p: &Player| p.world_time.is_night());
```

A `Roller` holds options, predicates and cached alias tables. `LootRegistry::roll`
is a shortcut that rolls once with default options. Keep a `Roller` if you roll
often with luck or conditions. See [Performance](#performance).

Item ids can be any `Clone + Eq + Hash + Debug` type: `String`, `&str`, integers,
or your own enums. To load them from files they also need `Deserialize`.

## File format

The examples are in RON. JSON and TOML use the same structure (see below).

```ron
(
    tiers: { "common": 0, "uncommon": 1, "rare": 2, "epic": 3, "legendary": 4 },
    tables: {
        "gems": (
            entries: [
                (item: "quartz",   weight: 50, tier: "common", quantity: Uniform(1, 3)),
                (item: "sapphire", weight: 15, tier: "rare"),
                (item: "diamond",  weight: 2,  tier: "epic"),
            ],
        ),
        "boss_chest": (
            picks: Fixed(3),
            replacement: false,
            pity: (target: MinTier("legendary"), soft_start: 10, soft_step: 0.5, hard: 25),
            entries: [
                (item: "gold_coin", guaranteed: true, quantity: Uniform(50, 120)),
                (table: "gems", weight: 30, label: "gem_roll"),
                (item: "dragon_scale", weight: 12, tier: "epic", conditions: [Min("level", 20)]),
                (item: "crown_of_ages", weight: 1, tier: "legendary"),
                (weight: 16), // nothing
            ],
        ),
    },
)
```

RON is parsed with `implicit_some`, so you write `tier: "rare"` and not
`tier: Some("rare")`. Unknown fields are rejected, so a typo like `wieght` is
reported as an error.

### Table fields

| Field | Default | Meaning |
|---|---|---|
| `picks` | `Fixed(1)` | how many weighted picks per roll (a quantity distribution; max 1024) |
| `replacement` | `true` | whether the same entry can be picked more than once per roll |
| `pity` | none | bad-luck protection, see below |
| `entries` | `[]` | the entries |

### Entry fields

| Field | Default | Meaning |
|---|---|---|
| `item` | - | item id to drop |
| `table` | - | nested table to roll (once per pick) |
| `weight` | `1.0` | relative weight among the non-guaranteed entries |
| `quantity` | `Fixed(1)` | stack size (items only) |
| `tier` | none | rarity tier, used by luck, tier multipliers and pity |
| `conditions` | `[]` | all must hold |
| `guaranteed` | `false` | always dropped (if eligible) on top of the picks |
| `label` | none | name used by pity targets and error messages |

Set at most one of `item` and `table`. An entry with neither is a "nothing"
entry.

### Quantities

| Form | Meaning |
|---|---|
| `Fixed(3)` | always 3 |
| `Uniform(1, 5)` | 1 to 5 inclusive, all equally likely |
| `Binomial(10, 0.3)` | successes in 10 trials at 30% (n at most 10 000) |
| `Weighted([(1, 6.0), (2, 3.0), (5, 1.0)])` | explicit values and weights |

### Conditions

| Form | True when |
|---|---|
| `Min("level", 20)` | stat `level` exists and is `>= 20` |
| `Max("level", 50)` | stat `level` exists and is `<= 50` |
| `HasTag("biome:desert")` | the context has the tag |
| `Predicate("is_night")` | the named callback returns true |
| `All([...])` / `Any([...])` / `Not(...)` | combinators |

### JSON and TOML

```json
{ "tables": { "chest": { "picks": { "Uniform": [1, 2] }, "entries": [
  { "item": "gold", "guaranteed": true, "quantity": { "Uniform": [5, 15] } },
  { "table": "gems", "weight": 2.5, "conditions": [ { "Min": ["level", 3] }, { "Not": { "HasTag": "cursed" } } ] },
  { "weight": 4 }
] } } }
```

```toml
[tables.chest]
picks = { Uniform = [1, 2] }

[[tables.chest.entries]]
item = "gold"
guaranteed = true
quantity = { Uniform = [5, 15] }

[[tables.chest.entries]]
table = "gems"
weight = 2.5
conditions = [ { Min = ["level", 3] }, { Not = { HasTag = "cursed" } } ]

[[tables.chest.entries]]
weight = 4
```

`LootRegistry::from_path` picks the format from the file extension. Use
`to_ron_string`, `to_json_string` and `to_toml_string` to write a registry back
out.

## Validation

Validation runs when a registry is built or loaded. It collects every problem
instead of stopping at the first one:

```text
$ lootwright validate bad.ron
error: 4 loot table validation errors:
  - chest.entries[0] (table "gemz"): references unknown table `gemz`
  - chest.entries[1] (item "x"): unknown tier `mythic`
  - chest.entries[1] (item "x"): conditions can never be satisfied: stat `level` must be >= 30 and <= 10
  - a: table reference cycle: a -> b -> a
```

Validation checks for:

- missing nested tables
- reference cycles
- empty tables and tables whose non-guaranteed weights sum to zero
- negative, NaN or infinite weights
- malformed quantities
- unknown tiers
- duplicate labels
- malformed pity rules
- conditions that provably can never hold: contradictory `Min`/`Max` on one
  stat, a tag that is both required and forbidden, an empty `Any`

The condition check is conservative. It never rejects a satisfiable entry, and
it does not try to reason about predicates. Predicates are not known until
rolling time: `Roller::missing_predicates()` lists the ones you have not
registered, and rolling an entry that uses one returns
`RollError::UnknownPredicate`.

## Luck, multipliers and pity: the math

All of these change the weights of non-guaranteed entries only.

**Luck.** An entry's effective weight is

```text
w_eff = w * 2^(luck * rank) * tier_multiplier[tier]
```

`rank` is the rank of the entry's tier, or 0 if the entry has no tier. So
`luck = 1` doubles a rank-1 entry relative to rank-0 entries, quadruples a
rank-2 entry, and so on. `luck = 0` changes nothing, and negative luck pushes
weight toward common entries. Probabilities are `w_eff / sum(w_eff)` over the
eligible entries. Untiered "nothing" entries keep rank 0, so luck also makes
"nothing" relatively less likely.

For example, take weights 4 / 2 / 1 for ranks 0 / 1 / 2. With `luck = 1` they
become 4 / 4 / 4 (one third each). With `luck = -1` they become
4 / 1 / 0.25.

**Tier multipliers.** `roller.tier_multiplier("rare", 2.0)` doubles the weight
of every `rare` entry, for example during an event.

**Quantity multiplier.** Each sampled quantity `q` becomes `q * m`, rounded
stochastically: 2.5 becomes 2 or 3 with equal chance. This keeps the expected
quantity at exactly `q * m`. A result of 0 produces no drop.

**Pity.** A table's `pity` rule picks *target* entries, either by
`MinTier("legendary")` (tier rank at least that tier's) or by
`Labels(["..."])`. A `PityState` stores `m`, the number of consecutive rolls of
that table without a target pick, in a counter named after the table (set
`counter` to share one counter between tables). Before each roll:

- **Soft pity**: if `m >= soft_start`, target weights are multiplied by
  `1 + soft_step * (m - soft_start + 1)`. With `soft_start: 10, soft_step: 0.5`
  the multiplier is x1.5 after 10 misses, x2.0 after 11, and so on.
- **Hard pity**: if `m + 1 >= hard`, the roll's first pick is drawn only from
  eligible targets, so a target drops at least once every `hard` rolls. If no
  target is eligible under the current conditions, the pick falls back to the
  normal draw.

After the roll, the counter resets if any of this table's own picks was a
target, and otherwise increments. Guaranteed entries never count. Drops from
nested tables don't count either: to give pity to something inside a nested
table, put the label or tier on the table-reference entry. Pity only applies
when you pass a `PityState` (`roll_with_pity`). It applies to every table with
a rule that the roll reaches, nested ones included.

## Exact analysis and simulation

`roller.analyze(table, &ctx)` computes, for one roll and *without* pity:

- the exact expected quantity of every reachable item
- the exact chance that the item drops at least once
- the chance that the roll drops nothing at all

The result includes nested tables, conditions (evaluated against `ctx`), luck,
tier multipliers, quantity multipliers and random pick counts.

- With replacement, this uses closed-form products over independent picks.
- Without replacement (and more than one pick), it runs a dynamic program over
  the sets of entries picked so far. That is exponential in the worst case. It
  returns `AnalysisError::TooComplex` instead of hanging when a table has more
  than 128 eligible entries, or when the program would explore more than
  200 000 states. Rolling those tables still works normally.

`roller.simulate(table, &ctx, rolls, pity, &mut rng)` tallies real rolls. The
test suite checks that simulated frequencies match the exact values, using
chi-square tests for single-pick tables and per-item z-tests for nested
multi-pick tables. All tests use fixed seeds.

## CLI

```text
cargo install lootwright --features cli
```

```text
lootwright validate <FILE>
lootwright analyze  <FILE> --table <T> [--luck L] [--quantity-multiplier M] [--stat k=v]... [--tag t]... [--predicate name=bool]...
lootwright simulate <FILE> --table <T> [--rolls N] [--seed S] [--pity] [same options as analyze]
```

Real output from the bundled example (release build, Windows, i9-12900K):

```text
$ lootwright simulate examples/loot.ron --table boss_chest --rolls 100000 --stat level=35
table boss_chest: 100000 rolls, seed 0, luck 0, pity off

item                   expected   observed       z      exp qty    obs qty
gold_coin              100.000%   100.000%       -       85.000     84.927
quartz                  38.131%    38.283%   +0.99        0.763      0.765
amethyst                19.066%    19.086%   +0.16        0.191      0.191
sapphire                11.439%    11.525%   +0.85        0.114      0.115
ruby                     6.101%     6.018%   -1.10        0.061      0.060
diamond                  1.525%     1.425%   -2.59        0.015      0.014
boss_trophy             70.057%    70.234%   +1.22        0.701      0.702
enchanted_ring          50.455%    50.507%   +0.33        0.505      0.505
dragon_scale            42.230%    41.916%   -2.01        0.422      0.419
crown_of_ages            4.017%     3.997%   -0.33        0.040      0.040
void_blade               4.017%     4.046%   +0.46        0.040      0.040
(nothing at all)         0.000%     0.000%

1472190 rolls/s
```

`expected` is the exact chance that a roll drops the item. `z` is
`(observed - expected) / standard error`: with 11 items, a few values around
|2| are normal noise. Adding `--pity` keeps pity state across the simulated
rolls. The legendaries then rise from 4.0% to about 5.6%, and the CLI notes
that the exact column ignores pity:

```text
$ lootwright simulate examples/loot.ron --table boss_chest --rolls 100000 --stat level=35 --pity
...
crown_of_ages            4.017%     5.558%  +24.81        0.040      0.056
void_blade               4.017%     5.547%  +24.63        0.040      0.055
```

(Only the legendary rows of the second run are shown; the other rows shift down to make room.)

```text
$ lootwright analyze examples/loot.ron --table iron_chest --luck 1
table iron_chest (exact, one roll, no pity)

item                  drop chance   expected qty
silver_coin              100.000%         5.5000
iron_sword                59.270%         0.5927
iron_shield               59.270%         0.5927
health_potion             47.786%         0.7168
quartz                     8.095%         0.1619
amethyst                   8.095%         0.0810
sapphire                   9.714%         0.0971
ruby                       5.181%         0.0518
diamond                    2.590%         0.0259
desert_scarab              0.000%         0.0000
(nothing at all)           0.000%
```

(`desert_scarab` is 0% because no `--tag biome:desert` was given.)

The CLI uses `String` item ids and a `SimpleContext` built from `--stat` and
`--tag`. It cannot run your predicates; fix their results with
`--predicate name=true`.

## Determinism

With the same registry, the same `RollOptions` and predicates, the same seed
(`seeded_rng(seed)`, which is ChaCha8), the same `PityState`, and the same
sequence of calls, you get the same drops on every platform.

- lootwright only takes raw `u64` words from the RNG. It converts them to
  floats, ranges and weighted choices itself, so results do not depend on how
  `rand` implements distributions.
- The drop sequence for a given seed is **stable within a major version**.
  Any change to it is a breaking change, and a fixed-seed snapshot test
  enforces this.
- The RNG state (`LootRng`) and `PityState` both implement
  `Serialize`/`Deserialize`. Saving and restoring them resumes the exact same
  sequence, and this is also tested.
- Rolling through a cached `Roller` or a fresh one gives identical results.
- You can pass any `rand_core::Rng`. The guarantee only covers `LootRng`.

Things that change the sequence: editing tables (including entry order),
changing options, or rolling in a different order. Tables are keyed by name in
a sorted map, so the order of tables in the file does not matter.

## Bevy

Enable the `bevy` feature (it targets Bevy 0.20 with `default-features = false`,
so it needs no system libraries):

```rust
use bevy::prelude::*;
use lootwright::bevy::{LootPity, LootRolled, LootwrightPlugin, RollLoot};

App::new()
    .add_plugins(LootwrightPlugin::new(registry, /* seed */ 1234))
    .add_systems(Update, (open_chest, show_loot))
    .run();

fn open_chest(mut rolls: MessageWriter<RollLoot>, player: Single<Entity, With<Player>>) {
    rolls.write(RollLoot::new("boss_chest").by(*player));
}

fn show_loot(mut rolled: MessageReader<LootRolled<String>>) {
    for msg in rolled.read() {
        if let Ok(drops) = &msg.result { /* spawn items */ }
    }
}
```

The plugin inserts a `LootTables<I>` resource (the registry) and a
`LootRngResource` (seeded RNG). It also registers the `RollLoot` and
`LootRolled<I>` messages and a system in `Update` that handles requests in
order. If the requesting entity has a `LootPity` component, pity is applied and
updated on that component. Each request carries its own `SimpleContext` and
`RollOptions`. The plugin does not support predicates; for those, use a
`Roller` in your own system.

## Performance

Measured with `cargo bench` (Criterion, release, Windows 11, i9-12900K, one
roll per iteration, `u32` item ids, reused `Roller` and output buffer):

| Benchmark | Time per roll | Rolls/sec |
|---|---|---|
| flat table, 1000 entries, 1 pick | 73.5 ns | ~13.6 M |
| same, with `luck(0.5)` (cached alias table) | 84.2 ns | ~11.9 M |
| nested, 3 levels, 3 picks without replacement + guaranteed | 341 ns | ~2.9 M |
| 1000 entries that each have a condition | 18.0 µs | ~55 K |

Notes on these numbers:

- Weighted picks with replacement are O(1) (alias table). Alias tables are
  rebuilt only when the effective weights change.
- For tables without conditions, luck and multipliers are applied once per
  `Roller`.
- Conditional tables evaluate every entry's conditions on every roll, so they
  cost O(entries). That is the 18 µs row: 1000 `Min` conditions, each looking
  up a stat in a `BTreeMap`.
- Picks *without* replacement use a linear scan per pick, O(entries x picks).
- `LootRegistry::roll` builds a fresh `Roller` each call. That is fine for
  unconditioned tables at luck 0. Otherwise keep a `Roller` around.

## Limitations

- Exact analysis ignores pity, because pity depends on history; simulate with
  `--pity` instead. Without-replacement analysis can return `TooComplex` (see
  above).
- Pity counts only a table's direct picks, not drops from inside nested
  tables. There is one hard-pity guarantee per roll: the first pick.
- Impossible-condition detection is best-effort. Predicates are opaque.
- `picks` is capped at 1024 and `Binomial` n at 10 000. Binomial sampling is
  O(n).
- Item ids in the CLI are strings.
- The Bevy plugin is deliberately small: one global RNG, `SimpleContext` only,
  no asset loader.
- MSRV is Rust 1.88 for everything except the `bevy` feature, which follows
  Bevy 0.20's requirement (Rust 1.97.1 at the time of writing).

## Features

| Feature | Default | Enables |
|---|---|---|
| `serde` | yes | serde derives on all definition and state types, `RegistryDef` |
| `ron` / `json` / `toml` | yes | loaders and writers for each format |
| `cli` | no | the `lootwright` binary (clap) |
| `bevy` | no | `lootwright::bevy` plugin (Bevy 0.20) |

With `--no-default-features` the crate depends only on `rand_core`,
`rand_chacha` and `thiserror`.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or <http://opensource.org/licenses/MIT>)

at your option. Copyright (c) 2026 Charlie Ryan.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
