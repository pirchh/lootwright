//! The validated, compiled collection of tables.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Debug;
use std::hash::Hash;
use std::sync::Arc;

use crate::alias::AliasTable;
use crate::condition::{LootContext, impossibility};
use crate::error::{RollError, ValidationError, ValidationErrorKind, ValidationErrors};
use crate::pity::PityTarget;
use crate::quantity::Quantity;
use crate::rng::Rng;
use crate::roll::{LootDrop, Roller};
use crate::table::{EntryKind, LootTable};

/// Largest number of picks a table may make per roll.
pub const MAX_PICKS: u32 = 1024;

/// Bounds required of item ids.
///
/// Blanket-implemented for every `Clone + Eq + Hash + Debug` type, so `String`,
/// `&'static str`, integers and your own enums all work.
pub trait ItemId: Clone + Eq + Hash + Debug {}
impl<T: Clone + Eq + Hash + Debug> ItemId for T {}

/// A set of named tables and rarity tiers, validated and ready to roll.
///
/// Build one in code with [`LootRegistry::builder`], or load one from RON,
/// JSON or TOML (with the `serde` feature) using
/// [`LootRegistry::from_ron_str`] and friends.
///
/// ```
/// use lootwright::{Entry, LootRegistry, LootTable, rng::seeded_rng};
///
/// let registry = LootRegistry::builder()
///     .tier("common", 0)
///     .tier("rare", 2)
///     .table(
///         "chest",
///         LootTable::new()
///             .entry(Entry::item("potion").weight(9.0).tier("common"))
///             .entry(Entry::item("crown").weight(1.0).tier("rare")),
///     )
///     .build()
///     .unwrap();
///
/// let mut rng = seeded_rng(42);
/// let drops = registry.roll("chest", &(), &mut rng).unwrap();
/// assert_eq!(drops.len(), 1);
/// ```
#[derive(Debug, Clone)]
pub struct LootRegistry<I> {
    pub(crate) tiers: BTreeMap<String, u32>,
    pub(crate) index: HashMap<String, usize>,
    pub(crate) tables: Vec<Compiled<I>>,
    pub(crate) predicate_names: BTreeSet<String>,
}

/// A table plus everything precomputed for fast rolling.
#[derive(Debug, Clone)]
pub(crate) struct Compiled<I> {
    pub name: Arc<str>,
    pub def: LootTable<I>,
    /// Indices (into `def.entries`) of guaranteed entries.
    pub guaranteed: Vec<usize>,
    /// Indices (into `def.entries`) of weighted entries.
    pub weighted: Vec<usize>,
    /// Base weight per weighted entry.
    pub base_weights: Vec<f64>,
    /// Tier rank per weighted entry (0 if untiered).
    pub ranks: Vec<u32>,
    /// Whether each weighted entry is a pity target.
    pub targets: Vec<bool>,
    /// Tier name per entry (all entries).
    pub tier_names: Vec<Option<Arc<str>>>,
    /// Nested table index per entry (all entries).
    pub nested: Vec<Option<usize>>,
    /// Alias table over `base_weights` (None if there are no weighted entries).
    pub base_alias: Option<AliasTable>,
    /// Whether any weighted entry has conditions.
    pub conditional: bool,
    /// Pity counter name, if the table has a pity rule.
    pub pity_counter: Option<String>,
}

/// Builder for [`LootRegistry`]; see [`LootRegistry::builder`].
#[derive(Debug, Clone)]
pub struct RegistryBuilder<I> {
    tiers: BTreeMap<String, u32>,
    tables: BTreeMap<String, LootTable<I>>,
}

impl<I> Default for RegistryBuilder<I> {
    fn default() -> Self {
        Self {
            tiers: BTreeMap::new(),
            tables: BTreeMap::new(),
        }
    }
}

impl<I: ItemId> RegistryBuilder<I> {
    /// Declare a rarity tier with a rank. Higher ranks are rarer; luck scales
    /// weights by `2^(luck * rank)`.
    pub fn tier(mut self, name: impl Into<String>, rank: u32) -> Self {
        self.tiers.insert(name.into(), rank);
        self
    }

