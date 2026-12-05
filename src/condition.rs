//! Conditions that gate entries on the rolling context.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;

/// Information about whoever (or whatever) is rolling for loot.
///
/// Implement this for your own player/world type. Both methods have defaults,
/// so you only implement what your conditions use. A stat that returns `None`
/// makes every `Min`/`Max` condition on it fail.
///
/// ```
/// use lootwright::LootContext;
///
/// struct Player { level: u32, zone: &'static str }
///
/// impl LootContext for Player {
///     fn stat(&self, name: &str) -> Option<f64> {
///         match name {
///             "level" => Some(self.level as f64),
///             _ => None,
///         }
///     }
///     fn has_tag(&self, tag: &str) -> bool {
///         tag == self.zone
///     }
/// }
/// ```
pub trait LootContext {
    /// A numeric stat such as `"level"` or `"luck"`.
    fn stat(&self, name: &str) -> Option<f64> {
        let _ = name;
        None
    }

    /// Whether a tag such as `"biome:desert"` or `"hardcore"` applies.
    fn has_tag(&self, tag: &str) -> bool {
        let _ = tag;
        false
    }
}

/// The empty context: no stats, no tags.
impl LootContext for () {}

impl<T: LootContext + ?Sized> LootContext for &T {
    fn stat(&self, name: &str) -> Option<f64> {
        (**self).stat(name)
    }
    fn has_tag(&self, tag: &str) -> bool {
        (**self).has_tag(tag)
    }
}

/// A ready-made [`LootContext`] backed by a map of stats and a set of tags.
///
/// ```
/// use lootwright::{LootContext, SimpleContext};
///
/// let ctx = SimpleContext::new().with_stat("level", 12.0).with_tag("biome:desert");
/// assert_eq!(ctx.stat("level"), Some(12.0));
/// assert!(ctx.has_tag("biome:desert"));
/// ```
#[derive(Debug, Clone, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct SimpleContext {
    /// Numeric stats.
    pub stats: BTreeMap<String, f64>,
    /// Tags.
    pub tags: BTreeSet<String>,
}

impl SimpleContext {
    /// An empty context.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder: set a stat.
    pub fn with_stat(mut self, name: impl Into<String>, value: f64) -> Self {
        self.stats.insert(name.into(), value);
        self
    }

    /// Builder: add a tag.
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.tags.insert(tag.into());
        self
    }
}

impl LootContext for SimpleContext {
    fn stat(&self, name: &str) -> Option<f64> {
        self.stats.get(name).copied()
    }
    fn has_tag(&self, tag: &str) -> bool {
        self.tags.contains(tag)
    }
}

/// A condition on the [`LootContext`].
///
/// An entry with several conditions is only eligible when *all* of them hold.
///
/// In RON: `Min("level", 20)`, `HasTag("biome:desert")`,
/// `Any([HasTag("a"), Not(HasTag("b"))])`, `Predicate("is_night")`.
/// In JSON: `{"Min": ["level", 20]}`; in TOML: `{ Min = ["level", 20] }`.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Condition {
    /// `stat >= value`. Fails if the stat is missing.
    Min(String, f64),
    /// `stat <= value`. Fails if the stat is missing.
    Max(String, f64),
    /// The context has this tag.
    HasTag(String),
    /// A named callback registered with
    /// [`Roller::predicate`](crate::Roller::predicate).
    Predicate(String),
    /// All of the inner conditions hold (true when empty).
    All(Vec<Condition>),
    /// At least one inner condition holds (false when empty).
    Any(Vec<Condition>),
    /// The inner condition does not hold.
    Not(Box<Condition>),
}

impl Condition {
    /// Shorthand for [`Condition::Min`].
    pub fn min(stat: impl Into<String>, value: f64) -> Self {
        Condition::Min(stat.into(), value)
    }
    /// Shorthand for [`Condition::Max`].
    pub fn max(stat: impl Into<String>, value: f64) -> Self {
        Condition::Max(stat.into(), value)
    }
    /// Shorthand for [`Condition::HasTag`].
    pub fn has_tag(tag: impl Into<String>) -> Self {
        Condition::HasTag(tag.into())
    }
    /// Shorthand for [`Condition::Predicate`].
    pub fn predicate(name: impl Into<String>) -> Self {
        Condition::Predicate(name.into())
    }
    /// Shorthand for [`Condition::Not`].
    #[allow(clippy::should_implement_trait)]
    pub fn not(inner: Condition) -> Self {
        Condition::Not(Box::new(inner))
    }

