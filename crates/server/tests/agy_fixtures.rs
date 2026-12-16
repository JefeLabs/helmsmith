//! The fixtures made from agy's recordings, and `fake-agy`, the stand-in that
//! replays them. The fixtures hold no path, account, id or log text of the
//! machine they were recorded on; `every_fixture_is_clean` reads each one for
//! that, and `each_fixture_has_the_shape_the_parser_tests_read` pins the steps
//! of each, so a later test can rely on both.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::Value;
use smithagents_test_support::{agy_fixture, fake_agy, shell_script};

/// The ten stream fixtures, with the one conversation id each holds.
const STREAMS: [(&str, &str); 10] = [
    (
        "agy_stream_hello.jsonl",
        "11111111-2222-4333-8444-555555555555",
    ),
    (
        "agy_stream_resumed.jsonl",
        "11111111-2222-4333-8444-555555555555",
    ),
    (
        "agy_stream_tool_use.jsonl",
        "22222222-3333-4444-8555-666666666666",
    ),
    (
        "agy_stream_structured.jsonl",
        "33333333-4444-4555-8666-777777777777",
    ),
    (
        "agy_stream_structured_denied.jsonl",
        "44444444-5555-4666-8777-888888888888",
    ),
    (
        "agy_stream_key_refused.jsonl",
        "55555555-6666-4777-8888-999999999999",
    ),
    (
        "agy_stream_interrupted.jsonl",
        "66666666-7777-4888-8999-aaaaaaaaaaaa",
    ),
    (
        "agy_stream_resumed_after_stop.jsonl",
        "66666666-7777-4888-8999-aaaaaaaaaaaa",
    ),
    (
        "agy_stream_init_only.jsonl",
        "11111111-2222-4333-8444-555555555555",
    ),
    // Made by hand from the key-refused fixture, since a signed-out agy was
    // never recorded; `authentication required` is the spelling agy's
    // documentation gives.
    (
        "agy_stream_signed_out.jsonl",
        "77777777-8888-4999-8aaa-bbbbbbbbbbbb",
    ),
];

fn fixture_text(name: &str) -> String {
    let path = agy_fixture(name);
    assert!(path.exists(), "{} does not exist", path.display());
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn fixture_lines(name: &str) -> Vec<Value> {
    fixture_text(name)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{name}: {l}: {e}")))
        .collect()
}

/// Every string value in `v`, and every key, with the path of keys above it.
fn walk(v: &Value, keys: &mut Vec<String>, strings: &mut Vec<String>) {
    match v {
        Value::String(s) => strings.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| walk(x, keys, strings)),
        Value::Object(o) => {
            for (k, x) in o {
                keys.push(k.clone());
                walk(x, keys, strings);
            }
        }
        _ => {}
    }
}

/// The 36-character runs of `text` shaped 8-4-4-4-12 in hex digits.
fn uuids(text: &str) -> BTreeSet<String> {
    let bytes = text.as_bytes();
    let mut found = BTreeSet::new();
    for start in 0..bytes.len().saturating_sub(35) {
        let run = &bytes[start..start + 36];
        let shaped = run.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        });
        if shaped {
            found.insert(String::from_utf8_lossy(run).into_owned());
        }
    }
    found
}

#[test]
fn every_fixture_is_clean() {
    for (name, id) in STREAMS {
        let text = fixture_text(name);
        for line in fixture_lines(name) {
            assert!(
                line.get("event").and_then(Value::as_str).is_some(),
                "{name}: a line has no event: {line}"
            );
            let (mut keys, mut strings) = (Vec::new(), Vec::new());
            walk(&line, &mut keys, &mut strings);
            for key in ["log_uri", "workspace_uris"] {
                assert!(!keys.iter().any(|k| k == key), "{name} has the key {key}");
            }
            for s in strings.iter().filter(|s| s.starts_with('/')) {
                assert!(
                    s == "/work" || s.starts_with("/work/"),
                    "{name}: a path outside /work: {s}"
                );
            }
        }
        for banned in ["/Users/", "/home/", "not-a-key"] {
            assert!(!text.contains(banned), "{name} holds {banned}");
        }
        let chars: Vec<char> = text.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            if *c == '@' && i > 0 {
                assert!(
                    !chars[i - 1].is_ascii_alphanumeric(),
                    "{name}: an @ that follows a letter or a digit (an email?)"
                );
            }
        }
        let ids = uuids(&text);
        assert_eq!(ids, BTreeSet::from([id.to_owned()]), "{name}'s ids");
    }
}

