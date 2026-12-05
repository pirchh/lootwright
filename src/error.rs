//! Error types.

use std::fmt;

/// What is wrong with a table definition.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum ValidationErrorKind {
    /// An entry references a table that does not exist.
    #[error("references unknown table `{name}`")]
    MissingTable {
        /// The missing table's name.
        name: String,
    },
    /// Nested table references form a cycle.
    #[error("table reference cycle: {}", cycle.join(" -> "))]
    Cycle {
        /// The tables in the cycle, first and last equal.
        cycle: Vec<String>,
    },
    /// The table has non-guaranteed entries but their weights sum to zero, or
    /// the table has no entries at all.
    #[error("{0}")]
    ZeroTotalWeight(String),
    /// A weight is negative, NaN or infinite.
    #[error("weight {weight} must be finite and >= 0")]
    InvalidWeight {
        /// The weight.
        weight: f64,
    },
    /// A quantity or picks distribution is malformed.
    #[error("invalid quantity: {0}")]
    InvalidQuantity(String),
    /// An entry or pity rule names a tier that is not declared.
    #[error("unknown tier `{tier}`")]
    UnknownTier {
        /// The tier name.
        tier: String,
    },
    /// An entry's conditions can never all be true.
    #[error("conditions can never be satisfied: {0}")]
    ImpossibleCondition(String),
    /// A pity rule is malformed.
    #[error("invalid pity rule: {0}")]
    InvalidPity(String),
    /// Two entries in a table share a label.
    #[error("duplicate label `{0}`")]
    DuplicateLabel(String),
}

/// One validation problem, with the path to where it occurred
/// (for example `boss_chest.entries[2] (table "gemz")`).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{path}: {kind}")]
pub struct ValidationError {
    /// Where the problem is.
    pub path: String,
    /// What the problem is.
    pub kind: ValidationErrorKind,
}

/// All validation problems found in a registry (never empty).
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationErrors(pub Vec<ValidationError>);

impl ValidationErrors {
    /// Iterate over the individual errors.
    pub fn iter(&self) -> std::slice::Iter<'_, ValidationError> {
        self.0.iter()
    }
}

impl fmt::Display for ValidationErrors {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} loot table validation error{}:",
            self.0.len(),
            if self.0.len() == 1 { "" } else { "s" }
        )?;
        for e in &self.0 {
            write!(f, "\n  - {e}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ValidationErrors {}

impl<'a> IntoIterator for &'a ValidationErrors {
    type Item = &'a ValidationError;
    type IntoIter = std::slice::Iter<'a, ValidationError>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// Errors that can happen while rolling.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RollError {
    /// No table with this name.
    #[error("unknown table `{0}`")]
    UnknownTable(String),
    /// A condition uses a predicate that was not registered on the roller.
    #[error("{path}: predicate `{name}` is not registered")]
    UnknownPredicate {
        /// Predicate name.
        name: String,
        /// Path of the entry using it.
        path: String,
    },
}

/// Errors from exact analysis.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AnalysisError {
    /// Rolling-related error (unknown table / predicate).
    #[error(transparent)]
    Roll(#[from] RollError),
    /// The exact computation would be too expensive (only possible for
    /// tables picking several entries *without* replacement).
    #[error("{table}: exact analysis is too expensive: {reason}")]
    TooComplex {
        /// The table.
        table: String,
        /// Why.
        reason: String,
    },
}

/// Errors from loading a registry from text or a file.
#[cfg(feature = "serde")]
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LoadError {
    /// Reading the file failed.
    #[error("failed to read {path}: {source}")]
    Io {
        /// The path.
        path: String,
        /// The I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The text could not be parsed.
    #[error("failed to parse {format}: {message}")]
    Parse {
        /// `"RON"`, `"JSON"` or `"TOML"`.
        format: &'static str,
        /// Parser message (includes position where available).
        message: String,
    },
    /// The file extension is not one of the enabled formats.
    #[error(
        "cannot tell the format of {path}; expected a .ron, .json or .toml extension (with the matching feature enabled)"
    )]
    UnknownFormat {
        /// The path.
        path: String,
    },
    /// The definitions parsed but failed validation.
    #[error(transparent)]
    Invalid(#[from] ValidationErrors),
}
