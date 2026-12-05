//! Quantity distributions (how many of an item drop, how many picks a table makes).

use crate::rng::{Rng, inclusive, unit_f64};

/// Largest `n` accepted for [`Quantity::Binomial`].
pub const MAX_BINOMIAL_N: u32 = 10_000;

/// A distribution over non-negative integers.
///
/// Used for item stack sizes (`quantity`) and for how many weighted picks a
/// table makes (`picks`).
///
/// | Variant | RON | Meaning |
/// |---|---|---|
/// | `Fixed(n)` | `Fixed(3)` | always `n` |
/// | `Uniform(lo, hi)` | `Uniform(1, 5)` | every integer in `lo..=hi` equally likely |
/// | `Binomial(n, p)` | `Binomial(10, 0.3)` | successes in `n` trials of chance `p` |
/// | `Weighted(list)` | `Weighted([(1, 6.0), (2, 3.0), (5, 1.0)])` | explicit values with weights |
///
/// ```
/// use lootwright::Quantity;
///
/// assert_eq!(Quantity::Uniform(1, 5).mean(), 3.0);
/// assert_eq!(Quantity::Binomial(10, 0.25).mean(), 2.5);
/// assert_eq!(Quantity::Weighted(vec![(1, 3.0), (5, 1.0)]).mean(), 2.0);
/// ```
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Quantity {
    /// Always this value.
    Fixed(u32),
    /// Uniform over the inclusive range.
    Uniform(u32, u32),
    /// Binomial: number of successes in `n` independent trials with chance `p`.
    Binomial(u32, f64),
    /// Explicit `(value, weight)` pairs.
    Weighted(Vec<(u32, f64)>),
}

impl Default for Quantity {
    fn default() -> Self {
        Quantity::Fixed(1)
    }
}

impl From<u32> for Quantity {
    fn from(n: u32) -> Self {
        Quantity::Fixed(n)
    }
}

impl From<std::ops::RangeInclusive<u32>> for Quantity {
    fn from(r: std::ops::RangeInclusive<u32>) -> Self {
        Quantity::Uniform(*r.start(), *r.end())
    }
}

impl Quantity {
    /// Check the distribution is well-formed; returns a reason if not.
    pub fn validate(&self) -> Result<(), String> {
        match self {
            Quantity::Fixed(_) => Ok(()),
            Quantity::Uniform(lo, hi) if lo > hi => Err(format!(
                "Uniform({lo}, {hi}): lower bound exceeds upper bound"
            )),
            Quantity::Uniform(..) => Ok(()),
            Quantity::Binomial(n, p) => {
                if !(0.0..=1.0).contains(p) {
                    Err(format!("Binomial({n}, {p}): p must be within 0..=1"))
                } else if *n > MAX_BINOMIAL_N {
                    Err(format!("Binomial({n}, {p}): n must be <= {MAX_BINOMIAL_N}"))
                } else {
                    Ok(())
                }
            }
            Quantity::Weighted(list) => {
                if list.is_empty() {
                    return Err("Weighted([]) has no values".into());
                }
                let mut total = 0.0;
                for (v, w) in list {
                    if !w.is_finite() || *w < 0.0 {
                        return Err(format!(
                            "Weighted: weight {w} for value {v} must be finite and >= 0"
                        ));
                    }
                    total += w;
                }
                if total <= 0.0 {
                    Err("Weighted: total weight is zero".into())
                } else {
                    Ok(())
                }
            }
        }
    }

    /// The largest value this distribution can produce.
    pub fn max_value(&self) -> u32 {
        match self {
            Quantity::Fixed(n) => *n,
            Quantity::Uniform(_, hi) => *hi,
            Quantity::Binomial(n, p) => {
                if *p > 0.0 {
                    *n
                } else {
                    0
                }
            }
            Quantity::Weighted(list) => list
                .iter()
                .filter(|(_, w)| *w > 0.0)
                .map(|(v, _)| *v)
                .max()
                .unwrap_or(0),
        }
    }