    /// Add (or replace) a table.
    pub fn table(mut self, name: impl Into<String>, table: LootTable<I>) -> Self {
        self.tables.insert(name.into(), table);
        self
    }

    /// Validate and compile.
    pub fn build(self) -> Result<LootRegistry<I>, ValidationErrors> {
        LootRegistry::new(self.tiers, self.tables)
    }
}

impl<I: ItemId> LootRegistry<I> {
    /// Start building a registry in code.
    pub fn builder() -> RegistryBuilder<I> {
        RegistryBuilder::default()
    }

    /// Validate and compile a set of tiers and tables.
    ///
    /// All problems are collected and returned together, each with the path
    /// to the offending table, entry or field.
    pub fn new(
        tiers: BTreeMap<String, u32>,
        tables: BTreeMap<String, LootTable<I>>,
    ) -> Result<Self, ValidationErrors> {
        let mut errors = Vec::new();
        let index: HashMap<String, usize> = tables
            .keys()
            .enumerate()
            .map(|(i, k)| (k.clone(), i))
            .collect();
        let mut compiled = Vec::with_capacity(tables.len());
        let mut predicate_names = BTreeSet::new();

        for (name, def) in tables {
            let mut err = |path: String, kind| errors.push(ValidationError { path, kind });

            if let Err(reason) = def.picks.validate() {
                err(
                    format!("{name}.picks"),
                    ValidationErrorKind::InvalidQuantity(reason),
                );
            } else if def.picks.max_value() > MAX_PICKS {
                err(
                    format!("{name}.picks"),
                    ValidationErrorKind::InvalidQuantity(format!(
                        "picks may not exceed {MAX_PICKS}"
                    )),
                );
            }

            let mut guaranteed = Vec::new();
            let mut weighted = Vec::new();
            let mut tier_names = Vec::with_capacity(def.entries.len());
            let mut nested = Vec::with_capacity(def.entries.len());
            let mut labels = HashSet::new();
            let mut conditional = false;

            for (ei, e) in def.entries.iter().enumerate() {
                let path = format!("{name}.{}", e.describe(ei));
                if e.guaranteed {
                    guaranteed.push(ei);
                } else {
                    weighted.push(ei);
                    if !e.conditions.is_empty() {
                        conditional = true;
                    }
                    if !e.weight.is_finite() || e.weight < 0.0 {
                        err(
                            path.clone(),
                            ValidationErrorKind::InvalidWeight { weight: e.weight },
                        );
                    }
                }
                if matches!(e.kind, EntryKind::Item(_))
                    && let Err(reason) = e.quantity.validate()
                {
                    err(path.clone(), ValidationErrorKind::InvalidQuantity(reason));
                }
                match &e.tier {
                    Some(t) if !tiers.contains_key(t) => {
                        err(
                            path.clone(),
                            ValidationErrorKind::UnknownTier { tier: t.clone() },
                        );
                    }
                    _ => {}
                }
                tier_names.push(e.tier.as_deref().map(Arc::from));
                match &e.kind {
                    EntryKind::Table(t) => match index.get(t) {
                        Some(&i) => nested.push(Some(i)),
                        None => {
                            err(
                                path.clone(),
                                ValidationErrorKind::MissingTable { name: t.clone() },
                            );
                            nested.push(None);
                        }
                    },
                    _ => nested.push(None),
                }
                if let Some(reason) = impossibility(&e.conditions) {
                    err(
                        path.clone(),
                        ValidationErrorKind::ImpossibleCondition(reason),
                    );
                }
                if let Some(l) = &e.label
                    && !labels.insert(l.clone())
                {
                    err(path.clone(), ValidationErrorKind::DuplicateLabel(l.clone()));
                }
                let mut names = Vec::new();
                for c in &e.conditions {
                    c.predicate_names(&mut names);
                }
                predicate_names.extend(names.into_iter().map(str::to_string));
            }

            if def.entries.is_empty() {
                err(
                    name.clone(),
                    ValidationErrorKind::ZeroTotalWeight("table has no entries".into()),
                );
            }
            let base_weights: Vec<f64> = weighted
                .iter()
                .map(|&ei| {
                    let w = def.entries[ei].weight;
                    if w.is_finite() && w >= 0.0 { w } else { 0.0 }
                })
                .collect();
            let total: f64 = base_weights.iter().sum();
            if !weighted.is_empty() && total <= 0.0 {
                err(
                    name.clone(),
                    ValidationErrorKind::ZeroTotalWeight(
                        "total weight of non-guaranteed entries is zero".into(),
                    ),
                );
            }
            let base_alias = AliasTable::new(&base_weights).ok();

            let ranks: Vec<u32> = weighted
                .iter()
                .map(|&ei| {
                    def.entries[ei]
                        .tier
                        .as_ref()
                        .and_then(|t| tiers.get(t).copied())
                        .unwrap_or(0)
                })
                .collect();

            let mut targets = vec![false; weighted.len()];
            let mut pity_counter = None;
            if let Some(rule) = &def.pity {
                let ppath = format!("{name}.pity");
                pity_counter = Some(rule.counter.clone().unwrap_or_else(|| name.clone()));
                match &rule.target {
                    PityTarget::MinTier(t) => match tiers.get(t) {
                        Some(&min) => {
                            for (wi, &ei) in weighted.iter().enumerate() {
                                let e = &def.entries[ei];
                                targets[wi] = e
                                    .tier
                                    .as_ref()
                                    .and_then(|t| tiers.get(t))
                                    .is_some_and(|&r| r >= min);
                            }
                        }
                        None => err(
                            ppath.clone(),
                            ValidationErrorKind::UnknownTier { tier: t.clone() },
                        ),
                    },
                    PityTarget::Labels(ls) => {
                        for l in ls {
                            let found = def.entries.iter().any(|e| e.label.as_ref() == Some(l));
                            if !found {
                                err(
                                    ppath.clone(),
                                    ValidationErrorKind::InvalidPity(format!(
                                        "target label `{l}` does not match any entry"
                                    )),
                                );
                            }
                        }
                        for (wi, &ei) in weighted.iter().enumerate() {
                            targets[wi] = def.entries[ei]
                                .label
                                .as_ref()
                                .is_some_and(|l| ls.contains(l));
                        }
                    }
                }
                let any_target = targets
                    .iter()
                    .zip(&base_weights)
                    .any(|(t, w)| *t && *w > 0.0);
                if !any_target {
                    err(
                        ppath.clone(),
                        ValidationErrorKind::InvalidPity(
                            "no non-guaranteed entry with positive weight matches the target"
                                .into(),
                        ),
                    );
                }
                if rule.hard == Some(0) {
                    err(
                        ppath.clone(),
                        ValidationErrorKind::InvalidPity("`hard` must be at least 1".into()),
                    );
                }
                if !rule.soft_step.is_finite() || rule.soft_step < 0.0 {
                    err(
                        ppath.clone(),
                        ValidationErrorKind::InvalidPity(format!(
                            "`soft_step` {} must be finite and >= 0",
                            rule.soft_step
                        )),
                    );
                }
            }

            compiled.push(Compiled {
                name: Arc::from(name.as_str()),
                def,
                guaranteed,
                weighted,
                base_weights,
                ranks,
                targets,
                tier_names,
                nested,
                base_alias,
                conditional,
                pity_counter,
            });
        }

        find_cycles(&compiled, &mut errors);

        if errors.is_empty() {
            Ok(Self {
                tiers,
                index,
                tables: compiled,
                predicate_names,
            })
        } else {
            Err(ValidationErrors(errors))
        }
    }

