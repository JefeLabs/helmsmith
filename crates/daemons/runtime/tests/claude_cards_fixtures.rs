//! Claude Code's recorded card turns, scrubbed: no fixture holds a private detail, and every
//! id and folder in them is an invented one.

use serde_json::Value;

/// The recorded turns the cards' mapper is tested against, in `tests/fixtures/`.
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

/// Words no fixture holds: a machine's home and temporary folders, the recordings' folder
/// names and the configuration folder.
const WORDS: [&str; 7] = [
    "/Users/",
    "/home/",
    "/private/",
    "/var/folders/",
    "sa-rec",
    "/.claude",
    "claude-501",
];

/// The keys whose every string is an invented value.
const ID_KEYS: [&str; 8] = [
    "session_id",
    "request_id",
    "agent_id",
    "agentId",
    "task_id",
    "run_id",
    "harnessSectionHash",
    "signature",
];

#[test]
fn cards_fixtures_hold_no_private_detail() {
    for name in CARDS_FIXTURES {
        let text = std::fs::read_to_string(fixture(name)).unwrap();
        assert!(text.lines().count() > 10, "{name}");
        let lines: Vec<Value> = text
            .lines()
            .enumerate()
            .map(|(n, line)| {
                serde_json::from_str(line).unwrap_or_else(|_| panic!("{name}:{n} is not JSON"))
            })
            .collect();
        assert!(
            lines.iter().all(|v| v["type"] != "rate_limit_event"),
            "{name}"
        );
        // the lines, and each block's deltas joined, so a path split across fragments is seen whole
        for (what, hay) in
            std::iter::once(("lines".to_owned(), text.clone())).chain(joined_blocks(&lines))
        {
            for word in WORDS {
                assert!(!hay.contains(word), "{name}: {what} holds {word}");
            }
            assert!(!has_email(&hay), "{name}: {what} holds an address");
        }
        for prefix in ["toolu_", "msg_", "req_"] {
            assert!(
                every_after(&text, prefix, "fx_"),
                "{name}: a {prefix} id that is not invented"
            );
        }
        assert!(
            uuids(&text)
                .iter()
                .all(|u| u.starts_with("00000000-0000-4000-8000-")),
            "{name}: a uuid"
        );
        // every key of every line, at any depth
        for (key, value) in string_values(&lines) {
            assert!(
                is_invented(&key, &value),
                "{name}: the value under {key} is not invented"
            );
        }
    }
}

#[test]
fn every_plans_path_in_the_plan_fixture_is_under_the_invented_folder() {
    let text = std::fs::read_to_string(fixture("claude_cards_plan.jsonl")).unwrap();
    let lines: Vec<Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    for (what, hay) in
        std::iter::once(("lines".to_owned(), text.clone())).chain(joined_blocks(&lines))
    {
        let at: Vec<usize> = hay.match_indices("/plans/").map(|(i, _)| i).collect();
        assert!(
            at.iter().all(|&i| hay[..i].ends_with("/config")),
            "{what}: a /plans/ not under /config"
        );
    }
    assert!(text.contains("/config/plans/"));
}

#[test]
fn the_two_to_do_turns_share_one_session_and_the_plan_names_the_invented_folder() {
    assert_eq!(session_of("claude_cards_todo.jsonl"), "session-fx-t4");
    assert_eq!(
        session_of("claude_cards_todo_resume.jsonl"),
        "session-fx-t4"
    );
    let plan = std::fs::read_to_string(fixture("claude_cards_plan.jsonl")).unwrap();
    assert!(plan.contains("/config/plans/"));
    assert!(init_line("claude_cards_plan.jsonl")["permissionMode"] == "plan");
    assert!(init_line("claude_cards_edits.jsonl")["cwd"] == "/work/app");
}

