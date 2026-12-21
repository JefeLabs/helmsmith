//! Moving homes (`helmsmith_runtime::move_home`, `helmsmithd move-home`).
//!
//! Every home here is made by the built daemon, with a scratch `--home`
//! inside the test's own temporary folder: a scratch user's `.smithagents`,
//! and nested homes under it (`nested/<id>`). Every path of a plan is
//! inside that folder ([`plan_in`] asserts it). The subcommand's own tests
//! run the built daemon with its environment cleared and `HOME` a scratch
//! folder. No assertion message names a path: paths are compared.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use chrono::{DateTime, TimeZone as _, Utc};
use helmsmith_protocol::daemon::{read_lockfile, resolve_home, HomeInputs, HomeKind, RealDisk};
use helmsmith_protocol::ids::AgentId;
use helmsmith_runtime::engine::container::home_label;
use helmsmith_runtime::move_home::{
    blockers, forget_old, go_back, move_homes, move_homes_with, new_homes, settle_moved_home,
    Blocker, Fault, MoveError, MovePlan, MovedFrom, MovedTo, Step,
};
use helmsmith_runtime::sign_ins::record::{self, SignInsRecord};
use helmsmith_runtime::store::Store;
use helmsmith_test_support::{
    daemon_bin, drop_shell_keys, fake_claude, no_agy_or_codex, stop_daemon,
};
use sqlx::Connection as _;

const PATIENCE: Duration = Duration::from_secs(20);

/// The move's time, `seconds` after a fixed one.
fn at(seconds: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 18, 0, 0, 0)
        .single()
        .unwrap_or_else(|| panic!("a fixed time"))
        + chrono::Duration::seconds(seconds)
}

/// A scratch user with an old home made by the built daemon.
struct User {
    tmp: tempfile::TempDir,
}

impl User {
    fn new() -> User {
        let user = User {
            tmp: tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}")),
        };
        fs::create_dir(user.home()).unwrap_or_else(|e| panic!("the user's home: {e}"));
        make_home(user.tmp.path(), &user.old());
        // What the app and the plugins keep beside the daemon's own files.
        let old = user.old();
        fs::write(
            old.join("app-settings.json"),
            "{\"theme\": \"smith-light\"}\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        fs::create_dir_all(old.join("plugins").join("shop")).unwrap_or_else(|e| panic!("{e}"));
        fs::write(
            old.join("plugins").join("shop").join("plugin.toml"),
            "id = \"shop\"\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        #[cfg(unix)]
        std::os::unix::fs::symlink("shop", old.join("plugins").join("shop-link"))
            .unwrap_or_else(|e| panic!("{e}"));
        user
    }

    fn home(&self) -> PathBuf {
        self.tmp.path().join("user")
    }

    fn old(&self) -> PathBuf {
        self.home().join(".smithagents")
    }

    fn new_home(&self) -> PathBuf {
        self.home().join(".helmsmith").join("runtime")
    }

    /// The plan of the user's old home and the nested homes `inner` under it
    /// (`nested/<id>`), at `when`.
    fn plan(&self, inner: &[&str], when: i64) -> MovePlan {
        let pairs = inner
            .iter()
            .map(|id| {
                (
                    self.old().join("nested").join(id),
                    self.new_home().join("nested").join(id),
                )
            })
            .collect();
        plan_in(
            self.tmp.path(),
            MovePlan::new(self.old(), self.new_home(), pairs, at(when))
                .unwrap_or_else(|e| panic!("the plan: {e}")),
        )
    }

    /// What the resolver answers for this user, the guard off, from disk.
    fn resolved(&self) -> (PathBuf, HomeKind) {
        let inputs = HomeInputs {
            given: None,
            old_given: None,
            user_home: Some(self.home()),
            no_real_home: false,
        };
        let home = resolve_home(&inputs, &RealDisk).unwrap_or_else(|e| panic!("the resolver: {e}"));
        (home.path, home.kind)
    }

    /// The folders beside the new home whose name starts with `runtime.`.
    fn beside_new(&self, what: &str) -> Vec<PathBuf> {
        let parent = self.home().join(".helmsmith");
        let Ok(entries) = fs::read_dir(&parent) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name().is_some_and(|name| {
                    name.to_string_lossy()
                        .starts_with(&format!("runtime.{what}-"))
                })
            })
            .collect()
    }
}

/// `plan`, after checking that each of its paths is inside `tmp`.
fn plan_in(tmp: &Path, plan: MovePlan) -> MovePlan {
    let mut every = vec![plan.old_user_home.clone(), plan.backups.clone()];
    for (old, new) in &plan.homes {
        every.extend([old.clone(), new.clone()]);
    }
    for path in every {
        assert!(
            path.starts_with(tmp),
            "a path of the plan is outside the test's folder"
        );
    }
    plan
}

/// Makes `home` with the built daemon: started with `--home`, the fake
/// Claude Code and no agy or Codex, until it serves, then stopped.
fn make_home(scratch: &Path, home: &Path) {
    let (mut child, _) = spawn_daemon(scratch, home);
    let deadline = Instant::now() + PATIENCE;
    loop {
        if read_lockfile(home)
            .ok()
            .flatten()
            .is_some_and(|info| info.pid == child.id())
        {
            break;
        }
        if let Ok(Some(status)) = child.try_wait() {
            panic!("the daemon ended with {status} before it served");
        }
        assert!(
            Instant::now() < deadline,
            "the daemon did not serve in time"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    stop_daemon(home);
    let _ = child.kill();
    let _ = child.wait();
}

/// Starts the built daemon on `home` with `--home`, the fake Claude Code
/// and no agy or Codex, its output in a log in `scratch`: the child and
/// its log.
fn spawn_daemon(scratch: &Path, home: &Path) -> (std::process::Child, PathBuf) {
    static STARTS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = STARTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let log = scratch.join(format!("daemon-{n}.log"));
    let out = File::create(&log).unwrap_or_else(|e| panic!("the log: {e}"));
    let err = out.try_clone().unwrap_or_else(|e| panic!("the log: {e}"));
    let mut cmd = Command::new(daemon_bin());
    drop_shell_keys(&mut cmd)
        .arg("--home")
        .arg(home)
        .arg("--claude-bin")
        .arg(fake_claude())
        .args(no_agy_or_codex(scratch))
        .args(["--idle-timeout-secs", "30"])
        .env_remove("HELMSMITH_RUNTIME_HOME")
        .env_remove("SMITHAGENTS_HOME")
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err);
    let child = cmd.spawn().unwrap_or_else(|e| panic!("the daemon: {e}"));
    (child, log)
}

/// Starts the built daemon on `home`, which it must refuse: what it said,
/// once it ended unsuccessfully. A daemon that serves instead is stopped,
/// and the test fails.
fn start_refused(scratch: &Path, home: &Path) -> String {
    let (mut child, log) = spawn_daemon(scratch, home);
    let deadline = Instant::now() + PATIENCE;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            assert!(!status.success(), "the daemon ended successfully");
            return fs::read_to_string(&log).unwrap_or_else(|e| panic!("the log: {e}"));
        }
        let serving = read_lockfile(home)
            .ok()
            .flatten()
            .is_some_and(|info| info.pid == child.id());
        if serving || Instant::now() >= deadline {
            if serving {
                stop_daemon(home);
            }
            let _ = child.kill();
            let _ = child.wait();
            panic!("the daemon opened the home it should refuse");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Opens `home`'s state database.
async fn db(home: &Path) -> sqlx::SqliteConnection {
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(home.join("smithagents.db"));
    sqlx::SqliteConnection::connect_with(&options)
        .await
        .unwrap_or_else(|e| panic!("the database: {e}"))
}

/// Adds a repository at `path` and an open agent of `isolation` on it,
/// named `fix-<isolation>`.
async fn open_agent(home: &Path, path: &Path, isolation: &str) -> AgentId {
    let mut conn = db(home).await;
    let repo = AgentId::new().to_string();
    let path = path
        .to_str()
        .unwrap_or_else(|| panic!("a path that is not text"));
    sqlx::query("INSERT INTO repos (id, path, created_at) VALUES (?1, ?2, '2026-12-18T00:00:00Z')")
        .bind(&repo)
        .bind(path)
        .execute(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("the repository: {e}"));
    let agent = AgentId::new();
    sqlx::query(
        "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, state, \
         created_at, isolation) VALUES (?1, ?5, '{}', ?2, ?3, 'agent/a', 'idle', \
         '2026-12-18T00:00:00Z', ?4)",
    )
    .bind(agent.to_string())
    .bind(&repo)
    .bind(format!("{path}/wt"))
    .bind(isolation)
    .bind(format!("fix-{isolation}"))
    .execute(&mut conn)
    .await
    .unwrap_or_else(|e| panic!("the agent: {e}"));
    agent
}

/// The blocker of an open worktree agent `agent` named `name`, in `home`.
fn working_copy(agent: AgentId, name: &str, home: &Path) -> Blocker {
    Blocker::OpenWorkingCopy {
        agent,
        name: name.to_owned(),
        home: home.to_path_buf(),
    }
}

/// Every file under `dir` and its bytes.
fn snapshot(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap_or_else(|e| panic!("a folder: {e}")) {
            let path = entry.unwrap_or_else(|e| panic!("an entry: {e}")).path();
            if path.is_dir() {
                folders.push(path);
            } else {
                let bytes = fs::read(&path).unwrap_or_default();
                files.insert(path, bytes);
            }
        }
    }
    files
}

#[tokio::test]
async fn an_open_worktree_agent_blocks_the_move() {
    let user = User::new();
    let worktree = open_agent(&user.old(), &user.home().join("shop-web"), "worktree").await;
    open_agent(&user.old(), &user.home().join("shop-docs"), "folder").await;
    let plan = user.plan(&[], 0);
    assert!(
        blockers(&plan).await.unwrap_or_else(|e| panic!("{e}"))
            == [working_copy(worktree, "fix-worktree", &user.old())],
        "the open agent is not named"
    );
    assert!(matches!(
        move_homes(&plan).await,
        Err(MoveError::Blocked(1))
    ));
    assert!(!user.new_home().exists(), "the new home was made");
    assert!(user.beside_new("moving").is_empty(), "a copy was started");
    assert!(!user.old().join("moved-to").exists());
    assert!(!plan.backups.exists(), "backups were made");
}

/// Runs each of `statements` on `home`'s state database.
async fn run_sql(home: &Path, statements: &[String]) {
    let mut conn = db(home).await;
    for statement in statements {
        sqlx::query(sqlx::AssertSqlSafe(statement.clone()))
            .execute(&mut conn)
            .await
            .unwrap_or_else(|e| panic!("a statement: {e}"));
    }
    conn.close().await.unwrap_or_else(|e| panic!("{e}"));
}

/// Intents, sessions and their working copies written into a user's old
/// home, on three repositories.
struct Units<'a> {
    user: &'a User,
    repos: [String; 3],
    rows: Vec<String>,
}