/// `(event, step_type or finished_reason, state or status, step_index or -1)`.
type Shape = (String, String, String, i64);

fn shape_of(line: &Value) -> Shape {
    let event = line["event"].as_str().unwrap_or("").to_owned();
    let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
    match event.as_str() {
        "step_update" => {
            let s = &line["step_update"];
            (
                event,
                text(s, "step_type"),
                text(s, "state"),
                s["step_index"].as_i64().unwrap_or(-2),
            )
        }
        "result" => {
            let r = &line["result"];
            (event, text(r, "finished_reason"), text(r, "status"), -1)
        }
        _ => (event, String::new(), String::new(), -1),
    }
}

fn expected(rows: &[(&str, &str, &str, i64)]) -> Vec<Shape> {
    rows.iter()
        .map(|(a, b, c, d)| ((*a).to_owned(), (*b).to_owned(), (*c).to_owned(), *d))
        .collect()
}

fn shapes(name: &str) -> Vec<Shape> {
    fixture_lines(name).iter().map(shape_of).collect()
}

/// The sum of the input tokens of the `DONE` `agent_response` steps.
fn done_input(name: &str) -> i64 {
    fixture_lines(name)
        .iter()
        .filter_map(|l| l.get("step_update"))
        .filter(|s| s["step_type"] == "agent_response" && s["state"] == "DONE")
        .filter_map(|s| s["usage"]["input_tokens"].as_i64())
        .sum()
}

fn result_input(name: &str) -> i64 {
    let lines = fixture_lines(name);
    let last = lines.last().unwrap_or_else(|| panic!("{name} is empty"));
    last["result"]["usage"]["input_tokens"]
        .as_i64()
        .unwrap_or(-1)
}

#[test]
fn each_fixture_has_the_shape_the_parser_tests_read() {
    let init = ("init", "", "", -1);
    let user = |i| ("step_update", "user_input", "DONE", i);
    let result = |reason, status| ("result", reason, status, -1);
    assert_eq!(
        shapes("agy_stream_hello.jsonl"),
        expected(&[
            init,
            user(0),
            ("step_update", "agent_response", "ACTIVE", 1),
            ("step_update", "agent_response", "DONE", 1),
            result("", "SUCCESS"),
        ])
    );
    assert_eq!(
        shapes("agy_stream_resumed.jsonl"),
        expected(&[
            init,
            user(2),
            ("step_update", "system_message", "DONE", 3),
            ("step_update", "agent_response", "ACTIVE", 4),
            ("step_update", "agent_response", "DONE", 4),
            result("", "SUCCESS"),
        ])
    );
    assert_eq!(
        shapes("agy_stream_tool_use.jsonl"),
        expected(&[
            init,
            user(0),
            ("step_update", "agent_response", "DONE", 1),
            ("step_update", "tool", "ACTIVE", 2),
            ("step_update", "tool", "DONE", 2),
            ("step_update", "tool", "ACTIVE", 3),
            ("step_update", "tool", "DONE", 3),
            ("step_update", "agent_response", "ACTIVE", 4),
            ("step_update", "agent_response", "DONE", 4),
            result("", "SUCCESS"),
        ])
    );
    assert_eq!(
        shapes("agy_stream_structured.jsonl"),
        expected(&[
            init,
            user(0),
            ("step_update", "agent_response", "DONE", 1),
            ("step_update", "finish", "DONE", 2),
            result("", "SUCCESS"),
        ])
    );
    assert_eq!(
        shapes("agy_stream_structured_denied.jsonl"),
        expected(&[
            init,
            user(0),
            ("step_update", "agent_response", "DONE", 1),
            ("step_update", "tool", "ACTIVE", 2),
            ("step_update", "tool", "ERROR", 2),
            ("step_update", "tool", "ACTIVE", 3),
            ("step_update", "tool", "ERROR", 3),
            ("step_update", "agent_response", "DONE", 4),
            ("step_update", "finish", "DONE", 5),
            result("", "SUCCESS"),
        ])
    );
    assert_eq!(
        shapes("agy_stream_key_refused.jsonl"),
        expected(&[
            init,
            user(0),
            ("step_update", "error_message", "DONE", 1),
            result("error", "ERROR"),
        ])
    );
    assert_eq!(
        shapes("agy_stream_interrupted.jsonl"),
        expected(&[
            init,
            user(0),
            ("step_update", "agent_response", "DONE", 1),
            ("step_update", "tool", "ACTIVE", 2),
            result("interrupted", "ERROR"),
        ])
    );
    assert_eq!(
        shapes("agy_stream_resumed_after_stop.jsonl"),
        expected(&[
            init,
            user(4),
            ("step_update", "system_message", "DONE", 5),
            ("step_update", "agent_response", "DONE", 6),
            result("", "SUCCESS"),
        ])
    );
    assert_eq!(shapes("agy_stream_init_only.jsonl"), expected(&[init]));
    assert_eq!(
        shapes("agy_stream_signed_out.jsonl"),
        shapes("agy_stream_key_refused.jsonl")
    );
}

