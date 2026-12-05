//! Exact probability computation and Monte Carlo simulation.

use std::collections::{BTreeMap, HashMap};

use crate::condition::{LootContext, Predicates};
use crate::error::{AnalysisError, RollError};
use crate::quantity::prob_zero_after_scale;
use crate::registry::{ItemId, LootRegistry, picks_pmf};
use crate::roll::{LootDrop, RollOptions};
use crate::table::EntryKind;

/// Upper bound on subset states explored for picks without replacement.
const MAX_STATES: usize = 200_000;
/// Upper bound on `states * tracked outcomes` work for picks without replacement.
const MAX_WORK: usize = 100_000_000;

/// Exact odds for one item.
#[derive(Debug, Clone, PartialEq)]
pub struct ItemOdds<I> {
    /// The item.
    pub item: I,
    /// Expected total quantity of this item per roll.
    pub expected_quantity: f64,
    /// Probability that a roll drops this item at least once.
    pub drop_chance: f64,
}

/// Exact results for one roll of a table, computed by
/// [`Roller::analyze`](crate::Roller::analyze).
///
/// Includes nested tables, conditions (evaluated against the given context),
/// luck, tier multipliers and the quantity multiplier. Pity is *not* included,
/// because it makes rolls depend on history.
///
/// Every item reachable from the table is listed, in the order first
/// encountered (depth-first through entries), including items whose chance is
/// zero under the given context.
///
/// ```
/// use lootwright::{Entry, LootRegistry, LootTable, Quantity};
///
/// let registry = LootRegistry::builder()
///     .table("gems", LootTable::new()
///         .entry(Entry::item("ruby").weight(1.0))
///         .entry(Entry::item("opal").weight(3.0)))
///     .table("chest", LootTable::new()
///         .picks(2)
///         .entry(Entry::table("gems").weight(1.0))
///         .entry(Entry::nothing().weight(1.0)))
///     .build()
///     .unwrap();
///
/// let a = registry.roller::<()>().analyze("chest", &()).unwrap();
/// let ruby = a.item(&"ruby").unwrap();
/// // Each pick: 1/2 gems * 1/4 ruby = 1/8. Two picks.
/// assert!((ruby.expected_quantity - 0.25).abs() < 1e-12);
/// assert!((ruby.drop_chance - (1.0 - (7.0f64 / 8.0).powi(2))).abs() < 1e-12);
/// assert!((a.empty_chance - 0.25).abs() < 1e-12);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis<I> {
    /// The analysed table.
    pub table: String,
    /// Per-item odds.
    pub items: Vec<ItemOdds<I>>,
    /// Probability that a roll drops nothing at all.
    pub empty_chance: f64,
}

impl<I: PartialEq> Analysis<I> {
    /// Odds for one item.
    pub fn item(&self, item: &I) -> Option<&ItemOdds<I>> {
        self.items.iter().find(|o| &o.item == item)
    }
}

/// Simulated tallies for one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulatedItem<I> {
    /// The item.
    pub item: I,
    /// Total quantity over all rolls.
    pub total_quantity: u64,
    /// Number of rolls that dropped this item at least once.
    pub rolls_with_item: u64,
}

/// Results of [`Roller::simulate`](crate::Roller::simulate).
#[derive(Debug, Clone)]
pub struct Simulation<I> {
    /// The simulated table.
    pub table: String,
    /// Number of rolls.
    pub rolls: u64,
    /// Per-item tallies, in order of first appearance.
    pub items: Vec<SimulatedItem<I>>,
    /// Number of rolls that dropped nothing.
    pub empty_rolls: u64,
    index: HashMap<I, usize>,
}

impl<I: ItemId> Simulation<I> {
    pub(crate) fn new(table: &str, rolls: u64) -> Self {
        Self {
            table: table.to_string(),
            rolls,
            items: Vec::new(),
            empty_rolls: 0,
            index: HashMap::new(),
        }
    }

