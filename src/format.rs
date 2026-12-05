//! Loading and saving registries as RON, JSON or TOML (`serde` feature).
//!
//! The document shape is the same in every format:
//!
//! ```ron
//! (
//!     tiers: { "common": 0, "rare": 2 },
//!     tables: {
//!         "chest": (
//!             picks: Uniform(1, 2),
//!             entries: [
//!                 (item: "gold", guaranteed: true, quantity: Uniform(5, 15)),
//!                 (item: "ring", weight: 1, tier: "rare"),
//!                 (weight: 9),  // nothing
//!             ],
//!         ),
//!     },
//! )
//! ```
//!
//! RON is parsed with the `implicit_some` extension enabled, so optional
//! fields can be written as `tier: "rare"` instead of `tier: Some("rare")`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::condition::Condition;
use crate::error::{LoadError, ValidationErrors};
use crate::quantity::Quantity;
use crate::registry::{ItemId, LootRegistry};
use crate::table::{Entry, EntryKind, LootTable};

pub(crate) fn default_true() -> bool {
    true
}

fn default_weight() -> f64 {
    1.0
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_one(w: &f64) -> bool {
    *w == 1.0
}

fn is_default_quantity(q: &Quantity) -> bool {
    *q == Quantity::Fixed(1)
}

/// Serialized form of an [`Entry`].
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(serialize = "I: Serialize", deserialize = "I: Deserialize<'de>"))]
pub(crate) struct EntryDef<I> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    item: Option<I>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    table: Option<String>,
    #[serde(default = "default_weight", skip_serializing_if = "is_one")]
    weight: f64,
    #[serde(default, skip_serializing_if = "is_default_quantity")]
    quantity: Quantity,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tier: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    conditions: Vec<Condition>,
    #[serde(default, skip_serializing_if = "is_false")]
    guaranteed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label: Option<String>,
}

impl<I> TryFrom<EntryDef<I>> for Entry<I> {
    type Error = &'static str;

    fn try_from(d: EntryDef<I>) -> Result<Self, Self::Error> {
        let kind = match (d.item, d.table) {
            (Some(_), Some(_)) => return Err("an entry may set `item` or `table`, not both"),
            (Some(i), None) => EntryKind::Item(i),
            (None, Some(t)) => EntryKind::Table(t),
            (None, None) => EntryKind::Nothing,
        };
        Ok(Entry {
            kind,
            weight: d.weight,
            quantity: d.quantity,
            tier: d.tier,
            conditions: d.conditions,
            guaranteed: d.guaranteed,
            label: d.label,
        })
    }
}

impl<I> From<Entry<I>> for EntryDef<I> {
    fn from(e: Entry<I>) -> Self {
        let (item, table) = match e.kind {
            EntryKind::Item(i) => (Some(i), None),
            EntryKind::Table(t) => (None, Some(t)),
            EntryKind::Nothing => (None, None),
        };
        EntryDef {
            item,
            table,
            weight: e.weight,
            quantity: e.quantity,
            tier: e.tier,
            conditions: e.conditions,
            guaranteed: e.guaranteed,
            label: e.label,
        }
    }
}

/// The top-level document: tiers and named tables.
///
/// [`LootRegistry`] deserializes through this type and validates it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound(
    serialize = "I: Serialize + Clone",
    deserialize = "I: Deserialize<'de>"
))]
pub struct RegistryDef<I> {
    /// Tier name to rank (higher is rarer).
    #[serde(default)]
    pub tiers: BTreeMap<String, u32>,
    /// Table name to table.
    #[serde(default)]
    pub tables: BTreeMap<String, LootTable<I>>,
}

impl<I: ItemId> TryFrom<RegistryDef<I>> for LootRegistry<I> {
    type Error = ValidationErrors;
    fn try_from(d: RegistryDef<I>) -> Result<Self, ValidationErrors> {
        LootRegistry::new(d.tiers, d.tables)
    }
}

impl<I: ItemId> From<&LootRegistry<I>> for RegistryDef<I> {
    fn from(r: &LootRegistry<I>) -> Self {
        let (tiers, tables) = r.to_definitions();
        RegistryDef { tiers, tables }
    }
}

