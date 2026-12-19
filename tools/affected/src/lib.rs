//! The affected check: which crates of the Cargo workspace a change touches,
//! through Cargo's own dependencies and a hand-kept table of the ones Cargo
//! cannot see, and which changes ask for the full check instead; the steps
//! a check after it takes, the test executables its one build made, the
//! environment cargo gives them and the order they start in, side by side,
//! and clippy's counted warnings per crate.

mod exec;
mod glob;
mod lints;
mod manifest_diff;
mod run;
mod schedule;
mod set;

pub use exec::{
    alone_runs, chosen_tests, config_env, dylib_search_path, packages_from_metadata, read_build,
    test_environment, Built, Chosen, PackageEnv, RunEnv, TestExecutable, TestRun, DYLIB_VAR,
};
pub use lints::{
    baselines_text, carried_baselines, counts_by_crate, judge, read_baselines, updated_baselines,
    Baselines, NO_CRATE,
};
pub use run::{
    changed_files, gone_crates, moved_crates, package_name, parse_args, plan_commands,
    renamed_files, renamed_in_place, run_id, stale_bin_folders, workspace_members, Action, Args,
    CommandLine, HelperBuild, Step, TestSelection, DEFAULT_JOBS, EXIT_CLEAN, EXIT_FAILED,
    EXIT_FULL, EXIT_TOOL, HELPER_BUILDS, PREBUILT_BINS_VAR, PREBUILT_FOLDER, USAGE,
};
pub use schedule::{longest_first, side_by_side, timing_key, Timings, TIMINGS_FILE};
pub use set::{
    crates_missing_an_edge, every_crate, read_config, verdict, workspace_from_metadata, Change,
    Config, CrateInfo, FullReason, LayoutRule, SoloTest, TestTarget, Verdict, Workspace,
};

/// Why the check's inputs could not be read.
#[derive(Debug, thiserror::Error)]
pub enum AffectedError {
    /// `cargo metadata`'s output is not the JSON the check reads.
    #[error("cargo metadata's output could not be read: {0}")]
    Metadata(#[from] serde_json::Error),
    /// The build's output is not cargo's JSON messages.
    #[error("the build's JSON output could not be read: {0}")]
    BuildOutput(serde_json::Error),
    /// The cargo config's `[env]` is not what the check can read, so it
    /// cannot give the tests what cargo would.
    #[error("the cargo config's [env] could not be read: {0}")]
    CargoConfig(String),
    /// An entry of the config's `solo` names no test executable the build
    /// made: never let pass, or the test it meant would run beside others.
    #[error("the config's solo names {0}, and the build made no such test executable")]
    UnknownSolo(String),
    /// The check's config (`affected.toml`) is not the TOML it reads.
    #[error("the check's config could not be read: {0}")]
    Config(#[from] toml::de::Error),
    /// A package's manifest is not inside the repository's root.
    #[error("the manifest of {package} is not inside the repository's root")]
    OutsideRoot {
        /// The package's name.
        package: String,
    },
    /// The lint baselines file is not the TOML the check reads.
    #[error("the lint baselines could not be read: {0}")]
    Baselines(toml::de::Error),
    /// The lint baselines' counts do not add up to their total.
    #[error("the lint baselines' counts add up to {sum}, not their total {total}")]
    BaselinesTotal {
        /// The sum of the crates' counts.
        sum: usize,
        /// The file's `total`.
        total: usize,
    },
    /// A crate renamed in place would carry its row onto a name that has
    /// its own: adding them would let the crate rise by the other's count.
    #[error("{old} was renamed to {new}, and the lint baselines already hold a row for {new}: carry the row by hand")]
    CarryOntoRow {
        /// The crate's name at the base.
        old: String,
        /// Its name now.
        new: String,
    },
}
