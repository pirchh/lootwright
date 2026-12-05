# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the project uses
[Semantic Versioning](https://semver.org/). Changes to the sequence of drops
produced for a given seed are treated as breaking (see "Determinism" in the
README).

## [Unreleased]

## [0.1.0] - unreleased

### Added

- `LootRegistry` of named tables and rarity tiers, built in code
  (`LootRegistry::builder`) or loaded from RON, JSON or TOML.
- Entries: items, nested table references and "nothing"; weights, quantity
  distributions (`Fixed`, `Uniform`, `Binomial`, `Weighted`), tiers,
  guaranteed drops, labels; picks per roll with or without replacement.
- Conditions (`Min`, `Max`, `HasTag`, `Predicate`, `All`, `Any`, `Not`) on a
  user-implemented `LootContext`, with named predicate callbacks.
- `Roller` with luck (`w * 2^(luck * rank)`), per-tier weight multipliers and a
  stochastically rounded quantity multiplier; cached Vose alias tables.
- Pity: soft (weight boost) and hard (forced target) bad-luck protection with a
  serializable `PityState`.
- Validation of missing tables, cycles, zero total weight, bad weights and
  quantities, unknown tiers, provably impossible conditions, pity rules and
  duplicate labels, all reported with paths.
- Exact analysis (`Roller::analyze`) and Monte Carlo simulation
  (`Roller::simulate`).
- `lootwright` CLI (`cli` feature): `validate`, `analyze`, `simulate`.
- Bevy 0.20 plugin (`bevy` feature).
