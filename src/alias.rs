//! Vose's alias method for O(1) weighted sampling.
//!
//! [`AliasTable`] is what every lootwright table uses internally to pick
//! entries. It is public because it is useful on its own.

use crate::rng::{Rng, below, unit_f64};

/// Errors returned by [`AliasTable::new`].
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum AliasError {
    /// A weight was negative, NaN or infinite.
    #[error("weight #{index} is {weight}; weights must be finite and >= 0")]
    InvalidWeight {
        /// Position of the offending weight.
        index: usize,
        /// The offending weight.
        weight: f64,
    },
    /// All weights were zero (or there were none).
    #[error("total weight is zero")]
    ZeroTotal,
    /// More weights than the table can index (`u32::MAX`).
    #[error("too many weights")]
    TooLarge,
}

/// A precomputed table for drawing indices with probability proportional to
/// their weight in constant time (Vose's alias method).
///
/// Construction is `O(n)`; each [`sample`](AliasTable::sample) consumes exactly
/// two `u64` words from the RNG (plus rare rejection redraws) and is `O(1)`.
/// Zero-weight indices are excluded entirely, so they can never be returned,
/// not even through floating point rounding.
///
/// ```
/// use lootwright::alias::AliasTable;
/// use lootwright::rng::seeded_rng;
///
/// let table = AliasTable::new(&[1.0, 0.0, 3.0]).unwrap();
/// assert!((table.probability(2) - 0.75).abs() < 1e-12);
/// assert_eq!(table.probability(1), 0.0);
///
/// let mut rng = seeded_rng(1);
/// let i = table.sample(&mut rng);
/// assert!(i == 0 || i == 2);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct AliasTable {
    /// Original index for each column.
    index: Vec<u32>,
    /// Probability of keeping the column's own index.
    prob: Vec<f64>,
    /// Column to fall back to (a position in `index`).
    alias: Vec<u32>,
    /// Number of original weights (including zeros).
    len: usize,
    total: f64,
}

impl AliasTable {
    /// Build a table from non-negative, finite weights.
    pub fn new(weights: &[f64]) -> Result<Self, AliasError> {
        if weights.len() > u32::MAX as usize {
            return Err(AliasError::TooLarge);
        }
        let mut total = 0.0;
        let mut index = Vec::new();
        for (i, &w) in weights.iter().enumerate() {
            if !w.is_finite() || w < 0.0 {
                return Err(AliasError::InvalidWeight {
                    index: i,
                    weight: w,
                });
            }
            if w > 0.0 {
                total += w;
                index.push(i as u32);
            }
        }
        if index.is_empty() || total <= 0.0 || !total.is_finite() {
            return Err(AliasError::ZeroTotal);
        }

        let n = index.len();
        let scale = n as f64 / total;
        let mut scaled: Vec<f64> = index.iter().map(|&i| weights[i as usize] * scale).collect();
        let mut prob = vec![0.0; n];
        let mut alias: Vec<u32> = (0..n as u32).collect();

        let mut small = Vec::with_capacity(n);
        let mut large = Vec::with_capacity(n);
        for (col, &p) in scaled.iter().enumerate() {
            if p < 1.0 {
                small.push(col);
            } else {
                large.push(col);
            }
        }
        while let (Some(&s), Some(&l)) = (small.last(), large.last()) {
            small.pop();
            large.pop();
            prob[s] = scaled[s];
            alias[s] = l as u32;
            scaled[l] = (scaled[l] + scaled[s]) - 1.0;
            if scaled[l] < 1.0 {
                small.push(l);
            } else {
                large.push(l);
            }
        }
        // Whatever remains is (up to rounding error) exactly 1. Every column
        // here has a strictly positive weight, so this cannot resurrect a
        // zero-weight index.
        for col in large.into_iter().chain(small) {
            prob[col] = 1.0;
        }

        Ok(Self {
            index,
            prob,
            alias,
            len: weights.len(),
            total,
        })
    }

    /// Number of weights the table was built from (including zero weights).
    pub fn len(&self) -> usize {
        self.len
    }

    /// `true` if built from an empty slice. Always `false` for a successfully
    /// built table; provided for API symmetry.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Sum of all weights.
    pub fn total_weight(&self) -> f64 {
        self.total
    }

    /// Draw an index with probability `weight[i] / total`.
    #[inline]
    pub fn sample<R: Rng + ?Sized>(&self, rng: &mut R) -> usize {
        let col = below(rng, self.index.len() as u64) as usize;
        let u = unit_f64(rng);
        let chosen = if u < self.prob[col] {
            col
        } else {
            self.alias[col] as usize
        };
        self.index[chosen] as usize
    }

    /// The exact probability that [`sample`](AliasTable::sample) returns `i`,
    /// reconstructed from the table itself (not from the input weights).
    ///
    /// Useful for verifying the table; `O(n)`.
    pub fn probability(&self, i: usize) -> f64 {
        let n = self.index.len() as f64;
        let mut p = 0.0;
        for col in 0..self.index.len() {
            if self.index[col] as usize == i {
                p += self.prob[col];
            }
            if self.index[self.alias[col] as usize] as usize == i {
                p += 1.0 - self.prob[col];
            }
        }
        p / n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rng::seeded_rng;

    #[test]
    fn rejects_bad_weights() {
        assert_eq!(AliasTable::new(&[]), Err(AliasError::ZeroTotal));
        assert_eq!(AliasTable::new(&[0.0, 0.0]), Err(AliasError::ZeroTotal));
        assert!(matches!(
            AliasTable::new(&[1.0, -1.0]),
            Err(AliasError::InvalidWeight { index: 1, .. })
        ));
        assert!(AliasTable::new(&[f64::NAN]).is_err());
        assert!(AliasTable::new(&[f64::INFINITY]).is_err());
    }

    #[test]
    fn single_weight_always_wins() {
        let t = AliasTable::new(&[0.0, 5.0, 0.0]).unwrap();
        let mut rng = seeded_rng(9);
        for _ in 0..100 {
            assert_eq!(t.sample(&mut rng), 1);
        }
        assert_eq!(t.len(), 3);
        assert_eq!(t.total_weight(), 5.0);
    }

    #[test]
    fn frequencies_roughly_match() {
        let w = [1.0, 2.0, 3.0, 4.0];
        let t = AliasTable::new(&w).unwrap();
        let mut rng = seeded_rng(11);
        let mut counts = [0u32; 4];
        let n = 200_000;
        for _ in 0..n {
            counts[t.sample(&mut rng)] += 1;
        }
        for (i, c) in counts.iter().enumerate() {
            let expected = w[i] / 10.0;
            let got = f64::from(*c) / f64::from(n);
            assert!((got - expected).abs() < 0.005, "{i}: {got} vs {expected}");
        }
    }
}
