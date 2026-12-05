//! Table and entry definitions (the data you write in RON/JSON/TOML or build in code).

use crate::condition::Condition;
use crate::pity::PityRule;
use crate::quantity::Quantity;

/// What an entry produces when it is picked.
#[derive(Debug, Clone, PartialEq)]
pub enum EntryKind<I> {
    /// Drop an item (with the entry's quantity).
    Item(I),
    /// Roll another table by name, once per pick. The entry's quantity is
    /// ignored for table references.
    Table(String),
    /// Drop nothing. Useful as a weighted "miss".
    Nothing,
}

/// One line of a loot table.
///
/// In data files an entry is a struct with optional fields. Exactly one of
/// `item` / `table` may be set; if neither is set the entry is a "nothing"
/// entry.
///
/// | Field | Default | Meaning |
/// |---|---|---|
/// | `item` | - | item id to drop |
/// | `table` | - | name of a nested table to roll |
/// | `weight` | `1.0` | relative weight among the table's non-guaranteed entries |
/// | `quantity` | `Fixed(1)` | stack size distribution (items only) |
/// | `tier` | none | rarity tier name; used by luck, tier multipliers and pity |
/// | `conditions` | `[]` | all must hold for the entry to be eligible |
/// | `guaranteed` | `false` | always dropped (if eligible), in addition to the picks |
/// | `label` | none | name used by pity targets and in error paths |
///
/// ```
/// use lootwright::{Condition, Entry, Quantity};
///
/// let e: Entry<&str> = Entry::item("ruby")
///     .weight(5.0)
///     .quantity(Quantity::Uniform(1, 2))
///     .tier("rare")
///     .when(Condition::min("level", 10.0));
/// assert_eq!(e.weight, 5.0);
/// ```
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(
    feature = "serde",
    serde(
        try_from = "crate::format::EntryDef<I>",
        into = "crate::format::EntryDef<I>",
        bound(
            serialize = "I: serde::Serialize + Clone",
            deserialize = "I: serde::Deserialize<'de>"
        )
    )
)]
pub struct Entry<I> {
    /// What the entry produces.
    pub kind: EntryKind<I>,
    /// Relative weight (ignored for guaranteed entries).
    pub weight: f64,
    /// Quantity distribution (items only).
    pub quantity: Quantity,
    /// Rarity tier name.
    pub tier: Option<String>,
    /// Conditions that must all hold.
    pub conditions: Vec<Condition>,
    /// Always dropped instead of competing in the weighted picks.
    pub guaranteed: bool,
    /// Optional name for pity targeting and diagnostics.
    pub label: Option<String>,
}

impl<I> Entry<I> {
    fn with_kind(kind: EntryKind<I>) -> Self {
        Self {
            kind,
            weight: 1.0,
            quantity: Quantity::Fixed(1),
            tier: None,
            conditions: Vec::new(),
            guaranteed: false,
            label: None,
        }
    }

    /// An entry that drops `item`.
    pub fn item(item: I) -> Self {
        Self::with_kind(EntryKind::Item(item))
    }

    /// An entry that rolls the table named `name`.
    pub fn table(name: impl Into<String>) -> Self {
        Self::with_kind(EntryKind::Table(name.into()))
    }

    /// An entry that drops nothing.
    pub fn nothing() -> Self {
        Self::with_kind(EntryKind::Nothing)
    }

    /// Set the weight.
    pub fn weight(mut self, weight: f64) -> Self {
        self.weight = weight;
        self
    }

    /// Set the quantity distribution.
    pub fn quantity(mut self, quantity: impl Into<Quantity>) -> Self {
        self.quantity = quantity.into();
        self
    }

    /// Set the rarity tier.
    pub fn tier(mut self, tier: impl Into<String>) -> Self {
        self.tier = Some(tier.into());
        self
    }

    /// Add a condition (all conditions must hold).
    pub fn when(mut self, condition: Condition) -> Self {
        self.conditions.push(condition);
        self
    }

    /// Make this entry guaranteed.
    pub fn guaranteed(mut self) -> Self {
        self.guaranteed = true;
        self
    }

    /// Set the label.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// A short human-readable description used in error paths.
    pub(crate) fn describe(&self, index: usize) -> String
    where
        I: std::fmt::Debug,
    {
        match (&self.label, &self.kind) {
            (Some(l), _) => format!("entries[{index}] ({l})"),
            (None, EntryKind::Item(i)) => format!("entries[{index}] (item {i:?})"),
            (None, EntryKind::Table(t)) => format!("entries[{index}] (table {t:?})"),
            (None, EntryKind::Nothing) => format!("entries[{index}] (nothing)"),
        }
    }
}

/// A loot table: guaranteed entries plus a number of weighted picks.
///
/// Rolling a table:
///
/// 1. Every eligible `guaranteed` entry is resolved, in order.
/// 2. `picks` is sampled to get `k`, then `k` entries are drawn from the
///    eligible non-guaranteed entries by weight, with or without replacement.
/// 3. Picked items drop with their sampled quantity; picked table references
///    roll the nested table once; `nothing` entries drop nothing.
///
/// | Field | Default | Meaning |
/// |---|---|---|
/// | `picks` | `Fixed(1)` | how many weighted picks per roll |
/// | `replacement` | `true` | whether one entry can be picked more than once per roll |
/// | `pity` | none | bad-luck protection, see [`PityRule`] |
/// | `entries` | `[]` | the entries |
///
/// ```
/// use lootwright::{Entry, LootTable, Quantity};
///
/// let table: LootTable<&str> = LootTable::new()
///     .picks(Quantity::Uniform(1, 3))
///     .without_replacement()
///     .entry(Entry::item("gold").guaranteed().quantity(10..=20))
///     .entry(Entry::item("sword").weight(1.0))
///     .entry(Entry::item("shield").weight(2.0))
///     .entry(Entry::nothing().weight(7.0));
/// assert_eq!(table.entries.len(), 4);
/// ```
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
#[cfg_attr(
    feature = "serde",
    serde(bound(
        serialize = "I: serde::Serialize + Clone",
        deserialize = "I: serde::Deserialize<'de>"
    ))
)]
pub struct LootTable<I> {
    /// How many weighted picks to make per roll.
    #[cfg_attr(feature = "serde", serde(default))]
    pub picks: Quantity,
    /// Whether picks are made with replacement.
    #[cfg_attr(feature = "serde", serde(default = "crate::format::default_true"))]
    pub replacement: bool,
    /// Optional bad-luck protection.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub pity: Option<PityRule>,
    /// The entries.
    #[cfg_attr(feature = "serde", serde(default))]
    pub entries: Vec<Entry<I>>,
}

impl<I> Default for LootTable<I> {
    fn default() -> Self {
        Self {
            picks: Quantity::Fixed(1),
            replacement: true,
            pity: None,
            entries: Vec::new(),
        }
    }
}

impl<I> LootTable<I> {
    /// An empty table with one pick, with replacement, no pity.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the number of picks.
    pub fn picks(mut self, picks: impl Into<Quantity>) -> Self {
        self.picks = picks.into();
        self
    }

    /// Pick without replacement.
    pub fn without_replacement(mut self) -> Self {
        self.replacement = false;
        self
    }

    /// Set the pity rule.
    pub fn pity(mut self, rule: PityRule) -> Self {
        self.pity = Some(rule);
        self
    }

    /// Append an entry.
    pub fn entry(mut self, entry: Entry<I>) -> Self {
        self.entries.push(entry);
        self
    }
}
