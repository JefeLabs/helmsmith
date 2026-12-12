# The Agent's Tools, Part 1, Plan A: Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-11.** Written against `feat/agent-tools` at `5fa6a7d2` (`main` at `46dea59d`, `PROTOCOL` 17).
> Built on **`feat/agent-tools`**. Plan B (the `file` and `diff` routes, their masking, the file and diff tabs and
> the clicks that open them) is a plan of its own; nothing here reads a file's text or a diff.

**Goal:** The right rail gains the active agent's tools (`Intent`, `Files`, `Changed files`), bright in the agent's
colour or muted with a reason, and each opens a right-dock panel: the agent's folder as a tree, the files its
branch changes, and its intent, read-only.

**Architecture:**
- **The daemon** answers two new `GET` routes on the agent's own daemon: `files` (one folder of the agent's folder)
  and `changes` (what its branch changes since its base). The wire types live in core
  (`crates/core/src/agent_files.rs`); the reading lives in the server (`crates/server/src/agent_files.rs`); the git
  calls live in `crates/server/src/git/agent_folder.rs`.
- **The client** gains `agent_files` and `agent_changes`.
- **The app** gains `AgentToolCommands` on the link, a pure model (`crates/app/src/agent_tools_vm.rs`: the texts,
  which tool is bright, the tree's lines, when to read), `RailEntry::Agent(AgentTool)`, one function for "the
  active agent", and three right-dock panels in `crates/app/src/views/agent_tools/`.

**Tech Stack:** Rust stable, edition 2021; axum; tokio (`time::timeout`, `fs`); GPUI through `gpui-kit` 0.11.0
(`Button`, `TextView`, the `DockArea` right group); `smithagents-client`; contractgen. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-12-11-agent-tools-files-and-changes-design.md` (part 1, Plan A only), with
decisions 304 and 305 and their additions at the end of `.superpowers/roadmap/decisions.md`.

## Global Constraints

- Tests never run a real claude, agy, codex, gh, mise, docker, sbx, box, ssh or work; git runs only in temporary
  repositories with GIT_CONFIG_NOSYSTEM=1 and GIT_CONFIG_GLOBAL=/dev/null and an invented identity. No test launches
  the app, captures the screen, opens a native dialog or posts a notification; the app's tests draw in test
  windows.
- The daemon's log never holds a path, a file's name or text, or a branch name; a refusal is logged as its code. The
  app's log holds counts and codes only. No test or assertion message prints a real path, id or account detail.
- No migration. Clippy's workspace warning count stays 2936 (the gate's clippy line). TDD: each test is seen failing
  on its subject before the code.
- Texts exactly as the spec's Texts table. Guides and code comments name no decision, plan, task, branch or review
  item. Say Workspace, never "Space".
- Builders run cargo under `nice -n 10`.
- **The texts** (copy them, never retype; `−` is U+2212, `↻` is U+21BB), all `pub const` in `agent_tools_vm.rs`:

  | Constant | Text |
  |---|---|
  | `NO_AGENT` | `Open an agent's chat to use its tools.` |
  | `UNAVAILABLE` | `Not available yet for an agent in a container or a sandbox.` |
  | `NO_SOURCE_CONTROL` | `This repository was added without source control.` |
  | `NO_INTENT` | `This agent is not working on an intent.` |
  | `NO_CHANGES` | `No changes yet.` |
  | `FOLDER_CUT` | `Only the first 2,000 entries are shown.` |
  | `CHANGES_CUT` | `Only the first 1,000 changed files are shown.` |
  | `READ_FAILED` | `Could not read the agent's files. Press ↻ to try again.` |
  | `OPEN_IN_INTENTS` | `Open in Intents` |
  | `REFRESH` | `Refresh` |

  Plus the labels `Intent`, `Files`, `Changed files`, the title `Changed files {n}`, `Against {branch}`, and the
  counts `+{added} −{removed}` and `binary`.
- **The bounds:** a folder answers at most 2,000 entries (`MAX_FOLDER_ENTRIES`), changes at most 1,000 files
  (`MAX_CHANGED_FILES`); the whole of one route's work answers within `crate::git::local_timeout()` (60 s), past
  it 504 `agent_files_timeout`.
- **`render` is pure:** no read starts, no entity is updated and nothing is notified in a `render`
  (`crates/app/tests/architecture_remed.rs`). Reads start from observers and click handlers.
- **Git in the daemon** runs only through `crate::git` functions awaited in the handler's own task: never inside
  `detached`, `tokio::spawn` or `spawn_blocking`, so a test's `with_git_program` and `with_git_timeout` (task-locals)
  reach it. File work goes through `tokio::fs`.
- No new function over about 100 lines; no `.unwrap()`/`.expect()` outside tests; `# Errors` on every public
  function returning a `Result`.

## Calls this plan makes where the spec is open

1. **The active agent is one function:** `WorkspaceAgentsState::active_agent(&self) -> Option<&Agent>`, today the
   agent of `active_tab()`, or `None` when that agent is gone. The rail and every panel call it and nothing else;
   when the center holds groups of tabs, only its body changes. No new code calls `active_tab()`.
2. **Who is refused (409) is one core predicate,** `Agent::folder_is_readable()`: false for `Isolation::Container`
   and for any agent with a `sandbox` (Docker Sandboxes and Strands Box). `works_on_host()` cannot serve: it is
   true for a Strands Box agent. The daemon's refusal and the app's muted rule both call it.
3. **The tools are one ordered list, `AgentTool`,** drawn as `RailEntry::Agent(AgentTool)`. `AgentTool::ALL` is
   the owner's order, `Intent, Context, Files, Changed files, Terminal, Run, Logs, Browser`, holding only the tools
   that work: here `[Intent, Files, ChangedFiles]`. Each variant carries everything about its tool in its own match
   arms (label, icon, element id, `as_str`, and `light`: when it applies and its hover sentence), so a later plan adds
   a variant at its place in `ALL` with its arms and its view, and nothing else. `RailEntry::ALL` stays the three
   built-ins. `as_str`: `agent_intent`, `files`, `changed_files`; `parse` knows them, so a shown agent tool is
   remembered in `app-state.json` like the others (with no active agent at the next start, its panel says
   `NO_AGENT`).
4. **Muted sentences, when several apply,** in this order: no active agent; then a container or sandbox agent
   (`Files`, `Changed files`); then no source control (`Changed files`). An agent whose repository the app does not
   know gets `NO_SOURCE_CONTROL` on `Changed files`.
5. **Paths refused with 400 `invalid_path`,** beyond the spec's four (absolute, `..`, NUL, backslash): an empty
   segment (so `a//b` and a trailing `/`), a `.` segment, a `.git` segment, a path through a link, a path that
   names nothing or names a file, and an agent folder that no longer exists. The empty path is the root.
6. **Listing:** a link sorts with the files; an entry that is neither a file, a folder nor a link (a socket, a
   pipe) is left out; a name that is not UTF-8 is left out; `size` is sent for files only. `.git` (a folder, or a
   worktree's file) is left out at every level. Ignored entries are dropped, then the rest is sorted, then cut.
   `.git` is matched without regard to ASCII case (`eq_ignore_ascii_case`), in the listing and in a path's
   segments, since `.GIT` names the same folder on a case-insensitive disk.
7. **Ignored paths** are asked of git in the folder being listed (`git check-ignore -z --stdin`), so a nested
   repository's own rules apply inside it. A tracked file that matches an ignore rule stays.
8. **The base** is the pull request draft's rule, one function shared by both
   (`crate::hosts::base_branch`): the intent's `base_branch`, else the repository's default branch. When that
   branch no longer resolves, or shares no commit with `HEAD`, the list is counted from `HEAD` (uncommitted and
   untracked only) and still names that base.
9. **Untracked files** are counted by the daemon: a link is 1 line added; a file whose first 8 KiB hold a NUL is
   `binary`; any other file counts its lines. An untracked nested repository (git lists it as `sub/`) is listed as
   `added`, path without the `/`, with no counts and `binary: false`. A path that is not UTF-8 is left out.
10. **Statuses:** git's `T` (type change) and `U` (unmerged) are `modified`; `C` never appears (no `-C`).
11. **The client gives up first:** the two calls use `READ_TIMEOUT` (30 s), under the daemon's 60 s. The app shows
    `READ_FAILED` for any failure, so the person sees the same line either way.
12. **The count at zero:** the title is `Changed files` (no `0`), also while the first read is in flight; past the
    cut it shows the count it holds (`Changed files 1000`), with `CHANGES_CUT` under the list.
13. **Panels** draw a title row (`pane_heading`: `Files`, `Changed files {n}`, `Intent`) and below it the agent's
    header (a 2 px bar in its colour, its name, and `↻` for `Files` and `Changed files` while the tool applies).
    With no active agent there is no header, only the sentence.
14. **Turn end** is the active agent's state leaving `Working` or `Quiet` (`turn_ended`), not `ChatsEvent::TurnEnded`,
    which is sent only for a turn the native chat sent.
15. **Files' refresh** reads the root and every open folder again. A folder read answered `invalid_path` (it went
    away) closes that folder silently; any other failure draws `READ_FAILED` beneath it (or alone, for the root).
16. **A first read** shows no list and no loading text; a re-read of the same agent keeps the old list until the
    answer; a read for another agent clears the list first.

## Review Focus

1. **The agent's own git runs in the same folder at the same moment** (a commit, a rebase): the daemon's reads take
   no lock and never write the index (`GIT_OPTIONAL_LOCKS=0`). Task 2's
   `the_changes_read_takes_no_lock_and_leaves_the_index_as_it_was`.
2. **Odd names** (a space, non-ASCII letters, a newline, a leading `-`): each listed and each change's path exactly
   as on disk. Task 1's `odd_names_are_listed_as_they_are`; Task 2's `odd_names_keep_their_paths_in_the_changes`.
3. **A nested repository inside the agent's folder:** listed as a folder, opened with its own ignore rules, and
   listed once in the changes. Task 2's `a_nested_repository_is_a_folder_with_its_own_ignores_and_one_change`.
4. **The intent's base branch was deleted or never existed here:** the list still answers, from `HEAD`, naming that
   base. Task 2's `a_base_that_does_not_resolve_counts_from_head`.
5. **Answers arriving late:** a previous agent's answer, or an older read's, never replaces what is drawn. Task 4's
   `switching_agents_drops_the_previous_agent_s_answer` and Task 5's
   `a_changes_answer_for_the_previous_agent_is_dropped`.

## The spec against the code (for the builders)

- "404 `agent_not_found` for an unknown or closed agent, as today": today `open_agent` answers a closed agent 409
  `agent_closed` (`crates/server/src/service/agents.rs:508`). Coordinator's ruling: follow today, through
  `open_agent`: 404 `agent_not_found` for an unknown agent, 409 `agent_closed` for a closed one (the spec is
  corrected to say so).
- "within git's usual timeout (`with_git_timeout`)": `with_git_timeout` is test-only
  (`crates/server/src/git/exec.rs:326`); the real bound is `local_timeout()` (`LOCAL_TIMEOUT`, 60 s), and
  `GitError::TimedOut` maps to 500 `git_error` today (`service/error.rs:214`), so 504 needs its own mapping.
- The client's `READ_TIMEOUT` (30 s) is shorter than that 60 s (call 11).
- "Files … not for an agent in … a Strands Box": `works_on_host()` is true for one (call 2).
- "its tabs' top border": a tab draws the agent's colour as a dot today (`views/tabs.rs:113`), from the same
  `agent_accent` (`views/center.rs:172`). The rail uses that colour; this plan changes no tab.

---

### Task 1: The agent's folder, listed (`files`)

**Files:**
- Create: `crates/core/src/agent_files.rs`; modify `crates/core/src/lib.rs` (module), `crates/core/src/agent.rs`
  (`folder_is_readable` and its unit test).
- Create: `crates/server/src/agent_files.rs`, `crates/server/src/git/agent_folder.rs`,
  `crates/server/src/api/agent_files.rs`.
- Modify: `crates/server/src/lib.rs` (module), `crates/server/src/git/mod.rs` (module and `pub use`),
  `crates/server/src/service/error.rs` (variant, `logged`, `status_and_code`), `crates/server/src/api/mod.rs`
  (route beside `sandbox-records`, module).
- Modify: `tools/contractgen/src/lib.rs` (`wire_types!`, in name order); regenerate
  `crates/core/wire-schema.json`, `web/src/generated/wire.ts`, `crates/server/tests/fixtures/wire_golden.json`.
- Modify: `crates/client/src/api/agents.rs`.
- Test: create `crates/server/tests/agent_files.rs` (a `[[test]]` in `crates/server/Cargo.toml` with
  `required-features = ["test-util"]`); modify `crates/server/tests/common/hosts.rs` (`agent_with`);
  modify `crates/smithagentsd/tests/daemon_process.rs`.

**Interfaces:**
- Produces (core, all `Debug, Clone, PartialEq, Eq, Serialize, Deserialize`, `JsonSchema` under `schema`):
  ```rust
  pub const MAX_FOLDER_ENTRIES: usize = 2_000;
  #[serde(rename_all = "snake_case")] pub enum EntryKind { File, Folder, Link }
  pub struct FolderEntry { pub name: String, pub kind: EntryKind,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub size: Option<u64> }
  pub struct FolderListing { pub entries: Vec<FolderEntry>, pub truncated: bool }
  impl Agent { pub fn folder_is_readable(&self) -> bool }
  ```
- Produces (server):
  ```rust
  // crates/server/src/agent_files.rs
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum FilesRefusal { InvalidPath, Unavailable, TimedOut }
  impl FilesRefusal { pub fn code(self) -> &'static str }   // "invalid_path", "agent_files_unavailable", "agent_files_timeout"
  impl fmt::Display for FilesRefusal  // "a path is relative to the agent's folder, separated by /, and stays inside it";
                                      // "the daemon does not read the folder of an agent in a container or a sandbox";
                                      // "reading the agent's folder took too long"
  pub(crate) async fn list_folder_of(agent: &Agent, repo: &Repo, path: &str) -> Result<FolderListing, ServiceError>
  // crates/server/src/git/agent_folder.rs
  pub async fn ignored_names(folder: &Path, names: &[String]) -> Result<HashSet<String>, GitError>
  // crates/server/src/service/error.rs
  ServiceError::AgentFiles(FilesRefusal)   // 400 / 409 / 504 with its code; logged() == "refused: <code>"
  // crates/server/src/api/agent_files.rs, route GET /v1/agents/{id}/files
  pub(super) async fn agent_files(State(s): State<AppState>, ApiPath(id): ApiPath<String>, uri: Uri)
      -> Result<Json<FolderListing>, ApiError>
  ```
- Produces (client): `pub async fn agent_files(&self, id: AgentId, path: &str) -> Result<FolderListing, ClientError>`
  (`segments_url(&format!("/v1/agents/{id}/files"), &[], params)`, `params` holding `("path", path)` only when
  `path` is not empty; `fetch_read`).
- Produces (server tests): `pub async fn agent_with(store, repo, worktree, branch, intent, change: impl FnOnce(&mut Agent)) -> Agent`
  in `common/hosts.rs`; `agent_on` becomes `agent_with(.., |_| {})`.

**The handler, in order:** `agent_id` → the service's `open_agent` (none → `AgentNotFound`, 404; `closed_at` set → `AgentClosed`, 409, as every agent route) →
`!agent.folder_is_readable()` → `AgentFiles(Unavailable)` → the repository (`RepoNotFound`) → the `path` query
(`query_pairs(&uri, "")`, `once`) → `tokio::time::timeout(crate::git::local_timeout(), list_folder_of(..))`, its
`Elapsed` and any `GitError::TimedOut` → `AgentFiles(TimedOut)`. Dropping the route's future at the deadline kills
a git still running (`run`'s `GroupKiller`, `crates/server/src/git/exec.rs:545`). The handler logs nothing.

**`list_folder_of`:** check the path's segments (call 5); `root = canonicalize(agent.worktree_path)`; walk the
segments from `root` with `symlink_metadata`, refusing a link or a missing or non-folder segment; then
`canonicalize` the target and refuse it unless it `starts_with(root)` (both sides canonical: macOS temporary
folders sit behind a link). Read the entries (call 6), drop `ignored_names` only when `repo.source_control` is
`Some` (a plain folder runs no git), sort (folders, then files and links; each by `to_lowercase()`, then exactly),
cut at `MAX_FOLDER_ENTRIES` with `truncated`.

**`ignored_names`:** `git check-ignore -z --stdin` run in `folder` with the names NUL-separated on stdin; its
NUL-separated output is the ignored names. Exit 1 means none is ignored (not an error). Run through
`isolated_command` with `GIT_OPTIONAL_LOCKS=0`.

- [ ] **Step 1: Write the failing tests**

  Server tests (`crates/server/tests/agent_files.rs`). At the top, the file's own helpers:
  - `git_in(dir, args)`: the real git (`smithagents_server::git::programs_to_test()[0].0`) with `env_clear`, `PATH`,
    `HOME=<scratch>`, `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `LC_ALL=C`, author and committer
    `Test` / `test@example.invalid`, `-c commit.gpgsign=false`; panics on failure without printing a path.
  - `standin(dir) -> PathBuf`: the daemon's git for these tests (the daemon strips `GIT_CONFIG_*` from its own
    environment, so the isolation must sit in the script), as `common/clone.rs` builds its own:
    ```sh
    #!/bin/sh
    echo called >> '@DIR@/calls'
    n=0
    while [ -e '@DIR@/slow' ] && [ "$n" -lt 400 ]; do sleep 0.05; n=$((n + 1)); done
    export HOME='@DIR@/home' GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
    exec '@REAL@' "$@"
    ```
  - Every request goes through `common::hosts::api(&store, &bus, &manager).get(uri)` inside
    `with_git_program(standin, …)` (the router's `oneshot` runs in the test's task). The store is
    `Store::open_in_memory`; repositories are inserted directly (`store.insert_repo`) with
    `source_control: Some(SourceControl::Git { default_branch: "main" })` or `None`, never through `add_repo`
    (its git is not isolated); agents through `agent_with`.

  Tests (each asserts the status and the JSON's `error` code where it is a refusal):
  - `the_root_lists_folders_then_files_each_by_name`: a plain folder with `b.txt` (3 bytes), `A.txt`, `a.txt`,
    `l.txt` (a link to `b.txt`), `src/`, `Docs/` → `GET /v1/agents/{id}/files` is 200, names
    `["Docs", "src", "A.txt", "a.txt", "b.txt", "l.txt"]`, kinds `folder, folder, file, file, file, link`,
    `b.txt`'s `size` is 3, `Docs` and `l.txt` have no `size` key, `truncated` false; `?path=src` lists `src`.
  - `a_link_is_listed_and_never_followed`: `out` links to a folder outside, `inner` links to `src` →
    `?path=out` and `?path=inner` are both 400 `invalid_path`; `?path=inner%2Fx` too.
  - `a_path_that_is_not_plain_and_relative_is_refused`: each of `%2Fetc`, `..`, `src%2F..%2F..`, `a%5Cb`,
    `src%00`, `.%2Fsrc`, `src%2F%2Fx`, `src%2F`, `.git`, `.GIT`, `nope`, `b.txt` → 400 `invalid_path`.
  - `git_and_ignored_paths_are_left_out_under_source_control`: a git repository (`git_in`) holding `.gitignore`
    (`target/` and `*.log`), `keep.rs`, `a.log`, `target/x`, and `forced.log` added with `git add -f` and
    committed → names `[".gitignore", "forced.log", "keep.rs"]`.
  - `a_plain_folder_leaves_out_only_git_and_runs_no_git`: a plain folder holding a `.git` folder, `.gitignore`
    (`*.log`), `a.log`, and `sub/.git` as a file beside `sub/x` → root names `["sub", ".gitignore", "a.log"]`;
    `?path=sub` names `["x"]`; the stand-in's `calls` file does not exist.
  - `a_folder_of_more_than_2000_entries_answers_its_first_2000`: 2,001 files `f0000`..`f2000` → 2,000 entries,
    the last `f1999`, `truncated` true.
  - `odd_names_are_listed_as_they_are` (Review Focus 2): `with space.txt`, `ünï.txt`, `line\nbreak.txt`,
    `-dash.txt` → each name exactly; `?path=` of a folder named `with space` lists it.
  - `an_agent_in_a_container_or_a_sandbox_is_refused`: agents with `Isolation::Container`; `Worktree` with
    `AgentSandbox { provider: DockerSandboxes, policy: None }`; `Folder` with `provider: StrandsBox` → each 409
    `agent_files_unavailable`.
  - `an_unknown_agent_is_not_found_and_a_closed_one_is_closed`: a new `AgentId` → 404 `agent_not_found`; an agent
    closed with `store.close_agent` → 409 `agent_closed`.
  - `a_read_past_git_s_time_answers_agent_files_timeout`: a git repository, the stand-in's `slow` file present,
    under `with_git_timeout(Duration::from_millis(500), …)` → 504 `agent_files_timeout`.
  - `a_timeout_is_logged_as_its_code_and_names_nothing`: as above, in a folder whose name holds a made-up
    `MARK` and with `?path=` holding it; through `common::logs` → the log holds `agent_files_timeout` and no line
    holds `MARK` (the assertion prints neither the log nor the path).

  Core unit tests: `folder_is_readable_is_false_in_a_container_and_in_any_sandbox` (in `agent.rs`'s `tests`:
  folder and worktree agents true; container, Docker Sandboxes and Strands Box false);
  `a_folder_entry_without_a_size_has_no_size_key` (in `agent_files.rs`: the JSON of a folder entry is
  `{"name":"src","kind":"folder"}`, and it reads back).

  Daemon process (`a_daemon_runs_no_git_until_git_is_asked_for`, before its `!calls.exists()` assert): write
  `notes.txt` into the plain folder; `client.agent_files(agent.id, "")` holds `notes.txt` (`kind` file) and no
  `.git`; `client.agent_files(agent.id, "..")` is `ClientError::Api { status: 400, code: "invalid_path", .. }`.

- [ ] **Step 2: Run them and see each fail on its subject**

  Run: `nice -n 10 cargo test -p smithagents-server --features test-util --test agent_files`,
  `nice -n 10 cargo test -p smithagents-core --lib agent`, and
  `nice -n 10 cargo test -p smithagentsd --test daemon_process a_daemon_runs_no_git_until_git_is_asked_for`.
  Expected: the routes answer 404 (no route) and the core and client names do not exist yet.

- [ ] **Step 3: Implement** the Interfaces above, then `nice -n 10 cargo run -q -p contractgen -- generate`.

- [ ] **Step 4: Run the tests and the wire checks**

  Run Step 2's commands, then `nice -n 10 cargo run -q -p contractgen -- check` and
  `nice -n 10 cargo test -p smithagents-core --test wire_schema` (the schema's hash and the golden fixtures).
  Expected: all pass.

- [ ] **Step 5: Commit**: `feat(server): the agent's folder, one folder at a time` (the three generated files
  included).

---

### Task 2: What the agent's branch changes (`changes`)

**Files:**
- Modify: `crates/core/src/agent_files.rs`; `crates/server/src/agent_files.rs`;
  `crates/server/src/git/agent_folder.rs` (functions and a unit test); `crates/server/src/hosts.rs` (extract
  `base_branch`, `check_pull_request` calls it); `crates/server/src/api/agent_files.rs`;
  `crates/server/src/api/mod.rs`; `tools/contractgen/src/lib.rs` and the three generated files;
  `crates/client/src/api/agents.rs`.
- Test: `crates/server/tests/agent_files.rs`; `crates/smithagentsd/tests/daemon_process.rs`.

**Interfaces:**
- Consumes: Task 1's `FilesRefusal`, `ServiceError::AgentFiles`, `agent_with`, `git_in`, `standin`.
- Produces (core):
  ```rust
  pub const MAX_CHANGED_FILES: usize = 1_000;
  #[serde(rename_all = "snake_case")] pub enum ChangeStatus { Added, Modified, Deleted, Renamed }
  pub struct ChangedFile { pub path: String, pub status: ChangeStatus,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub from: Option<String>,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub added: Option<u64>,
      #[serde(default, skip_serializing_if = "Option::is_none")] pub removed: Option<u64>,
      pub binary: bool }
  pub struct ChangesListing { pub git: bool, pub base: Option<String>, pub files: Vec<ChangedFile>, pub truncated: bool }
  impl ChangesListing { pub fn plain() -> Self }   // {"git":false,"base":null,"files":[],"truncated":false}
  ```
  `base` is always serialized (`null` when `None`).
- Produces (server):
  ```rust
  pub(crate) fn base_branch(intent: Option<&Intent>, repo: &Repo) -> String          // crate::hosts
  pub(crate) async fn list_changes_of(agent: &Agent, repo: &Repo, base: &str) -> Result<ChangesListing, ServiceError>
  // crate::git::agent_folder
  pub async fn start_of(folder: &Path, base: &str) -> Result<String, GitError>     // merge-base commit, else HEAD's
  pub async fn tracked_changes(folder: &Path, start: &str) -> Result<Vec<ChangedFile>, GitError>
  pub async fn untracked_paths(folder: &Path) -> Result<Vec<String>, GitError>
  pub(crate) fn parse_tracked(name_status: &[u8], numstat: &[u8]) -> Vec<ChangedFile>
  // route GET /v1/agents/{id}/changes
  pub(super) async fn agent_changes(State(s): State<AppState>, ApiPath(id): ApiPath<String>)
      -> Result<Json<ChangesListing>, ApiError>
  ```
- Produces (client): `pub async fn agent_changes(&self, id: AgentId) -> Result<ChangesListing, ClientError>`
  (`fetch_read`).

**The handler:** as Task 1's through the repository; a plain repository answers `ChangesListing::plain()` before
any git; else the intent (`agent.intent_id` → `s.store.get_intent`, a missing one is none) → `base_branch` →
`timeout(local_timeout(), list_changes_of(..))`, mapped as in Task 1.

**The git commands** (each through `isolated_command` with `GIT_OPTIONAL_LOCKS=0`, the base through
`branch_or_commit`):
- `start_of`: `git merge-base <base> HEAD`; when it fails (no such branch, or no common commit),
  `git rev-parse --verify HEAD^{commit}`.
- `tracked_changes`: `git -c diff.autoRefreshIndex=false diff --name-status -z -M --no-ext-diff --no-textconv
  <start>` and the same with `--numstat` in place of `--name-status` (the commit against the folder as it is now),
  joined by `parse_tracked`. `diff.autoRefreshIndex=false` and `GIT_OPTIONAL_LOCKS=0` together keep `git diff`
  from writing the index back.
- `untracked_paths`: `git ls-files --others --exclude-standard -z`, run in the agent's folder.

**`parse_tracked`'s two formats** (the one place the plan gives the input shape, since `-z` rename records differ
from every other):
- `--name-status -z`: `<status>\0<path>\0`, and for a rename `R<score>\0<old>\0<new>\0`.
- `--numstat -z`: `<added>\t<removed>\t<path>\0`, for a rename `<added>\t<removed>\t\0<old>\0<new>\0`, and `-\t-\t`
  for a binary file.