    /// The expected value.
    pub fn mean(&self) -> f64 {
        match self {
            Quantity::Fixed(n) => f64::from(*n),
            Quantity::Uniform(lo, hi) => (f64::from(*lo) + f64::from(*hi)) / 2.0,
            Quantity::Binomial(n, p) => f64::from(*n) * p,
            Quantity::Weighted(list) => {
                let total: f64 = list.iter().map(|(_, w)| w).sum();
                list.iter().map(|(v, w)| f64::from(*v) * w).sum::<f64>() / total
            }
        }
    }

    /// Call `f(value, probability)` for every value with non-zero probability
    /// that is `<= limit`, in increasing order (for `Weighted`, in list order).
    pub(crate) fn for_each_pmf_upto(&self, limit: u32, mut f: impl FnMut(u32, f64)) {
        match self {
            Quantity::Fixed(n) => {
                if *n <= limit {
                    f(*n, 1.0)
                }
            }
            Quantity::Uniform(lo, hi) => {
                let p = 1.0 / (f64::from(*hi - *lo) + 1.0);
                for v in *lo..=(*hi).min(limit) {
                    f(v, p);
                }
            }
            Quantity::Binomial(n, p) => {
                let n = *n;
                let p = *p;
                if p <= 0.0 {
                    f(0, 1.0);
                    return;
                }
                if p >= 1.0 {
                    if n <= limit {
                        f(n, 1.0);
                    }
                    return;
                }
                // Work in log space so large n does not underflow.
                let lp = p.ln();
                let lq = (1.0 - p).ln();
                let mut log_choose = 0.0; // ln C(n, 0)
                for k in 0..=n.min(limit) {
                    if k > 0 {
                        log_choose += (f64::from(n - k + 1)).ln() - f64::from(k).ln();
                    }
                    let lpmf = log_choose + f64::from(k) * lp + f64::from(n - k) * lq;
                    f(k, lpmf.exp());
                }
            }
            Quantity::Weighted(list) => {
                let total: f64 = list.iter().map(|(_, w)| w).sum();
                for (v, w) in list {
                    if *w > 0.0 && *v <= limit {
                        f(*v, w / total);
                    }
                }
            }
        }
    }

    /// Draw a value.
    ///
    /// RNG usage (part of the determinism contract): `Fixed` draws nothing;
    /// `Uniform` draws one bounded integer (nothing if `lo == hi`); `Binomial`
    /// draws `n` unit floats (nothing if `p` is 0 or 1); `Weighted` draws one
    /// unit float (nothing if there is a single value).
    pub fn sample<R: Rng + ?Sized>(&self, rng: &mut R) -> u32 {
        match self {
            Quantity::Fixed(n) => *n,
            Quantity::Uniform(lo, hi) => {
                if lo == hi {
                    *lo
                } else {
                    inclusive(rng, *lo, *hi)
                }
            }
            Quantity::Binomial(n, p) => {
                if *p <= 0.0 {
                    0
                } else if *p >= 1.0 {
                    *n
                } else {
                    (0..*n).filter(|_| unit_f64(rng) < *p).count() as u32
                }
            }
            Quantity::Weighted(list) => {
                if list.len() == 1 {
                    return list[0].0;
                }
                let total: f64 = list.iter().map(|(_, w)| w).sum();
                let mut x = unit_f64(rng) * total;
                let mut last = list[0].0;
                for (v, w) in list {
                    if *w <= 0.0 {
                        continue;
                    }
                    last = *v;
                    if x < *w {
                        return *v;
                    }
                    x -= w;
                }
                last
            }
        }
    }
}

/// Multiply a quantity by `m` with stochastic rounding, so that the expected
/// value is exactly `q * m`. Draws one unit float only when the product has a
/// fractional part.
#[inline]
pub(crate) fn scale<R: Rng + ?Sized>(q: u32, m: f64, rng: &mut R) -> u32 {
    if m == 1.0 || q == 0 {
        return q;
    }
    let x = f64::from(q) * m;
    let fl = x.floor();
    let frac = x - fl;
    let mut out = fl;
    if frac > 0.0 && unit_f64(rng) < frac {
        out += 1.0;
    }
    if out >= f64::from(u32::MAX) {
        u32::MAX
    } else {
        out as u32
    }
}