#[test]
fn the_fixtures_carry_the_numbers_the_parser_tests_count() {
    assert_eq!(done_input("agy_stream_hello.jsonl"), 9511);
    // A resumed turn's own steps, not the conversation's total.
    assert_eq!(done_input("agy_stream_resumed.jsonl"), 2251);
    assert_eq!(result_input("agy_stream_resumed.jsonl"), 11762);
    assert_eq!(done_input("agy_stream_tool_use.jsonl"), 9520 + 2303);
    // A stopped turn's DONE steps, not the larger total its result gives.
    assert_eq!(done_input("agy_stream_interrupted.jsonl"), 9509);
    assert_eq!(result_input("agy_stream_interrupted.jsonl"), 11800);
    let denied = fixture_lines("agy_stream_structured_denied.jsonl");
    let errors = denied
        .iter()
        .filter_map(|l| l.get("step_update"))
        .filter(|s| s["state"] == "ERROR")
        .count();
    assert_eq!(errors, 2);
    let structured = fixture_lines("agy_stream_structured.jsonl");
    let answer = &structured[structured.len() - 1]["result"]["structured_output"];
    assert_eq!(answer["questions"], serde_json::json!([]));
    for key in ["current_behavior", "kind", "title"] {
        assert!(answer[key].is_string(), "structured_output has no {key}");
    }
    let init = &fixture_lines("agy_stream_hello.jsonl")[0];
    assert_eq!(init["init"]["cwd"], "/work");
    assert_eq!(init["init"]["permission_mode"], "always-proceed");
}

#[test]
fn the_usage_fixtures_are_four_lines_of_four_fields() {
    for name in ["agy_usage.txt", "agy_usage_disabled.txt"] {
        let text = fixture_text(name);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 4, "{name}");
        for line in &lines {
            assert_eq!(line.split('\t').count(), 4, "{name}: {line:?}");
        }
    }
    let disabled = fixture_text("agy_usage_disabled.txt");
    let last: Vec<&str> = disabled.lines().last().unwrap_or("").split('\t').collect();
    assert_eq!(last[2], "disabled");
    assert_eq!(last[3], "");
    let plain = fixture_text("agy_usage.txt");
    for line in plain.lines() {
        let third = line.split('\t').nth(2).unwrap_or("");
        assert!(third.ends_with('%'), "{line:?}");
    }
}

/// A wrapper of `fake-agy`, as a test's `--agy-bin` would be: written and
/// warmed once for this test binary, in cargo's own scratch folder.
fn wrapper() -> &'static Path {
    static WRAPPER: OnceLock<PathBuf> = OnceLock::new();
    WRAPPER.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("agy_fixtures-wrapper");
        std::fs::create_dir_all(&dir)
            .unwrap_or_else(|e| panic!("could not make the wrapper's folder: {e}"));
        shell_script(
            &dir.join("agy"),
            &format!("exec '{}' \"$@\"", fake_agy().display()),
        )
    })
}