- Join on the new path. `A` added, `M` modified, `D` deleted, `R` renamed with `from`, `T` and `U` modified (call
  10); a path that is not UTF-8 is left out.

**`list_changes_of`:** `start_of`, `tracked_changes` and `untracked_paths`; merge them, sort by path (byte order),
cut at `MAX_CHANGED_FILES` with `truncated`, and only then count the untracked files that were kept (call 9), so a
large untracked tree is never read whole; `base: Some(base)`, `git: true`.

- [ ] **Step 1: Write the failing tests**

  Unit test in `git/agent_folder.rs`: `parse_tracked_reads_git_s_nul_separated_records` with
  ```rust
  let name_status = b"M\0a.txt\0R087\0old name.txt\0new name.txt\0D\0gone.txt\0A\0added.bin\0T\0link\0";
  let numstat = b"1\t0\ta.txt\x000\t0\t\0old name.txt\0new name.txt\x000\t1\tgone.txt\0-\t-\tadded.bin\x001\t1\tlink\0";
  ```
  → `a.txt` modified +1 −0; `new name.txt` renamed `from: "old name.txt"` +0 −0; `gone.txt` deleted +0 −1;
  `added.bin` added, `binary`, no counts; `link` modified +1 −1.

  Server tests (`crates/server/tests/agent_files.rs`), each repository built with `git_in` on `main`:
  - `changes_count_committed_uncommitted_and_untracked_files_since_the_branch_left_main`: `main` holds `.gitignore`
    (`*.log`), `a.txt` (`1\n2\n3\n`), `gone.txt` (`g\n`) and `old.txt` (ten lines); the folder moves to branch
    `work` and commits `a.txt` with a fourth line; `main` then gains `main-only.txt` (checkout `main`, commit,
    checkout `work`); last, uncommitted: `gone.txt` deleted, `git mv old.txt new.txt`, untracked `fresh.txt`
    (`x\ny\n`) and `skip.log`. The agent is on `work` in that folder → `GET /v1/agents/{id}/changes` is
    `{"git": true, "base": "main", "truncated": false}` with files, in order: `a.txt` modified +1 −0, `fresh.txt`
    added +2 −0, `gone.txt` deleted +0 −1, `new.txt` renamed from `old.txt` +0 −0; none `binary`; neither
    `skip.log` nor `main-only.txt`.
  - `a_binary_file_says_binary_and_has_no_counts`: a committed change to `img.bin` holding NUL bytes, and an
    untracked `new.bin` with a NUL in its first 8 KiB → both `binary: true`, without `added` or `removed`.
  - `the_intent_s_base_branch_is_the_base`: branch `release` exists; an intent (`common::hosts::intent_on`,
    `base_branch: Some("release")`) and the agent working on it → `base` is `release`; an agent with no intent →
    `main`.
  - `a_base_that_does_not_resolve_counts_from_head` (Review Focus 4): the intent's base is `gone-branch`, which
    does not exist → 200, `base` `gone-branch`, files only the uncommitted and untracked ones (the committed
    `a.txt` change is not listed).
  - `a_plain_folder_answers_no_git_and_runs_none`: → the JSON equals
    `{"git": false, "base": null, "files": [], "truncated": false}`; the stand-in's `calls` file does not exist.
  - `more_than_1000_changed_files_answers_the_first_1000`: 1,001 untracked files → 1,000 files, `truncated` true.
  - `the_changes_read_takes_no_lock_and_leaves_the_index_as_it_was` (Review Focus 1): rewrite a tracked file with
    its same text (its stat changes); keep `.git/index`'s bytes and modified time; read the changes → both
    unchanged, and `.git/index.lock` does not exist.
  - `odd_names_keep_their_paths_in_the_changes` (Review Focus 2): untracked `with space.txt`, `ünï.txt`,
    `line\nbreak.txt`, and a committed change to `-dash.txt` → each `path` exactly.
  - `a_nested_repository_is_a_folder_with_its_own_ignores_and_one_change` (Review Focus 3): `sub/` is a repository
    of its own (not added to the outer one) holding `.gitignore` (`*.tmp`), `a.tmp`, `b.rs` → `files` lists `sub`
    as a folder; `?path=sub` names `[".gitignore", "b.rs"]`; `changes` lists `sub` once, `added`, no counts,
    `binary` false.
  - `changes_past_git_s_time_answer_agent_files_timeout`: the `slow` file present, `with_git_timeout(500 ms)` → 504
    `agent_files_timeout`.
  - Extend Task 1's `an_agent_in_a_container_or_a_sandbox_is_refused` and
    `an_unknown_agent_is_not_found_and_a_closed_one_is_closed` to ask `changes` as well (409; 404 and 409).

  Daemon process (same test, before the `!calls.exists()` assert): `client.agent_changes(agent.id)` equals
  `ChangesListing { git: false, base: None, files: vec![], truncated: false }`.