    /// Roll a table once with default options and no pity.
    ///
    /// For luck, multipliers, predicates, pity, or to reuse cached alias
    /// tables across many rolls, use a [`Roller`].
    pub fn roll<C: LootContext + ?Sized, R: Rng + ?Sized>(
        &self,
        table: &str,
        ctx: &C,
        rng: &mut R,
    ) -> Result<Vec<LootDrop<I>>, RollError> {
        Roller::new(self).roll(table, ctx, rng)
    }

    /// Create a [`Roller`] for this registry.
    pub fn roller<C: LootContext + ?Sized>(&self) -> Roller<'_, I, C> {
        Roller::new(self)
    }
}

impl<I> LootRegistry<I> {
    /// Look up a table definition.
    pub fn table(&self, name: &str) -> Option<&LootTable<I>> {
        self.index.get(name).map(|&i| &self.tables[i].def)
    }

    /// Whether a table exists.
    pub fn contains(&self, name: &str) -> bool {
        self.index.contains_key(name)
    }

    /// Table names, sorted.
    pub fn table_names(&self) -> impl Iterator<Item = &str> {
        self.tables.iter().map(|t| &*t.name)
    }

    /// Declared tiers and their ranks.
    pub fn tiers(&self) -> &BTreeMap<String, u32> {
        &self.tiers
    }