impl<'a> Units<'a> {
    fn new(user: &'a User) -> Units<'a> {
        let repos = [(); 3].map(|()| AgentId::new().to_string());
        let rows = repos
            .iter()
            .zip(["shop-web", "shop-api", "shop-docs"])
            .map(|(id, name)| {
                format!(
                    "INSERT INTO repos (id, path, created_at) VALUES ('{id}', '{}', \
                     '2026-12-18T00:00:00Z')",
                    user.home().join(name).to_string_lossy()
                )
            })
            .collect();
        Units { user, repos, rows }
    }

    /// An intent `slug` in `state`, with `content`, made `second` seconds
    /// after the fixed time.
    fn intent(&mut self, slug: &str, content: &str, state: &str, second: u8) -> String {
        let id = AgentId::new().to_string();
        self.rows.push(format!(
            "INSERT INTO intents (id, repo_id, slug, state, phase_json, seed_json, content_json, \
             created_at, updated_at) VALUES ('{id}', '{}', '{slug}', '{state}', '{{}}', '{{}}', \
             '{content}', '2026-12-18T00:00:0{second}Z', '2026-12-18T00:00:00Z')",
            self.repos[0]
        ));
        id
    }

    /// A session whose one agent, `name`, works in its copies; closed when
    /// `closed`. The session and the agent's id.
    fn session(&mut self, name: &str, closed: bool, second: u8) -> (String, AgentId) {
        let (id, agent) = (AgentId::new().to_string(), AgentId::new());
        let closed_at = if closed {
            format!("'2026-12-18T00:00:0{second}Z'")
        } else {
            "NULL".to_owned()
        };
        self.rows.push(format!(
            "INSERT INTO work_sessions (id, created_at) VALUES ('{id}', \
             '2026-12-18T00:00:0{second}Z')"
        ));
        self.rows.push(format!(
            "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, state, \
             created_at, closed_at, work_session_id, has_set) VALUES ('{agent}', '{name}', '{{}}', \
             '{}', '', 'work/a', 'idle', '2026-12-18T00:00:0{second}Z', {closed_at}, '{id}', 1)",
            self.repos[0]
        ));
        (id, agent)
    }

    /// An open agent `name` of the intent `intent`, working in its copies.
    fn intent_agent(&mut self, intent: &str, name: &str) {
        self.rows.push(format!(
            "INSERT INTO agents (id, name, color_json, repo_id, worktree_path, branch, state, \
             created_at, intent_id, has_set) VALUES ('{}', '{name}', '{{}}', '{}', '', \
             'work/a', 'idle', '2026-12-18T00:00:00Z', '{intent}', 1)",
            AgentId::new(),
            self.repos[0]
        ));
    }

    /// A copy of the unit `unit` (`unit_column` is `intent_id` or
    /// `work_session_id`) of repository `repo` at `path` (none: inside a
    /// sandbox), removed when `removed`.
    fn copy(
        &mut self,
        unit_column: &str,
        unit: &str,
        repo: usize,
        path: Option<&Path>,
        removed: bool,
    ) {
        let path = path.map_or_else(
            || "NULL".to_owned(),
            |path| format!("'{}'", path.to_string_lossy()),
        );
        let removed = if removed {
            "'2026-12-18T00:00:09Z'"
        } else {
            "NULL"
        };
        self.rows.push(format!(
            "INSERT INTO working_copies (id, {unit_column}, repo_id, name, path, branch, base, \
             ord, created_at, last_used_at, removed_at) VALUES ('{}', '{unit}', '{}', \
             'shop-web', {path}, 'work/a', 'main', 0, '2026-12-18T00:00:00Z', \
             '2026-12-18T00:00:00Z', {removed})",
            AgentId::new(),
            self.repos[repo]
        ));
    }

    /// `<old>/worktrees/<unit>/<repo>`.
    fn place(&self, unit: &str, repo: &str) -> PathBuf {
        self.user.old().join("worktrees").join(unit).join(repo)
    }

    async fn write(self) {
        run_sql(&self.user.old(), &self.rows).await;
    }
}

/// A working copy of an intent not yet resolved blocks the move, even with
/// no agent open: git still names the copy's folder there. Each intent is
/// named once, by its title, else its slug, and its open agent is not
/// named beside it; a removed copy, one inside a
/// sandbox (no folder) and one outside the home do not block. The line
/// `--check` prints is the one the app reads.
#[tokio::test]
async fn a_live_intent_s_working_copy_blocks_the_move() {
    let user = User::new();
    let old = user.old();
    let mut units = Units::new(&user);
    let titled = units.intent("dark-mode", r#"{"title": "Add dark mode"}"#, "sent", 1);
    let untitled = units.intent("fix-login", r#"{"title": "  "}"#, "draft", 2);
    // Its open agent is not listed beside it: one blocker per unit.
    units.intent_agent(&titled, "dark-mode-agent");
    let none = units.intent("old-work", r#"{"title": "Old work"}"#, "queued", 3);
    for (repo, name) in [(0, "shop-web"), (1, "shop-api")] {
        let place = units.place("i1", name);
        units.copy("intent_id", &titled, repo, Some(&place), false);
    }
    let place = units.place("i2", "shop-web");
    units.copy("intent_id", &untitled, 0, Some(&place), false);
    let place = units.place("i3", "shop-web");
    units.copy("intent_id", &none, 0, Some(&place), true);
    units.copy("intent_id", &none, 1, None, false);
    let elsewhere = user.home().join("elsewhere");
    units.copy("intent_id", &none, 2, Some(&elsewhere), false);
    units.write().await;
    let plan = user.plan(&[], 0);
    let found = blockers(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    let intent = |title: &str| Blocker::IntentWorkingCopy {
        title: title.to_owned(),
        home: old.clone(),
    };
    assert!(
        found == [intent("Add dark mode"), intent("fix-login")],
        "the live intents are not named by their titles"
    );
    let line = serde_json::to_value(&found[0]).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        line == serde_json::json!({"blocker": "intent_working_copy", "title": "Add dark mode",
            "home": old}),
        "a check line is not in the form the app reads"
    );
    assert!(matches!(
        move_homes(&plan).await,
        Err(MoveError::Blocked(2))
    ));
    assert!(!user.new_home().exists(), "the new home was made");
    assert!(!plan.backups.exists(), "backups were made");
}

/// A resolved intent's copy, still on disk, does not block: the move
/// copies it, and git's entry still reaches the old copy, since the old
/// folder is kept.
#[tokio::test]
async fn a_resolved_intent_s_copy_on_disk_does_not_block_the_move() {
    let user = User::new();
    let mut units = Units::new(&user);
    let done = units.intent("dark-mode", r#"{"title": "Add dark mode"}"#, "resolved", 1);
    let place = units.place("i1", "shop-web");
    fs::create_dir_all(&place).unwrap_or_else(|e| panic!("{e}"));
    fs::write(place.join("shop.txt"), "shop\n").unwrap_or_else(|e| panic!("{e}"));
    units.copy("intent_id", &done, 0, Some(&place), false);
    units.write().await;
    let plan = user.plan(&[], 0);
    assert!(
        blockers(&plan)
            .await
            .unwrap_or_else(|e| panic!("{e}"))
            .is_empty(),
        "a resolved intent's copy blocks the move"
    );
    move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    assert!(place.join("shop.txt").is_file(), "the old copy is not kept");
}

/// `worktrees/` is shared with other tools, whose folders there take the
/// same forms (`session-<id>` too): only the folders the home's own
/// database names move (a working copy's, an agent's, an intent's or a
/// session's by its id). Another tool's stays byte for byte, is listed,
/// and a path into it keeps naming it there.
#[tokio::test]
async fn only_the_worktrees_the_home_s_database_names_are_moved() {
    let user = User::new();
    let old = user.old();
    let worktrees = old.join("worktrees");
    let mut units = Units::new(&user);
    let done = units.intent("dark-mode", r#"{"title": "Add dark mode"}"#, "resolved", 1);
    let copy = units.place(&format!("intent-{done}"), "shop-web");
    units.copy("intent_id", &done, 0, Some(&copy), false);
    let (session, _) = units.session("Mercury", true, 2);
    units.write().await;
    let agent_folder = worktrees.join("shop-web-1a2b3c4d");
    let agent = open_agent(&old, &agent_folder, "worktree").await;
    run_sql(
        &old,
        &[format!(
            "UPDATE agents SET closed_at = '2026-12-18T00:00:00Z' WHERE id = '{agent}'"
        )],
    )
    .await;
    let ours = [
        copy.clone(),
        worktrees.join(format!("session-{session}")),
        agent_folder.join("wt"),
    ];
    let theirs = [
        worktrees.join(format!("session-{}", AgentId::new())),
        worktrees.join(AgentId::new().to_string()),
    ];
    for folder in ours.iter().chain(&theirs) {
        fs::create_dir_all(folder).unwrap_or_else(|e| panic!("{e}"));
        fs::write(folder.join("notes.txt"), format!("{}\n", folder.display()))
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let before = snapshot_of(&theirs);
    let report = move_homes(&user.plan(&[], 0))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let new = user.new_home();
    let moved = |path: &Path| new.join(path.strip_prefix(&old).unwrap_or(path));
    for folder in &ours {
        let text = fs::read_to_string(moved(folder).join("notes.txt"))
            .unwrap_or_else(|e| panic!("a folder of the home's was not moved: {e}"));
        assert!(
            text.trim() == moved(folder).to_string_lossy(),
            "a path into the home's own folder was not rewritten"
        );
    }
    assert!(
        snapshot_of(&theirs) == before,
        "another tool's worktree changed"
    );
    for folder in &theirs {
        assert!(!moved(folder).exists(), "another tool's worktree was moved");
    }
    let mut listed: Vec<PathBuf> = report
        .other_tools
        .iter()
        .filter(|path| path.starts_with(&worktrees))
        .cloned()
        .collect();
    listed.sort();
    let mut wanted = theirs.to_vec();
    wanted.sort();
    assert_eq!(
        names_in(&old, &listed),
        names_in(&old, &wanted),
        "the report does not list another tool's worktrees"
    );
}

/// A session's copy blocks the move while the session is open, named once,
/// by its agent; a closed session's does not.
#[tokio::test]
async fn a_live_session_s_copy_blocks_the_move_and_a_closed_one_s_does_not() {
    let user = User::new();
    let old = user.old();
    let mut units = Units::new(&user);
    let (open, _) = units.session("tidy-docs", false, 1);
    let (closed, _) = units.session("old-docs", true, 2);
    let place = units.place("s1", "shop-web");
    units.copy("work_session_id", &open, 0, Some(&place), false);
    let place = units.place("s2", "shop-web");
    units.copy("work_session_id", &closed, 0, Some(&place), false);
    units.write().await;
    let plan = user.plan(&[], 0);
    let found = blockers(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    let session = Blocker::SessionWorkingCopy {
        name: "tidy-docs".to_owned(),
        home: old.clone(),
    };
    assert!(
        found == [session],
        "the open session is not named once, or the closed one is"
    );
    let line = serde_json::to_value(&found[0]).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        line == serde_json::json!({"blocker": "session_working_copy", "name": "tidy-docs",
            "home": old}),
        "a check line is not in the form the app reads"
    );
    assert!(matches!(
        move_homes(&plan).await,
        Err(MoveError::Blocked(1))
    ));
}

/// A daemon on an old home blocks the move before anything is written: the
/// move takes every old home's lock first, and reads what else holds the
/// homes under them.
#[tokio::test]
async fn a_daemon_on_an_old_home_blocks_the_move_before_anything_is_written() {
    use helmsmith_runtime::lifecycle::acquire_instance_lock;
    use helmsmith_runtime::paths::Paths;
    let user = User::new();
    let nested = user.old().join("nested").join("w1");
    make_home(user.tmp.path(), &nested);
    let running = acquire_instance_lock(&Paths {
        home: nested.clone(),
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let plan = user.plan(&["w1"], 0);
    let before = snapshot(&user.old());
    assert!(matches!(
        move_homes(&plan).await,
        Err(MoveError::Blocked(1))
    ));
    assert!(!plan.backups.exists(), "backups were made");
    assert!(!user.new_home().exists(), "the new home was made");
    assert!(user.beside_new("moving").is_empty(), "a copy was started");
    assert!(snapshot(&user.old()) == before, "the old home changed");
    drop(running);
    move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
}

/// A nested home an older build last opened has an older `agents`
/// table: its columns are read as their migrations' defaults.
#[tokio::test]
async fn an_older_database_is_read_for_blockers() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let old = tmp.path().join("user").join(".smithagents");
    fs::create_dir_all(&old).unwrap_or_else(|e| panic!("{e}"));
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(old.join("smithagents.db"))
        .create_if_missing(true);
    let mut conn = sqlx::SqliteConnection::connect_with(&options)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let worktree = AgentId::new();
    for statement in [
        "CREATE TABLE agents (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, \
         color_json TEXT NOT NULL, repo_id TEXT NOT NULL, worktree_path TEXT NOT NULL, \
         branch TEXT NOT NULL, harness_session_id TEXT, state TEXT NOT NULL, \
         created_at TEXT NOT NULL, closed_at TEXT)"
            .to_owned(),
        format!(
            "INSERT INTO agents VALUES ('{worktree}', 'a', '{{}}', 'r', '/w', 'agent/a', NULL, \
             'idle', '2026-12-18T00:00:00Z', NULL)"
        ),
        format!(
            "INSERT INTO agents VALUES ('{}', 'b', '{{}}', 'r', '', '', NULL, 'idle', \
             '2026-12-18T00:00:01Z', NULL)",
            AgentId::new()
        ),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut conn)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
    }
    conn.close().await.unwrap_or_else(|e| panic!("{e}"));
    let plan = plan_in(
        tmp.path(),
        MovePlan::new(old.clone(), tmp.path().join("new"), vec![], at(0))
            .unwrap_or_else(|e| panic!("{e}")),
    );
    assert!(
        blockers(&plan).await.unwrap_or_else(|e| panic!("{e}"))
            == [working_copy(worktree, "a", &old)],
        "the older database's open agent is not named"
    );
}

/// A row still in a home's `-wal` (a connection holds it open, so nothing
/// checkpoints it) reaches the new home.
#[tokio::test]
async fn a_row_still_in_the_wal_is_carried() {
    let user = User::new();
    let mut held = db(&user.old()).await;
    sqlx::query("PRAGMA wal_autocheckpoint = 0")
        .execute(&mut held)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&mut held)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(mode, "wal", "the daemon's database is in WAL mode");
    sqlx::query(
        "INSERT INTO repos (id, path, created_at) VALUES ('in-wal', '/x', '2026-12-18T00:00:00Z')",
    )
    .execute(&mut held)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    let wal = fs::metadata(user.old().join("smithagents.db-wal")).map(|m| m.len());
    assert!(wal.is_ok_and(|len| len > 0), "the row is not in the -wal");
    move_homes(&user.plan(&[], 0))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let mut moved = db(&user.new_home()).await;
    let found: i64 = sqlx::query_scalar("SELECT count(*) FROM repos WHERE id = 'in-wal'")
        .fetch_one(&mut moved)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(found, 1, "the row in the -wal was lost");
    drop(held);
}

#[tokio::test]
async fn the_move_copies_verifies_and_marks_each_home() {
    let user = User::new();
    for id in ["w1", "w2"] {
        make_home(user.tmp.path(), &user.old().join("nested").join(id));
        fs::create_dir_all(user.old().join("nested").join(id).join("claude-config"))
            .unwrap_or_else(|e| panic!("{e}"));
    }
    fs::create_dir_all(user.old().join("claude-config")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(user.old().join("claude-config").join("stand-in"), b"x")
        .unwrap_or_else(|e| panic!("{e}"));
    let plan = user.plan(&["w1", "w2"], 0);
    let labels: Vec<String> = plan.homes.iter().map(|(old, _)| home_label(old)).collect();
    let report = move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    assert!(report.copied_files > 0);
    assert_eq!(
        report.kept_in_place.len(),
        3,
        "each home's claude-config stays"
    );
    for (k, (old, new)) in plan.homes.iter().enumerate() {
        assert!(
            new.join("smithagents.db").is_file(),
            "home {k} has no database"
        );
        assert!(
            report
                .databases
                .iter()
                .any(|check| check.home == *new && check.file == "smithagents.db"),
            "home {k}'s database was not verified"
        );
        assert!(
            !new.join("claude-config").exists(),
            "home {k}'s claude-config was copied"
        );
        assert!(
            !new.join("run").exists(),
            "home {k}'s run folder was copied"
        );
        let from: MovedFrom = serde_json::from_slice(
            &fs::read(new.join("moved-from")).unwrap_or_else(|e| panic!("{e}")),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(
            from.from == *old,
            "home {k}'s moved-from names another home"
        );
        assert_eq!(from.label, labels[k]);
        let to: MovedTo = serde_json::from_slice(
            &fs::read(old.join("moved-to")).unwrap_or_else(|e| panic!("{e}")),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(to.to == *new && !to.done, "home {k}'s moved-to");
        assert!(plan
            .backups
            .join(k.to_string())
            .join("smithagents.db")
            .is_file());
    }
    assert_ne!(
        labels[1], labels[2],
        "the two nested homes have their own labels"
    );
    assert!(user.old().join("claude-config").join("stand-in").is_file());
    #[cfg(unix)]
    {
        let link = fs::symlink_metadata(user.new_home().join("plugins").join("shop-link"))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(link.file_type().is_symlink(), "a link was followed");
        assert_eq!(
            fs::read_link(user.new_home().join("plugins").join("shop-link")).ok(),
            Some(PathBuf::from("shop"))
        );
    }
    let (home, kind) = user.resolved();
    assert!(
        home == user.new_home(),
        "the resolver does not give the new home"
    );
    assert_eq!(kind, HomeKind::New);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = fs::metadata(&plan.backups).map(|m| m.permissions().mode() & 0o777);
        assert_eq!(mode.ok(), Some(0o700));
    }
}

/// Every file under each of `paths` (a folder or a file) and its bytes.
fn snapshot_of(paths: &[PathBuf]) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut all = BTreeMap::new();
    for path in paths {
        if path.is_dir() {
            all.extend(snapshot(path));
        } else {
            all.insert(path.clone(), fs::read(path).unwrap_or_default());
        }
    }
    all
}

/// Each of `paths` from `dir`, as text; one outside it is not named.
fn names_in(dir: &Path, paths: &[PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|path| {
            path.strip_prefix(dir).map_or_else(
                |_| "a path outside the folder".to_owned(),
                |path| path.display().to_string(),
            )
        })
        .collect()
}

/// The old home's folder is shared with other tools: an entry that is
/// not a home's own is neither copied nor searched, stays byte for byte,
/// and is listed. In `logs/`, only agy's logs are the home's, and each
/// other entry there is listed.
#[tokio::test]
async fn only_a_home_s_own_entries_are_moved_and_other_tools_files_are_listed() {
    let user = User::new();
    let old = user.old();
    let naming_the_home = format!("{{\"root\": \"{}\"}}\n", old.display());
    let folders = [
        "agents",
        "avatars",
        "config",
        "queue",
        "sessions",
        "squads",
        "users",
        "work",
        "workspaces",
    ];
    let files = [
        "cli-tools.json",
        "containers.json",
        "state-version.json",
        "workspaces.json",
    ];
    for folder in folders {
        fs::create_dir_all(old.join(folder).join("deep")).unwrap_or_else(|e| panic!("{e}"));
        fs::write(
            old.join(folder).join("deep").join("notes.json"),
            &naming_the_home,
        )
        .unwrap_or_else(|e| panic!("{e}"));
    }
    for file in files {
        fs::write(old.join(file), &naming_the_home).unwrap_or_else(|e| panic!("{e}"));
    }
    // What looks like an incomplete home, in another tool's folder.
    let fake = old.join("work").join("fake");
    fs::create_dir_all(fake.join("run")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(fake.join("smithagents.db"), b"not a database").unwrap_or_else(|e| panic!("{e}"));
    let logs = old.join("logs");
    for folder in ["agy", "task-1"] {
        fs::create_dir_all(logs.join(folder)).unwrap_or_else(|e| panic!("{e}"));
        fs::write(logs.join(folder).join("run.log"), folder).unwrap_or_else(|e| panic!("{e}"));
    }
    fs::write(logs.join("resets.jsonl"), b"{}\n").unwrap_or_else(|e| panic!("{e}"));
    let others: Vec<PathBuf> = folders
        .iter()
        .chain(&files)
        .map(|name| old.join(name))
        .chain([logs.join("task-1"), logs.join("resets.jsonl")])
        .collect();
    let before = snapshot_of(&others);
    let plan = user.plan(&[], 0);
    assert!(
        blockers(&plan)
            .await
            .unwrap_or_else(|e| panic!("{e}"))
            .is_empty(),
        "another tool's folder blocks the move"
    );
    let report = move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    assert!(
        snapshot_of(&others) == before,
        "another tool's files changed"
    );
    let new = user.new_home();
    for name in folders.iter().chain(&files) {
        assert!(!new.join(name).exists(), "{name} was copied");
    }
    assert!(new.join("logs").join("agy").join("run.log").is_file());
    assert!(!new.join("logs").join("task-1").exists());
    assert!(!new.join("logs").join("resets.jsonl").exists());
    assert!(new.join("app-settings.json").is_file());
    let mut listed = report.other_tools.clone();
    listed.sort();
    let mut wanted: Vec<PathBuf> = folders
        .iter()
        .chain(&files)
        .map(|name| old.join(name))
        .chain([logs.join("task-1"), logs.join("resets.jsonl")])
        .collect();
    wanted.sort();
    assert_eq!(
        names_in(&old, &listed),
        names_in(&old, &wanted),
        "the report does not list the other tools' entries"
    );
}

/// Every nested home under the old home goes through the move's own
/// path, or the move refuses. A nested home is known by what it holds (a
/// state database and a run folder), at any depth and under any name in
/// the home's own folders. One
/// the plan does not name is a blocker, and `--run` refuses; one it names
/// is moved like the top home: its open agents block, its sign-in folders
/// stay, its pointers to them are left, and its database is verified.
#[tokio::test]
async fn a_nested_home_not_in_the_plan_blocks_and_a_paired_one_is_moved_like_the_top() {
    let user = User::new();
    make_home(user.tmp.path(), &user.old().join("nested").join("n1"));
    let w2 = user.old().join("app-workspaces").join("deep").join("n2");
    make_home(user.tmp.path(), &w2);
    // Not homes: a folder with nothing in it, and a database with no run
    // folder beside it.
    fs::create_dir_all(user.old().join("nested").join("notes")).unwrap_or_else(|e| panic!("{e}"));
    let copies = user.old().join("copies");
    fs::create_dir_all(&copies).unwrap_or_else(|e| panic!("{e}"));
    fs::copy(w2.join("smithagents.db"), copies.join("smithagents.db"))
        .unwrap_or_else(|e| panic!("{e}"));
    let orphan = open_agent(&w2, &user.home().join("shop-web"), "worktree").await;
    let plan = user.plan(&["n1"], 0);
    let found = blockers(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(found.len(), 1, "the unpaired home is not the one blocker");
    assert!(
        matches!(&found[0], Blocker::HomeNotInPlan { home } if *home == w2),
        "the unpaired home is not named"
    );
    assert!(!found.contains(&working_copy(orphan, "fix-worktree", &w2)));
    let before = snapshot(&user.old());
    assert!(matches!(
        move_homes(&plan).await,
        Err(MoveError::Blocked(1))
    ));
    assert!(!user.new_home().exists(), "the new home was made");
    assert!(snapshot(&user.old()) == before, "the old home changed");

    // Paired, the same home is moved like the top one.
    let new_w2 = user
        .new_home()
        .join("app-workspaces")
        .join("deep")
        .join("n2");
    let mut pairs: Vec<(PathBuf, PathBuf)> = vec![(
        user.old().join("nested").join("n1"),
        user.new_home().join("nested").join("n1"),
    )];
    pairs.push((w2.clone(), new_w2.clone()));
    let paired = plan_in(
        user.tmp.path(),
        MovePlan::new(user.old(), user.new_home(), pairs, at(1)).unwrap_or_else(|e| panic!("{e}")),
    );
    assert!(
        blockers(&paired).await.unwrap_or_else(|e| panic!("{e}"))
            == [working_copy(orphan, "fix-worktree", &w2)],
        "the paired home's open agent does not block"
    );
    let mut conn = db(&w2).await;
    sqlx::query("UPDATE agents SET closed_at = '2026-12-18T00:00:00Z'")
        .execute(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    conn.close().await.unwrap_or_else(|e| panic!("{e}"));
    for kept in ["claude-config", "agy-home"] {
        fs::create_dir_all(w2.join(kept)).unwrap_or_else(|e| panic!("{e}"));
    }
    let pointer = format!("{}/claude-config", w2.display());
    fs::write(
        w2.join("secrets.toml"),
        format!("[agent_env]\nCLAUDE_CONFIG_DIR = {{ value = \"{pointer}\" }}\n"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let report = move_homes(&paired).await.unwrap_or_else(|e| panic!("{e}"));
    for kept in ["claude-config", "agy-home"] {
        assert!(w2.join(kept).is_dir(), "{kept} left the old nested home");
        assert!(!new_w2.join(kept).exists(), "{kept} was copied");
        assert!(
            report.kept_in_place.contains(&w2.join(kept)),
            "{kept} is not listed as kept"
        );
    }
    assert!(!new_w2.join("run").exists(), "the run folder was copied");
    let moved = fs::read_to_string(new_w2.join("secrets.toml")).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        moved.contains(&pointer),
        "the pointer to claude-config changed"
    );
    assert!(
        report
            .databases
            .iter()
            .any(|check| check.home == new_w2 && check.file == "smithagents.db"),
        "the nested home's database was not verified"
    );
    let from: MovedFrom = serde_json::from_slice(
        &fs::read(new_w2.join("moved-from")).unwrap_or_else(|e| panic!("{e}")),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(from.from == w2, "the nested home's moved-from");
    assert!(w2.join("moved-to").is_file());
}

/// A folder the plan leaves behind (`--leave`: a removed Workspace's, with
/// open agents) is neither moved nor read: its agents do not block, it is
/// not a home outside the plan, it stays in the old folder with no marker,
/// a path into it keeps naming it there, and the report lists it.
#[tokio::test]
async fn a_folder_left_behind_is_not_moved_does_not_block_and_is_listed() {
    let user = User::new();
    let kept = user.old().join("nested").join("w1");
    make_home(user.tmp.path(), &kept);
    let left = user.old().join("nested").join("gone");
    make_home(user.tmp.path(), &left);
    open_agent(&left, &user.home().join("shop-web"), "worktree").await;
    let pointer = format!("{}/notes", left.display());
    fs::write(
        user.old().join("plugins").join("notes.txt"),
        format!("{pointer}\n"),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let blocked = user.plan(&["w1", "gone"], 0);
    assert_eq!(
        blockers(&blocked)
            .await
            .unwrap_or_else(|e| panic!("{e}"))
            .len(),
        1,
        "the open agent in the folder does not block while it is moved"
    );
    let before = snapshot(&left);
    let plan = user
        .plan(&["w1"], 0)
        .with_left(vec![left.clone()])
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        blockers(&plan)
            .await
            .unwrap_or_else(|e| panic!("{e}"))
            .is_empty(),
        "a folder left behind blocks"
    );
    let report = move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    assert!(
        report.left_behind == [left.clone()],
        "the folder is not listed"
    );
    assert!(
        !user.new_home().join("nested").join("gone").exists(),
        "the folder left behind was moved"
    );
    assert!(user
        .new_home()
        .join("nested")
        .join("w1")
        .join("moved-from")
        .is_file());
    assert!(snapshot(&left) == before, "the folder left behind changed");
    let notes = fs::read_to_string(user.new_home().join("plugins").join("notes.txt"))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        notes.contains(&pointer),
        "a path into the folder left behind changed"
    );

    // Each folder left behind is inside --from and is no home of the plan.
    for bad in [
        user.home().join("elsewhere"),
        user.old(),
        kept,
        user.old().join("nested"),
    ] {
        assert!(
            matches!(
                user.plan(&["w1"], 1).with_left(vec![bad]),
                Err(MoveError::Plan(_))
            ),
            "a folder left behind that is not one was taken"
        );
    }
}

/// A folder outside the agents' folders that holds a state database and a
/// run folder but no lock file that is a plain file looks like a home but
/// is incomplete: it is never copied file by file, unchecked; it blocks
/// the check and the move, and nothing is written.
#[cfg(unix)]
#[tokio::test]
async fn an_incomplete_home_blocks_the_check_and_the_move() {
    let user = User::new();
    let missing = user.old().join("app-workspaces").join("half");
    let linked = user.old().join("app-workspaces").join("linked");
    for folder in [&missing, &linked] {
        fs::create_dir_all(folder.join("run")).unwrap_or_else(|e| panic!("{e}"));
        fs::write(folder.join("smithagents.db"), b"db").unwrap_or_else(|e| panic!("{e}"));
    }
    let outside = user.tmp.path().join("outside.lock");
    std::os::unix::fs::symlink(&outside, linked.join("run").join("daemon.lock"))
        .unwrap_or_else(|e| panic!("{e}"));
    let plan = user.plan(&[], 0);
    let found = blockers(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    assert!(
        found
            == [
                Blocker::IncompleteHome { home: missing },
                Blocker::IncompleteHome { home: linked },
            ],
        "an incomplete home does not block the check"
    );
    let before = snapshot(&user.old());
    assert!(
        matches!(move_homes(&plan).await, Err(MoveError::Blocked(2))),
        "the move of an incomplete home was not refused"
    );
    assert!(!user.new_home().exists(), "the new home was made");
    assert!(snapshot(&user.old()) == before, "the old home changed");
    assert!(!outside.exists(), "a linked lock file's target was made");
}

/// A link is copied as it is, never followed or changed; one whose target
/// is an absolute path into an old home is listed for the person, since
/// it still points there after the move.
#[cfg(unix)]
#[tokio::test]
async fn an_absolute_link_into_the_old_home_is_listed() {
    let user = User::new();
    let old = user.old();
    let target = old.join("plugins").join("shop");
    std::os::unix::fs::symlink(&target, old.join("plugins").join("abs-link"))
        .unwrap_or_else(|e| panic!("{e}"));
    let report = move_homes(&user.plan(&[], 0))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let new = user.new_home();
    assert!(
        fs::read_link(new.join("plugins").join("abs-link")).ok() == Some(target),
        "the link was changed"
    );
    let listed: Vec<&str> = report
        .listed
        .iter()
        .filter(|found| found.home == new)
        .map(|found| found.place.as_str())
        .collect();
    assert_eq!(
        listed,
        ["plugins/abs-link"],
        "only the absolute link is listed"
    );
}

#[tokio::test]
async fn a_home_s_own_path_in_secrets_toml_is_rewritten() {
    let user = User::new();
    let old = user.old();
    let text = |home: &Path, rest: &str| format!("{}{rest}", home.display());
    fs::write(
        old.join("secrets.toml"),
        format!(
            "[agent_env]\nOTHER_DIR = {{ value = \"{}\" }}\nCLAUDE_CONFIG_DIR = {{ value = \"{}\" }}\nAGY_DIR = {{ value = \"{}\" }}\nORG_DIR = {{ value = \"{}\" }}\n",
            text(&old, "/plugins/other"),
            text(&old, "/claude-config"),
            text(&old, "/agy-home"),
            text(&old, "/config/org"),
        ),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let repo = old.join("plugins").join("shop-api");
    // Another tool's repository, in its own folder of the old home.
    let theirs = old.join("config").join("shop-meta");
    let mut conn = db(&old).await;
    for (id, path) in [("r1", &repo), ("r2", &theirs)] {
        sqlx::query(
            "INSERT INTO repos (id, path, created_at) VALUES (?1, ?2, '2026-12-18T00:00:00Z')",
        )
        .bind(id)
        .bind(path.to_str().unwrap_or_default())
        .execute(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    }
    conn.close().await.unwrap_or_else(|e| panic!("{e}"));
    let plan = user.plan(&[], 0);
    let report = move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    let new = user.new_home();
    let moved = fs::read_to_string(new.join("secrets.toml")).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        moved.contains(&text(&new, "/plugins/other")),
        "the other folder was not rewritten"
    );
    assert!(
        moved.contains(&text(&old, "/config/org")),
        "a path into another tool's folder changed"
    );
    assert!(
        moved.contains(&text(&old, "/claude-config")),
        "claude-config's pointer changed"
    );
    assert!(
        moved.contains(&text(&old, "/agy-home")),
        "agy-home's pointer changed"
    );
    assert!(!moved.contains(&text(&old, "/plugins/other")));
    assert!(report
        .rewritten
        .iter()
        .any(|r| r.place == "secrets.toml" && r.count == 1));
    let mut conn = db(&new).await;
    let path: String = sqlx::query_scalar("SELECT path FROM repos WHERE id = 'r1'")
        .fetch_one(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        Path::new(&path) == new.join("plugins").join("shop-api"),
        "the column was not rewritten"
    );
    let path: String = sqlx::query_scalar("SELECT path FROM repos WHERE id = 'r2'")
        .fetch_one(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        Path::new(&path) == theirs,
        "another tool's repository's path changed"
    );
    assert!(report.rewritten.iter().any(|r| r.place == "repos.path"));
    // The old home is as it was.
    let kept = fs::read_to_string(old.join("secrets.toml")).unwrap_or_else(|e| panic!("{e}"));
    assert!(kept.contains(&text(&old, "/plugins/other")));
}

#[tokio::test]
async fn a_half_copied_home_is_renamed_only_at_the_switch() {
    let user = User::new();
    let plan = user.plan(&[], 0);
    assert!(matches!(
        move_homes_with(&plan, Fault::AfterFiles(1)).await,
        Err(MoveError::Stopped)
    ));
    assert!(
        !user.new_home().exists(),
        "the new home is there before the switch"
    );
    assert_eq!(user.beside_new("moving").len(), 1, "no copy is left to see");
    let (home, kind) = user.resolved();
    assert!(
        home == user.old(),
        "the resolver does not give the old home"
    );
    assert_eq!(kind, HomeKind::OldNotMoved);
}

#[tokio::test]
async fn an_interrupted_copy_leaves_the_old_home_working_and_the_next_try_starts_over() {
    let user = User::new();
    let first = user.plan(&[], 0);
    assert!(matches!(
        move_homes_with(&first, Fault::AfterFiles(2)).await,
        Err(MoveError::Stopped)
    ));
    assert!(
        !user.old().join("moved-to").exists(),
        "the first try left a marker"
    );
    // The old home still opens.
    make_home(user.tmp.path(), &user.old());
    // A second try, a second later, makes its own copy and finishes.
    let second = user.plan(&[], 1);
    move_homes(&second).await.unwrap_or_else(|e| panic!("{e}"));
    assert!(user.new_home().join("smithagents.db").is_file());
    assert!(user.old().join("moved-to").is_file());
    assert_eq!(
        user.beside_new("moving").len(),
        1,
        "the first try's copy is left as it is"
    );
    // The same second again cannot write into a copy that is there.
    let again = user.plan(&[], 0);
    assert!(matches!(
        move_homes(&again).await,
        Err(MoveError::TargetExists)
    ));
}

/// How many of `plan`'s old homes hold `moved-to`, and how many of its new
/// homes hold `moved-from`.
fn markers(plan: &MovePlan) -> (usize, usize) {
    plan.homes.iter().fold((0, 0), |(to, from), (old, new)| {
        (
            to + usize::from(old.join("moved-to").exists()),
            from + usize::from(new.join("moved-from").exists()),
        )
    })
}

/// Reads `old`'s `moved-to`.
fn moved_to(old: &Path) -> MovedTo {
    serde_json::from_slice(&fs::read(old.join("moved-to")).unwrap_or_else(|e| panic!("{e}")))
        .unwrap_or_else(|e| panic!("{e}"))
}

/// What a start on `new` does first: it settles the moved home.
async fn start_on(new: &Path) {
    let store = Store::open(&new.join("smithagents.db"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    settle_moved_home(&store, new)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
}

/// The rename of the copy is the move's one point of no return: a failure
/// at any step before it leaves the old home the home, with no marker
/// written and no new home.
#[tokio::test]
async fn a_failure_at_each_step_before_the_switch_leaves_the_old_home_in_use() {
    let user = User::new();
    make_home(user.tmp.path(), &user.old().join("nested").join("w1"));
    let mut when = 0;
    for step in [
        Step::BackUp,
        Step::Copy,
        Step::Databases,
        Step::Rewrite,
        Step::Verify,
        Step::MovedFrom,
        Step::Switch,
    ] {
        when += 1;
        let plan = user.plan(&["w1"], when);
        assert!(
            matches!(
                move_homes_with(&plan, Fault::Before(step)).await,
                Err(MoveError::Stopped)
            ),
            "{step:?}: the move did not stop"
        );
        assert!(!user.new_home().exists(), "{step:?}: the new home is there");
        assert_eq!(markers(&plan), (0, 0), "{step:?}: a marker was written");
        let (home, kind) = user.resolved();
        assert!(home == user.old(), "{step:?}: the old home is not the home");
        assert_eq!(kind, HomeKind::OldNotMoved, "{step:?}");
    }
    // A try after them all finishes.
    let plan = user.plan(&["w1"], when + 1);
    let report = move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    assert!(!report.steps_left);
    assert_eq!(markers(&plan), (2, 2));
    assert_eq!(user.resolved().1, HomeKind::New);
}

/// A failure after the switch (an old home's `moved-to`) is a move done
/// with steps left: the new home is the home, and the next start on each new
/// home writes its old home's marker, never over one that is there.
#[tokio::test]
async fn a_failure_after_the_switch_gives_the_new_home_and_the_next_start_finishes_the_markers() {
    for failed in [0, 1] {
        let user = User::new();
        make_home(user.tmp.path(), &user.old().join("nested").join("w1"));
        let plan = user.plan(&["w1"], 0);
        let report = move_homes_with(&plan, Fault::Before(Step::MovedTo(failed)))
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(report.steps_left, "marker {failed}: no step was left");
        let (home, kind) = user.resolved();
        assert!(home == user.new_home(), "marker {failed}: not the new home");
        assert_eq!(kind, HomeKind::New);
        // The nested home's marker is written first, `--from`'s last.
        let nested_old = &plan.homes[1].0;
        assert_eq!(
            (
                nested_old.join("moved-to").exists(),
                user.old().join("moved-to").exists()
            ),
            (failed == 1, false),
            "marker {failed}"
        );
        assert_eq!(markers(&plan).1, 2, "each new home holds moved-from");
        for (old, new) in &plan.homes {
            start_on(new).await;
            let to = moved_to(old);
            assert!(to.to == *new && !to.done, "marker {failed}: not finished");
        }
        // Done stays done: the next start never writes over a marker.
        forget_old(&plan).unwrap_or_else(|e| panic!("{e}"));
        start_on(&user.new_home()).await;
        assert!(moved_to(&user.old()).done, "the next start wrote over Done");
        assert_eq!(user.resolved().1, HomeKind::New);
    }
}

/// A nested home that no one opens again (a removed Workspace's) whose
/// `moved-to` was not written after the switch: the next start of the
/// MAIN new home finishes it, from the list its `moved-from` holds, so
/// every old home is marked and Done is offered. It writes only into an
/// old folder that is there, never over Done.
#[tokio::test]
async fn the_main_home_s_start_finishes_every_nested_home_s_marker() {
    let user = User::new();
    make_home(user.tmp.path(), &user.old().join("nested").join("w1"));
    make_home(user.tmp.path(), &user.old().join("nested").join("w2"));
    let plan = user.plan(&["w1", "w2"], 0);
    // The nested homes' markers are written first: none is.
    let report = move_homes_with(&plan, Fault::Before(Step::MovedTo(0)))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(report.steps_left);
    assert_eq!(markers(&plan).0, 0, "an old home was marked");
    // w2's old folder was removed by hand, and w1 was finished with Done
    // by an older build: neither is written.
    let (w1_old, w1_new) = plan.homes[1].clone();
    let w2_old = plan.homes[2].0.clone();
    fs::rename(&w2_old, user.tmp.path().join("w2-elsewhere")).unwrap_or_else(|e| panic!("{e}"));
    let done = serde_json::json!({"to": w1_new, "at": "earlier", "done": true}).to_string();
    fs::write(w1_old.join("moved-to"), &done).unwrap_or_else(|e| panic!("{e}"));

    start_on(&user.new_home()).await;
    let top = moved_to(&user.old());
    assert!(top.to == user.new_home() && !top.done, "the top's marker");
    assert!(
        fs::read_to_string(w1_old.join("moved-to")).ok() == Some(done),
        "a marker saying Done was written over"
    );
    assert!(!w2_old.exists(), "a removed old folder was made again");

    // With every old folder there and unmarked, all are marked: Done is
    // offered with only the main home started.
    let user = User::new();
    make_home(user.tmp.path(), &user.old().join("nested").join("w1"));
    let plan = user.plan(&["w1"], 0);
    move_homes_with(&plan, Fault::Before(Step::MovedTo(0)))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    start_on(&user.new_home()).await;
    for (old, new) in &plan.homes {
        let to = moved_to(old);
        assert!(to.to == *new && !to.done, "an old home was not marked");
    }
    assert!(
        !plan.homes[1].1.join("run").exists(),
        "the nested home was started"
    );
    forget_old(&plan).unwrap_or_else(|e| panic!("Done was not offered: {e}"));
}

/// Forget-old reads every home's marker before it writes any Done: with a
/// nested home's marker missing (a step left), it refuses and marks
/// nothing.
#[tokio::test]
async fn a_missing_nested_marker_means_forget_old_marks_nothing() {
    let user = User::new();
    make_home(user.tmp.path(), &user.old().join("nested").join("n1"));
    let plan = user.plan(&["n1"], 0);
    let report = move_homes_with(&plan, Fault::Before(Step::MovedTo(0)))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(report.steps_left);
    // The nested home's marker is the one left (its old folder could not be
    // written); write `--from`'s as a start would.
    start_on(&user.new_home()).await;
    fs::remove_file(plan.homes[1].0.join("moved-to")).unwrap_or_else(|e| panic!("{e}"));
    assert!(matches!(forget_old(&plan), Err(MoveError::Plan(_))));
    assert!(!moved_to(&user.old()).done, "--from was marked Done");
}

/// After a move, an old home removed and made again, empty (no
/// `moved-to`), is not taken for the home: the new home's `moved-from`
/// names it. A start on the new home never makes it.
#[tokio::test]
async fn after_a_move_an_old_home_made_again_empty_still_resolves_to_the_new_home() {
    let user = User::new();
    move_homes(&user.plan(&[], 0))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    fs::rename(user.old(), user.tmp.path().join("old-aside")).unwrap_or_else(|e| panic!("{e}"));
    start_on(&user.new_home()).await;
    assert!(!user.old().exists(), "a start made the old home again");
    fs::create_dir(user.old()).unwrap_or_else(|e| panic!("{e}"));
    let (home, kind) = user.resolved();
    assert!(home == user.new_home(), "the empty old home is the home");
    assert_eq!(kind, HomeKind::New);
}

#[tokio::test]
async fn go_back_and_forget_old_follow_the_markers() {
    let user = User::new();
    let plan = user.plan(&[], 0);
    assert!(
        matches!(forget_old(&plan), Err(MoveError::Plan(_))),
        "nothing was moved yet"
    );
    move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    go_back(&plan).unwrap_or_else(|e| panic!("{e}"));
    assert!(!user.old().join("moved-to").exists());
    assert!(!user.new_home().exists());
    assert_eq!(
        user.beside_new("gone-back").len(),
        1,
        "the new home was not set aside"
    );
    assert_eq!(user.resolved().1, HomeKind::OldNotMoved);

    let again = user.plan(&[], 5);
    move_homes(&again).await.unwrap_or_else(|e| panic!("{e}"));
    forget_old(&again).unwrap_or_else(|e| panic!("{e}"));
    let to: MovedTo = serde_json::from_slice(
        &fs::read(user.old().join("moved-to")).unwrap_or_else(|e| panic!("{e}")),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(to.done);
    assert_eq!(user.resolved().1, HomeKind::New);
    assert!(
        user.old().join("smithagents.db").is_file(),
        "the old home was removed"
    );
}

/// A daemon never opens a home that holds `moved-to`: started on it by
/// `--home`, it says why, naming no path, and writes nothing there. Go back
/// removes the marker first, and the home opens again.
#[tokio::test]
async fn a_daemon_refuses_a_moved_home_and_opens_it_after_go_back() {
    let user = User::new();
    let nested = user.old().join("nested").join("w1");
    make_home(user.tmp.path(), &nested);
    let plan = user.plan(&["w1"], 0);
    move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    for old in [user.old(), nested.clone()] {
        let before = snapshot(&old);
        let said = start_refused(user.tmp.path(), &old);
        assert!(
            said.contains(
                "This data folder was moved to Helmsmith's new folder, so it is not opened here."
            ),
            "the daemon did not say why it refused"
        );
        assert!(
            !said.contains(old.to_string_lossy().as_ref()),
            "the refusal names the home"
        );
        assert!(snapshot(&old) == before, "the refused home changed");
    }
    go_back(&plan).unwrap_or_else(|e| panic!("{e}"));
    make_home(user.tmp.path(), &user.old());
    make_home(user.tmp.path(), &nested);
}

/// Going back is no longer offered once the person said Done: it is
/// refused, in-process and by the subcommand, and nothing changes. Before
/// that, a daemon running on the new home blocks it.
#[tokio::test]
async fn go_back_after_done_is_refused_and_a_daemon_on_the_new_home_blocks_it() {
    use helmsmith_runtime::lifecycle::acquire_instance_lock;
    use helmsmith_runtime::paths::Paths;
    const DONE: &str = "This move was finished with Done, so going back is no longer offered.";
    let user = User::new();
    let plan = user.plan(&[], 0);
    move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    let running = acquire_instance_lock(&Paths {
        home: user.new_home(),
    })
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        matches!(go_back(&plan), Err(MoveError::Blocked(1))),
        "going back under a running daemon was not refused"
    );
    drop(running);
    assert!(
        user.old().join("moved-to").is_file(),
        "moved-to was removed"
    );
    assert!(user.new_home().is_dir(), "the new home was set aside");

    forget_old(&plan).unwrap_or_else(|e| panic!("{e}"));
    let before = tree(user.tmp.path());
    match go_back(&plan) {
        Err(e) => assert_eq!(e.to_string(), DONE),
        Ok(()) => panic!("going back after Done was not refused"),
    }
    let (old, new) = (user.old(), user.new_home());
    let out = move_home_command(
        &user.home(),
        &[
            OsStr::new("--go-back"),
            OsStr::new("--from"),
            old.as_os_str(),
            OsStr::new("--to"),
            new.as_os_str(),
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains(DONE));
    assert!(
        tree(user.tmp.path()) == before,
        "going back changed something"
    );
    assert_eq!(user.resolved().1, HomeKind::New);
}

/// Going back sets the whole new folder aside, so it waits for every home
/// in it: the plan's, and any other found by what it holds, such as a
/// Workspace's home made after the move. While a daemon holds one, going
/// back is refused and nothing changes; each is listed for the app to stop.
#[tokio::test]
async fn go_back_is_refused_while_a_home_made_after_the_move_is_held() {
    use helmsmith_runtime::lifecycle::acquire_instance_lock;
    use helmsmith_runtime::paths::Paths;
    let user = User::new();
    let plan = user.plan(&[], 0);
    move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    let made_after = user.new_home().join("app-workspaces").join("w9");
    make_home(user.tmp.path(), &made_after);
    let listed = new_homes(&plan).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        listed == [user.new_home(), made_after.clone()],
        "the homes in the new folder are not listed"
    );
    let running = acquire_instance_lock(&Paths {
        home: made_after.clone(),
    })
    .unwrap_or_else(|e| panic!("{e}"));
    let before = tree(user.tmp.path());
    assert!(
        matches!(go_back(&plan), Err(MoveError::Blocked(1))),
        "going back under a daemon of a home made after the move was not refused"
    );
    assert!(
        tree(user.tmp.path()) == before,
        "going back changed something"
    );
    drop(running);
    go_back(&plan).unwrap_or_else(|e| panic!("{e}"));
    assert!(!user.new_home().exists());
    assert_eq!(user.beside_new("gone-back").len(), 1);
}

/// A home is never looked for where an agent can write (a home's working
/// copies, containers' and sandboxes' folders), and a folder elsewhere is a
/// home only with a real `run/` folder and a lock file that is no link:
/// such a folder is never listed or locked, and going back is not held by
/// it; a linked lock file's target is never made.
#[cfg(unix)]
#[tokio::test]
async fn a_home_planted_where_an_agent_writes_is_never_listed_or_locked() {
    use helmsmith_runtime::lifecycle::acquire_instance_lock;
    use helmsmith_runtime::paths::Paths;
    let user = User::new();
    let plan = user.plan(&[], 0);
    move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    let new = user.new_home();
    let mut held = Vec::new();
    for agent_folder in ["worktrees", "containers", "sandboxes"] {
        let planted = new.join(agent_folder).join("shop-web-1").join("fake");
        fs::create_dir_all(planted.join("run")).unwrap_or_else(|e| panic!("{e}"));
        fs::write(planted.join("smithagents.db"), b"db").unwrap_or_else(|e| panic!("{e}"));
        held.push(
            acquire_instance_lock(&Paths { home: planted }).unwrap_or_else(|e| panic!("{e}")),
        );
    }
    let linked = new.join("app-workspaces").join("n3");
    fs::create_dir_all(linked.join("run")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(linked.join("smithagents.db"), b"db").unwrap_or_else(|e| panic!("{e}"));
    let outside = user.tmp.path().join("outside.lock");
    std::os::unix::fs::symlink(&outside, linked.join("run").join("daemon.lock"))
        .unwrap_or_else(|e| panic!("{e}"));

    let listed = new_homes(&plan).unwrap_or_else(|e| panic!("{e}"));
    assert!(listed == [new.clone()], "a planted home was listed");
    go_back(&plan).unwrap_or_else(|e| panic!("going back was held: {e}"));
    assert!(!outside.exists(), "a linked lock file's target was made");
    drop(held);
}

/// The first start's step stores the folders that stayed once: a folder
/// cleared on purpose afterwards stays cleared at the next start.
#[tokio::test]
async fn a_cleared_own_folder_stays_cleared_at_the_next_start() {
    use helmsmith_protocol::agent::AgentProgram;
    use helmsmith_protocol::sign_ins::SignInChoice;
    use helmsmith_runtime::sign_ins::assignment::Assignment;
    let user = User::new();
    let store = Store::open(&user.old().join("smithagents.db"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let mut own = SignInsRecord::default();
    own.set_assignment(
        AgentProgram::ClaudeCode,
        &Assignment {
            choice: SignInChoice::OwnFolder,
            ..Assignment::default()
        },
    );
    record::save(&store, &own)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    drop(store);
    fs::create_dir(user.old().join("agy-home")).unwrap_or_else(|e| panic!("{e}"));
    let plan = user.plan(&[], 0);
    move_homes(&plan).await.unwrap_or_else(|e| panic!("{e}"));
    let new = user.new_home();
    let store = Store::open(&new.join("smithagents.db"))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let moved = settle_moved_home(&store, &new)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(moved.map(|m| m.label), Some(home_label(&user.old())));
    let settled = record::load(&store).await;
    assert!(
        settled.own_folder_of(AgentProgram::ClaudeCode)
            == Some(user.old().join("claude-config").as_path()),
        "Claude Code's folder is not the old one"
    );
    assert!(
        settled.own_folder_of(AgentProgram::Agy) == Some(user.old().join("agy-home").as_path()),
        "agy's folder is not the old one"
    );
    let mut cleared = settled.clone();
    cleared.clear_own_folder(AgentProgram::ClaudeCode);
    record::save(&store, &cleared)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    settle_moved_home(&store, &new)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        record::load(&store)
            .await
            .own_folder_of(AgentProgram::ClaudeCode),
        None,
        "the cleared folder came back"
    );
}

/// Every path under `dir`, folders included, and each file's bytes.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap_or_else(|e| panic!("a folder: {e}")) {
            let path = entry.unwrap_or_else(|e| panic!("an entry: {e}")).path();
            let kind = fs::symlink_metadata(&path).unwrap_or_else(|e| panic!("{e}"));
            if kind.is_dir() {
                folders.push(path.clone());
                found.insert(path, Vec::new());
            } else {
                found.insert(path.clone(), fs::read(&path).unwrap_or_default());
            }
        }
    }
    found
}

/// A move whose old home is not there (removed, or never made) is refused
/// in every mode before any lock or backup, and makes nothing anywhere: no
/// mode ever makes `--from`, an old nested home, or anything above them.
#[tokio::test]
async fn a_missing_old_home_is_refused_and_nothing_is_made() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let user = tmp.path().join("user");
    let new = user.join(".helmsmith").join("runtime");
    fs::create_dir_all(&new).unwrap_or_else(|e| panic!("{e}"));
    fs::write(new.join("moved-from"), "{}").unwrap_or_else(|e| panic!("{e}"));
    let gone = user.join(".smithagents");
    // `--from` there, a nested home of the plan not.
    let other = tmp.path().join("other");
    make_home(tmp.path(), &other.join(".smithagents"));
    let plans = [
        MovePlan::new(gone.clone(), new.clone(), vec![], at(0)),
        MovePlan::new(
            other.join(".smithagents"),
            other.join(".helmsmith").join("runtime"),
            vec![(
                other.join(".smithagents").join("nested").join("w9"),
                other
                    .join(".helmsmith")
                    .join("runtime")
                    .join("nested")
                    .join("w9"),
            )],
            at(0),
        ),
    ];
    for (k, plan) in plans.into_iter().enumerate() {
        let plan = plan_in(tmp.path(), plan.unwrap_or_else(|e| panic!("{e}")));
        let before = tree(tmp.path());
        let refused = |answer: Result<(), MoveError>, what: &str| {
            assert!(
                matches!(answer, Err(MoveError::Plan(why)) if why == "an old home is not there"),
                "plan {k}: {what} was not refused"
            );
        };
        refused(blockers(&plan).await.map(|_| ()), "check");
        refused(move_homes(&plan).await.map(|_| ()), "run");
        refused(go_back(&plan), "go back");
        refused(forget_old(&plan), "forget old");
        assert!(tree(tmp.path()) == before, "plan {k}: something was made");
    }
    assert!(!gone.exists(), "the old home was made");
    // The subcommand says so, in one line that names no path.
    for mode in ["--check", "--run", "--go-back", "--forget-old"] {
        let before = tree(tmp.path());
        let out = move_home_command(
            &user,
            &[
                OsStr::new(mode),
                OsStr::new("--from"),
                gone.as_os_str(),
                OsStr::new("--to"),
                new.as_os_str(),
            ],
        );
        assert_eq!(out.status.code(), Some(1), "{mode}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("an old home is not there"), "{mode}");
        assert!(
            !said.contains(tmp.path().to_string_lossy().as_ref()),
            "{mode}: the sentence names a path"
        );
        assert!(tree(tmp.path()) == before, "{mode}: something was made");
    }
}

/// The sign-ins record's stored text in `home`'s database.
async fn sign_ins_text(home: &Path) -> Option<String> {
    let mut conn = db(home).await;
    let text = sqlx::query_scalar("SELECT value_json FROM settings WHERE key = 'sign_ins'")
        .fetch_optional(&mut conn)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    conn.close().await.unwrap_or_else(|e| panic!("{e}"));
    text
}

/// A sign-ins record that cannot be read is left for the person: the first
/// start on the moved home skips the settle step and writes nothing over it
/// (an assignment the build cannot read is not lost).
#[tokio::test]
async fn an_unreadable_sign_ins_record_is_byte_identical_after_a_first_start() {
    let user = User::new();
    fs::create_dir(user.old().join("agy-home")).unwrap_or_else(|e| panic!("{e}"));
    let mut conn = db(&user.old()).await;
    sqlx::query(
        "INSERT INTO settings (key, value_json) VALUES ('sign_ins', ?1) \
         ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json",
    )
    .bind(r#"{"version": "x", "agents": {"claude_code": {"choice": "secrets"}}}"#)
    .execute(&mut conn)
    .await
    .unwrap_or_else(|e| panic!("{e}"));
    conn.close().await.unwrap_or_else(|e| panic!("{e}"));
    move_homes(&user.plan(&[], 0))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let new = user.new_home();
    let before = sign_ins_text(&new).await;
    assert!(before.is_some(), "the record was not carried");
    make_home(user.tmp.path(), &new);
    assert!(
        sign_ins_text(&new).await == before,
        "the unreadable record was written over"
    );
}

/// `helmsmithd` run as the app runs it, its environment cleared: `HOME` a
/// scratch folder, the real-home guard off, every other guard on.
fn move_home_command(scratch_home: &Path, args: &[&OsStr]) -> std::process::Output {
    Command::new(daemon_bin())
        .env_clear()
        .env("HOME", scratch_home)
        .env("PATH", "/usr/bin:/bin")
        .env("HELMSMITH_NO_REAL_HOME", "0")
        .env("HELMSMITH_NO_PROGRAM_LOOKUP", "1")
        .env("HELMSMITH_NO_MISE_INSTALL", "1")
        .env("HELMSMITH_NO_ENGINE_LOOKUP", "1")
        .env("HELMSMITH_NO_SANDBOX_LOOKUP", "1")
        .arg("move-home")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("the daemon: {e}"))
}

#[test]
fn move_home_never_resolves_a_default_home() {
    let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let scratch_home = tmp.path().join("user");
    let planted = scratch_home.join(".smithagents");
    fs::create_dir_all(planted.join("nested")).unwrap_or_else(|e| panic!("{e}"));
    fs::write(planted.join("secrets.toml"), "# planted\n").unwrap_or_else(|e| panic!("{e}"));
    let before = snapshot(&planted);
    for mode in [
        "--check",
        "--run",
        "--list-new-homes",
        "--go-back",
        "--forget-old",
    ] {
        let out = move_home_command(&scratch_home, &[OsStr::new(mode)]);
        assert_eq!(out.status.code(), Some(2), "{mode}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains("needs --from and --to"), "{mode}: {said}");
        assert!(out.stdout.is_empty(), "{mode}");
    }
    assert!(snapshot(&planted) == before, "the planted home changed");
    assert!(
        !scratch_home.join(".helmsmith").exists(),
        "a new home was made"
    );
}

#[test]
fn move_home_checks_and_runs_with_the_paths_it_is_given() {
    let user = User::new();
    let (old, new) = (user.old(), user.new_home());
    let paths = |mode: &'static str| -> Vec<std::ffi::OsString> {
        vec![
            mode.into(),
            "--from".into(),
            old.clone().into_os_string(),
            "--to".into(),
            new.clone().into_os_string(),
        ]
    };
    let run = |mode: &'static str| {
        let args = paths(mode);
        let args: Vec<&OsStr> = args.iter().map(|arg| arg.as_os_str()).collect();
        move_home_command(&user.home(), &args)
    };
    let check = run("--check");
    assert!(check.status.success());
    assert!(
        check.stdout.is_empty(),
        "a home with no open agent is blocked"
    );
    let moved = run("--run");
    assert!(
        moved.status.success(),
        "{}",
        String::from_utf8_lossy(&moved.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&moved.stdout).unwrap_or_else(|e| panic!("the report: {e}"));
    assert!(report["copied_files"].as_u64().is_some_and(|n| n > 0));
    assert!(new.join("moved-from").is_file() && old.join("moved-to").is_file());
}