- [ ] **Step 2: Run them and see each fail on its subject**

  Run: `nice -n 10 cargo test -p smithagents-server --features test-util --test agent_files`,
  `nice -n 10 cargo test -p smithagents-server --features test-util --lib agent_folder`, and the daemon process
  test as in Task 1. Expected: the route answers 404 (no route); `parse_tracked` and `agent_changes` do not exist.

- [ ] **Step 3: Implement** the Interfaces above; `contractgen -- generate`.

- [ ] **Step 4: Run** Step 2's commands, Task 1's wire checks, and
  `nice -n 10 cargo test -p smithagents-server --features test-util --test agent_pull_request` (the shared base
  rule). Expected: all pass.

- [ ] **Step 5: Commit**: `feat(server): what an agent's branch changes`.

---

### Task 3: The rail's agent tools, bright or muted, and their panels' frames

**Files:**
- Create: `crates/app/src/agent_tools_vm.rs` (module in `crates/app/src/lib.rs`);
  `crates/app/src/views/agent_tools/mod.rs`, `files.rs`, `changed_files.rs`, `intent.rs` (module in
  `crates/app/src/views/mod.rs`).
- Modify: `crates/app/src/views/rail.rs` (`RailEntry::Agent`, `AgentToolButton`, the group in `rail()`);
  `crates/app/src/shell_state/domains.rs` (`active_agent`); `crates/app/src/shell.rs` (three panels in
  `right_panels` and the dock group, panel names, `observe` of `services.intents`, the buttons handed to `rail()`).
