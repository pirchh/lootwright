//! Deterministic random number generation.
//!
//! lootwright never asks an RNG for anything other than raw `u64` words
//! ([`Rng::next_u64`]). Every conversion from those words into floats, ranges
//! and weighted choices is implemented in this crate, so the sequence of drops
//! produced for a given seed depends only on:
//!
//! 1. the RNG's raw output stream (for [`LootRng`], ChaCha8 as implemented by
//!    `rand_chacha` 0.10), and
//! 2. lootwright's own sampling code, which is treated as part of the public
//!    contract and only changes in a new major version.
//!
//! You can use any [`Rng`] implementation, but only [`LootRng`] seeded with
//! [`seeded_rng`] is covered by the determinism guarantee.

pub use rand_core::{Rng, SeedableRng};

/// The RNG lootwright recommends and tests against: ChaCha with 8 rounds.
///
/// It is fast, has a well-specified portable output stream, and its state can
/// be serialized (with the `serde` feature) so a save game can resume the exact
/// same sequence.
pub type LootRng = rand_chacha::ChaCha8Rng;

/// Create a [`LootRng`] from a 64-bit seed.
///
/// ```
/// use lootwright::rng::{seeded_rng, Rng};
///
/// let mut a = seeded_rng(7);
/// let mut b = seeded_rng(7);
/// assert_eq!(a.next_u64(), b.next_u64());
/// ```
pub fn seeded_rng(seed: u64) -> LootRng {
    LootRng::seed_from_u64(seed)
}

/// A uniformly distributed `f64` in `[0, 1)` built from the top 53 bits of one
/// `u64` draw.
#[inline]
pub(crate) fn unit_f64<R: Rng + ?Sized>(rng: &mut R) -> f64 {
    (rng.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
}

/// A uniformly distributed integer in `[0, n)` using Lemire's nearly
/// divisionless method with rejection (unbiased). `n` must be non-zero.
#[inline]
pub(crate) fn below<R: Rng + ?Sized>(rng: &mut R, n: u64) -> u64 {
    debug_assert!(n > 0);
    let mut m = u128::from(rng.next_u64()) * u128::from(n);
    let mut low = m as u64;
    if low < n {
        let threshold = n.wrapping_neg() % n;
        while low < threshold {
            m = u128::from(rng.next_u64()) * u128::from(n);
            low = m as u64;
        }
    }
    (m >> 64) as u64
}

/// A uniformly distributed integer in `[lo, hi]` (inclusive).
#[inline]
pub(crate) fn inclusive<R: Rng + ?Sized>(rng: &mut R, lo: u32, hi: u32) -> u32 {
    debug_assert!(lo <= hi);
    let span = u64::from(hi - lo) + 1;
    lo + below(rng, span) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_is_in_range() {
        let mut rng = seeded_rng(1);
        for _ in 0..10_000 {
            let x = unit_f64(&mut rng);
            assert!((0.0..1.0).contains(&x));
        }
    }

    #[test]
    fn below_is_in_range_and_covers() {
        let mut rng = seeded_rng(2);
        let mut seen = [false; 7];
        for _ in 0..1_000 {
            let x = below(&mut rng, 7);
            seen[x as usize] = true;
        }
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn inclusive_hits_both_ends() {
        let mut rng = seeded_rng(3);
        let mut lo = false;
        let mut hi = false;
        for _ in 0..1_000 {
            match inclusive(&mut rng, 3, 5) {
                3 => lo = true,
                5 => hi = true,
                4 => {}
                other => panic!("out of range: {other}"),
            }
        }
        assert!(lo && hi);
        assert_eq!(inclusive(&mut rng, 9, 9), 9);
    }
}
