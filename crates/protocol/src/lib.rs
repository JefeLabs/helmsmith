pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The wire protocol between the daemon and its clients. The daemon reports
/// it in `GET /v1/health`, and a client refuses a daemon that reports another
/// number, even one of the same [`VERSION`]: every build carries the same
/// version, and a daemon outlives the app that started it, so the version
/// alone cannot tell a daemon built from other code.
///
/// Raise it by one, by hand, with any change after which a peer built before
/// the change and a peer built after it no longer understand each other: a
/// route or event type the other side relies on, a new variant of an enum on
/// the wire, a field that is no longer optional, a changed meaning. A field
/// the older side can ignore or default does not need it.
///
/// 6: the agent's environment (`[agent_env]` of `secrets.toml` in the
/// secrets overview and the check request). 7: an intent's origin in two
/// kinds (a feedback submission or a plugin record), and an agent started
/// from a local branch (`base` on `POST /v1/agents`). Two branches each
/// raised 5 to 6, so git merged the line as one edit and left 6: when two
/// branches meet, the number is one more than the higher of theirs.
/// 8: plugin actions: their routes, a plugin's actions in its status and
/// the catalog, and the event action_run_updated. 8 also covers what the
/// plan "mise when it is missing" changed while the number was 7: the
/// answer of the install route (`InstallAnswer`) and `GET …/install`.
/// 9: agent programs: a program's status and its check (GET /v1/programs,
/// POST /v1/programs/check), the event programs_updated, an agent's and an
/// intent's program (program on POST /v1/agents, PUT /v1/intents/{id}/program).
/// 10: monitors and alerts: their routes, the catalog's monitors and the
/// events alert_raised, alert_recovered and monitor_updated.
/// 11: sign-ins: GET /v1/sign-ins, POST /v1/sign-ins/check, PUT
/// /v1/sign-ins/settings and the event sign_ins_updated.
/// 12: agent isolation: the agent defaults' isolation; an agent's isolation
/// and delivery; container_engine in the programs status; container_git in
/// the secrets overview; Deliver and its answer; the close's body; isolation
/// on a new agent.
/// 13: sign-in assignment, on top of 12's container agent: PUT
/// /v1/sign-ins/agents/{program}, POST /v1/sign-ins/agents/{program}/sign-out,
/// and a program hold's reasons account_on_hold, organization, signed_out,
/// other_sign_in and gone.
/// 14: a plugin's vocabulary overrides (GET and PUT
/// /v1/plugins/{id}/vocabulary) and a record's links to agents and intents
/// (GET /v1/plugins/{id}/resources/{kind}/links); a resource's `fields` now
/// change at a change of the daemon's overrides, after which a client reads
/// the status route again.
/// 15: agent sandboxes: the agent defaults' sandbox (its default, Strands
/// Box's settings, the secrets' routes); an agent's sandbox; sandboxes in the
/// programs status; sandbox on a new agent; an agent's sandbox records (GET
/// /v1/agents/{id}/sandbox-records and …/{record}).
/// 16: the agent image's build: POST /v1/container-image/build and the error image_building.
/// 17: hosts through plugins: the role clone_url; a plugin's category host and
/// git_hosts in its status; git_hosts in a secret's status; a repository's host
/// (GET /v1/repos/hosts); an agent's pull request, drafted (with whether its
/// action offers a draft) and started (GET and POST
/// /v1/agents/{id}/pull-request); a clone from a host (POST /v1/repos: the
/// choice clone and clone_from); Deliver's compare_url from the holding plugin's
/// compare page.
/// 18: a message's mode: mode (ask, plan or agent) on the message and chat
/// bodies and on a chat message; modes in the programs status; and the
/// refusals 400 mode_unsupported and 409 mode_unavailable. An older daemon
/// would run Ask and Plan as Agent.
/// 19: an agent's folder and changes: GET /v1/agents/{id}/files (one folder,
/// ?path=) and GET /v1/agents/{id}/changes, with the errors invalid_path,
/// agent_files_unavailable and agent_files_timeout.
/// 20: a chat message's part: kind, part (folded), open, rev and updated_at;
/// the event message_updated; GET /v1/agents/{id}/messages/{seq}; the chat
/// stream's reasoning, data-part and data-thinking chunks, and each text's id
/// its message's.
/// 21: a program's models and thinking levels in its status; an agent's model
/// and effort; `PATCH /v1/agents/{id}`.
/// 22: prompt-based operations: GET, POST, PUT, DELETE /v1/prompt-operations…,
/// POST /v1/prompt-operations/{id}/calls, GET /v1/operation-calls, GET and PUT
/// /v1/settings/operation-caps, a monitor's operation (GET, PUT, DELETE
/// /v1/monitors/{id}/on-alert, GET /v1/monitor-follow-ups), the catalog's
/// operations, an intent's origin operation, and the events
/// prompt_operations_updated and operation_call_updated.
/// 23: sandboxes in the app: a sandbox record's `unplaced` (each variable
/// with its reason) and `said`; the programs status's `sign_in_variables` and
/// `sign_in_folder`; a save of the agent defaults refuses a route it adds or
/// changes that no sandbox tool can place.
/// 24: an agent's `working_copies`, `work_session_id` and `has_set`; an
/// intent's `more_repo_ids`; `GET /v1/agents/{id}/changes` answers each
/// working copy.
/// 25: flows kept by the daemon: GET /v1/flows, POST /v1/flows/fetch, GET,
/// PUT (with `replace`) and DELETE /v1/flows/{id}, POST
/// /v1/flows/{id}/pull-request, a refusal's problem (FlowErrorBody), the
/// refusal meta_hook_not_switchable, and the event flows_changed.
/// 26: flow runs: POST /v1/intents/{id}/flow-run, GET /v1/flow-runs (by
/// intent) and /v1/flow-runs/{id} (with ?nodes=1), POST …/stop, …/retry and
/// …/pull-request, POST /v1/flow-runs/{id}/steps/{step}/decision, …/done,
/// …/again and …/merge, GET and PUT /v1/settings/flow-runs, a refusal's
/// not_run (FlowErrorBody), an intent's flow_run_id, parent_intent_id and
/// origin flow_step, and the event flow_run_updated; a working copy's note in
/// GET /v1/agents/{id}/changes, and GET /v1/agents/{id}/files' refusal
/// agent_files_conditional_settings.
/// 27: terminals: POST, GET /v1/agents/{id}/terminals, DELETE
/// …/terminals/{terminal}, the socket …/terminals/{terminal}/stream and its
/// frames (a replay frame names its length), and the errors
/// terminal_unavailable, terminal_flow_step, terminal_folder_gone,
/// terminal_limit, terminal_not_found, invalid_terminal_size,
/// terminal_not_started and terminals_unavailable.
/// 28: the chat protocol: POST /v1/agents/{id}/chat/ag-ui (a turn as AG-UI
/// 1.0 events); the parts approval, ask, step and task, and a kind read but
/// never written; a chat message's part typed by its kind in the schema; the
/// chat frames.
/// 29: GET /v1/agents/{id}/file and /diff, and their answers FileText and FileDiff.
/// 30: the skill packs: GET and PUT /v1/skill-packs, POST
/// /v1/skill-packs/fetch and /v1/skill-packs/tags, the event
/// skill_packs_updated.
/// 31: live data: the socket GET /v1/live, its frames (subscribe,
/// unsubscribe, reset, batch, state) and codes, the error live_unavailable,
/// and the catalog's live_sources.
/// 32: a terminal's kind (OpenTerminalRequest.kind, Terminal.kind), a shell or a sidekick, and
/// the error sidekick_unavailable.
/// 33: the artifacts: GET and POST /v1/artifacts (a list of headers), GET
/// /v1/artifacts/{id} and /v1/artifacts/{id}/files/{name}, the errors bad_manifest, too_large,
/// artifact_not_found, file_not_found and artifacts_unavailable, the event
/// artifact_added.
/// 34: routines: GET and POST /v1/routines, PUT and DELETE /v1/routines/{id},
/// POST /v1/routines/{id}/enabled and /v1/routines/{id}/seen, GET
/// /v1/routines/{id}/runs, POST /v1/routines/runs-seen and
/// /v1/routines/check-schedule (a RoutineErrorBody with its field); FlowType;
/// an intent's origin routine; the errors bad_routine, bad_schedule,
/// routine_not_found, run_not_found, routine_newer, routines_full and
/// routines_unavailable; the events routines_changed and routine_run_updated.
/// 35: routines' runs: POST /v1/routines/{id}/run (RunNowRequest, RunNowAnswer,
/// RunPreview) and POST /v1/routines/{id}/runs/{run}/cancel; RunReason's run
/// codes; an intent's routine origin's model and effort; an operation call's
/// state waiting; Health's busy; the errors routine_working, routine_cap,
/// run_not_held and made_by_routine.
/// 36: an intent's kinds design and plan, and its group_id, role, references and skills;
/// CreateIntentRequest's and Patch's references; the refusals flow_document_kind,
/// document_place and references_not_copied; an agent's role; an artifact's made_by.role and
/// use; GET /v1/queue-groups and the event queue_groups_updated.
/// 37: routines' list says when it was read and each routine's preset (Routines.read_at, Routine.preset); routines' work: GET /v1/routines/{id}/work (RoutineWork, WorkRun).
/// 38: CLI mode: a terminal's kind cli, an agent's in_cli, a chat message's from_cli, a
/// notice's cli, and the errors cli_unavailable and sidekick_in_cli; routines' times: POST
/// /v1/routines/schedule (ScheduleSpan) and /schedule/days (ScheduleDays); the skill packs'
/// catalogue and a skill's text: GET /v1/skill-packs/skills (SkillCatalog, PackSkills,
/// PackSkill), GET /v1/skill-packs/skill-text, the errors skill_not_found and
/// skill_packs_timeout.
/// 38: a flow summary's `steps` and `step_count`.
pub const PROTOCOL: u32 = 38;

include!(concat!(env!("OUT_DIR"), "/wire_schema_hash.rs"));

#[cfg(feature = "schema")]
pub(crate) mod schema_helpers;

pub mod action;
pub mod agent;
pub mod agent_files;
pub mod artifacts;
pub mod chat;
pub mod cli;
pub mod daemon;
pub mod env;
pub mod event;
pub mod feedback;
pub mod flow;
pub mod flow_page;
pub mod flow_run;
pub mod hosts;
pub mod icon;
pub mod ids;
pub mod intent;
pub mod limits;
pub mod live;
pub mod monitor;
pub mod overrides;
pub mod pages;
pub mod palette;
pub mod parts;
pub mod plugin;
pub mod program;
pub mod prompt_operation;
pub mod queue;
pub mod references;
pub mod routine;
pub mod sandbox;
pub mod secret_files;
pub mod secrets;
pub mod sign_ins;
pub mod skill_packs;
pub mod terminal;
/// The one rule for the characters a plugin's text may not show
/// ([`text::hidden`]) and the line such a text is shown as ([`text::line`]),
/// from the plugin contract, so the daemon and the app clean by one rule.
pub use helmsmith_plugin_protocol::text;