- Test: create `crates/app/tests/agent_tools_vm.rs` and `crates/app/tests/agent_tools.rs`.

**Interfaces:**
- Produces (`agent_tools_vm.rs`): the text constants above, and
  ```rust
  /// The agent's tools on the rail, top to bottom; a tool joins only once it works.
  #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
  pub enum AgentTool { Intent, Files, ChangedFiles }
  /// What a tool's rule reads of the active agent.
  pub struct ToolSubject<'a> { pub agent: &'a Agent, pub repo: Option<&'a Repo>, pub intent_known: bool }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ToolLight { Bright, Muted(&'static str) }
  impl AgentTool {
      pub const ALL: [AgentTool; 3];                                   // [Intent, Files, ChangedFiles]
      pub fn label(self) -> &'static str;
      pub fn light(self, subject: Option<&ToolSubject<'_>>) -> ToolLight;  // None: Muted(NO_AGENT); else this tool's own rule (call 4)
  }
  ```
  A later tool's rule reads what it needs from `ToolSubject` (a field added with that tool); the rail, the shell and
  the panels never match on the tool to decide whether it applies.
- Produces (rail): `RailEntry::Agent(AgentTool)` (`label` from the tool; `element_id` `rail-agent-intent`,
  `rail-files`, `rail-changed-files`; `icon` `Target`, `FolderTree`, `FileDiff`; `placement` right; `as_str`
  `agent_intent`, `files`, `changed_files`; `parse` searches `ALL` then `AgentTool::ALL`), and
  `pub struct AgentToolButton { pub entry: RailEntry, pub light: ToolLight, pub accent: Option<Hsla> }`, one new
  `rail()` argument `agent_tools: Vec<AgentToolButton>`.
