//! `lootwright` command-line tool (build with `--features cli`).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand};
use lootwright::{LootRegistry, PityState, Roller, SimpleContext, seeded_rng};

#[derive(Parser)]
#[command(
    name = "lootwright",
    version,
    about = "Validate, analyse and simulate loot tables"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Validate a table file and list its tables.
    Validate {
        /// A .ron, .json or .toml file.
        file: PathBuf,
    },
    /// Print exact drop chances and expected quantities for one roll.
    Analyze {
        /// A .ron, .json or .toml file.
        file: PathBuf,
        #[command(flatten)]
        opts: RollArgs,
    },
    /// Roll a table many times and compare drop rates with the exact odds.
    Simulate {
        /// A .ron, .json or .toml file.
        file: PathBuf,
        #[command(flatten)]
        opts: RollArgs,
        /// Number of rolls.
        #[arg(long, default_value_t = 100_000)]
        rolls: u64,
        /// RNG seed.
        #[arg(long, default_value_t = 0)]
        seed: u64,
        /// Apply pity across the simulated rolls (the exact column ignores pity).
        #[arg(long)]
        pity: bool,
    },
}

#[derive(Args)]
struct RollArgs {
    /// Table to roll.
    #[arg(long)]
    table: String,
    /// Luck (weights scale by 2^(luck * tier rank)).
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    luck: f64,
    /// Quantity multiplier.
    #[arg(long, default_value_t = 1.0)]
    quantity_multiplier: f64,
    /// Context stat, e.g. `--stat level=30` (repeatable).
    #[arg(long = "stat", value_name = "NAME=VALUE")]
    stats: Vec<String>,
    /// Context tag, e.g. `--tag biome:desert` (repeatable).
    #[arg(long = "tag", value_name = "TAG")]
    tags: Vec<String>,
    /// Fix a named predicate's result, e.g. `--predicate is_night=true` (repeatable).
    #[arg(long = "predicate", value_name = "NAME=BOOL")]
    predicates: Vec<String>,
}

impl RollArgs {
    fn context(&self) -> Result<SimpleContext, String> {
        let mut ctx = SimpleContext::new();
        for s in &self.stats {
            let (k, v) = s
                .split_once('=')
                .ok_or_else(|| format!("--stat expects NAME=VALUE, got `{s}`"))?;
            let v: f64 = v
                .parse()
                .map_err(|_| format!("--stat {k}: `{v}` is not a number"))?;
            ctx = ctx.with_stat(k, v);
        }
        for t in &self.tags {
            ctx = ctx.with_tag(t.clone());
        }
        Ok(ctx)
    }

    fn roller<'r>(
        &self,
        reg: &'r LootRegistry<String>,
    ) -> Result<Roller<'r, String, SimpleContext>, String> {
        if !self.luck.is_finite() {
            return Err("--luck must be finite".into());
        }
        if !(self.quantity_multiplier.is_finite() && self.quantity_multiplier >= 0.0) {
            return Err("--quantity-multiplier must be finite and >= 0".into());
        }
        let mut roller = reg
            .roller::<SimpleContext>()
            .luck(self.luck)
            .quantity_multiplier(self.quantity_multiplier);
        for p in &self.predicates {
            let (k, v) = p
                .split_once('=')
                .ok_or_else(|| format!("--predicate expects NAME=BOOL, got `{p}`"))?;
            let v: bool = v
                .parse()
                .map_err(|_| format!("--predicate {k}: `{v}` is not true/false"))?;
            roller.insert_predicate(k, move |_| v);
        }
        let missing = roller.missing_predicates();
        if !missing.is_empty() {
            return Err(format!(
                "the tables use predicates the CLI cannot evaluate: {}; fix them with --predicate NAME=true|false",
                missing.join(", ")
            ));
        }
        Ok(roller)
    }
}

fn pct(p: f64) -> String {
    format!("{:.3}%", p * 100.0)
}

fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Command::Validate { file } => {
            let reg = load(&file)?;
            println!("{}: OK", file.display());
            println!("tiers:");
            let mut tiers: Vec<_> = reg.tiers().iter().collect();
            tiers.sort_by_key(|(name, rank)| (**rank, name.as_str()));
            for (t, r) in tiers {
                println!("  {t} (rank {r})");
            }
            println!("tables:");
            for name in reg.table_names() {
                let t = reg.table(name).expect("listed");
                println!(
                    "  {name}: {} entries, picks {:?}{}{}",
                    t.entries.len(),
                    t.picks,
                    if t.replacement {
                        ""
                    } else {
                        " without replacement"
                    },
                    if t.pity.is_some() { ", pity" } else { "" },
                );
            }
            Ok(())
        }
        Command::Analyze { file, opts } => {
            let reg = load(&file)?;
            let ctx = opts.context()?;
            let roller = opts.roller(&reg)?;
            let a = roller
                .analyze(&opts.table, &ctx)
                .map_err(|e| e.to_string())?;
            println!("table {} (exact, one roll, no pity)", a.table);
            println!();
            println!(
                "{:<20} {:>12} {:>14}",
                "item", "drop chance", "expected qty"
            );
            for o in &a.items {
                println!(
                    "{:<20} {:>12} {:>14.4}",
                    o.item,
                    pct(o.drop_chance),
                    o.expected_quantity
                );
            }
            println!("{:<20} {:>12}", "(nothing at all)", pct(a.empty_chance));
            Ok(())
        }
        Command::Simulate {
            file,
            opts,
            rolls,
            seed,
            pity,
        } => {
            let reg = load(&file)?;
            let ctx = opts.context()?;
            let mut roller = opts.roller(&reg)?;
            let exact = roller
                .analyze(&opts.table, &ctx)
                .map_err(|e| e.to_string())?;
            let mut rng = seeded_rng(seed);
            let mut state = PityState::new();
            let start = std::time::Instant::now();
            let sim = roller
                .simulate(
                    &opts.table,
                    &ctx,
                    rolls,
                    if pity { Some(&mut state) } else { None },
                    &mut rng,
                )
                .map_err(|e| e.to_string())?;
            let elapsed = start.elapsed();

            println!(
                "table {}: {rolls} rolls, seed {seed}, luck {}, pity {}",
                opts.table,
                opts.luck,
                if pity { "on" } else { "off" }
            );
            println!();
            println!(
                "{:<20} {:>10} {:>10} {:>7}   {:>10} {:>10}",
                "item", "expected", "observed", "z", "exp qty", "obs qty"
            );
            let n = rolls.max(1) as f64;
            for o in &exact.items {
                let observed = sim.drop_rate(&o.item);
                let sd = (o.drop_chance * (1.0 - o.drop_chance) / n).sqrt();
                let z = if sd > 0.0 {
                    format!("{:+.2}", (observed - o.drop_chance) / sd)
                } else {
                    "-".to_string()
                };
                println!(
                    "{:<20} {:>10} {:>10} {:>7}   {:>10.3} {:>10.3}",
                    o.item,
                    pct(o.drop_chance),
                    pct(observed),
                    z,
                    o.expected_quantity,
                    sim.mean_quantity(&o.item)
                );
            }
            let empty_obs = sim.empty_rolls as f64 / n;
            println!(
                "{:<20} {:>10} {:>10}",
                "(nothing at all)",
                pct(exact.empty_chance),
                pct(empty_obs)
            );
            println!();
            println!(
                "{:.0} rolls/s",
                rolls as f64 / elapsed.as_secs_f64().max(1e-9)
            );
            if pity {
                println!(
                    "note: pity was applied, so observed rates are expected to differ from the exact (pity-free) column"
                );
            }
            Ok(())
        }
    }
}

fn load(file: &PathBuf) -> Result<LootRegistry<String>, String> {
    LootRegistry::from_path(file).map_err(|e| e.to_string())
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