    /// Evaluate against a context. Returns `Err(name)` if a predicate is not
    /// registered.
    pub fn eval<C: LootContext + ?Sized>(
        &self,
        ctx: &C,
        predicates: &Predicates<C>,
    ) -> Result<bool, String> {
        Ok(match self {
            Condition::Min(stat, v) => ctx.stat(stat).is_some_and(|s| s >= *v),
            Condition::Max(stat, v) => ctx.stat(stat).is_some_and(|s| s <= *v),
            Condition::HasTag(tag) => ctx.has_tag(tag),
            Condition::Predicate(name) => match predicates.get(name) {
                Some(f) => f(ctx),
                None => return Err(name.clone()),
            },
            Condition::All(cs) => {
                for c in cs {
                    if !c.eval(ctx, predicates)? {
                        return Ok(false);
                    }
                }
                true
            }
            Condition::Any(cs) => {
                for c in cs {
                    if c.eval(ctx, predicates)? {
                        return Ok(true);
                    }
                }
                false
            }
            Condition::Not(c) => !c.eval(ctx, predicates)?,
        })
    }

    /// Visit every predicate name referenced by this condition.
    pub(crate) fn predicate_names<'a>(&'a self, out: &mut Vec<&'a str>) {
        match self {
            Condition::Predicate(n) => out.push(n),
            Condition::All(cs) | Condition::Any(cs) => {
                for c in cs {
                    c.predicate_names(out);
                }
            }
            Condition::Not(c) => c.predicate_names(out),
            _ => {}
        }
    }
}

/// Static check for conditions that can never all hold at once.
///
/// This is deliberately conservative: it only reports contradictions it can
/// prove (contradictory bounds on one stat, requiring and forbidding the same
/// tag, an empty `Any`, an `Any` whose every branch is impossible). It never
/// rejects a satisfiable set.
pub(crate) fn impossibility(conditions: &[Condition]) -> Option<String> {
    let mut lits = Vec::new();
    for c in conditions {
        if let Some(reason) = flatten(c, false, &mut lits) {
            return Some(reason);
        }
    }

    // stat -> (lower bound, inclusive), (upper bound, inclusive)
    let mut lower: HashMap<&str, (f64, bool)> = HashMap::new();
    let mut upper: HashMap<&str, (f64, bool)> = HashMap::new();
    let mut tags_yes: BTreeSet<&str> = BTreeSet::new();
    let mut tags_no: BTreeSet<&str> = BTreeSet::new();
    for lit in &lits {
        match lit {
            Lit::Lower(s, v, inc) => {
                let e = lower.entry(s).or_insert((*v, *inc));
                if *v > e.0 || (*v == e.0 && !*inc) {
                    *e = (*v, *inc);
                }
            }
            Lit::Upper(s, v, inc) => {
                let e = upper.entry(s).or_insert((*v, *inc));
                if *v < e.0 || (*v == e.0 && !*inc) {
                    *e = (*v, *inc);
                }
            }
            Lit::Tag(t, true) => {
                tags_yes.insert(t);
            }
            Lit::Tag(t, false) => {
                tags_no.insert(t);
            }
        }
    }
    let mut stats: Vec<&&str> = lower.keys().collect();
    stats.sort();
    for s in stats {
        if let (Some(&(lo, lo_inc)), Some(&(hi, hi_inc))) = (lower.get(*s), upper.get(*s))
            && (lo > hi || (lo == hi && !(lo_inc && hi_inc)))
        {
            return Some(format!(
                "stat `{s}` must be {} {lo} and {} {hi}",
                if lo_inc { ">=" } else { ">" },
                if hi_inc { "<=" } else { "<" },
            ));
        }
    }
    if let Some(t) = tags_yes.intersection(&tags_no).next() {
        return Some(format!("tag `{t}` is both required and forbidden"));
    }
    None
}

enum Lit<'a> {
    Lower(&'a str, f64, bool),
    Upper(&'a str, f64, bool),
    Tag(&'a str, bool),
}

/// Flatten a condition into conjunctive literals where possible. Returns
/// `Some(reason)` if a sub-part is provably impossible on its own.
fn flatten<'a>(c: &'a Condition, negated: bool, out: &mut Vec<Lit<'a>>) -> Option<String> {
    match (c, negated) {
        (Condition::Min(s, v), false) => out.push(Lit::Lower(s, *v, true)),
        (Condition::Min(s, v), true) => out.push(Lit::Upper(s, *v, false)),
        (Condition::Max(s, v), false) => out.push(Lit::Upper(s, *v, true)),
        (Condition::Max(s, v), true) => out.push(Lit::Lower(s, *v, false)),
        (Condition::HasTag(t), neg) => out.push(Lit::Tag(t, !neg)),
        (Condition::Predicate(_), _) => {}
        (Condition::Not(inner), neg) => return flatten(inner, !neg, out),
        (Condition::All(cs), false) => {
            for c in cs {
                if let Some(r) = flatten(c, false, out) {
                    return Some(r);
                }
            }
        }
        (Condition::Any(cs), false) => {
            if cs.is_empty() {
                return Some("`Any([])` can never be true".to_string());
            }
            if cs
                .iter()
                .all(|c| impossibility(std::slice::from_ref(c)).is_some())
            {
                return Some("every branch of `Any` is impossible".to_string());
            }
        }
        // Not(All([])) is impossible; other negated compound forms are
        // disjunctions we do not analyse.
        (Condition::All(cs), true) if cs.is_empty() => {
            return Some("`Not(All([]))` can never be true".to_string());
        }
        (Condition::All(_), true) => {}
        // Not(Any(xs)) == All(Not(x) for x in xs)
        (Condition::Any(cs), true) => {
            for c in cs {
                if let Some(r) = flatten(c, true, out) {
                    return Some(r);
                }
            }
        }
    }
    None
}

/// A named predicate callback.
pub type PredicateFn<C> = Box<dyn Fn(&C) -> bool + Send + Sync>;

/// Named callbacks for [`Condition::Predicate`].
///
/// `C` is your context type; callbacks get full access to it, not just to
/// stats and tags.
pub struct Predicates<C: ?Sized> {
    map: HashMap<String, PredicateFn<C>>,
}

impl<C: ?Sized> Default for Predicates<C> {
    fn default() -> Self {
        Self {
            map: HashMap::new(),
        }
    }
}

impl<C: ?Sized> fmt::Debug for Predicates<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut names: Vec<&String> = self.map.keys().collect();
        names.sort();
        f.debug_struct("Predicates").field("names", &names).finish()
    }
}

