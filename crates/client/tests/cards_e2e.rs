//! End to end, Claude Code's recorded card turns: the real `smithagentsd`,
//! found or started through `ensure_daemon_with`, with
//! `crates/daemons/runtime/tests/bin/fake-claude` replaying each scrubbed fixture of
//! `crates/daemons/runtime/tests/fixtures/` as a Claude Code the daemon has read at
//! 2.1.341, whose configuration folder is the fixtures' invented `/config`.
//! What `/chat` streamed is what a reload reads, the rows are the cards the
//! design draws, and the plan file's folder is in none of the daemon's own
//! fields.
//!
//! A daemon's environment is fixed when it starts, so the fixture a turn
//! replays is switched through fake-claude's control directory
//! (`FAKE_CLAUDE_CONTROL_DIR`'s `fixture` file), which it reads again on
//! every run.

mod common;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt;
use helmsmith_client::{Client, EventStream, SpawnOptions};
use helmsmith_protocol::agent::{AddSourceControl, AgentState, ChatMessage, Role};
use helmsmith_protocol::daemon::read_lockfile;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::ids::{AgentId, MessageId};
use helmsmith_protocol::parts::PartKind;
use serde_json::{json, Value};

use common::{
    daemon_bin, ensure_ready, fake_claude, init_repo, no_agy_or_codex, shell_script, TestHome,
};

/// The recorded turns the cards' mapper is tested against, in the server's
/// `tests/fixtures/`.
const CARDS_FIXTURES: [&str; 8] = [
    "claude_cards_thinking.jsonl",
    "claude_cards_thinking_omitted.jsonl",
    "claude_cards_edits.jsonl",
    "claude_cards_subagent.jsonl",
    "claude_cards_plan.jsonl",
    "claude_cards_todo.jsonl",
    "claude_cards_todo_resume.jsonl",
    "claude_cards_shell_edits.jsonl",
];

/// What fake-claude's `--version` prints: the version both of the daemon's
/// options for Claude Code need.
const VERSION: &str = "2.1.341 (Claude Code)";
/// The configuration folder the fixtures name.
const CONFIG_DIR: &str = "/config";
/// Its plans folder, where the plan fixture's plan is written.
const PLANS_DIR: &str = "/config/plans";
/// Bounds each wait: other checks may load this machine.
const PATIENCE: Duration = Duration::from_secs(60);
/// Bounds each test as a whole.
const TEST_DEADLINE: Duration = Duration::from_secs(300);