- Produces (state): `pub fn active_agent(&self) -> Option<&Agent>` on `WorkspaceAgentsState`. Its doc says it is
  the agent of the shown tab and the one place that decides it; it names no decision or branch.
- Produces (`views/agent_tools/mod.rs`):
  ```rust
  pub fn active_tool_light(tool: AgentTool, services: &ShellServices, cx: &App) -> ToolLight  // the ToolSubject of active_agent(), then tool.light
  pub(crate) fn agent_colour(agent: &Agent, native: Option<&NativeTheme>) -> Option<Hsla>  // center.rs:172's rule
  pub(crate) fn tool_shown(tool: AgentTool, services: &ShellServices, cx: &App) -> bool   // right view is it, and the dock is open
  ```
  and the ids: titles `agent-intent-title`, `files-title`, `changed-files-title`; headers' bars
  `agent-intent-bar`, `files-bar`, `changed-files-bar`; refresh buttons `files-refresh`, `changed-files-refresh`;
  the muted sentence `agent-intent-sentence`, `files-sentence`, `changed-files-sentence`.
- Produces (panels): `FilesPanel`, `ChangedFilesPanel`, `IntentToolPanel`, each `new(services: ShellServices,
  cx: &mut Context<Self>) -> Self`, each a `Panel` as `IntentsPane` is (`views/intents/mod.rs:566-611`: not
  closable or zoomable, no title bar, `visible` when the right view is `RightView::Entry(RailEntry::Agent(tool))`),
  drawing the title row, the header (call 13) and, when the tool is muted, its sentence. Their bodies come in
  Tasks 4 to 6. Panel names `Intent`, `Files`, `Changed files`.

**The rail's group** (`rail.rs`), after the alerts and before the plugins' tools, a divider (today's at
`rail.rs:311-316`) on each side: one button per `AgentToolButton`, in `AgentTool::ALL`'s order. A muted tool is
dimmed, never hidden, so the icons keep their places as the active agent changes.
- Bright: the button in a frame with `border_l_2()` in `accent` (transparent when `None`), the icon at full
  strength, `.tooltip(label)`, `.selected(active == Some(entry))`, its click `on_select(entry)`.
