//! Rolling tables.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::alias::AliasTable;
use crate::analysis::{Analysis, Simulation};
use crate::condition::{LootContext, Predicates};
use crate::error::{AnalysisError, RollError};
use crate::pity::PityState;
use crate::quantity::scale;
use crate::registry::{Compiled, ItemId, LootRegistry};
use crate::rng::{Rng, unit_f64};
use crate::table::EntryKind;

/// One dropped item stack.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct LootDrop<I> {
    /// The item.
    pub item: I,
    /// How many (always at least 1).
    pub quantity: u32,
    /// The entry's tier, if any.
    pub tier: Option<Arc<str>>,
    /// The table whose entry produced this drop (the innermost nested table).
    pub table: Arc<str>,
}

/// Modifiers applied to every roll made by a [`Roller`].
///
/// # Luck
///
/// Each non-guaranteed entry's weight is multiplied by `2^(luck * rank)`,
/// where `rank` is its tier's rank (0 for untiered entries and most "nothing"
/// entries). So `luck = 1.0` doubles the relative weight of a rank-1 entry,
/// quadruples a rank-2 entry, and so on; negative luck does the opposite.
/// `luck = 0.0` changes nothing.
///
/// # Tier multipliers
///
/// `tier_multipliers["rare"] = 2.0` doubles the weight of every entry in the
/// `rare` tier (applied after luck). Useful for events.
///
/// # Quantity multiplier
///
/// Every item quantity is multiplied by `quantity_multiplier` and rounded
/// stochastically: `q * m = 2.5` becomes 2 or 3 with equal chance, so the
/// expected quantity is exactly `q * m`. Results of 0 produce no drop.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct RollOptions {
    /// Shifts weight toward higher tier ranks.
    pub luck: f64,
    /// Multiplies item quantities.
    pub quantity_multiplier: f64,
    /// Per-tier weight multipliers.
    pub tier_multipliers: BTreeMap<String, f64>,
}

impl Default for RollOptions {
    fn default() -> Self {
        Self {
            luck: 0.0,
            quantity_multiplier: 1.0,
            tier_multipliers: BTreeMap::new(),
        }
    }
}

impl RollOptions {
    fn assert_valid(&self) {
        assert!(self.luck.is_finite(), "luck must be finite");
        assert!(
            self.quantity_multiplier.is_finite() && self.quantity_multiplier >= 0.0,
            "quantity_multiplier must be finite and >= 0"
        );
        for (t, m) in &self.tier_multipliers {
            assert!(
                m.is_finite() && *m >= 0.0,
                "tier multiplier for `{t}` must be finite and >= 0"
            );
        }
    }

    fn is_neutral(&self) -> bool {
        self.luck == 0.0 && self.tier_multipliers.values().all(|m| *m == 1.0)
    }

    /// The weight factor for an entry with this tier rank and name.
    pub(crate) fn factor(&self, rank: u32, tier: Option<&str>) -> f64 {
        let mut f = if self.luck == 0.0 || rank == 0 {
            1.0
        } else {
            (self.luck * f64::from(rank)).exp2()
        };
        if let Some(t) = tier
            && let Some(m) = self.tier_multipliers.get(t)
        {
            f *= m;
        }
        f
    }
}

#[derive(Debug, Clone)]
struct Cached {
    boost: f64,
    weights: Vec<f64>,
    alias: Option<AliasTable>,
}

/// Rolls tables from a [`LootRegistry`] with options, predicates and caching.
///
/// A `Roller` keeps one alias table per table whose effective weights differ
/// from the base weights (because of luck, tier multipliers, conditions or
/// soft pity), and only rebuilds it when those weights change. Keep a roller
/// around (for example one per player) to benefit from that.
///
/// `C` is your context type; it is usually inferred from the first roll.
///
/// ```
/// use lootwright::{Condition, Entry, LootRegistry, LootTable, SimpleContext, rng::seeded_rng};
///
/// let registry = LootRegistry::builder()
///     .tier("common", 0)
///     .tier("epic", 3)
///     .table(
///         "chest",
///         LootTable::new()
///             .entry(Entry::item("stick").weight(99.0).tier("common"))
///             .entry(Entry::item("night_blade").tier("epic").when(Condition::predicate("night"))),
///     )
///     .build()
///     .unwrap();
///
/// let mut roller = registry
///     .roller::<SimpleContext>()
///     .luck(0.5)
///     .predicate("night", |ctx: &SimpleContext| ctx.tags.contains("night"));
///
/// let ctx = SimpleContext::new().with_tag("night");
/// let mut rng = seeded_rng(3);
/// let drops = roller.roll("chest", &ctx, &mut rng).unwrap();
/// assert_eq!(drops.len(), 1);
/// ```
pub struct Roller<'r, I, C: ?Sized> {
    registry: &'r LootRegistry<I>,
    options: RollOptions,
    predicates: Predicates<C>,
    cache: Vec<Option<Cached>>,
    factors: Vec<Option<Vec<f64>>>,
    neutral: bool,
}

