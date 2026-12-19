//! The masker's tests that read a failure's stderr tail as the harness keeps
//! it ([`keep_line`] and [`tail_of`]).

use std::collections::VecDeque;

use futures::executor::block_on;
use futures::stream::{self, StreamExt};
use helmsmith_contracts::agent::{HarnessEvent, STDERR_TAIL};
use helmsmith_contracts::secret::agent_env::AgentEnv;
use helmsmith_contracts::secret::Secret;
use helmsmith_kernel::mask::{masked_events, Masker};

use super::{keep_line, tail_of};

fn masker() -> Masker {
    Masker::new(&AgentEnv::new(vec![
        ("GH_TOKEN".into(), Secret::new("ghx-12345-5ecret")),
        ("SHORT".into(), Secret::new("7-bytes")),
        ("NPM_TOKEN".into(), Secret::new("npm-5ecret-longer")),
    ]))
}

fn env_of(vars: &[(&str, &str)]) -> AgentEnv {
    AgentEnv::new(
        vars.iter()
            .map(|(name, value)| ((*name).to_owned(), Secret::new(*value)))
            .collect(),
    )
}

fn failed(message: &str) -> HarnessEvent {
    HarnessEvent::Failed {
        message: message.into(),
    }
}

/// `events` through a masked stream, read to its end.
fn masked(m: Masker, events: Vec<HarnessEvent>) -> Vec<HarnessEvent> {
    block_on(masked_events(stream::iter(events).boxed(), m).collect())
}

/// A failure's message as the harness makes it, with the tail of `lines`.
fn failure_with(lines: &VecDeque<String>) -> HarnessEvent {
    failed(&format!(
        "claude exited with exit status: 1{STDERR_TAIL}{}",
        tail_of(lines)
    ))
}

#[test]
fn a_stderr_tail_cut_through_a_value_shows_nothing_of_it() {
    // The last 4,096 bytes begin inside the value: its last 6, `5ecret`.
    let line = format!(
        "{}ghx-12345-5ecret{}",
        "x".repeat(200),
        "z".repeat(4096 - 6)
    );
    let out = masked(masker(), vec![failure_with(&VecDeque::from([line]))]);
    let want = format!(
        "claude exited with exit status: 1; stderr: …[GH_TOKEN]{}",
        "z".repeat(4096 - 6)
    );
    assert_eq!(out, [failed(&want)]);
    // A key of three lines, whose first the line limit dropped.
    let key = "fake-key-line-1\nfake-key-line-2\nfake-key-line-3";
    let noise: Vec<String> = (1..=18).map(|n| format!("noise {n}")).collect();
    let mut lines = VecDeque::new();
    for line in key.lines().map(str::to_owned).chain(noise.iter().cloned()) {
        keep_line(&mut lines, line);
    }
    let env = env_of(&[("KEY_FILE", key)]);
    let out = masked(Masker::new(&env), vec![failure_with(&lines)]);
    let want = format!(
        "claude exited with exit status: 1; stderr: …[KEY_FILE]\n{}",
        noise.join("\n")
    );
    assert_eq!(out, [failed(&want)]);
    // A tail not cut is masked as before.
    let lines = VecDeque::from(["5ecret and ghx-12345-5ecret".to_owned()]);
    let out = masked(masker(), vec![failure_with(&lines)]);
    let want = "claude exited with exit status: 1; stderr: 5ecret and [GH_TOKEN]";
    assert_eq!(out, [failed(want)]);
}

/// A made-up key in PEM form: its first line, `body` lines of 42 bytes,
/// each its own, and its last, joined by `line_break`.
fn fake_key(tag: &str, body: usize, line_break: &str) -> String {
    let mut lines = vec![format!("-----BEGIN FAKE {tag} KEY-----")];
    lines.extend((1..=body).map(|n| format!("FAKE{tag}LINE{n:02}{}", "A".repeat(29))));
    lines.push(format!("-----END FAKE {tag} KEY-----"));
    lines.join(line_break)
}

/// A failure's message with the tail of `printed`, kept as the harness
/// keeps stderr's lines.
fn failure_of<'a>(printed: impl IntoIterator<Item = &'a str>) -> String {
    let mut lines = VecDeque::new();
    for line in printed {
        keep_line(&mut lines, line.to_owned());
    }
    format!(
        "claude exited with exit status: 1{STDERR_TAIL}{}",
        tail_of(&lines)
    )
}

#[test]
fn a_whole_value_at_the_start_of_a_cut_tail_is_masked_whole() {
    // A key's last `-----` is also every key's first: a whole key at the
    // start of a cut tail is masked whole, not by that end.
    let one = fake_key("ONE", 3, "\n");
    let two = fake_key("TWO", 3, "\n");
    let m = Masker::new(&env_of(&[
        ("KEY_ONE", one.as_str()),
        ("KEY_TWO", two.as_str()),
    ]));
    // The line limit dropped exactly the line before the key.
    let noise: Vec<String> = (1..=15).map(|n| format!("noise {n}")).collect();
    let printed = std::iter::once("noise 0")
        .chain(one.lines())
        .chain(noise.iter().map(String::as_str));
    let message = failure_of(printed);
    assert!(message.contains("; stderr: …-----BEGIN FAKE ONE KEY-----\n"));
    let rest = noise.join("\n");
    assert_eq!(
        m.mask(&message),
        format!("claude exited with exit status: 1; stderr: …[KEY_ONE]\n{rest}")
    );
    assert_eq!(
        m.mask_for_log(&message),
        format!("claude exited with exit status: 1; stderr: …[secret]\n{rest}")
    );
    // A value whose end is its own start.
    let m = Masker::new(&env_of(&[("SAME_ENDS", "abcd-5ecret-abcd")]));
    let cut = format!("failed{STDERR_TAIL}…abcd-5ecret-abcd ok");
    assert_eq!(m.mask(&cut), "failed; stderr: …[SAME_ENDS] ok");
    assert_eq!(m.mask_for_log(&cut), "failed; stderr: …[secret] ok");
}