- Muted: the same frame with a transparent 2 px border (the icons keep their places), the icon in the muted
  foreground, `.disabled(true)`, `.tooltip(sentence)`, no click.
- The shell builds the buttons from `active_tool_light` and `agent_colour(active agent)` for each of
  `AgentTool::ALL`, and observes `services.intents` so the `Intent` tool follows the intents list.

- [ ] **Step 1: Write the failing tests**

  `crates/app/tests/agent_tools_vm.rs` (agents from `common::ui::agent`, intents from `common::intents::intent`):
  - `the_tools_are_intent_files_and_changed_files_in_that_order`: `AgentTool::ALL ==
    [Intent, Files, ChangedFiles]`; labels `Intent`, `Files`, `Changed files`; for each,
    `RailEntry::parse(RailEntry::Agent(t).as_str()) == Some(RailEntry::Agent(t))` and the `as_str` values are
    `agent_intent`, `files`, `changed_files`; `RailEntry::ALL` is unchanged.
  - `with_no_active_agent_every_tool_is_muted_with_one_sentence`: `t.light(None) == Muted(NO_AGENT)` for each
    tool. (The tests below build a `ToolSubject` and call `light` on it.)
  - `files_and_changed_files_are_muted_in_a_container_or_any_sandbox`: a container agent, a Docker Sandboxes
    worktree agent and a Strands Box folder agent on a git repository → `Files` and `ChangedFiles` are
    `Muted(UNAVAILABLE)`; `ChangedFiles` of a container agent on a plain folder is `Muted(UNAVAILABLE)` too.
  - `changed_files_is_muted_without_source_control`: a folder agent on a plain repository → `Files` `Bright`,
    `ChangedFiles` `Muted(NO_SOURCE_CONTROL)`; with `repo: None`, the same.
  - `intent_is_bright_only_while_the_app_knows_the_agent_s_intent`: `intent_id: None` → `Muted(NO_INTENT)`;
    `Some(id)` with `intent_known` false → `Muted(NO_INTENT)`; true → `Bright`.

  `crates/app/tests/agent_tools.rs` (headless, `open_shell_options` with `dark_native`, `connected()` as
  `agent_bar.rs` builds it; tabs opened with `Action::OpenTab`; hover as `agents_pane.rs:658-695` does, reading the
  drawn texts):
  - `the_active_agent_is_the_shown_tab_s_agent`: no tab → `shell.services().agents.read(cx).active_agent()` is
    `None`; `OpenTab(mars)` → Mars; `OpenTab(mercury)` → Mercury.
  - `the_agent_tools_sit_between_the_built_ins_and_the_plugins_tools`: the bounds of `rail-intents` are above
    `rail-agent-intent`, above `rail-files`, above `rail-changed-files`.
  - `with_no_tab_open_every_agent_tool_is_muted_and_says_why`: each tool's element is `disabled`; hovering each
    draws `Open an agent's chat to use its tools.`; clicking each leaves the rail's active entry and the right
    dock as they were.
  - `an_active_agent_brightens_its_tools_with_a_left_border_in_its_colour`: Mercury on a git repository working on
    a known intent, its tab open → no tool is `disabled`; for each, the quad at the button's left edge
    (`quad_at(window, point(left + px(0.5), center.y))`) has a 2 px left border whose colour is
    `srgb_to_hsla(agent_accent(native, mercury.color.h))`.
  - `a_tool_that_does_not_apply_is_muted_with_its_own_sentence`: an agent on a plain repository with no intent →
    `Files` enabled; hovering `Changed files` draws `This repository was added without source control.`; hovering
    `Intent` draws `This agent is not working on an intent.`; neither has a coloured border.
  - `clicking_a_bright_tool_shows_its_panel_and_clicking_it_again_hides_the_dock`: click `rail-files` → the
    rail's active entry is `RailEntry::Agent(AgentTool::Files)`, the right dock is open and `files-title` reads
    `Files`; click again → the dock is closed.
  - `a_shown_tool_stays_and_says_why_when_the_agent_changes`: `Changed files` shown for a git agent; the tab of an
    agent on a plain repository shown → the right view is still `Changed files` and `changed-files-sentence`
    reads `This repository was added without source control.`; every tab closed → it reads
    `Open an agent's chat to use its tools.` and no header bar is drawn.
  - `a_panel_s_header_carries_the_agent_s_colour_and_name`: `Files` shown for Mercury → `files-bar` is painted in
    Mercury's colour (`painted_at`), the header reads `Mercury`, `files-refresh` is drawn; `Intent` shown →
    no refresh button.

- [ ] **Step 2: Run them and see each fail on its subject**

  Run: `nice -n 10 cargo test -p smithagents-app --test agent_tools_vm --test agent_tools`, then the two tests that
  assert `RailEntry::ALL` (`--test rail --test feedback_rail`) to see they still pass. Expected: the new names do
  not exist.

- [ ] **Step 3: Implement** the Interfaces above.