impl<I, C: ?Sized> std::fmt::Debug for Roller<'_, I, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Roller")
            .field("options", &self.options)
            .field("predicates", &self.predicates)
            .finish_non_exhaustive()
    }
}

impl<'r, I: ItemId, C: LootContext + ?Sized> Roller<'r, I, C> {
    /// A roller with default options and no predicates.
    pub fn new(registry: &'r LootRegistry<I>) -> Self {
        Self {
            registry,
            options: RollOptions::default(),
            predicates: Predicates::new(),
            cache: vec![None; registry.tables.len()],
            factors: vec![None; registry.tables.len()],
            neutral: true,
        }
    }

    /// The registry this roller rolls from.
    pub fn registry(&self) -> &'r LootRegistry<I> {
        self.registry
    }

    /// Current options.
    pub fn options(&self) -> &RollOptions {
        &self.options
    }

    /// Replace all options.
    ///
    /// # Panics
    ///
    /// If luck is not finite or a multiplier is negative or not finite.
    pub fn with_options(mut self, options: RollOptions) -> Self {
        self.set_options(options);
        self
    }

    /// Replace all options in place (invalidates cached alias tables).
    ///
    /// # Panics
    ///
    /// If luck is not finite or a multiplier is negative or not finite.
    pub fn set_options(&mut self, options: RollOptions) {
        options.assert_valid();
        self.neutral = options.is_neutral();
        self.options = options;
        self.cache.iter_mut().for_each(|c| *c = None);
        self.factors.iter_mut().for_each(|c| *c = None);
    }

    /// Set luck. See [`RollOptions`] for the math.
    ///
    /// # Panics
    ///
    /// If `luck` is not finite.
    pub fn luck(mut self, luck: f64) -> Self {
        let mut o = self.options.clone();
        o.luck = luck;
        self.set_options(o);
        self
    }

    /// Set the quantity multiplier.
    ///
    /// # Panics
    ///
    /// If `m` is negative or not finite.
    pub fn quantity_multiplier(mut self, m: f64) -> Self {
        let mut o = self.options.clone();
        o.quantity_multiplier = m;
        self.set_options(o);
        self
    }

    /// Multiply the weight of every entry in `tier` by `m`.
    ///
    /// # Panics
    ///
    /// If `m` is negative or not finite.
    pub fn tier_multiplier(mut self, tier: impl Into<String>, m: f64) -> Self {
        let mut o = self.options.clone();
        o.tier_multipliers.insert(tier.into(), m);
        self.set_options(o);
        self
    }

    /// Register a predicate for [`Condition::Predicate`](crate::Condition::Predicate).
    pub fn predicate(
        mut self,
        name: impl Into<String>,
        f: impl Fn(&C) -> bool + Send + Sync + 'static,
    ) -> Self {
        self.predicates.insert(name, f);
        self
    }

    /// Register a predicate in place.
    pub fn insert_predicate(
        &mut self,
        name: impl Into<String>,
        f: impl Fn(&C) -> bool + Send + Sync + 'static,
    ) {
        self.predicates.insert(name, f);
    }

    /// Predicates referenced by the registry that are not registered here.
    /// Rolling an entry that uses one fails with
    /// [`RollError::UnknownPredicate`].
    pub fn missing_predicates(&self) -> Vec<&'r str> {
        self.registry
            .predicate_names()
            .filter(|n| !self.predicates.contains(n))
            .collect()
    }

    /// Roll a table once, without pity.
    pub fn roll<R: Rng + ?Sized>(
        &mut self,
        table: &str,
        ctx: &C,
        rng: &mut R,
    ) -> Result<Vec<LootDrop<I>>, RollError> {
        let mut out = Vec::new();
        self.roll_into(table, ctx, None, rng, &mut out)?;
        Ok(out)
    }

    /// Roll a table once, applying and updating pity counters.
    pub fn roll_with_pity<R: Rng + ?Sized>(
        &mut self,
        table: &str,
        ctx: &C,
        pity: &mut PityState,
        rng: &mut R,
    ) -> Result<Vec<LootDrop<I>>, RollError> {
        let mut out = Vec::new();
        self.roll_into(table, ctx, Some(pity), rng, &mut out)?;
        Ok(out)
    }

    /// Roll a table once, appending drops to `out` (avoids allocating).
    ///
    /// On error, `out` may contain drops from the partial roll and the RNG
    /// and pity state may have advanced.
    pub fn roll_into<R: Rng + ?Sized>(
        &mut self,
        table: &str,
        ctx: &C,
        mut pity: Option<&mut PityState>,
        rng: &mut R,
        out: &mut Vec<LootDrop<I>>,
    ) -> Result<(), RollError> {
        let ti = self.registry.table_index(table)?;
        self.roll_table(ti, ctx, &mut pity, rng, out)
    }

    /// Compute exact drop chances and expected quantities for one roll of a
    /// table (no pity). See [`Analysis`].
    pub fn analyze(&self, table: &str, ctx: &C) -> Result<Analysis<I>, AnalysisError> {
        crate::analysis::analyze(self.registry, &self.options, &self.predicates, table, ctx)
    }

    /// Roll a table `rolls` times and tally the results.
    ///
    /// With `pity: Some(_)`, pity counters are applied and carried across the
    /// simulated rolls (the exact [`analyze`](Self::analyze) ignores pity).
    pub fn simulate<R: Rng + ?Sized>(
        &mut self,
        table: &str,
        ctx: &C,
        rolls: u64,
        mut pity: Option<&mut PityState>,
        rng: &mut R,
    ) -> Result<Simulation<I>, RollError> {
        let ti = self.registry.table_index(table)?;
        let mut sim = Simulation::new(table, rolls);
        let mut buf = Vec::new();
        for _ in 0..rolls {
            buf.clear();
            self.roll_table(ti, ctx, &mut pity, rng, &mut buf)?;
            sim.record(&buf);
        }
        Ok(sim)
    }

    pub(crate) fn eligible(&self, t: &Compiled<I>, ei: usize, ctx: &C) -> Result<bool, RollError> {
        let e = &t.def.entries[ei];
        for c in &e.conditions {
            match c.eval(ctx, &self.predicates) {
                Ok(true) => {}
                Ok(false) => return Ok(false),
                Err(name) => {
                    return Err(RollError::UnknownPredicate {
                        name,
                        path: format!("{}.{}", t.name, e.describe(ei)),
                    });
                }
            }
        }
        Ok(true)
    }

    fn factors(&mut self, ti: usize) -> &[f64] {
        let t = &self.registry.tables[ti];
        let opts = &self.options;
        self.factors[ti].get_or_insert_with(|| {
            t.weighted
                .iter()
                .enumerate()
                .map(|(wi, &ei)| opts.factor(t.ranks[wi], t.tier_names[ei].as_deref()))
                .collect()
        })
    }

    /// Ensure `self.cache[ti]` holds the alias table for the current effective
    /// weights. Returns `false` if the base alias table can be used instead.
    fn prepare(&mut self, ti: usize, ctx: &C, boost: f64) -> Result<bool, RollError> {
        let t: &'r Compiled<I> = &self.registry.tables[ti];
        if !t.conditional && self.neutral && boost == 1.0 {
            return Ok(false);
        }
        if !t.conditional
            && let Some(c) = &self.cache[ti]
            && c.boost == boost
        {
            return Ok(true);
        }
        let mut weights = Vec::with_capacity(t.weighted.len());
        for (wi, &ei) in t.weighted.iter().enumerate() {
            let mut w = t.base_weights[wi];
            if w > 0.0 && t.conditional && !self.eligible(t, ei, ctx)? {
                w = 0.0;
            }
            weights.push(w);
        }
        let factors = self.factors(ti);
        for (wi, w) in weights.iter_mut().enumerate() {
            *w *= factors[wi];
            if t.targets[wi] {
                *w *= boost;
            }
        }
        if let Some(c) = &mut self.cache[ti]
            && c.weights == weights
        {
            c.boost = boost;
            return Ok(true);
        }
        let alias = AliasTable::new(&weights).ok();
        self.cache[ti] = Some(Cached {
            boost,
            weights,
            alias,
        });
        Ok(true)
    }

    fn roll_table<R: Rng + ?Sized>(
        &mut self,
        ti: usize,
        ctx: &C,
        pity: &mut Option<&mut PityState>,
        rng: &mut R,
        out: &mut Vec<LootDrop<I>>,
    ) -> Result<(), RollError> {
        let t: &'r Compiled<I> = &self.registry.tables[ti];

        for &ei in &t.guaranteed {
            if self.eligible(t, ei, ctx)? {
                self.resolve(t, ei, ctx, pity, rng, out)?;
            }
        }
        if t.weighted.is_empty() {
            return Ok(());
        }

        let rule = match (t.def.pity.as_ref(), pity.is_some()) {
            (Some(r), true) => Some(r),
            _ => None,
        };
        let counter = t.pity_counter.as_deref().unwrap_or("");
        let misses = match (rule, pity.as_deref()) {
            (Some(_), Some(p)) => p.misses(counter),
            _ => 0,
        };
        let boost = rule.map_or(1.0, |r| r.boost(misses));
        let force = rule.is_some_and(|r| r.forces(misses));

        let k = t.def.picks.sample(rng);
        let mut hit = false;
        if k > 0 {
            let use_cache = self.prepare(ti, ctx, boost)?;
            // Take the cache out so we can recurse with `&mut self`. Tables
            // cannot (transitively) contain themselves, so nothing else needs it.
            let cached = if use_cache {
                self.cache[ti].take()
            } else {
                None
            };
            let weights: &[f64] = match &cached {
                Some(c) => &c.weights,
                None => &t.base_weights,
            };
            let alias = match &cached {
                Some(c) => c.alias.as_ref(),
                None => t.base_alias.as_ref(),
            };

            let result = (|| {
                if t.def.replacement {
                    for p in 0..k {
                        let wi = if p == 0 && force {
                            pick_linear(weights, Some(&t.targets), rng)
                                .or_else(|| alias.map(|a| a.sample(rng)))
                        } else {
                            alias.map(|a| a.sample(rng))
                        };
                        let Some(wi) = wi else { break };
                        hit |= t.targets[wi];
                        self.resolve(t, t.weighted[wi], ctx, pity, rng, out)?;
                    }
                } else {
                    let mut remaining = weights.to_vec();
                    for p in 0..k {
                        let wi = if p == 0 && force {
                            pick_linear(&remaining, Some(&t.targets), rng)
                                .or_else(|| pick_linear(&remaining, None, rng))
                        } else {
                            pick_linear(&remaining, None, rng)
                        };
                        let Some(wi) = wi else { break };
                        remaining[wi] = 0.0;
                        hit |= t.targets[wi];
                        self.resolve(t, t.weighted[wi], ctx, pity, rng, out)?;
                    }
                }
                Ok(())
            })();
            if let Some(c) = cached {
                self.cache[ti] = Some(c);
            }
            result?;
        }

        if rule.is_some()
            && let Some(p) = pity.as_deref_mut()
        {
            p.record(counter, hit);
        }
        Ok(())
    }

    fn resolve<R: Rng + ?Sized>(
        &mut self,
        t: &'r Compiled<I>,
        ei: usize,
        ctx: &C,
        pity: &mut Option<&mut PityState>,
        rng: &mut R,
        out: &mut Vec<LootDrop<I>>,
    ) -> Result<(), RollError> {
        let e = &t.def.entries[ei];
        match &e.kind {
            EntryKind::Item(item) => {
                let q = e.quantity.sample(rng);
                let q = scale(q, self.options.quantity_multiplier, rng);
                if q > 0 {
                    out.push(LootDrop {
                        item: item.clone(),
                        quantity: q,
                        tier: t.tier_names[ei].clone(),
                        table: t.name.clone(),
                    });
                }
            }
            EntryKind::Table(_) => {
                let nested = t.nested[ei].expect("validated table reference");
                self.roll_table(nested, ctx, pity, rng, out)?;
            }
            EntryKind::Nothing => {}
        }
        Ok(())
    }
}

/// Weighted pick by linear scan over `weights`, optionally restricted to
/// entries with `mask[i] == true`. Draws one unit float if anything is
/// eligible; returns `None` (drawing nothing) if the eligible total is zero.
fn pick_linear<R: Rng + ?Sized>(
    weights: &[f64],
    mask: Option<&[bool]>,
    rng: &mut R,
) -> Option<usize> {
    let ok = |i: usize| mask.is_none_or(|m| m[i]);
    let total: f64 = weights
        .iter()
        .enumerate()
        .filter(|(i, _)| ok(*i))
        .map(|(_, w)| *w)
        .sum();
    if total <= 0.0 {
        return None;
    }
    let mut x = unit_f64(rng) * total;
    let mut last = None;
    for (i, &w) in weights.iter().enumerate() {
        if w <= 0.0 || !ok(i) {
            continue;
        }
        last = Some(i);
        if x < w {
            return Some(i);
        }
        x -= w;
    }
    last
}
