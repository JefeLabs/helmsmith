pub mod api;
pub mod flow_programs;
pub mod intent_groups;
pub mod live_inputs;
pub mod move_home;
pub mod programs;
pub mod record_link_sources;
pub mod routine_runs;
#[cfg(all(test, feature = "test-util"))]
mod service_intents_tests;
pub mod store;

// The kernel's modules, under the paths the daemon's code names them by.
pub use helmsmith_kernel::events;
pub use helmsmith_kernel::git;
pub use helmsmith_kernel::lifecycle;
pub use helmsmith_kernel::paths;
pub use helmsmith_kernel::repo_identity;
pub use helmsmith_kernel::repo_lock;
pub use helmsmith_kernel::tasks;
#[cfg(test)]
use helmsmith_kernel::test_log;
pub use helmsmith_kernel::tls;

// The features' crates, under the paths the daemon's code names them by.
pub use helmsmith_agents_service as agents;
pub use helmsmith_agents_service as service;
pub use helmsmith_agents_service::{agent_files, copy_settings, parts, ui_stream, working_copies};
pub use helmsmith_artifacts_service as artifacts;
pub use helmsmith_feedback_service as feedback;
pub use helmsmith_flows_service as flows;
pub use helmsmith_intents_service as intents;
pub use helmsmith_intents_service::{brief, polish, queue, record_intent};
pub use helmsmith_isolation_service as isolation;
pub use helmsmith_isolation_service::{engine, sandbox};
pub use helmsmith_limits_service as limits;
pub use helmsmith_limits_service::program_hold;
pub use helmsmith_live_service as live;
pub use helmsmith_monitors_service as monitors;
pub use helmsmith_operations_service as operations;
pub use helmsmith_plugins_service as plugins;
pub use helmsmith_plugins_service::record_links;
pub use helmsmith_repositories_service as repositories;
pub use helmsmith_repositories_service::repo_coord;
pub use helmsmith_routines_service as routines;
pub use helmsmith_secrets_service as secrets;
pub use helmsmith_sign_ins_service as sign_ins;
pub use helmsmith_skill_packs_service as skill_packs;
pub use helmsmith_terminals_service as terminals;
