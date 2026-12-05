//! A small Bevy plugin (`bevy` feature).
//!
//! * [`LootTables<I>`] resource holds the [`LootRegistry`].
//! * [`LootRngResource`] holds a seeded [`LootRng`], so a fixed seed and a
//!   fixed sequence of requests give the same drops.
//! * Write a [`RollLoot`] message; the plugin's system (in `Update`) rolls it
//!   and writes a [`LootRolled<I>`] message with the result.
//! * If the request names an entity that has a [`LootPity`] component, pity is
//!   applied and updated on that component.
//!
//! ```no_run
//! use bevy::prelude::*;
//! use lootwright::bevy::{LootRolled, LootwrightPlugin, RollLoot};
//! use lootwright::LootRegistry;
//!
//! let registry: LootRegistry<String> =
//!     LootRegistry::from_path("assets/loot.ron").expect("valid loot tables");
//!
//! App::new()
//!     .add_plugins(LootwrightPlugin::new(registry, 1234))
//!     .add_systems(Update, |mut rolled: MessageReader<LootRolled<String>>| {
//!         for msg in rolled.read() {
//!             println!("{:?}", msg.result);
//!         }
//!     })
//!     .run();
//! ```

use std::marker::PhantomData;

use bevy::app::{App, Plugin, Update};
use bevy::ecs::prelude::*;

use crate::condition::SimpleContext;
use crate::error::RollError;
use crate::pity::PityState;
use crate::registry::{ItemId, LootRegistry};
use crate::rng::{LootRng, seeded_rng};
use crate::roll::{LootDrop, RollOptions};

/// Resource holding the loot tables.
#[derive(Resource, Debug, Clone)]
pub struct LootTables<I: ItemId + Send + Sync + 'static>(pub LootRegistry<I>);

/// Resource holding the RNG used by the roll system.
#[derive(Resource, Debug, Clone)]
pub struct LootRngResource(pub LootRng);

/// Component holding an entity's pity counters.
#[derive(Component, Debug, Clone, Default)]
pub struct LootPity(pub PityState);

/// Request a roll.
#[derive(Message, Debug, Clone)]
pub struct RollLoot {
    /// Table name.
    pub table: String,
    /// Context for conditions.
    pub context: SimpleContext,
    /// Luck and multipliers.
    pub options: RollOptions,
    /// Who is rolling; used for [`LootPity`] and echoed back.
    pub requester: Option<Entity>,
}

impl RollLoot {
    /// Request a roll of `table` with an empty context and default options.
    pub fn new(table: impl Into<String>) -> Self {
        Self {
            table: table.into(),
            context: SimpleContext::default(),
            options: RollOptions::default(),
            requester: None,
        }
    }

    /// Set the requester.
    pub fn by(mut self, entity: Entity) -> Self {
        self.requester = Some(entity);
        self
    }

    /// Set the context.
    pub fn with_context(mut self, context: SimpleContext) -> Self {
        self.context = context;
        self
    }

    /// Set the options.
    pub fn with_options(mut self, options: RollOptions) -> Self {
        self.options = options;
        self
    }
}

/// Result of a [`RollLoot`] request.
#[derive(Message, Debug, Clone)]
pub struct LootRolled<I: ItemId + Send + Sync + 'static> {
    /// Table name.
    pub table: String,
    /// The requester, echoed back.
    pub requester: Option<Entity>,
    /// The drops, or why the roll failed.
    pub result: Result<Vec<LootDrop<I>>, RollError>,
}

/// Adds the resources, messages and roll system.
pub struct LootwrightPlugin<I> {
    registry: LootRegistry<I>,
    seed: u64,
    _marker: PhantomData<fn() -> I>,
}

impl<I: ItemId + Send + Sync + 'static> LootwrightPlugin<I> {
    /// Plugin with these tables and RNG seed.
    pub fn new(registry: LootRegistry<I>, seed: u64) -> Self {
        Self {
            registry,
            seed,
            _marker: PhantomData,
        }
    }
}

impl<I: ItemId + Send + Sync + 'static> Plugin for LootwrightPlugin<I> {
    fn build(&self, app: &mut App) {
        app.insert_resource(LootTables(self.registry.clone()))
            .insert_resource(LootRngResource(seeded_rng(self.seed)))
            .add_message::<RollLoot>()
            .add_message::<LootRolled<I>>()
            .add_systems(Update, roll_loot_system::<I>);
    }
}

/// Handles [`RollLoot`] messages in order. Added by [`LootwrightPlugin`].
pub fn roll_loot_system<I: ItemId + Send + Sync + 'static>(
    tables: Res<LootTables<I>>,
    mut rng: ResMut<LootRngResource>,
    mut requests: MessageReader<RollLoot>,
    mut results: MessageWriter<LootRolled<I>>,
    mut pity: Query<&mut LootPity>,
) {
    for req in requests.read() {
        let mut roller = tables
            .0
            .roller::<SimpleContext>()
            .with_options(req.options.clone());
        let result = match req.requester.and_then(|e| pity.get_mut(e).ok()) {
            Some(mut p) => roller.roll_with_pity(&req.table, &req.context, &mut p.0, &mut rng.0),
            None => roller.roll(&req.table, &req.context, &mut rng.0),
        };
        results.write(LootRolled {
            table: req.table.clone(),
            requester: req.requester,
            result,
        });
    }
}