impl<I: ItemId + Serialize> Serialize for LootRegistry<I> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        RegistryDef::from(self).serialize(s)
    }
}

impl<'de, I: ItemId + Deserialize<'de>> Deserialize<'de> for LootRegistry<I> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let def = RegistryDef::<I>::deserialize(d)?;
        LootRegistry::try_from(def).map_err(serde::de::Error::custom)
    }
}

impl<I: ItemId + serde::de::DeserializeOwned> LootRegistry<I> {
    /// Parse and validate a RON document.
    ///
    /// ```
    /// use lootwright::LootRegistry;
    ///
    /// let reg: LootRegistry<String> = LootRegistry::from_ron_str(r#"(
    ///     tables: {
    ///         "chest": (entries: [(item: "gold", quantity: Uniform(1, 3))]),
    ///     },
    /// )"#).unwrap();
    /// assert!(reg.contains("chest"));
    /// ```
    #[cfg(feature = "ron")]
    pub fn from_ron_str(s: &str) -> Result<Self, LoadError> {
        let def: RegistryDef<I> = ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(s)
            .map_err(|e| LoadError::Parse {
                format: "RON",
                message: e.to_string(),
            })?;
        Ok(LootRegistry::try_from(def)?)
    }

    /// Parse and validate a JSON document.
    ///
    /// ```
    /// use lootwright::LootRegistry;
    ///
    /// let reg: LootRegistry<String> = LootRegistry::from_json_str(r#"{
    ///     "tables": { "chest": { "entries": [ { "item": "gold", "quantity": { "Uniform": [1, 3] } } ] } }
    /// }"#).unwrap();
    /// assert!(reg.contains("chest"));
    /// ```
    #[cfg(feature = "json")]
    pub fn from_json_str(s: &str) -> Result<Self, LoadError> {
        let def: RegistryDef<I> = serde_json::from_str(s).map_err(|e| LoadError::Parse {
            format: "JSON",
            message: e.to_string(),
        })?;
        Ok(LootRegistry::try_from(def)?)
    }

    /// Parse and validate a TOML document.
    ///
    /// ```
    /// use lootwright::LootRegistry;
    ///
    /// let reg: LootRegistry<String> = LootRegistry::from_toml_str(r#"
    /// [[tables.chest.entries]]
    /// item = "gold"
    /// quantity = { Uniform = [1, 3] }
    /// "#).unwrap();
    /// assert!(reg.contains("chest"));
    /// ```
    #[cfg(feature = "toml")]
    pub fn from_toml_str(s: &str) -> Result<Self, LoadError> {
        let def: RegistryDef<I> = toml::from_str(s).map_err(|e| LoadError::Parse {
            format: "TOML",
            message: e.to_string(),
        })?;
        Ok(LootRegistry::try_from(def)?)
    }

    /// Read a file, choosing the format from its extension
    /// (`.ron`, `.json`, `.toml`).
    pub fn from_path(path: impl AsRef<std::path::Path>) -> Result<Self, LoadError> {
        let path = path.as_ref();
        let shown = path.display().to_string();
        let text = std::fs::read_to_string(path).map_err(|source| LoadError::Io {
            path: shown.clone(),
            source,
        })?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        match ext.as_deref() {
            #[cfg(feature = "ron")]
            Some("ron") => Self::from_ron_str(&text),
            #[cfg(feature = "json")]
            Some("json") => Self::from_json_str(&text),
            #[cfg(feature = "toml")]
            Some("toml") => Self::from_toml_str(&text),
            _ => {
                let _ = text;
                Err(LoadError::UnknownFormat { path: shown })
            }
        }
    }
}

impl<I: ItemId + Serialize> LootRegistry<I> {
    /// Serialize to pretty-printed RON.
    #[cfg(feature = "ron")]
    pub fn to_ron_string(&self) -> Result<String, ron::Error> {
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .to_string_pretty(&RegistryDef::from(self), ron::ser::PrettyConfig::default())
    }

    /// Serialize to pretty-printed JSON.
    #[cfg(feature = "json")]
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&RegistryDef::from(self))
    }

    /// Serialize to TOML.
    #[cfg(feature = "toml")]
    pub fn to_toml_string(&self) -> Result<String, toml::ser::Error> {
        toml::to_string(&RegistryDef::from(self))
    }
}
