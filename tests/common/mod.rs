#![allow(dead_code)]

use lootwright::LootDrop;

pub const LOOT_RON: &str = include_str!("../../examples/loot.ron");

/// Render drops compactly for snapshots.
pub fn render<I: std::fmt::Display>(drops: &[LootDrop<I>]) -> String {
    drops
        .iter()
        .map(|d| format!("{}x{}", d.item, d.quantity))
        .collect::<Vec<_>>()
        .join(",")
}

/// Upper critical value of the chi-square distribution at p = 0.001
/// (Wilson-Hilferty approximation; accurate to well under 1% for df >= 2).
pub fn chi2_critical_001(df: usize) -> f64 {
    let df = df as f64;
    let z = 3.090_232; // standard normal quantile for 0.999
    let a = 2.0 / (9.0 * df);
    df * (1.0 - a + z * a.sqrt()).powi(3)
}

/// Pearson chi-square statistic.
pub fn chi2(observed: &[u64], expected_p: &[f64], n: u64) -> f64 {
    observed
        .iter()
        .zip(expected_p)
        .map(|(&o, &p)| {
            let e = p * n as f64;
            (o as f64 - e).powi(2) / e
        })
        .sum()
}