    pub(crate) fn record(&mut self, drops: &[LootDrop<I>]) {
        if drops.is_empty() {
            self.empty_rolls += 1;
            return;
        }
        for (n, d) in drops.iter().enumerate() {
            let i = match self.index.get(&d.item) {
                Some(&i) => i,
                None => {
                    self.index.insert(d.item.clone(), self.items.len());
                    self.items.push(SimulatedItem {
                        item: d.item.clone(),
                        total_quantity: 0,
                        rolls_with_item: 0,
                    });
                    self.items.len() - 1
                }
            };
            self.items[i].total_quantity += u64::from(d.quantity);
            if !drops[..n].iter().any(|o| o.item == d.item) {
                self.items[i].rolls_with_item += 1;
            }
        }
    }

    /// Tallies for one item.
    pub fn item(&self, item: &I) -> Option<&SimulatedItem<I>> {
        self.index.get(item).map(|&i| &self.items[i])
    }

    /// Observed fraction of rolls that dropped `item`.
    pub fn drop_rate(&self, item: &I) -> f64 {
        if self.rolls == 0 {
            return 0.0;
        }
        self.item(item)
            .map_or(0.0, |s| s.rolls_with_item as f64 / self.rolls as f64)
    }

    /// Observed mean quantity of `item` per roll.
    pub fn mean_quantity(&self, item: &I) -> f64 {
        if self.rolls == 0 {
            return 0.0;
        }
        self.item(item)
            .map_or(0.0, |s| s.total_quantity as f64 / self.rolls as f64)
    }
}

/// Per-table results: expected quantity per item slot and the probability
/// that each slot is *absent* (last slot = "any item").
#[derive(Clone)]
struct Stats {
    expected: Vec<f64>,
    none: Vec<f64>,
}

/// How a single entry contributes.
enum Contribution {
    Item { slot: usize, mean: f64, p0: f64 },
    Table(usize),
    Nothing,
}

struct Analyzer<'a, I, C: ?Sized> {
    registry: &'a LootRegistry<I>,
    options: &'a RollOptions,
    predicates: &'a Predicates<C>,
    ctx: &'a C,
    slots: usize,
    item_slot: HashMap<I, usize>,
    memo: HashMap<usize, Stats>,
}

pub(crate) fn analyze<I: ItemId, C: LootContext + ?Sized>(
    registry: &LootRegistry<I>,
    options: &RollOptions,
    predicates: &Predicates<C>,
    table: &str,
    ctx: &C,
) -> Result<Analysis<I>, AnalysisError> {
    let root = registry.table_index(table)?;

    // Collect reachable items in depth-first order.
    let mut items: Vec<I> = Vec::new();
    let mut item_slot: HashMap<I, usize> = HashMap::new();
    let mut visited = vec![false; registry.tables.len()];
    // Explicit DFS preserving entry order.
    fn walk<I: ItemId>(
        reg: &LootRegistry<I>,
        t: usize,
        visited: &mut [bool],
        items: &mut Vec<I>,
        slots: &mut HashMap<I, usize>,
    ) {
        if visited[t] {
            return;
        }
        visited[t] = true;
        let ct = &reg.tables[t];
        for (ei, e) in ct.def.entries.iter().enumerate() {
            match &e.kind {
                EntryKind::Item(i) => {
                    if !slots.contains_key(i) {
                        slots.insert(i.clone(), items.len());
                        items.push(i.clone());
                    }
                }
                EntryKind::Table(_) => {
                    if let Some(n) = ct.nested[ei] {
                        walk(reg, n, visited, items, slots);
                    }
                }
                EntryKind::Nothing => {}
            }
        }
    }
    walk(registry, root, &mut visited, &mut items, &mut item_slot);

    let mut an = Analyzer {
        registry,
        options,
        predicates,
        ctx,
        slots: items.len() + 1,
        item_slot,
        memo: HashMap::new(),
    };
    let stats = an.table(root)?;
    let any = items.len();
    Ok(Analysis {
        table: table.to_string(),
        items: items
            .into_iter()
            .enumerate()
            .map(|(s, item)| ItemOdds {
                item,
                expected_quantity: stats.expected[s],
                // Quantities are non-negative, so a zero expectation means the
                // item can never drop; report an exact 0 rather than rounding noise.
                drop_chance: if stats.expected[s] == 0.0 {
                    0.0
                } else {
                    (1.0 - stats.none[s]).clamp(0.0, 1.0)
                },
            })
            .collect(),
        empty_chance: stats.none[any].clamp(0.0, 1.0),
    })
}