/// The masker's own test of a value with a line break at its end holds the
/// rest of this one: what is matched, and a streamed text cut anywhere.
#[test]
fn a_value_is_matched_without_the_line_break_at_its_end_in_a_stderr_tail() {
    let env = env_of(&[
        ("LF_TOKEN", "lf-5ecret-value\n"),
        ("CRLF_TOKEN", "crlf-5ecret-value\r\n"),
        ("SHORT_LINE", "7-bytes\n"),
    ]);
    let m = Masker::new(&env);
    // The last thing of a stderr tail that was not cut.
    assert_eq!(
        m.mask(&failure_of([
            "error",
            "crlf-5ecret-value",
            "lf-5ecret-value"
        ])),
        "claude exited with exit status: 1; stderr: error\n[CRLF_TOKEN]\n[LF_TOKEN]"
    );
}

#[test]
fn a_tail_that_is_the_middle_of_a_long_key_shows_none_of_its_lines() {
    for line_break in ["\n", "\r\n"] {
        // 40 lines; the program printed the first 30, and the tail keeps
        // lines 11 to 30: neither a start nor an end of the key.
        let key = fake_key("BIG", 38, line_break);
        let m = Masker::new(&env_of(&[("BIG_KEY", key.as_str())]));
        let message = failure_of(key.lines().take(30));
        assert!(message.contains("; stderr: …FAKEBIGLINE10"), "{message}");
        assert_eq!(
            m.mask(&message),
            format!(
                "claude exited with exit status: 1; stderr: …{}",
                ["[BIG_KEY]"; 20].join("\n")
            )
        );
        assert_eq!(
            m.mask_for_log(&message),
            format!(
                "claude exited with exit status: 1; stderr: …{}",
                ["[secret]"; 20].join("\n")
            )
        );
        // Uncut, a part of the key is masked line by line, however it is
        // stored.
        let message = failure_of(key.lines().take(3));
        assert_eq!(
            m.mask(&message),
            "claude exited with exit status: 1; stderr: [BIG_KEY]\n[BIG_KEY]\n[BIG_KEY]"
        );
    }
    // An ordinary stderr of several lines is left as it is.
    let m = Masker::new(&env_of(&[("BIG_KEY", fake_key("BIG", 38, "\n").as_str())]));
    let ordinary = failure_of([
        "Error: the request failed",
        "  at step two of the plan",
        "AAAAAAAAAAAAAAAAAAAAAAAA",
    ]);
    assert_eq!(m.mask(&ordinary), ordinary);
    // A line of a value under 8 bytes is left; a longer one is masked,
    // as a whole line of the tail only.
    let m = Masker::new(&env_of(&[(
        "SHORT_LINES",
        "first-line-5ecret\nAB==\nlast-line-5ecret",
    )]));
    let message = failure_of(["AB==", "first-line-5ecret", "see first-line-5ecret"]);
    assert_eq!(
        m.mask(&message),
        "claude exited with exit status: 1; stderr: AB==\n[SHORT_LINES]\nsee first-line-5ecret"
    );
    // Streamed text keeps the whole-value rule only.
    assert_eq!(m.mask("first-line-5ecret"), "first-line-5ecret");
}

#[test]
fn both_stderr_limits_at_once_give_one_mark() {
    // 25 lines of 300 bytes: lines are dropped, and then bytes.
    let lines: Vec<String> = (0..25)
        .map(|n| format!("{n:02}{}", "z".repeat(298)))
        .chain(["ghx-12345-5ecret".to_owned()])
        .collect();
    let message = failure_of(lines.iter().map(String::as_str));
    let tail = message.split_once(STDERR_TAIL).map_or("", |(_, tail)| tail);
    assert!(tail.starts_with('…'), "{tail}");
    assert_eq!(tail.matches('…').count(), 1);
    assert_eq!(tail.len(), '…'.len_utf8() + 4096);
    let masked = masker().mask(&message);
    assert!(masked.ends_with("\n[GH_TOKEN]"));
    assert_eq!(masked.matches('…').count(), 1);
}

#[test]
fn only_the_harness_s_own_stderr_words_mark_a_cut() {
    // The program's own output holds the harness's words and the mark.
    let said = format!("said{STDERR_TAIL}…5ecret ok");
    // In a tail that was not cut, they are no cut.
    let out = masked(
        masker(),
        vec![failure_with(&VecDeque::from([said.clone()]))],
    );
    let want = format!("claude exited with exit status: 1; stderr: {said}");
    assert_eq!(out, [failed(&want)]);
    // In a tail that was cut, only the first, the harness's, is one.
    let rest = "z".repeat(4096 - 6 - said.len());
    let line = format!("{}ghx-12345-5ecret{said}{rest}", "x".repeat(200));
    let out = masked(masker(), vec![failure_with(&VecDeque::from([line]))]);
    let want = format!("claude exited with exit status: 1; stderr: …[GH_TOKEN]{said}{rest}");
    assert_eq!(out, [failed(&want)]);
}
