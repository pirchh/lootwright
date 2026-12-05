//! # lootwright
//!
//! Data-driven, deterministic loot tables for games.
//!
//! * Define tables in RON, JSON or TOML (`serde` feature), or in code.
//! * Entries drop an item, roll a nested table, or drop nothing; with weights,
//!   quantity distributions, rarity tiers, guaranteed drops and "pick N with or
//!   without replacement".
//! * Gate entries on a [`LootContext`] (stats, tags, named predicates).
//! * Luck shifts weight toward rarer tiers; per-roll multipliers.
//! * Pity / bad-luck protection with a serializable [`PityState`].
//! * Deterministic: same seed + same state + same calls = same drops.
//! * Validation with descriptive paths; exact odds via [`Roller::analyze`] and
//!   Monte Carlo via [`Roller::simulate`].
//!
//! ```
//! use lootwright::{Condition, Entry, LootRegistry, LootTable, Quantity, SimpleContext};
//! use lootwright::rng::seeded_rng;
//!
//! let registry = LootRegistry::builder()
//!     .tier("common", 0)
//!     .tier("rare", 2)
//!     .table("gems", LootTable::new()
//!         .entry(Entry::item("ruby").weight(1.0).tier("rare"))
//!         .entry(Entry::item("quartz").weight(4.0).tier("common")))
//!     .table("chest", LootTable::new()
//!         .picks(Quantity::Uniform(1, 2))
//!         .entry(Entry::item("gold").guaranteed().quantity(10..=20))
//!         .entry(Entry::table("gems").weight(2.0))
//!         .entry(Entry::item("crown").weight(1.0).tier("rare")
//!             .when(Condition::min("level", 10.0)))
//!         .entry(Entry::nothing().weight(5.0)))
//!     .build()?;
//!
//! let player = SimpleContext::new().with_stat("level", 12.0);
//! let mut rng = seeded_rng(2024);
//! let mut roller = registry.roller().luck(0.25);
//! let drops = roller.roll("chest", &player, &mut rng)?;
//! assert!(drops.iter().any(|d| d.item == "gold"));
//!
//! let odds = roller.analyze("chest", &player)?;
//! let gold = odds.item(&"gold").unwrap();
//! assert_eq!(gold.drop_chance, 1.0);
//! assert_eq!(gold.expected_quantity, 15.0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! See the README for the file format, the luck and pity math, and the
//! determinism guarantees.
//!
//! ## Features
//!
//! | Feature | Default | Enables |
//! |---|---|---|
//! | `serde` | yes | `Serialize`/`Deserialize` on all definition and state types |
//! | `ron`, `json`, `toml` | yes | `LootRegistry::from_*_str`, `to_*_string`, `from_path` |
//! | `cli` | no | the `lootwright` binary |
//! | `bevy` | no | the `lootwright::bevy` plugin module |

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod alias;
pub mod analysis;
pub mod condition;
pub mod error;
pub mod pity;
pub mod quantity;
pub mod registry;
pub mod rng;
pub mod roll;
pub mod table;

#[cfg(feature = "serde")]
pub mod format;

#[cfg(feature = "bevy")]
pub mod bevy;

pub use analysis::{Analysis, ItemOdds, SimulatedItem, Simulation};
pub use condition::{Condition, LootContext, Predicates, SimpleContext};
#[cfg(feature = "serde")]
pub use error::LoadError;
pub use error::{AnalysisError, RollError, ValidationError, ValidationErrorKind, ValidationErrors};
#[cfg(feature = "serde")]
pub use format::RegistryDef;
pub use pity::{PityRule, PityState, PityTarget};
pub use quantity::Quantity;
pub use registry::{ItemId, LootRegistry, RegistryBuilder};
pub use rng::{LootRng, seeded_rng};
pub use roll::{LootDrop, RollOptions, Roller};
pub use table::{Entry, EntryKind, LootTable};