/// Runs the wrapper in `dir`; the values of `env` are plain text.
fn run(dir: &Path, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(wrapper());
    cmd.args(args).current_dir(dir).stdin(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.output()
        .unwrap_or_else(|e| panic!("could not run fake-agy: {e}"))
}

/// A path as the text of an environment value.
fn text(path: &Path) -> &str {
    path.to_str()
        .unwrap_or_else(|| panic!("a path that is not text: {path:?}"))
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn fake_agy_answers_version_alone() {
    let dir = tempfile::tempdir().unwrap();
    let args_file = dir.path().join("args");
    let out = run(
        dir.path(),
        &["--version"],
        &[("FAKE_AGY_ARGS_FILE", text(&args_file))],
    );
    assert!(out.status.success());
    assert_eq!(stdout(&out), "1.5.18\n");
    assert!(!args_file.exists(), "a version check records nothing");
    let out = Command::new(wrapper())
        .arg("--version")
        .env("FAKE_AGY_VERSION", "2.0.0")
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout), "2.0.0\n");
}

#[test]
fn fake_agy_answers_usage_and_logs_its_run() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("a.log");
    let usage_log = dir.path().join("usage.log");
    let (args_file, stdin_file) = (dir.path().join("args"), dir.path().join("stdin"));
    let (cwd_file, names_file) = (dir.path().join("cwd"), dir.path().join("names"));
    let out = run(
        dir.path(),
        &[
            "--gemini_dir",
            "/tmp/x",
            "--log-file",
            log.to_str().unwrap(),
            "-p",
            "/usage",
        ],
        &[
            ("FAKE_AGY_USAGE_LOG", text(&usage_log)),
            ("FAKE_AGY_ARGS_FILE", text(&args_file)),
            ("FAKE_AGY_STDIN_FILE", text(&stdin_file)),
            ("FAKE_AGY_CWD_FILE", text(&cwd_file)),
            ("FAKE_AGY_ENV_NAMES_FILE", text(&names_file)),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), fixture_text("agy_usage.txt"));
    assert_eq!(
        std::fs::read_to_string(&log).unwrap().trim(),
        "a made-up log line"
    );
    let logged = std::fs::read_to_string(&usage_log).unwrap();
    assert_eq!(logged.lines().count(), 1);
    assert!(logged.contains("-p /usage"), "{logged}");
    assert!(!args_file.exists() && !stdin_file.exists());
    let cwd = std::fs::read_to_string(&cwd_file).unwrap();
    assert_eq!(
        Path::new(cwd.trim()),
        dir.path().canonicalize().unwrap().as_path()
    );
    assert!(std::fs::read_to_string(&names_file)
        .unwrap()
        .contains("PATH"));
}

#[test]
fn fake_agy_can_answer_usage_from_another_file_and_exit_as_told() {
    let dir = tempfile::tempdir().unwrap();
    let disabled = agy_fixture("agy_usage_disabled.txt");
    let out = run(
        dir.path(),
        &["-p", "/usage"],
        &[("FAKE_AGY_USAGE", text(&disabled))],
    );
    assert_eq!(stdout(&out), fixture_text("agy_usage_disabled.txt"));
    let control = dir.path().join("control");
    std::fs::create_dir(&control).unwrap();
    std::fs::write(control.join("usage"), format!("{}\n", disabled.display())).unwrap();
    let plain = agy_fixture("agy_usage.txt");
    let out = run(
        dir.path(),
        &["-p", "/usage"],
        &[
            ("FAKE_AGY_USAGE", text(&plain)),
            ("FAKE_AGY_CONTROL_DIR", text(&control)),
        ],
    );
    assert_eq!(stdout(&out), fixture_text("agy_usage_disabled.txt"));
    let out = Command::new(wrapper())
        .args(["-p", "/usage"])
        .env("FAKE_AGY_USAGE_EXIT", "7")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(7));
}

