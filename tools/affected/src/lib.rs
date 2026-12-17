//! The affected check: which crates of the Cargo workspace a change touches,
//! through Cargo's own dependencies and a hand-kept table of the ones Cargo
//! cannot see, and which changes ask for the full check instead.

mod glob;
mod manifest_diff;
mod set;

pub use set::{
    crates_missing_an_edge, read_config, verdict, workspace_from_metadata, Change, Config,
    CrateInfo, FullReason, LayoutRule, TestTarget, Verdict, Workspace,
};

/// Why the check's inputs could not be read.
#[derive(Debug, thiserror::Error)]
pub enum AffectedError {
    /// `cargo metadata`'s output is not the JSON the check reads.
    #[error("cargo metadata's output could not be read: {0}")]
    Metadata(#[from] serde_json::Error),
    /// The check's config (`affected.toml`) is not the TOML it reads.
    #[error("the check's config could not be read: {0}")]
    Config(#[from] toml::de::Error),
    /// A package's manifest is not inside the repository's root.
    #[error("the manifest of {package} is not inside the repository's root")]
    OutsideRoot {
        /// The package's name.
        package: String,
    },
}