impl<C: ?Sized> Predicates<C> {
    /// No predicates.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register (or replace) a predicate.
    pub fn insert(
        &mut self,
        name: impl Into<String>,
        f: impl Fn(&C) -> bool + Send + Sync + 'static,
    ) {
        self.map.insert(name.into(), Box::new(f));
    }

    /// Look up a predicate.
    pub fn get(&self, name: &str) -> Option<&PredicateFn<C>> {
        self.map.get(name)
    }

    /// Whether a predicate with this name is registered.
    pub fn contains(&self, name: &str) -> bool {
        self.map.contains_key(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> SimpleContext {
        SimpleContext::new()
            .with_stat("level", 10.0)
            .with_tag("desert")
    }

    #[test]
    fn evaluates_basic_conditions() {
        let p = Predicates::new();
        let c = ctx();
        assert!(Condition::min("level", 10.0).eval(&c, &p).unwrap());
        assert!(!Condition::min("level", 11.0).eval(&c, &p).unwrap());
        assert!(Condition::max("level", 10.0).eval(&c, &p).unwrap());
        assert!(!Condition::min("missing", -1e9).eval(&c, &p).unwrap());
        assert!(Condition::has_tag("desert").eval(&c, &p).unwrap());
        assert!(
            Condition::not(Condition::has_tag("snow"))
                .eval(&c, &p)
                .unwrap()
        );
        assert!(Condition::All(vec![]).eval(&c, &p).unwrap());
        assert!(!Condition::Any(vec![]).eval(&c, &p).unwrap());
        assert!(
            Condition::Any(vec![
                Condition::has_tag("snow"),
                Condition::has_tag("desert")
            ])
            .eval(&c, &p)
            .unwrap()
        );
    }

    #[test]
    fn predicates_are_called_and_missing_ones_error() {
        let mut p: Predicates<SimpleContext> = Predicates::new();
        p.insert("high_level", |c: &SimpleContext| {
            c.stat("level").unwrap_or(0.0) > 5.0
        });
        assert!(Condition::predicate("high_level").eval(&ctx(), &p).unwrap());
        assert_eq!(
            Condition::predicate("nope").eval(&ctx(), &p),
            Err("nope".to_string())
        );
        assert!(format!("{p:?}").contains("high_level"));
    }

    #[test]
    fn detects_impossible_sets() {
        assert!(
            impossibility(&[Condition::min("lvl", 10.0), Condition::max("lvl", 5.0)]).is_some()
        );
        assert!(impossibility(&[Condition::min("lvl", 5.0), Condition::max("lvl", 5.0)]).is_none());
        assert!(
            impossibility(&[
                Condition::min("lvl", 5.0),
                Condition::not(Condition::min("lvl", 5.0))
            ])
            .is_some()
        );
        assert!(
            impossibility(&[
                Condition::has_tag("a"),
                Condition::not(Condition::has_tag("a"))
            ])
            .is_some()
        );
        assert!(impossibility(&[Condition::Any(vec![])]).is_some());
        assert!(
            impossibility(&[Condition::Any(vec![Condition::All(vec![
                Condition::min("x", 2.0),
                Condition::max("x", 1.0)
            ])])])
            .is_some()
        );
        assert!(
            impossibility(&[Condition::All(vec![
                Condition::has_tag("a"),
                Condition::not(Condition::Any(vec![Condition::has_tag("a")]))
            ])])
            .is_some()
        );
        // Satisfiable things are never rejected.
        assert!(impossibility(&[Condition::predicate("p"), Condition::has_tag("a")]).is_none());
        assert!(
            impossibility(&[Condition::Any(vec![
                Condition::has_tag("a"),
                Condition::has_tag("b")
            ])])
            .is_none()
        );
    }
}
