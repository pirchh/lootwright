//! Pity (bad-luck protection).
//!
//! A [`PityRule`] on a table names a set of *target* entries (by minimum tier
//! or by label). A per-player [`PityState`] counts consecutive rolls of that
//! table that did not pick a target.
//!
//! With `m` consecutive misses recorded before a roll:
//!
//! * **Soft pity.** If `soft_start = Some(s)` and `m >= s`, every target
//!   entry's weight is multiplied by `1 + soft_step * (m - s + 1)`.
//!   For example `soft_start: 10, soft_step: 0.5` gives x1.5 on the roll after
//!   10 misses, x2.0 after 11, x2.5 after 12, and so on.
//! * **Hard pity.** If `hard = Some(h)` and `m + 1 >= h`, the first pick of the
//!   roll is drawn only from eligible target entries (by their weights). So a
//!   target is guaranteed at least once every `h` rolls, provided a target is
//!   eligible under the current conditions.
//!
//! After the roll the counter resets to 0 if any pick of this table's own
//! entries was a target, otherwise it increments. Guaranteed entries never
//! count, and drops from nested tables do not count either: to pity something
//! inside a nested table, label (or tier) the table-reference entry itself.
//!
//! Pity applies to every table with a rule that is rolled while a
//! `PityState` is supplied, including tables reached through nesting.

use std::collections::BTreeMap;

/// Which entries count as a pity "hit".
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PityTarget {
    /// Entries whose tier rank is at least that of the named tier.
    MinTier(String),
    /// Entries whose `label` is in the list.
    Labels(Vec<String>),
}

/// Bad-luck protection settings for one table. See the [module docs](self).
///
/// ```
/// use lootwright::{PityRule, PityTarget};
///
/// let rule = PityRule::new(PityTarget::MinTier("legendary".into()))
///     .soft(10, 0.5)
///     .hard(30);
/// assert_eq!(rule.boost(9), 1.0);
/// assert_eq!(rule.boost(10), 1.5);
/// assert_eq!(rule.boost(12), 2.5);
/// assert!(!rule.forces(28));
/// assert!(rule.forces(29));
/// ```
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
pub struct PityRule {
    /// Counter name in [`PityState`]. Defaults to the table's name, so tables
    /// can share a counter by naming it explicitly.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub counter: Option<String>,
    /// Which entries count as a hit.
    pub target: PityTarget,
    /// Misses after which soft pity starts boosting target weights.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub soft_start: Option<u32>,
    /// Extra weight multiplier added per miss once soft pity is active.
    #[cfg_attr(feature = "serde", serde(default))]
    pub soft_step: f64,
    /// A target is forced on the `hard`-th consecutive roll without one.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub hard: Option<u32>,
}

impl PityRule {
    /// A rule with no soft or hard pity yet.
    pub fn new(target: PityTarget) -> Self {
        Self {
            counter: None,
            target,
            soft_start: None,
            soft_step: 0.0,
            hard: None,
        }
    }

    /// Enable soft pity.
    pub fn soft(mut self, start: u32, step: f64) -> Self {
        self.soft_start = Some(start);
        self.soft_step = step;
        self
    }

    /// Enable hard pity: guarantee a target every `n` rolls.
    pub fn hard(mut self, n: u32) -> Self {
        self.hard = Some(n);
        self
    }

    /// Use a named counter instead of the table name.
    pub fn counter(mut self, name: impl Into<String>) -> Self {
        self.counter = Some(name.into());
        self
    }

    /// Weight multiplier applied to targets after `misses` consecutive misses.
    pub fn boost(&self, misses: u32) -> f64 {
        match self.soft_start {
            Some(s) if misses >= s => 1.0 + self.soft_step * f64::from(misses - s + 1),
            _ => 1.0,
        }
    }

    /// Whether the next roll forces a target after `misses` consecutive misses.
    pub fn forces(&self, misses: u32) -> bool {
        self.hard.is_some_and(|h| misses.saturating_add(1) >= h)
    }
}

/// Per-player pity counters. Serializable so it can live in a save file.
///
/// ```
/// use lootwright::PityState;
///
/// let mut state = PityState::new();
/// assert_eq!(state.misses("boss"), 0);
/// state.set_misses("boss", 3);
/// assert_eq!(state.misses("boss"), 3);
/// state.reset("boss");
/// assert_eq!(state.misses("boss"), 0);
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(transparent))]
pub struct PityState {
    counters: BTreeMap<String, u32>,
}

impl PityState {
    /// No counters.
    pub fn new() -> Self {
        Self::default()
    }

    /// Consecutive misses recorded for a counter.
    pub fn misses(&self, counter: &str) -> u32 {
        self.counters.get(counter).copied().unwrap_or(0)
    }

    /// Overwrite a counter.
    pub fn set_misses(&mut self, counter: impl Into<String>, misses: u32) {
        self.counters.insert(counter.into(), misses);
    }

    /// Reset a counter to zero.
    pub fn reset(&mut self, counter: &str) {
        self.counters.remove(counter);
    }

    /// Iterate over all non-zero counters.
    pub fn iter(&self) -> impl Iterator<Item = (&str, u32)> {
        self.counters.iter().map(|(k, v)| (k.as_str(), *v))
    }

    pub(crate) fn record(&mut self, counter: &str, hit: bool) {
        if hit {
            self.counters.remove(counter);
        } else {
            let c = self.counters.entry(counter.to_string()).or_insert(0);
            *c = c.saturating_add(1);
        }
    }
}