#[test]
fn fake_agy_writes_usages_standard_error_and_takes_its_controls() {
    let dir = tempfile::tempdir().unwrap();
    let args = ["-p", "/usage"];
    let out = run(
        dir.path(),
        &args,
        &[
            ("FAKE_AGY_USAGE", "/dev/null"),
            ("FAKE_AGY_USAGE_STDERR", "error: authentication required"),
            ("FAKE_AGY_USAGE_EXIT", "1"),
        ],
    );
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(out.stdout, b"");
    assert_eq!(out.stderr, b"error: authentication required\n");
    // The control folder overrides both, read again at each run.
    let control = dir.path().join("control");
    std::fs::create_dir(&control).unwrap();
    std::fs::write(control.join("usage_exit"), "0\n").unwrap();
    std::fs::write(control.join("usage_stderr"), "made-up text").unwrap();
    let controlled = [
        ("FAKE_AGY_CONTROL_DIR", text(&control)),
        ("FAKE_AGY_USAGE_EXIT", "1"),
        ("FAKE_AGY_USAGE_STDERR", "error: authentication required"),
    ];
    let out = run(dir.path(), &args, &controlled);
    assert_eq!(
        (out.status.code(), out.stderr.as_slice()),
        (Some(0), &b"made-up text\n"[..])
    );
    // Changed between two runs on the one folder: the second reads the new.
    std::fs::write(control.join("usage_exit"), "2\n").unwrap();
    std::fs::write(control.join("usage_stderr"), "other made-up text").unwrap();
    let out = run(dir.path(), &args, &controlled);
    assert_eq!(
        (out.status.code(), out.stderr.as_slice()),
        (Some(2), &b"other made-up text\n"[..])
    );
}

#[test]
fn fake_agy_writes_the_log_line_it_is_given_before_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("a.log");
    let args = ["--log-file", text(&log), "-p", "/usage"];
    run(
        dir.path(),
        &args,
        &[("FAKE_AGY_LOG_LINE", "a made-up line of agy's log")],
    );
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "a made-up line of agy's log\na made-up log line\n"
    );
    run(dir.path(), &args, &[]);
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "a made-up log line\n",
        "only when given"
    );
}

#[test]
fn fake_agy_refuses_its_folder_when_told() {
    let dir = tempfile::tempdir().unwrap();
    let refuse = "1";
    let out = run(
        dir.path(),
        &["--gemini_dir", "/tmp/x", "-p", "/usage"],
        &[("FAKE_AGY_REFUSE_GEMINI_DIR", refuse)],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("gemini_dir"));
    assert!(stdout(&out).is_empty());
    let out = run(
        dir.path(),
        &["-p", "/usage"],
        &[("FAKE_AGY_REFUSE_GEMINI_DIR", refuse)],
    );
    assert!(out.status.success(), "without the flag it answers");
}

#[test]
fn fake_agy_sleeps_on_usage_when_told() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let started = Instant::now();
    let out = run(
        dir.path(),
        &["-p", "/usage"],
        &[
            ("FAKE_AGY_USAGE_SLEEP", "1"),
            ("FAKE_AGY_PID_FILE", text(&pid_file)),
        ],
    );
    assert!(
        started.elapsed() >= Duration::from_secs(1),
        "it did not sleep"
    );
    assert_eq!(stdout(&out), fixture_text("agy_usage.txt"));
    let pid = std::fs::read_to_string(&pid_file).unwrap();
    assert!(pid.trim().parse::<u32>().is_ok(), "{pid:?}");
}