- [ ] **Step 4: Run** Step 2's commands and `nice -n 10 cargo test -p smithagents-app --test architecture_remed
  --test app_state`. Expected: all pass.

- [ ] **Step 5: Commit**: `feat(app): the rail's agent tools, bright in the agent's colour or muted`.

---

### Task 4: The Files panel

**Files:**
- Create: `crates/app/src/link/agent_tools.rs` (declared and re-exported in `crates/app/src/link.rs` as `hosts`
  is); `crates/app/tests/common/agent_tools.rs` (module in `common/mod.rs`).
- Modify: `crates/app/src/agent_tools_vm.rs`; `crates/app/src/views/agent_tools/files.rs`;
  `crates/app/src/shell_state/domains.rs` (`ConnectionState`); `crates/app/src/shell.rs` (`ShellOptions` field,
  handed over beside `set_chat_commands`, `shell.rs:647`); `crates/app/tests/common/hosts.rs` (`Replies` made
  `pub` for the new fake).
- Test: `crates/app/tests/agent_tools_vm.rs`, `crates/app/tests/agent_tools.rs`.

**Interfaces:**
- Consumes: Task 1's `FolderListing`, `EntryKind`; Task 3's panels, ids and `tool_shown`.
- Produces (link):
  ```rust
  pub trait AgentToolCommands {
      fn files(&self, agent: AgentId, path: String) -> LocalBoxFuture<'static, Result<FolderListing, LinkError>>;
      fn changes(&self, agent: AgentId) -> LocalBoxFuture<'static, Result<ChangesListing, LinkError>>;
  }
  ```
  implemented for `DaemonLink` as `link/hosts.rs` does; `ConnectionState::agent_tool_commands(&self) ->
  Option<&dyn AgentToolCommands>` (the injected ones, else the link's) and `pub(crate) fn
  set_agent_tool_commands`; `ShellOptions::agent_tool_commands: Option<Rc<dyn AgentToolCommands>>`.
- Produces (vm):
  ```rust
  pub fn child_path(folder: &str, name: &str) -> String                 // "" + "src" = "src"; "src" + "api" = "src/api"
  pub fn turn_ended(before: AgentState, after: AgentState) -> bool       // leaves Working or Quiet
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub struct Seen { pub shown: bool, pub applies: bool, pub agent: Option<AgentId>, pub state: Option<AgentState> }
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum ReadCue { Nothing, Read { cleared: bool }, Drop }
  #[derive(Debug, Default)]
  pub struct ReadWatch { /* the last Seen, and the agent the held list is of */ }
  impl ReadWatch { pub fn next(&mut self, now: Seen) -> ReadCue }
  pub enum FolderRead { Reading, Read(FolderListing), Failed }
  pub enum TreeLine { Entry { path: String, name: String, kind: EntryKind, depth: usize, open: bool }, Cut { depth: usize }, Failed { depth: usize } }
  pub fn tree_lines(folders: &HashMap<String, FolderRead>, open: &HashSet<String>) -> Vec<TreeLine>
  ```
  `ReadWatch::next`: readable means `shown && applies && agent.is_some()`. Becoming readable → `Read { cleared }`,
  `cleared` when the agent differs from the held list's; readable before and now with another agent → `Read {
  cleared: true }`; same agent and `turn_ended(before, after)` → `Read { cleared: false }`; ceasing to be readable
  → `Drop`; else `Nothing`.
- Produces (fake, tests): `FakeAgentTools` with `pub enum ToolCall { Files(AgentId, String), Changes(AgentId) }`,
  `calls()`, `answer_files`, `hold_files`, `release_files`, `answer_changes`, `hold_changes`, `release_changes`
  (`Replies`, as `FakeHosts` does), and `FakeHosts::api_error`'s twin `api_error(status, code, message)`.

**The panel:** observes `services.agents`, `services.chrome` and `services.intents` and feeds `ReadWatch` a `Seen`
(`tool_shown`, `active_tool_light == Bright`, the active agent's id and state). `Read` reads the root (and, for a
refresh of the same agent, every open folder); `Drop` drops the tasks in flight. Each read carries a generation
and the agent; an answer whose generation or agent is not the current one is dropped. Rows (`("files-row", ix)`)
draw the folder or file or link icon, indented by depth; a folder's click opens it (reads it) or closes it; a file's
or a link's click selects it (`selected`), opens nothing and reads nothing. `↻` (`files-refresh`, tooltip
`Refresh`) re-reads (call 15). The log: `tracing::debug!(entries, truncated, "agent folder read")` and, on failure,
`error = %e.logged()`; never a path, a name or an id.

- [ ] **Step 1: Write the failing tests**

  `agent_tools_vm.rs`:
  - `child_path_joins_with_a_slash_and_the_root_is_empty`.
  - `turn_ended_is_leaving_working_or_quiet`: `Working → Done`, `Working → Idle`, `Quiet → Blocked` true;
    `Working → Quiet`, `Idle → Working`, `Done → Done` false.
  - `a_read_is_owed_on_being_shown_on_another_agent_and_on_a_turn_end`: from default, shown/applies/Mercury/Idle →
    `Read { cleared: true }`; the same again → `Nothing`; Mercury `Working` → `Nothing`; Mercury `Done` →
    `Read { cleared: false }`; Mars → `Read { cleared: true }`; hidden → `Drop`; shown again on Mars →
    `Read { cleared: false }`.
  - `nothing_is_read_while_hidden_or_while_the_tool_does_not_apply`: hidden, or `applies: false`, or no agent,
    from default → `Nothing`; Mercury's turn ending while hidden → `Nothing`.
  - `tree_lines_put_an_open_folder_s_entries_beneath_it_one_level_deeper`: root `[src (folder), Cargo.toml]`, `src`
    open and read `[api (folder), login.rs]`, `api` not open → lines `src@0 open, api@1, login.rs@1,
    Cargo.toml@0`; a cut `src` adds `Cut { depth: 1 }` after `login.rs`; a failed `src` gives `Failed { depth: 1 }`
    beneath it; a failed root gives `[Failed { depth: 0 }]`.

  `agent_tools.rs` (with `FakeAgentTools` in `ShellOptions::agent_tool_commands`):
  - `files_reads_the_root_when_shown_and_draws_its_entries`: Mercury's tab open, `Files` clicked → calls
    `[Files(mercury, "")]`; answered `[src (folder), Cargo.toml (file)]` → rows read `src`, `Cargo.toml`.
  - `opening_a_folder_reads_it_and_draws_its_entries_beneath_it`: click row 0 → call `Files(mercury, "src")`;
    answered `[api, login.rs]` → rows `src`, `api`, `login.rs`, `Cargo.toml`; `api` drawn right of `src`.
  - `clicking_a_file_selects_it_and_reads_nothing`: click `Cargo.toml` → its row is `selected()`; no new call.
  - `refresh_reads_the_root_and_every_open_folder_again`: with `src` open, hover `files-refresh` draws `Refresh`;
    click it → the next calls are `Files(mercury, "")` and `Files(mercury, "src")`.
  - `a_folder_that_went_away_closes_on_refresh`: the refresh's `src` read answered `api_error(400, "invalid_path",
    "…")` → `src` is drawn closed and no `READ_FAILED` line is drawn.
  - `a_cut_folder_says_so`: the root answered with `truncated: true` → `Only the first 2,000 entries are shown.`
    is drawn after its entries.
  - `a_failed_read_says_so`: the root answered `api_error(504, "agent_files_timeout", "…")` →
    `Could not read the agent's files. Press ↻ to try again.`
  - `a_turn_ending_reads_the_folder_again`: Mercury `Working` then `Done` (`Action::AgentUpdated`) → one more
    `Files(mercury, "")`; `Working` then `Quiet` → none.
  - `switching_agents_drops_the_previous_agent_s_answer` (Review Focus 5): Mercury's root read held; Mars's tab
    shown → call `Files(mars, "")`; Mercury's answer `[old]` released, then Mars's `[new]` → rows read only `new`.
    And the other way: Mars's answer first, then Mercury's → still only `new`.
  - `a_hidden_files_panel_reads_nothing`: `Settings` shown; Mercury's turn ends → no call; the dock closed while
    `Files` is the right view → no call.

- [ ] **Step 2: Run them and see each fail on its subject**

  Run: `nice -n 10 cargo test -p smithagents-app --test agent_tools_vm --test agent_tools`. Expected: the new names
  do not exist.

- [ ] **Step 3: Implement** the Interfaces above.

- [ ] **Step 4: Run** Step 2's command and `nice -n 10 cargo test -p smithagents-app --test architecture_remed
  --test hosts_log`. Expected: all pass.

- [ ] **Step 5: Commit**: `feat(app): the Files panel, the agent's folder as a tree`.

---

### Task 5: The Changed files panel

**Files:**
- Modify: `crates/app/src/agent_tools_vm.rs`; `crates/app/src/views/agent_tools/changed_files.rs`.
- Test: `crates/app/tests/agent_tools_vm.rs`, `crates/app/tests/agent_tools.rs`; create
  `crates/app/tests/agent_tools_log.rs` (its own binary, one test, as `hosts_log.rs` is).

**Interfaces:**
- Consumes: Task 2's `ChangesListing`, `ChangedFile`, `ChangeStatus`; Task 4's `AgentToolCommands::changes`,
  `ReadWatch`, `FakeAgentTools`.
- Produces (vm):
  ```rust
  pub fn changed_files_title(count: Option<usize>) -> String   // None or Some(0): "Changed files"; Some(3): "Changed files 3"
  pub fn against_line(base: &str) -> String                     // "Against main"
  pub fn change_mark(status: ChangeStatus) -> &'static str      // "A" "M" "D" "R"
  pub fn change_counts(file: &ChangedFile) -> Option<String>    // "+12 −3", "binary", None without counts
  ```