/// A row as the design draws it: who said it, its kind, and its line.
type Card = (Role, Option<PartKind>, &'static str);

/// What a card's line reads for the model's own words: the reload test pins
/// them to what streamed.
const REPLY: &str = "(the reply)";
/// The message each turn is given.
const GO: Card = (Role::User, Some(PartKind::Text), "go");
/// A text of the model's.
const SAID: Card = (Role::Assistant, Some(PartKind::Text), REPLY);

/// A thought's card, its line `line`.
const fn thought(line: &'static str) -> Card {
    (Role::Tool, Some(PartKind::Thought), line)
}

/// A tool call's card, its line `line`.
const fn call(line: &'static str) -> Card {
    (Role::Tool, Some(PartKind::ToolCall), line)
}

/// A card of `kind` that is no tool call, its line `line`.
const fn card(kind: PartKind, line: &'static str) -> Card {
    (Role::Tool, Some(kind), line)
}

/// The heredoc that adds `sub` and `mul`, as its card's line cuts it.
const ADDS_SUB_AND_MUL: &str =
    "Bash: cat >> calc.py <<'EOF'\n\n\ndef sub(a, b):\n    return a - b\n\n\ndef mul(a, b):\n    re…";
/// The check that `calc` still imports.
const IMPORTS: &str = "Bash: python3 -c \"import calc\" && echo OK";

/// The cards of each fixture whose turn is the first of its agent, in
/// order: the to-do turns are [`TODO`] and [`TODO_RESUME`].
const DRAWN: [(&str, &[Card]); 6] = [
    (
        "claude_cards_thinking.jsonl",
        &[GO, thought("Thought for 2 s"), SAID],
    ),
    (
        "claude_cards_thinking_omitted.jsonl",
        &[GO, thought("Thought for 1 s"), SAID],
    ),
    (
        "claude_cards_edits.jsonl",
        &[
            GO,
            thought("Thought for 1 s"),
            SAID,
            call("Read: /work/app/a.txt"),
            call("Read: /work/app/existing.md"),
            call("Edit: /work/app/a.txt"),
            thought("Thought for 2 s"),
            SAID,
            call("Edit: /work/app/a.txt"),
            call("Write: /work/app/notes.md"),
            call("Write: /work/app/existing.md"),
            card(PartKind::Artifact, "Artifact: notes.md"),
            SAID,
            call("Bash: ls"),
            call("Bash: cat no-such-file"),
            call("Read: /work/app/big.txt"),
            thought("Thought for 3 s"),
            SAID,
        ],
    ),
    // no card for the sub-agent's own Bash
    (
        "claude_cards_subagent.jsonl",
        &[GO, call("Agent: Append line to a.txt"), SAID],
    ),
    (
        "claude_cards_plan.jsonl",
        &[
            GO,
            thought("Thought for 1 s"),
            call("Bash: git ls-files && ls -a"),
            card(PartKind::Plan, "Plan"),
            thought("Thought for 3 s"),
            SAID,
        ],
    ),
    // a shell edit of two files makes no artifact
    (
        "claude_cards_shell_edits.jsonl",
        &[
            GO,
            call("Bash: cat calc.py; ls"),
            thought("Thought for 1 s"),
            call(ADDS_SUB_AND_MUL),
            SAID,
        ],
    ),
];

/// The to-do turn's cards: two tasks added and done.
const TODO: &[Card] = &[
    GO,
    call("Bash: cat calc.py"),
    card(PartKind::Todo, "To-do: 2 of 2 done"),
    call(ADDS_SUB_AND_MUL),
    call(IMPORTS),
    thought("Thought for 1 s"),
    SAID,
];

/// The resumed to-do turn's cards, on the same agent: two more tasks.
const TODO_RESUME: &[Card] = &[
    GO,
    SAID,
    card(PartKind::Todo, "To-do: 4 of 4 done"),
    call("Bash: cat >> calc.py <<'EOF'\n\n\ndef div(a, b):\n    return a / b\n\n\ndef mod(a, b):\n    re…"),
    call(IMPORTS),
    thought("Thought for 2 s"),
    SAID,
];

/// `cards` with each line owned, as [`cards`] answers them.
fn owned(cards: &[Card]) -> Vec<(Role, Option<PartKind>, String)> {
    cards
        .iter()
        .map(|&(role, kind, line)| (role, kind, line.to_owned()))
        .collect()
}

async fn bounded<T>(test: impl Future<Output = T>) -> T {
    tokio::time::timeout(TEST_DEADLINE, test)
        .await
        .unwrap_or_else(|_| panic!("the test did not finish within {TEST_DEADLINE:?}"))
}

async fn within<T>(what: &str, fut: impl Future<Output = T>) -> T {
    tokio::time::timeout(PATIENCE, fut)
        .await
        .unwrap_or_else(|_| panic!("{what} did not finish within {PATIENCE:?}"))
}

/// The path of the fixture `name`.
fn fixture(name: &str) -> PathBuf {
    helmsmith_test_support::repo_root()
        .join("crates/daemons/runtime/tests/fixtures")
        .join(name)
}

/// `text` quoted for `sh`.
fn sh_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// fake-claude's side of one test: the stand-in the daemon runs as
/// `claude`, the control directory that says which fixture its next run
/// replays, and the argv of its latest run.
struct FakeClaude {
    claude: PathBuf,
    control_dir: PathBuf,
    args_file: PathBuf,
}

impl FakeClaude {
    /// The stand-in sets fake-claude's version itself: the daemon reads a
    /// program's version with only an allowed list of its own variables, so
    /// one set in the daemon's environment never reaches that run.
    fn new(scratch: &Path) -> Self {
        let control_dir = scratch.join("fake-claude-control");
        std::fs::create_dir(&control_dir)
            .unwrap_or_else(|e| panic!("the control folder could not be made: {e}"));
        let fake = fake_claude();
        let fake = fake
            .to_str()
            .unwrap_or_else(|| panic!("fake-claude's path is not UTF-8"));
        let claude = shell_script(
            &scratch.join("claude"),
            &format!(
                "export FAKE_CLAUDE_VERSION={}\nexec {} \"$@\"",
                sh_quoted(VERSION),
                sh_quoted(fake)
            ),
        );
        FakeClaude {
            claude,
            control_dir,
            args_file: scratch.join("fake-claude-args"),
        }
    }

    /// Options for a daemon of `home` that runs the stand-in as `claude`,
    /// with [`CONFIG_DIR`] in its environment and no agy or Codex of this
    /// computer.
    fn daemon_options(&self, home: &Path) -> SpawnOptions {
        let mut args = vec!["--claude-bin".into(), self.claude.clone().into()];
        args.extend(no_agy_or_codex(home));
        SpawnOptions {
            args,
            env: vec![
                ("CLAUDE_CONFIG_DIR".into(), CONFIG_DIR.into()),
                (
                    "FAKE_CLAUDE_CONTROL_DIR".into(),
                    self.control_dir.clone().into(),
                ),
                (
                    "FAKE_CLAUDE_ARGS_FILE".into(),
                    self.args_file.clone().into(),
                ),
            ],
        }
    }

    /// Later runs replay the fixture `name`.
    fn replay(&self, name: &str) {
        let path = fixture(name);
        std::fs::write(
            self.control_dir.join("fixture"),
            format!("{}\n", path.display()),
        )
        .unwrap_or_else(|e| panic!("{name}: the control file could not be written: {e}"));
    }

    /// The argv of the latest run, one entry per line of the args file.
    fn last_args(&self) -> Vec<String> {
        std::fs::read_to_string(&self.args_file)
            .unwrap_or_else(|e| panic!("the args file could not be read: {e}"))
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

/// What one turn gave: the `/chat` stream's JSON chunks, in order, and the
/// messages its `message_appended` and `message_updated` events carried.
struct Turn {
    chunks: Vec<Value>,
    published: Vec<ChatMessage>,
}

/// A daemon of the test's own home: its client, and its port and token for
/// the two routes the client has no call for, `/chat` and one message read
/// whole.
struct Daemon {
    client: Client,
    port: u16,
    token: String,
    fake: FakeClaude,
}

impl Daemon {
    async fn start(home: &TestHome, bin: &Path) -> Daemon {
        let fake = FakeClaude::new(home.scratch());
        let client = ensure_ready(home, bin, &fake.daemon_options(home.path())).await;
        let info = read_lockfile(home.path())
            .ok()
            .flatten()
            .unwrap_or_else(|| panic!("the daemon left no lockfile"));
        Daemon {
            client,
            port: info.port,
            token: info.token.expose().to_owned(),
            fake,
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    /// A new agent, on a repository of its own in `scratch` named for the
    /// fixture `name`.
    async fn agent(&self, scratch: &Path, name: &str) -> AgentId {
        let dir = scratch.join(name.trim_end_matches(".jsonl"));
        init_repo(&dir);
        let repo = self
            .client
            .add_repo(&dir, AddSourceControl::Git)
            .await
            .unwrap_or_else(|e| panic!("{name}: the repository was refused: {e}"));
        self.client
            .create_agent(repo.id)
            .await
            .unwrap_or_else(|e| panic!("{name}: the agent was refused: {e}"))
            .id
    }

    /// One turn of `agent` replaying the fixture `name`: "go" posted to
    /// `/chat` and its stream read whole, while the events socket, opened
    /// first, is read until the agent's turn ends, which must be Done.
    async fn turn(&self, agent: AgentId, name: &str) -> Turn {
        self.posted(agent, name, json!({ "text": "go" })).await
    }

    /// As [`Daemon::turn`], "go" sent in the composer's mode `mode`.
    async fn turn_in_mode(&self, agent: AgentId, name: &str, mode: &str) -> Turn {
        self.posted(agent, name, json!({ "text": "go", "mode": mode }))
            .await
    }

    /// As [`Daemon::turn`], `body` posted to `/chat`.
    async fn posted(&self, agent: AgentId, name: &str, body: Value) -> Turn {
        self.fake.replay(name);
        let seq = self
            .client
            .health()
            .await
            .unwrap_or_else(|e| panic!("{name}: the health could not be read: {e}"))
            .latest_seq;
        let mut events = self
            .client
            .events(Some(seq))
            .await
            .unwrap_or_else(|e| panic!("{name}: the events socket did not open: {e}"));
        let chat = async {
            reqwest::Client::new()
                .post(self.url(&format!("/v1/agents/{agent}/chat")))
                .bearer_auth(&self.token)
                .json(&body)
                .send()
                .await
                .unwrap_or_else(|e| panic!("{name}: the chat was refused: {e}"))
                .text()
                .await
                .unwrap_or_else(|e| panic!("{name}: the chat's stream broke: {e}"))
        };
        let (body, (state, published)) = within(name, async {
            tokio::join!(chat, turn_end(&mut events, agent, name))
        })
        .await;
        assert_eq!(state, AgentState::Done, "{name}: the turn's end");
        Turn {
            chunks: sse_json(&body, name),
            published,
        }
    }

    /// Every message of `agent`, oldest first, as a reload lists them.
    async fn rows(&self, agent: AgentId, name: &str) -> Vec<ChatMessage> {
        self.client
            .messages(agent, 0)
            .await
            .unwrap_or_else(|e| panic!("{name}: the messages could not be read: {e}"))
    }

    /// The message `seq` of `agent`, read whole.
    async fn whole(&self, agent: AgentId, seq: u64, name: &str) -> ChatMessage {
        let answer = reqwest::Client::new()
            .get(self.url(&format!("/v1/agents/{agent}/messages/{seq}")))
            .bearer_auth(&self.token)
            .send()
            .await
            .unwrap_or_else(|e| panic!("{name}: the message route was refused: {e}"));
        assert!(
            answer.status().is_success(),
            "{name}: the message route answered {}",
            answer.status()
        );
        answer
            .json()
            .await
            .unwrap_or_else(|e| panic!("{name}: the message route's answer: {e}"))
    }

    /// The part of the message `seq` of `agent`, read whole.
    async fn whole_part(&self, agent: AgentId, seq: u64, name: &str) -> Value {
        self.whole(agent, seq, name)
            .await
            .part
            .unwrap_or_else(|| panic!("{name}: a part row read whole has no part"))
    }
}

/// Reads `events` until `agent`'s turn ends, Done or Dead; answers that
/// state and every message of `agent` a `message_appended` or
/// `message_updated` carried on the way.
async fn turn_end(
    events: &mut EventStream,
    agent: AgentId,
    name: &str,
) -> (AgentState, Vec<ChatMessage>) {
    let mut published = Vec::new();
    while let Some(item) = events.next().await {
        let event = item.unwrap_or_else(|e| panic!("{name}: the events socket failed: {e}"));
        match event.kind {
            EventKind::MessageAppended(message) | EventKind::MessageUpdated(message)
                if message.agent_id == agent =>
            {
                published.push(message);
            }
            EventKind::AgentUpdated(a)
                if a.id == agent && matches!(a.state, AgentState::Done | AgentState::Dead) =>
            {
                return (a.state, published);
            }
            _ => {}
        }
    }
    panic!("{name}: the events socket ended first");
}

/// The JSON of each `data:` of a `/chat` stream, `[DONE]` as a string.
fn sse_json(body: &str, name: &str) -> Vec<Value> {
    body.split("\n\n")
        .filter_map(|block| {
            let data: Vec<&str> = block
                .lines()
                .filter_map(|line| line.strip_prefix("data: "))
                .collect();
            if data.is_empty() {
                return None;
            }
            let data = data.join("\n");
            Some(if data == "[DONE]" {
                Value::String(data)
            } else {
                serde_json::from_str(&data)
                    .unwrap_or_else(|e| panic!("{name}: a chunk that is not JSON: {e}"))
            })
        })
        .collect()
}

/// The deltas of kind `kind` (`text-delta` or `reasoning-delta`) of the item
/// `id`, joined.
fn deltas_of(chunks: &[Value], kind: &str, id: MessageId) -> String {
    chunks
        .iter()
        .filter(|c| c["type"] == kind && c["id"] == json!(id.to_string()))
        .filter_map(|c| c["delta"].as_str())
        .collect()
}

/// The `data-part` chunks of the row `id`, in order.
fn parts_of(chunks: &[Value], id: MessageId) -> Vec<&Value> {
    chunks
        .iter()
        .filter(|c| c["type"] == "data-part" && c["id"] == json!(id.to_string()))
        .collect()
}

/// Every row of `rows` as the card the design draws; the model's own words
/// read [`REPLY`].
fn cards(rows: &[ChatMessage]) -> Vec<(Role, Option<PartKind>, String)> {
    rows.iter()
        .map(|m| {
            let line = match m.role {
                Role::Assistant => REPLY.to_owned(),
                _ => m.text.clone(),
            };
            (m.role, m.kind, line)
        })
        .collect()
}

/// Whether any string of `v`, at any depth, starts with [`CONFIG_DIR`], or
/// any `title` or `uri` holds [`PLANS_DIR`] anywhere in it.
fn names_the_folder(v: &Value) -> bool {
    match v {
        Value::String(s) => s.starts_with(CONFIG_DIR),
        Value::Array(items) => items.iter().any(names_the_folder),
        Value::Object(map) => map.iter().any(|(key, value)| {
            let shown = matches!(key.as_str(), "title" | "uri");
            names_the_folder(value)
                || (shown && value.as_str().is_some_and(|s| s.contains(PLANS_DIR)))
        }),
        _ => false,
    }
}

/// The plan turn of `agent`, `turn`, whose reload is `rows`, names the
/// folder in none of the daemon's fields: no `data-part` or
/// `data-thinking` chunk, no part row listed, read whole or published. The
/// plan's row is among them.
async fn assert_names_no_folder(
    daemon: &Daemon,
    agent: AgentId,
    name: &str,
    turn: &Turn,
    rows: &[ChatMessage],
) {
    let chunks: Vec<&Value> = turn
        .chunks
        .iter()
        .filter(|c| c["type"] == "data-part" || c["type"] == "data-thinking")
        .collect();
    assert!(!chunks.is_empty(), "{name}: no part streamed");
    for chunk in chunks {
        assert!(
            !names_the_folder(chunk),
            "{name}: a {} chunk",
            chunk["type"]
        );
    }
    let part_rows: Vec<&ChatMessage> = rows.iter().filter(|m| m.part.is_some()).collect();
    assert!(
        part_rows.iter().any(|m| m.kind == Some(PartKind::Plan)),
        "{name}: the plan's row"
    );
    for row in part_rows {
        assert!(
            !names_the_folder(row.part.as_ref().unwrap_or(&Value::Null)),
            "{name}: a listed row"
        );
        let whole = daemon.whole_part(agent, row.seq, name).await;
        assert!(!names_the_folder(&whole), "{name}: a row read whole");
    }
    let published: Vec<&ChatMessage> = turn.published.iter().filter(|m| m.part.is_some()).collect();
    assert!(!published.is_empty(), "{name}: no part row was published");
    for message in published {
        assert!(
            !names_the_folder(message.part.as_ref().unwrap_or(&Value::Null)),
            "{name}: a published row"
        );
    }
}

/// A reload of `agent`, `rows`, is what the turn of the fixture `name`
/// streamed in `chunks`: each `data-part` names a row; each part row but a
/// thought streamed every `rev` from 0 to its own, one up per change, and
/// its last chunk is its seq and part; each text's deltas are its row's
/// text; each thought's deltas are its whole part's text; no row is open.
async fn assert_reloads_as_streamed(
    daemon: &Daemon,
    agent: AgentId,
    name: &str,
    chunks: &[Value],
    rows: &[ChatMessage],
) {
    assert!(rows.iter().any(|m| m.part.is_some()), "{name}: no part row");
    let ids: Vec<Value> = rows.iter().map(|m| json!(m.id.to_string())).collect();
    for chunk in chunks.iter().filter(|c| c["type"] == "data-part") {
        assert!(ids.contains(&chunk["id"]), "{name}: a data-part of no row");
    }
    for row in rows
        .iter()
        .filter(|m| m.part.is_some() && m.kind != Some(PartKind::Thought))
    {
        let mine = parts_of(chunks, row.id);
        let revs: Vec<u64> = mine
            .iter()
            .map(|c| {
                c["data"]["rev"]
                    .as_u64()
                    .unwrap_or_else(|| panic!("{name}: a data-part chunk without its rev"))
            })
            .collect();
        assert_eq!(
            revs,
            (0..=row.rev).collect::<Vec<_>>(),
            "{name}: a row's revs"
        );
        let last = mine
            .last()
            .unwrap_or_else(|| panic!("{name}: a part row never streamed"));
        assert_eq!(
            (last["data"]["seq"].as_u64(), &last["data"]["part"]),
            (Some(row.seq), row.part.as_ref().unwrap_or(&Value::Null)),
            "{name}: a row's last chunk"
        );
    }
    for row in rows.iter().filter(|m| m.role == Role::Assistant) {
        assert_eq!(deltas_of(chunks, "text-delta", row.id), row.text, "{name}");
    }
    for row in rows.iter().filter(|m| m.kind == Some(PartKind::Thought)) {
        let whole = daemon.whole_part(agent, row.seq, name).await;
        let text = whole["text"]
            .as_str()
            .unwrap_or_else(|| panic!("{name}: a thought read whole has no text"));
        assert_eq!(deltas_of(chunks, "reasoning-delta", row.id), text, "{name}");
    }
    assert!(rows.iter().all(|m| !m.open), "{name}: nothing left open");
}

/// The number of files of each shell edit the fixture `name` recorded, in
/// order: one for each Bash result that carries `bashEditDiff`.
fn shell_edit_files(name: &str) -> Vec<usize> {
    let text = std::fs::read_to_string(fixture(name))
        .unwrap_or_else(|e| panic!("{name} could not be read: {e}"));
    text.lines()
        .map(|line| {
            serde_json::from_str::<Value>(line)
                .unwrap_or_else(|e| panic!("{name}: a line that is not JSON: {e}"))
        })
        .filter(|line| line["type"] == "user")
        .filter_map(|line| {
            line["tool_use_result"]["bashEditDiff"]["files"]
                .as_array()
                .map(Vec::len)
        })
        .collect()
}

/// Each Bash card of `rows`, read whole, carries one diff for each file its
/// recorded shell edit changed, and no other Bash card carries any.
async fn assert_shell_edits_as_recorded(
    daemon: &Daemon,
    agent: AgentId,
    name: &str,
    rows: &[ChatMessage],
) {
    let mut diffs = Vec::new();
    for row in rows.iter().filter(|m| m.text.starts_with("Bash: ")) {
        let part = daemon.whole_part(agent, row.seq, name).await;
        let files = part["_meta"]["diffs"].as_array().map_or(0, Vec::len);
        if files > 0 {
            diffs.push(files);
        }
    }
    assert_eq!(
        diffs,
        shell_edit_files(name),
        "{name}: the shell edits' diffs"
    );
}

/// What the cards of the fixture `name` hold beyond their lines: the thought
/// whose text the program left out reads whole with no text; the shell
/// command that failed is the one failed call.
async fn assert_details(daemon: &Daemon, agent: AgentId, name: &str, rows: &[ChatMessage]) {
    match name {
        "claude_cards_thinking_omitted.jsonl" => {
            let thought = rows
                .iter()
                .find(|m| m.kind == Some(PartKind::Thought))
                .unwrap_or_else(|| panic!("{name}: no thought"));
            let whole = daemon.whole_part(agent, thought.seq, name).await;
            assert_eq!(whole["text"], json!(""), "{name}: the thought's text");
        }
        "claude_cards_edits.jsonl" => {
            let failed: Vec<&str> = rows
                .iter()
                .filter(|m| m.kind == Some(PartKind::ToolCall))
                .filter(|m| m.part.as_ref().is_some_and(|p| p["status"] != "completed"))
                .map(|m| m.text.as_str())
                .collect();
            assert_eq!(
                failed,
                ["Bash: cat no-such-file"],
                "{name}: the calls not completed"
            );
            let row = rows
                .iter()
                .find(|m| m.text == "Bash: cat no-such-file")
                .and_then(|m| m.part.as_ref())
                .unwrap_or_else(|| panic!("{name}: no failed call"));
            assert_eq!(row["status"], "failed", "{name}");
        }
        _ => {}
    }
}

/// The to-do turn, then its resumed turn on the same agent: the second
/// turn's list starts from the first's two done tasks and ends with all four
/// done.
async fn assert_the_to_do_list_resumes(daemon: &Daemon, scratch: &Path) {
    let (first, second) = ("claude_cards_todo.jsonl", "claude_cards_todo_resume.jsonl");
    let agent = daemon.agent(scratch, first).await;
    daemon.turn(agent, first).await;
    let before = daemon.rows(agent, first).await;
    assert_eq!(cards(&before), owned(TODO), "{first}");
    assert_shell_edits_as_recorded(daemon, agent, first, &before).await;
    let turn = daemon.turn(agent, second).await;
    let rows = daemon.rows(agent, second).await;
    let after = &rows[before.len()..];
    assert_eq!(cards(after), owned(TODO_RESUME), "{second}");
    assert_shell_edits_as_recorded(daemon, agent, second, after).await;
    let list_of = |rows: &[ChatMessage], name: &str| {
        rows.iter()
            .find(|m| m.kind == Some(PartKind::Todo))
            .map(|m| (m.id, m.seq))
            .unwrap_or_else(|| panic!("{name}: no to-do row"))
    };
    let (_, seq) = list_of(&before, first);
    let done = daemon.whole_part(agent, seq, first).await;
    let (id, _) = list_of(after, second);
    let streamed = parts_of(&turn.chunks, id);
    let started = streamed
        .first()
        .unwrap_or_else(|| panic!("{second}: the to-do row never streamed"));
    assert_eq!(started["data"]["rev"], 0, "{second}");
    let entries = |part: &Value| part["entries"].as_array().cloned().unwrap_or_default();
    assert_eq!(
        entries(&started["data"]["part"]).get(..2),
        Some(&entries(&done)[..]),
        "{second}: the list starts from the first turn's two done tasks"
    );
}

#[test]
fn the_folder_scan_finds_the_plans_folder_in_a_title_or_a_uri() {
    for named in [
        json!({"title": "Edit: /config/plans/p.md"}),
        json!([{"uri": "file:///config/plans/p.md"}]),
        json!({"locations": [{"path": "/config/plans/p.md"}]}),
    ] {
        assert!(names_the_folder(&named), "{named}");
    }
    for clean in [
        json!({"title": "Edit: /work/app/config/p.md"}),
        json!({"uri": "file:///work/app/plans/p.md"}),
        json!({"text": "Saved to /config/plans/p.md"}),
    ] {
        assert!(!names_the_folder(&clean), "{clean}");
    }
}

#[test]
fn the_fixtures_replayed_are_every_recorded_card_turn() {
    let folder = fixture("");
    let mut found: Vec<String> = std::fs::read_dir(&folder)
        .unwrap_or_else(|e| panic!("the fixtures folder could not be read: {e}"))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("a fixture could not be read: {e}"))
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .filter(|name| name.starts_with("claude_cards_") && name.ends_with(".jsonl"))
        .collect();
    found.sort();
    let mut listed = CARDS_FIXTURES.map(str::to_owned).to_vec();
    listed.sort();
    assert_eq!(listed, found);
}

#[tokio::test]
async fn each_recorded_turn_reloads_as_it_streamed() {
    let bin = daemon_bin();
    let home = TestHome::new();
    bounded(async {
        let daemon = Daemon::start(&home, bin).await;
        for name in CARDS_FIXTURES {
            let agent = daemon.agent(home.scratch(), name).await;
            let turn = daemon.turn(agent, name).await;
            let rows = daemon.rows(agent, name).await;
            assert_reloads_as_streamed(&daemon, agent, name, &turn.chunks, &rows).await;
        }
        assert!(
            daemon
                .fake
                .last_args()
                .iter()
                .any(|a| a == "--thinking-display"),
            "the daemon read Claude Code's version"
        );
    })
    .await;
}

#[tokio::test]
async fn each_recorded_turn_makes_the_cards_the_design_draws() {
    let bin = daemon_bin();
    let home = TestHome::new();
    bounded(async {
        let daemon = Daemon::start(&home, bin).await;
        for (name, drawn) in DRAWN {
            let agent = daemon.agent(home.scratch(), name).await;
            daemon.turn(agent, name).await;
            let rows = daemon.rows(agent, name).await;
            assert_eq!(cards(&rows), owned(drawn), "{name}");
            assert_shell_edits_as_recorded(&daemon, agent, name, &rows).await;
            assert_details(&daemon, agent, name, &rows).await;
        }
        assert_the_to_do_list_resumes(&daemon, home.scratch()).await;
    })
    .await;
}

#[tokio::test]
async fn the_plan_file_s_folder_is_in_none_of_the_daemon_s_fields() {
    let bin = daemon_bin();
    let home = TestHome::new();
    bounded(async {
        let name = "claude_cards_plan.jsonl";
        let daemon = Daemon::start(&home, bin).await;
        let agent = daemon.agent(home.scratch(), name).await;
        let turn = daemon.turn(agent, name).await;
        let rows = daemon.rows(agent, name).await;
        // the control: the same scan finds the folder in the recorded lines' own fields
        let recorded = std::fs::read_to_string(fixture(name)).unwrap();
        assert!(recorded
            .lines()
            .any(|line| names_the_folder(&serde_json::from_str(line).unwrap())));
        assert_names_no_folder(&daemon, agent, name, &turn, &rows).await;
        // the reply's text row keeps the model's own words, "/config/plans/" among them
        let reply = rows
            .iter()
            .rev()
            .find(|m| m.role == Role::Assistant)
            .unwrap();
        assert!(reply.text.contains("/config/plans/"));
        // the log is checked for the leak itself: a bare "/config" is in any git folder's ".git/config"
        let daemon_log = home.log();
        assert!(!daemon_log.is_empty(), "the daemon wrote no log");
        assert!(!daemon_log.contains("/config/plans"));
    })
    .await;
}

#[tokio::test]
async fn a_turn_sent_in_plan_mode_makes_the_plan_s_cards() {
    let bin = daemon_bin();
    let home = TestHome::new();
    bounded(async {
        let name = "claude_cards_plan.jsonl";
        let daemon = Daemon::start(&home, bin).await;
        let agent = daemon.agent(home.scratch(), name).await;
        let turn = daemon.turn_in_mode(agent, name, "plan").await;
        // the composer's Plan line and the host's options, in one argv
        let args = daemon.fake.last_args();
        for pair in [
            ["--permission-mode", "plan"],
            ["--thinking-display", "summarized"],
        ] {
            assert!(
                args.windows(2).any(|w| w == pair),
                "the argv holds {}",
                pair.join(" ")
            );
        }
        let rows = daemon.rows(agent, name).await;
        let drawn = DRAWN
            .iter()
            .find(|(fixture, _)| *fixture == name)
            .map_or(&[][..], |(_, cards)| *cards);
        assert_eq!(cards(&rows), owned(drawn), "{name}");
        assert_names_no_folder(&daemon, agent, name, &turn, &rows).await;
    })
    .await;
}
