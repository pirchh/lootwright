use lootwright::alias::AliasTable;
use lootwright::seeded_rng;
use proptest::prelude::*;

proptest! {
    /// The probabilities encoded in the alias table equal the normalized weights.
    #[test]
    fn alias_table_matches_weights(weights in prop::collection::vec(
        prop_oneof![Just(0.0), 1e-6f64..1e6],
        1..200,
    )) {
        let total: f64 = weights.iter().sum();
        prop_assume!(total > 0.0);
        let table = AliasTable::new(&weights).unwrap();
        prop_assert_eq!(table.len(), weights.len());
        let mut sum = 0.0;
        for (i, w) in weights.iter().enumerate() {
            let p = table.probability(i);
            let expected = w / total;
            prop_assert!((p - expected).abs() < 1e-9, "index {}: {} vs {}", i, p, expected);
            if *w == 0.0 {
                prop_assert_eq!(p, 0.0);
            }
            sum += p;
        }
        prop_assert!((sum - 1.0).abs() < 1e-9);
    }

    /// Sampling never returns an index with zero weight or out of range.
    #[test]
    fn alias_never_returns_zero_weight(
        weights in prop::collection::vec(prop_oneof![Just(0.0), 0.001f64..10.0], 1..50),
        seed in any::<u64>(),
    ) {
        prop_assume!(weights.iter().any(|w| *w > 0.0));
        let table = AliasTable::new(&weights).unwrap();
        let mut rng = seeded_rng(seed);
        for _ in 0..200 {
            let i = table.sample(&mut rng);
            prop_assert!(i < weights.len());
            prop_assert!(weights[i] > 0.0);
        }
    }
}