**The panel:** the same read rules as Files (one `changes` call per read, never while not shown); the title is
`changed_files_title` of the held list; under the header `Against {base}` when `base` is `Some`; rows
(`("changed-files-row", ix)`) draw the mark, the path and the counts; a renamed row's tooltip is its `from`; a
row's click selects it and opens nothing; an answer with `git: false` draws `NO_SOURCE_CONTROL`; an empty list
draws `NO_CHANGES`; a cut list ends with `CHANGES_CUT`; a failure draws `READ_FAILED`. The log:
`tracing::debug!(files, truncated, "agent changes read")`, failures by `e.logged()`.

- [ ] **Step 1: Write the failing tests**

  `agent_tools_vm.rs`:
  - `the_changed_files_title_shows_a_count_above_zero`: `None` and `Some(0)` → `Changed files`; `Some(3)` →
    `Changed files 3`; `Some(1000)` → `Changed files 1000`.
  - `a_change_shows_its_mark_and_its_counts`: marks `A`, `M`, `D`, `R`; `added: 12, removed: 3` →
    `"+12 \u{2212}3"`; `binary` → `binary`; no counts → `None`; `against_line("main") == "Against main"`.

  `agent_tools.rs`:
  - `changed_files_reads_only_while_its_panel_is_shown`: Mercury active, `Files` shown, its turn ends → no
    `Changes` call; `Changed files` clicked → exactly one `Changes(mercury)`.
  - `the_title_counts_the_files_and_the_list_names_its_base`: answered base `main` with `src/new.rs` added +12 −0,
    `src/lib.rs` modified +12 −3, `img.png` modified binary → `changed-files-title` reads `Changed files 3`;
    `Against main` drawn; rows show `A`, `M`, `M`, the paths, `+12 −0`, `+12 −3`, `binary`.
  - `a_renamed_file_s_hover_is_its_old_path`: a renamed `src/new.rs` from `src/old.rs` → mark `R`; hovering its row
    draws `src/old.rs`.
  - `no_changes_says_so`: an empty list → `No changes yet.`; the title reads `Changed files`.
  - `a_cut_list_says_so`: `truncated: true` → `Only the first 1,000 changed files are shown.`
  - `a_failed_changes_read_says_so`: answered `api_error(504, "agent_files_timeout", "…")` → `READ_FAILED`'s text.
  - `refresh_reads_the_changes_again`: click `changed-files-refresh` → one more `Changes(mercury)`.
  - `a_changes_answer_for_the_previous_agent_is_dropped` (Review Focus 5): Mercury's read held; Mars shown → call
    `Changes(mars)`; Mercury's answer released → nothing of it drawn; Mars's answered → its rows drawn.

  `agent_tools_log.rs`, one test, `the_app_logs_counts_and_codes_of_an_agent_s_files_never_a_path`: a made-up
  `MARK` in an entry's name, a changed file's path, the agent's name and a refusal's message; a folder read
  answered, a changes read answered, and one refused `api_error(400, "invalid_path", "<MARK>")` → the captured log
  holds `invalid_path` and the counts, and no line holds `MARK` (the assertion prints neither).

- [ ] **Step 2: Run them and see each fail on its subject**

  Run: `nice -n 10 cargo test -p smithagents-app --test agent_tools_vm --test agent_tools --test agent_tools_log`.

- [ ] **Step 3: Implement** the Interfaces above.

- [ ] **Step 4: Run** Step 2's command. Expected: all pass.

- [ ] **Step 5: Commit**: `feat(app): the Changed files panel`.

---

### Task 6: The Intent panel

**Files:**
- Modify: `crates/app/src/views/intents/detail.rs` (its private `body` becomes `pub(crate) fn intent_body`, which
  the detail screen calls with its own id); `crates/app/src/views/agent_tools/intent.rs`.
- Test: `crates/app/tests/agent_tools.rs`.

**Interfaces:**
- Consumes: Task 3's `IntentToolPanel`, `active_agent`; `IntentsState::intent(id)`; `intent_state_label`,
  `kind_label`, `body_text`; `ChromeState::open_intent` (`domains.rs:2366`).
- Produces: `pub(crate) fn intent_body(id: impl Into<ElementId>, intent: &Intent, color: Hsla) -> impl IntoElement`
  (today's body: `TextView::markdown`, `selectable`, `no_image`, `open_body_link`, the link's tooltip); ids
  `agent-intent-body` and `agent-intent-open`.

**The panel:** with the tool bright, below the header: the state (`intent_state_label`), the slug (monospace, as
the detail header shows it), the kind (`kind_label`), the title, `intent_body`, then a button `Open in Intents`
(`agent-intent-open`) whose click is `chrome.open_intent(intent.id)`. Nothing in it edits. It reads
`IntentsState::intent(id)` directly and asks the daemon nothing.

- [ ] **Step 1: Write the failing tests** (`agent_tools.rs`, intents from `common::intents::intent` loaded as
  `model_with` does):
  - `the_intent_panel_shows_the_agent_s_intent_read_only`: Mercury works on `fix-login` (`IntentState::Sent`),
    `Intent` clicked → the panel draws `intent_state_label` of it, `fix-login`, `kind_label(Enhancement)`,
    `Fix login`, and `Seed of fix-login` (its body).
  - `a_finished_intent_still_lights_the_tool_and_says_it_is_finished`: the intent `Resolved` → `rail-agent-intent`
    is not `disabled`; the panel draws its resolved state's label.
  - `open_in_intents_shows_the_intents_pane_on_that_intent`: click `agent-intent-open` → the rail's active entry is
    `RailEntry::Intents` and `shell.intents_pane().read(cx).screen() == &Screen::Detail(intent.id)`.
  - `the_intent_panel_follows_the_active_agent`: Mars works on no intent; its tab shown → `agent-intent-sentence`
    reads `This agent is not working on an intent.`
  - The Intents pane's existing detail tests still pass (the body moved, unchanged).

- [ ] **Step 2: Run** `nice -n 10 cargo test -p smithagents-app --test agent_tools` and see the new tests fail.

- [ ] **Step 3: Implement** the Interfaces above.

- [ ] **Step 4: Run** Step 2's command and `nice -n 10 cargo test -p smithagents-app --test intent_detail
  --test intents_pane`. Expected: all pass.

- [ ] **Step 5: Commit**: `feat(app): the Intent panel, the agent's intent read-only`.

---

### Task 7: The protocol rises by one

`PROTOCOL` is main's value at merge, plus one. It is raised last, after the coordinator has taken `main` into the
branch if `main` has moved (`GIT_CONFIG_NOSYSTEM=1 git merge --no-ff main`), so the number and the history line sit
on top of main's.

**Files:** `crates/core/src/lib.rs` (the history line and the constant); the three generated files.

- [ ] **Step 1: Read main's value**: `git show main:crates/core/src/lib.rs | grep '^pub const PROTOCOL'` → `N`.
  The branch's own value must equal `N` before the change; if it does not, stop and report (main was not taken).
- [ ] **Step 2: Raise it** to `N + 1` and add the history line, worded as the others:
  `/// {N+1}: an agent's folder and changes: GET /v1/agents/{id}/files (one folder, ?path=) and`
  `/// GET /v1/agents/{id}/changes, with the errors invalid_path, agent_files_unavailable and agent_files_timeout.`
- [ ] **Step 3: See the wire checks fail, then regenerate**: `nice -n 10 cargo test -p smithagents-core --test
  wire_schema` fails; `nice -n 10 cargo run -q -p contractgen -- generate`; it passes, and
  `contractgen -- check` is clean.
- [ ] **Step 4: Run** `nice -n 10 cargo test -p smithagents-app --test link --test app_root` (the version check and
  the shown protocol). Expected: pass.
- [ ] **Step 5: Commit**: `feat(core): the protocol of an agent's folder and changes`.