/// Probability that `scale(sample(), m)` is zero.
pub(crate) fn prob_zero_after_scale(q: &Quantity, m: f64) -> f64 {
    if m == 1.0 {
        let mut p0 = 0.0;
        q.for_each_pmf_upto(0, |_, p| p0 += p);
        return p0;
    }
    if m <= 0.0 {
        return 1.0;
    }
    // q*m < 1  <=>  q < 1/m. For those values the result is 0 with
    // probability 1 - q*m; for larger values it is never 0.
    let limit = (1.0 / m).ceil().min(f64::from(u32::MAX)) as u32;
    let mut total = 0.0;
    q.for_each_pmf_upto(limit, |v, p| {
        let x = f64::from(v) * m;
        if x < 1.0 {
            total += p * (1.0 - x);
        }
    });
    total
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::seeded_rng;

    fn pmf_sum(q: &Quantity) -> f64 {
        let mut s = 0.0;
        q.for_each_pmf_upto(u32::MAX, |_, p| s += p);
        s
    }

    #[test]
    fn pmfs_sum_to_one() {
        for q in [
            Quantity::Fixed(3),
            Quantity::Uniform(2, 9),
            Quantity::Binomial(50, 0.3),
            Quantity::Binomial(5000, 0.5),
            Quantity::Weighted(vec![(1, 1.0), (4, 2.0), (9, 0.0)]),
        ] {
            assert!((pmf_sum(&q) - 1.0).abs() < 1e-9, "{q:?}");
        }
    }

    #[test]
    fn validation() {
        assert!(Quantity::Uniform(3, 2).validate().is_err());
        assert!(Quantity::Binomial(3, 1.5).validate().is_err());
        assert!(
            Quantity::Binomial(MAX_BINOMIAL_N + 1, 0.5)
                .validate()
                .is_err()
        );
        assert!(Quantity::Weighted(vec![]).validate().is_err());
        assert!(Quantity::Weighted(vec![(1, 0.0)]).validate().is_err());
        assert!(Quantity::Weighted(vec![(1, -1.0)]).validate().is_err());
        assert!(Quantity::Uniform(2, 3).validate().is_ok());
    }

    #[test]
    fn samples_stay_in_support() {
        let mut rng = seeded_rng(5);
        for _ in 0..1000 {
            assert!((2..=4).contains(&Quantity::Uniform(2, 4).sample(&mut rng)));
            assert!(Quantity::Binomial(6, 0.5).sample(&mut rng) <= 6);
            let w = Quantity::Weighted(vec![(1, 1.0), (7, 0.0), (3, 1.0)]).sample(&mut rng);
            assert!(w == 1 || w == 3);
        }
        assert_eq!(Quantity::Binomial(6, 0.0).sample(&mut rng), 0);
        assert_eq!(Quantity::Binomial(6, 1.0).sample(&mut rng), 6);
    }

    #[test]
    fn scaling_preserves_mean() {
        let mut rng = seeded_rng(6);
        let n = 100_000;
        let total: u64 = (0..n).map(|_| u64::from(scale(3, 0.5, &mut rng))).sum();
        let mean = total as f64 / n as f64;
        assert!((mean - 1.5).abs() < 0.01, "{mean}");
        assert_eq!(scale(4, 1.0, &mut rng), 4);
        assert_eq!(scale(4, 2.0, &mut rng), 8);
    }

    #[test]
    fn zero_probability_after_scale() {
        // Fixed(1) * 0.25 is 0 with probability 0.75.
        assert!((prob_zero_after_scale(&Quantity::Fixed(1), 0.25) - 0.75).abs() < 1e-12);
        // Uniform(0, 1): half the time 0 already.
        assert!((prob_zero_after_scale(&Quantity::Uniform(0, 1), 1.0) - 0.5).abs() < 1e-12);
        assert_eq!(prob_zero_after_scale(&Quantity::Fixed(2), 0.0), 1.0);
        assert_eq!(prob_zero_after_scale(&Quantity::Fixed(2), 0.5), 0.0);
    }

    #[test]
    fn conversions() {
        assert_eq!(Quantity::from(4), Quantity::Fixed(4));
        assert_eq!(Quantity::from(1..=3), Quantity::Uniform(1, 3));
        assert_eq!(Quantity::default(), Quantity::Fixed(1));
        assert_eq!(Quantity::Binomial(4, 0.0).max_value(), 0);
    }
}