#[test]
fn an_address_is_read_through_json_escapes() {
    // a line's JSON as written: the `n` of `\n` is no letter before the `@`
    assert!(!has_email(r#""lines":"\n@app.route(\"/\")""#));
    assert!(has_email(r"\nname@example.com"));
    // an escape that writes a letter is that letter: a backslash, then `u0041`, is `A`
    assert!(has_email(&format!("{}u0041@example.com", '\\')));
    assert!(has_email("name@example.com"));
    // a dot at the word's end is no domain's
    assert!(!has_email("name@example."));
}

/// The path of the fixture `name`.
fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// The fixture's `system` `init` line.
fn init_line(name: &str) -> Value {
    let text = std::fs::read_to_string(fixture(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
    text.lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap_or_else(|e| panic!("{name}: {e}")))
        .find(|v| v["type"] == "system" && v["subtype"] == "init")
        .unwrap_or_else(|| panic!("{name} has no init line"))
}

/// The session the fixture's init line names.
fn session_of(name: &str) -> String {
    init_line(name)["session_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// Each block's deltas (`text`, `thinking`, `partial_json`) joined, by its message (counted at
/// each `message_start`) and the block's `index`, named "message M block I".
fn joined_blocks(lines: &[Value]) -> Vec<(String, String)> {
    let mut blocks: Vec<((usize, u64), String)> = Vec::new();
    let mut message = 0;
    for line in lines.iter().filter(|v| v["type"] == "stream_event") {
        let event = &line["event"];
        if event["type"] == "message_start" {
            message += 1;
        }
        if event["type"] != "content_block_delta" {
            continue;
        }
        let delta = &event["delta"];
        let piece = ["text", "thinking", "partial_json"]
            .iter()
            .find_map(|key| delta[*key].as_str());
        let (Some(index), Some(piece)) = (event["index"].as_u64(), piece) else {
            continue;
        };
        match blocks.iter_mut().find(|(at, _)| *at == (message, index)) {
            Some((_, joined)) => joined.push_str(piece),
            None => blocks.push(((message, index), piece.to_owned())),
        }
    }
    blocks
        .into_iter()
        .map(|((m, i), joined)| (format!("message {m} block {i}"), joined))
        .collect()
}

/// Every string under one of `ID_KEYS`, at any depth of any line, with its key.
fn string_values(lines: &[Value]) -> Vec<(String, String)> {
    fn walk(value: &Value, found: &mut Vec<(String, String)>) {
        match value {
            Value::Object(map) => {
                for (key, inner) in map {
                    if ID_KEYS.contains(&key.as_str()) {
                        if let Some(text) = inner.as_str() {
                            found.push((key.clone(), text.to_owned()));
                        }
                    }
                    walk(inner, found);
                }
            }
            Value::Array(items) => items.iter().for_each(|item| walk(item, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    lines.iter().for_each(|line| walk(line, &mut found));
    found
}

/// Whether `value`, found under `key`, is one the scrub invented.
fn is_invented(key: &str, value: &str) -> bool {
    match key {
        "session_id" => value.starts_with("session-fx-"),
        "request_id" => value.starts_with("req_fx_"),
        "agent_id" | "agentId" | "task_id" => value.starts_with("agent-fx-"),
        "run_id" => value.starts_with("run-fx-"),
        "harnessSectionHash" => value.starts_with("hash-fx-"),
        "signature" => value == "sig",
        _ => false,
    }
}

/// Whether `text` holds an address: an `@` with a letter before it and a dot after it in the
/// same word (letters, digits, `.`, `_`, `%`, `+` and `-`). A dot at the word's end is trimmed
/// first, so `a@b.` is no address. `text` is read with its JSON escapes undone (`unescaped`),
/// so the `n` of a `\n` is no letter.
fn has_email(text: &str) -> bool {
    let text = unescaped(text);
    let text = text.as_str();
    let in_word = |c: &char| c.is_alphanumeric() || ".-_%+".contains(*c);
    text.match_indices('@').any(|(at, _)| {
        let letter_before = text[..at]
            .chars()
            .rev()
            .take_while(in_word)
            .any(|c| c.is_alphabetic());
        let domain: String = text[at + 1..].chars().take_while(in_word).collect();
        letter_before && domain.trim_end_matches('.').contains('.')
    })
}

/// `text` with each JSON escape written as what it stands for: a backslash-u escape of four
/// hex digits as the character it writes (a backslash, then `u0041`, as `A`), and every
/// other escape (`\n`, `\"`, `\\`, a `\u` that is no character) as a space, which ends a word
/// as each of those characters does.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let written = match chars.next() {
            Some('u') => {
                let digits: String = chars.by_ref().take(4).collect();
                u32::from_str_radix(&digits, 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ => None,
        };
        out.push(written.unwrap_or(' '));
    }
    out
}

/// Whether every `prefix` in `text` is followed by `then`.
fn every_after(text: &str, prefix: &str, then: &str) -> bool {
    text.match_indices(prefix)
        .all(|(at, _)| text[at + prefix.len()..].starts_with(then))
}

/// Every 36-character run in `text` of hex digits and hyphens in the 8-4-4-4-12 shape.
fn uuids(text: &str) -> Vec<&str> {
    let shaped = |run: &[u8]| {
        run.iter().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                *b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
    };
    let bytes = text.as_bytes();
    (0..bytes.len().saturating_sub(35))
        .filter(|&at| shaped(&bytes[at..at + 36]))
        .map(|at| &text[at..at + 36])
        .collect()
}