#[test]
fn fake_agy_prints_a_structured_answer_and_copies_the_schema() {
    let dir = tempfile::tempdir().unwrap();
    let answer = dir.path().join("answer.json");
    std::fs::write(
        &answer,
        "{\"title\":\"A made-up title\",\"kind\":\"bug\",\"current_behavior\":\"none\",\"questions\":[]}\n",
    )
    .unwrap();
    let schema = dir.path().join("schema.json");
    std::fs::write(&schema, "{\"type\":\"object\"}").unwrap();
    let copy = dir.path().join("schema-copy.json");
    let fixture = agy_fixture("agy_stream_structured.jsonl");
    let out = run(
        dir.path(),
        &["--json-schema", schema.to_str().unwrap(), "-p", "hi"],
        &[
            ("FAKE_AGY_FIXTURE", text(&fixture)),
            ("FAKE_AGY_STRUCTURED_FILE", text(&answer)),
            ("FAKE_AGY_SCHEMA_COPY", text(&copy)),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    let lines: Vec<Value> = stdout(&out)
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let recorded = fixture_lines("agy_stream_structured.jsonl");
    assert_eq!(lines.len(), recorded.len());
    assert_eq!(&lines[..lines.len() - 1], &recorded[..recorded.len() - 1]);
    let last = &lines[lines.len() - 1]["result"];
    assert_eq!(lines[lines.len() - 1]["event"], "result");
    assert_eq!(last["status"], "SUCCESS");
    assert_eq!(
        last["conversation_id"],
        "33333333-4444-4555-8666-777777777777"
    );
    assert_eq!(last["structured_output"]["title"], "A made-up title");
    assert_eq!(
        last["structured_output"]["questions"],
        serde_json::json!([])
    );
    assert_eq!(
        std::fs::read_to_string(&copy).unwrap(),
        "{\"type\":\"object\"}"
    );
    // Without a structured file it prints the recording as it is.
    let out = run(
        dir.path(),
        &["--json-schema", schema.to_str().unwrap(), "-p", "hi"],
        &[("FAKE_AGY_FIXTURE", text(&fixture))],
    );
    assert_eq!(stdout(&out), fixture_text("agy_stream_structured.jsonl"));
}

#[test]
fn fake_agy_records_a_turn() {
    let dir = tempfile::tempdir().unwrap();
    let (args_file, cwd_file) = (dir.path().join("args"), dir.path().join("cwd"));
    let stdin_file = dir.path().join("stdin");
    let fixture = agy_fixture("agy_stream_hello.jsonl");
    let mut child = Command::new(wrapper())
        .args(["--gemini_dir", "/tmp/x", "-p", "say hello"])
        .current_dir(dir.path())
        .env("FAKE_AGY_FIXTURE", &fixture)
        .env("FAKE_AGY_ARGS_FILE", &args_file)
        .env("FAKE_AGY_CWD_FILE", &cwd_file)
        .env("FAKE_AGY_STDIN_FILE", &stdin_file)
        .env("FAKE_AGY_STDERR", "a made-up complaint")
        .env("FAKE_AGY_EXIT", "3")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"a line on stdin\n").unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert_eq!(stdout(&out), fixture_text("agy_stream_hello.jsonl"));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr).trim(),
        "a made-up complaint"
    );
    assert_eq!(
        std::fs::read_to_string(&args_file).unwrap(),
        "--gemini_dir\n/tmp/x\n-p\nsay hello\n"
    );
    assert_eq!(
        std::fs::read_to_string(&stdin_file).unwrap(),
        "a line on stdin\n"
    );
    let cwd = std::fs::read_to_string(&cwd_file).unwrap();
    assert_eq!(
        Path::new(cwd.trim()),
        dir.path().canonicalize().unwrap().as_path()
    );
}

#[test]
fn fake_agy_takes_its_fixture_and_exit_from_the_control_folder() {
    let dir = tempfile::tempdir().unwrap();
    let control = dir.path().join("control");
    std::fs::create_dir(&control).unwrap();
    let fixture = agy_fixture("agy_stream_init_only.jsonl");
    std::fs::write(control.join("fixture"), format!("{}\n", fixture.display())).unwrap();
    std::fs::write(control.join("exit"), "4\n").unwrap();
    let other = agy_fixture("agy_stream_hello.jsonl");
    let out = run(
        dir.path(),
        &["-p", "hi"],
        &[
            ("FAKE_AGY_FIXTURE", text(&other)),
            ("FAKE_AGY_CONTROL_DIR", text(&control)),
        ],
    );
    assert_eq!(out.status.code(), Some(4));
    assert_eq!(stdout(&out), fixture_text("agy_stream_init_only.jsonl"));
}