    /// Rank of a tier.
    pub fn tier_rank(&self, tier: &str) -> Option<u32> {
        self.tiers.get(tier).copied()
    }

    /// Names of all predicates referenced by any condition, sorted.
    pub fn predicate_names(&self) -> impl Iterator<Item = &str> {
        self.predicate_names.iter().map(String::as_str)
    }

    /// Clone the definitions back out (for example to serialize them).
    pub fn to_definitions(&self) -> (BTreeMap<String, u32>, BTreeMap<String, LootTable<I>>)
    where
        I: Clone,
    {
        (
            self.tiers.clone(),
            self.tables
                .iter()
                .map(|t| (t.name.to_string(), t.def.clone()))
                .collect(),
        )
    }

    pub(crate) fn table_index(&self, name: &str) -> Result<usize, RollError> {
        self.index
            .get(name)
            .copied()
            .ok_or_else(|| RollError::UnknownTable(name.to_string()))
    }
}

fn find_cycles<I>(tables: &[Compiled<I>], errors: &mut Vec<ValidationError>) {
    #[derive(Clone, Copy, PartialEq)]
    enum Color {
        White,
        Grey,
        Black,
    }
    let mut color = vec![Color::White; tables.len()];
    let mut seen = HashSet::new();

    fn visit<I>(
        t: usize,
        tables: &[Compiled<I>],
        color: &mut [Color],
        stack: &mut Vec<usize>,
        seen: &mut HashSet<Vec<usize>>,
        errors: &mut Vec<ValidationError>,
    ) {
        color[t] = Color::Grey;
        stack.push(t);
        let mut children: Vec<usize> = tables[t].nested.iter().flatten().copied().collect();
        children.dedup();
        for c in children {
            match color[c] {
                Color::White => visit(c, tables, color, stack, seen, errors),
                Color::Grey => {
                    let start = stack.iter().position(|&x| x == c).unwrap_or(0);
                    let mut cyc: Vec<usize> = stack[start..].to_vec();
                    // Canonical rotation so each cycle is reported once.
                    let min_pos = cyc
                        .iter()
                        .enumerate()
                        .min_by_key(|(_, x)| **x)
                        .map(|(i, _)| i)
                        .unwrap_or(0);
                    cyc.rotate_left(min_pos);
                    if seen.insert(cyc.clone()) {
                        let mut names: Vec<String> =
                            cyc.iter().map(|&i| tables[i].name.to_string()).collect();
                        names.push(names[0].clone());
                        errors.push(ValidationError {
                            path: names[0].clone(),
                            kind: ValidationErrorKind::Cycle { cycle: names },
                        });
                    }
                }
                Color::Black => {}
            }
        }
        stack.pop();
        color[t] = Color::Black;
    }

    for t in 0..tables.len() {
        if color[t] == Color::White {
            let mut stack = Vec::new();
            visit(t, tables, &mut color, &mut stack, &mut seen, errors);
        }
    }
}

/// Picks distribution helper used by analysis.
pub(crate) fn picks_pmf(q: &Quantity) -> Vec<(u32, f64)> {
    let mut out = Vec::new();
    q.for_each_pmf_upto(MAX_PICKS, |k, p| out.push((k, p)));
    out
}