impl<I: ItemId, C: LootContext + ?Sized> Analyzer<'_, I, C> {
    fn eligible(&self, ti: usize, ei: usize) -> Result<bool, RollError> {
        let t = &self.registry.tables[ti];
        let e = &t.def.entries[ei];
        for c in &e.conditions {
            match c.eval(self.ctx, self.predicates) {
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

    fn contribution(&mut self, ti: usize, ei: usize) -> Result<Contribution, AnalysisError> {
        let t = &self.registry.tables[ti];
        let e = &t.def.entries[ei];
        Ok(match &e.kind {
            EntryKind::Item(i) => {
                let m = self.options.quantity_multiplier;
                Contribution::Item {
                    slot: self.item_slot[i],
                    mean: e.quantity.mean() * m,
                    p0: prob_zero_after_scale(&e.quantity, m),
                }
            }
            EntryKind::Table(_) => {
                let n = t.nested[ei].expect("validated");
                self.table(n)?;
                Contribution::Table(n)
            }
            EntryKind::Nothing => Contribution::Nothing,
        })
    }

    /// Add `scale * E[entry]` into `expected`.
    fn add_expected(&self, c: &Contribution, scale: f64, expected: &mut [f64]) {
        match c {
            Contribution::Item { slot, mean, .. } => expected[*slot] += scale * mean,
            Contribution::Table(n) => {
                for (dst, src) in expected.iter_mut().zip(&self.memo[n].expected) {
                    *dst += scale * src;
                }
            }
            Contribution::Nothing => {}
        }
    }

    /// Multiply `none` elementwise by the entry's absence probabilities.
    fn mul_none(&self, c: &Contribution, none: &mut [f64]) {
        match c {
            Contribution::Item { slot, p0, .. } => {
                none[*slot] *= p0;
                let any = none.len() - 1;
                none[any] *= p0;
            }
            Contribution::Table(n) => {
                for (dst, src) in none.iter_mut().zip(&self.memo[n].none) {
                    *dst *= src;
                }
            }
            Contribution::Nothing => {}
        }
    }

    /// Add `scale * N[entry]` into `acc`.
    fn add_none(&self, c: &Contribution, scale: f64, acc: &mut [f64]) {
        match c {
            Contribution::Item { slot, p0, .. } => {
                let any = acc.len() - 1;
                for (s, a) in acc.iter_mut().enumerate() {
                    *a += if s == *slot || s == any {
                        scale * p0
                    } else {
                        scale
                    };
                }
            }
            Contribution::Table(n) => {
                for (dst, src) in acc.iter_mut().zip(&self.memo[n].none) {
                    *dst += scale * src;
                }
            }
            Contribution::Nothing => {
                for a in acc.iter_mut() {
                    *a += scale;
                }
            }
        }
    }

    fn table(&mut self, ti: usize) -> Result<Stats, AnalysisError> {
        if let Some(s) = self.memo.get(&ti) {
            return Ok(s.clone());
        }
        let reg = self.registry;
        let t = &reg.tables[ti];
        let mut expected = vec![0.0; self.slots];
        let mut none = vec![1.0; self.slots];

        for &ei in &t.guaranteed {
            if self.eligible(ti, ei)? {
                let c = self.contribution(ti, ei)?;
                self.add_expected(&c, 1.0, &mut expected);
                self.mul_none(&c, &mut none);
            }
        }

        // Effective weights (no pity).
        let mut weights = Vec::with_capacity(t.weighted.len());
        for (wi, &ei) in t.weighted.iter().enumerate() {
            let mut w = t.base_weights[wi];
            if w > 0.0 && !self.eligible(ti, ei)? {
                w = 0.0;
            }
            w *= self
                .options
                .factor(t.ranks[wi], t.tier_names[ei].as_deref());
            weights.push(w);
        }
        let total: f64 = weights.iter().sum();

        if total > 0.0 {
            let pmf = picks_pmf(&t.def.picks);
            let kmax = pmf.iter().map(|(k, _)| *k).max().unwrap_or(0);
            let positive: Vec<usize> = (0..weights.len()).filter(|&i| weights[i] > 0.0).collect();
            let mut contribs = Vec::with_capacity(positive.len());
            for &wi in &positive {
                contribs.push(self.contribution(ti, t.weighted[wi])?);
            }

            if t.def.replacement || kmax <= 1 {
                // Independent picks.
                let mean_k: f64 = pmf.iter().map(|(k, p)| f64::from(*k) * p).sum();
                let mut pick_none = vec![0.0; self.slots];
                for (j, &wi) in positive.iter().enumerate() {
                    let p = weights[wi] / total;
                    self.add_expected(&contribs[j], mean_k * p, &mut expected);
                    self.add_none(&contribs[j], p, &mut pick_none);
                }
                for (s, n) in none.iter_mut().enumerate() {
                    let q = pick_none[s];
                    let pk: f64 = pmf.iter().map(|(k, p)| p * q.powi(*k as i32)).sum();
                    *n *= pk;
                }
            } else {
                self.without_replacement(
                    ti,
                    &positive,
                    &weights,
                    &contribs,
                    &pmf,
                    kmax,
                    &mut expected,
                    &mut none,
                )?;
            }
        }

        let stats = Stats { expected, none };
        self.memo.insert(ti, stats.clone());
        Ok(stats)
    }

    /// Exact computation for picks without replacement via a dynamic program
    /// over the set of entries picked so far.
    #[allow(clippy::too_many_arguments)]
    fn without_replacement(
        &self,
        ti: usize,
        positive: &[usize],
        weights: &[f64],
        contribs: &[Contribution],
        pmf: &[(u32, f64)],
        kmax: u32,
        expected: &mut [f64],
        none: &mut [f64],
    ) -> Result<(), AnalysisError> {
        let name = self.registry.tables[ti].name.to_string();
        let n = positive.len();
        if n > 128 {
            return Err(AnalysisError::TooComplex {
                table: name,
                reason: format!("{n} eligible entries picked without replacement (limit 128)"),
            });
        }
        let w: Vec<f64> = positive.iter().map(|&wi| weights[wi]).collect();
        let kmax = (kmax as usize).min(n);

        // levels[j] = distribution over picked sets after j picks.
        let mut levels: Vec<BTreeMap<u128, f64>> = Vec::with_capacity(kmax + 1);
        levels.push(BTreeMap::from([(0u128, 1.0)]));
        let mut states = 1usize;
        for j in 0..kmax {
            let mut next: BTreeMap<u128, f64> = BTreeMap::new();
            for (&set, &p) in &levels[j] {
                let remaining: f64 = (0..n)
                    .filter(|&i| set & (1u128 << i) == 0)
                    .map(|i| w[i])
                    .sum();
                for (i, wi) in w.iter().enumerate() {
                    if set & (1u128 << i) == 0 {
                        *next.entry(set | (1u128 << i)).or_insert(0.0) += p * wi / remaining;
                    }
                }
            }
            states += next.len();
            if states > MAX_STATES || states.saturating_mul(self.slots) > MAX_WORK {
                return Err(AnalysisError::TooComplex {
                    table: name,
                    reason: format!(
                        "more than {MAX_STATES} subset states for picks without replacement"
                    ),
                });
            }
            levels.push(next);
        }

        let mut acc_none = vec![0.0; self.slots];
        let mut prod = vec![0.0; self.slots];
        for &(k, pk) in pmf {
            if pk == 0.0 {
                continue;
            }
            let level = &levels[(k as usize).min(n)];
            for (&set, &ps) in level {
                let weight = pk * ps;
                prod.iter_mut().for_each(|x| *x = 1.0);
                for (i, c) in contribs.iter().enumerate() {
                    if set & (1u128 << i) != 0 {
                        self.add_expected(c, weight, expected);
                        self.mul_none(c, &mut prod);
                    }
                }
                for (a, p) in acc_none.iter_mut().zip(&prod) {
                    *a += weight * p;
                }
            }
        }
        for (n, a) in none.iter_mut().zip(&acc_none) {
            *n *= a;
        }
        Ok(())
    }
}
