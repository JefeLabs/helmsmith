# Automatic intents Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Changed after Task 1 (decision 361):** the version floor below was removed. Automatic intents run under every
> Claude Code the runtime runs (the Claude Code plugin's own minimum is 2.1.331), and a monitor's "When it alerts…"
> sheet lists intent operations, with the editor's line "When a monitor runs it, the intent is made and polished at
> once; no agent starts until you accept it." Task 1's fix round (`.superpowers/sdd/2026-12-14-automatic-intents/task-1-fixes.md`)
> says what changed; the text below is the plan as first written.

**Goal:** An alert's automatic run of an `intent` operation makes its intent, as a run by hand does, when the runtime's Claude Code is 2.1.346 or later.

**Architecture:** `AUTOMATIC_INTENTS` (`crates/server/src/operations/rules.rs`) becomes `true`.
- A new refusal in `AutomaticRuns::refusal_before_claim` (`crates/server/src/operations/automatic.rs`) holds back an automatic `intent` run whose default program's known version is under a new floor, and so does a version not known.
- The monitor's operation `note` (`OperationService`'s note in `crates/server/src/operations/service.rs`) says the same, as it does for the other refusals.
- Runs by hand are unchanged.

**Tech Stack:** Rust, tokio, `semver`; the server's integration tests in `crates/server/tests/`.

**Spec:**
- Decision 359 in `.superpowers/roadmap/decisions.md`. It rests on the real run in `.superpowers/roadmap/recordings/claude/R7-FINDINGS.md`, where a polish pass's line, asked to read outside its folder, was refused by `--restricted` on Claude Code 2.1.346.
- The gate it meets is in `.superpowers/roadmap/d7-rulings-1.md` ("A real run before the merge") and decision 348 I2.
- The guide is `docs/plugins.md`, "When a monitor alerts" and "Where an automatic run's agent works".

## Global Constraints

- **No wire change** (`PROTOCOL` stays 23), no migration, no app change.
- **The floor:** `MIN_UNATTENDED_POLISH_VERSION: semver::Version = semver::Version::new(2, 1, 346)`, a `pub const` in `crates/server/src/harness/claude.rs` beside `MIN_STRUCTURED_VERSION`.
  - Its doc comment: the oldest Claude Code seen keeping a polish pass's reads inside its working folder, so the oldest an alert's run polishes under with nobody present.
  - A run by hand keeps `MIN_STRUCTURED_VERSION` (2.1.259).
- **The call's sentence** (`not_run`, after `not run: `), fixed text with the two versions filled in:
  - version known: `an automatic run of this operation makes an intent only with Claude Code 2.1.346 or later, and this runtime's is {version}; run it by hand from the alert's row`
  - version not known: `an automatic run of this operation makes an intent only with Claude Code 2.1.346 or later, and this runtime's version is not known; run it by hand from the alert's row`
- **The note's sentence**, in the same two forms: `an automatic run of this operation will not run: it makes an intent only with Claude Code 2.1.346 or later, and this runtime's is {version}; run it by hand from the alert's row`. With no version known, the clause reads `and this runtime's version is not known`.
- **The log's reason code** is `polish_version`, a fixed code like the others, never the version text.
- **What the switch keeps:** `NO_INTENTS`, `NOTE_NO_INTENTS` and `with_automatic_intents` stay, so one line can turn the switch off again. Their tests keep passing `false` explicitly.
- **Guides** describe what is built and name no decision, plan, task, branch, run or recording.
- **Lints:** `unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines` and `cognitive_complexity` are counted warnings. The baseline is 2923 on `main` at `a336d024`, and no commit raises it.
- **The gate's clippy command** is `nice -n 10 cargo clippy --workspace --all-targets --message-format=short -- --force-warn clippy::unwrap_used --force-warn clippy::expect_used --force-warn clippy::cast_possible_wrap --force-warn clippy::missing_errors_doc --force-warn clippy::too_many_lines --force-warn clippy::cognitive_complexity`.
  - Count the unique warnings as `.superpowers/roadmap/gate.sh` counts them.
  - The full check is judged by `cargo test` exit 0 plus four exits: clippy, fmt, themegen and contractgen.

## Review Focus

1. **A runtime with no program status connected** (`svc.agents.programs()` is `None`, as in many tests). The floor check is skipped there, as `runner::admit_polish` skips its checks. It never refuses for want of a status.
2. **A Claude Code that cannot run** (`ProgramService::runnable` is an error). The floor check gives no sentence of its own, and the later checks refuse with theirs (`program_refusal`, then `admit_polish` at the run), so the person reads one reason, the true one.
3. **A pre-release or build-suffixed version** (for example `2.1.346-beta.1`). It compares as `semver` orders it, so `2.1.346-beta.1` is under the floor. A test pins it.
4. **Where the check sits.** It runs only for an `intent` operation, after `runner::polishes_under(program)` and before `self.program_refusal(program)`. A `chat` operation never reads the version.
5. **The note matches the call.** When the note gives the floor's sentence, an automatic run at that moment is `not_run` with the floor's call sentence, and the reverse. A test checks both with the same version.

---

### Task 1: Automatic intents on, from Claude Code 2.1.346

**Files:**
- Modify: `crates/server/src/harness/claude.rs` (the floor constant)
- Modify: `crates/server/src/operations/rules.rs:268-274` (`AUTOMATIC_INTENTS` true; its doc comment)
- Modify: `crates/server/src/operations/automatic.rs` (the sentence constant, the refusal, the order in `refusal_before_claim`'s doc comment)
- Modify: `crates/server/src/operations/service.rs` (the note's sentence, in the note's order: after the default program's polish check)
- Modify: `docs/plugins.md`, the sentences at ~2307-2316, ~2349-2350, ~2408-2414 and ~2431-2434 on `main`
- Test: `crates/server/tests/operation_follow_ups.rs`, `crates/server/tests/operations_api.rs`, and the test helpers in `crates/server/tests/common/operations.rs` where a program status with a version is needed

**Interfaces:**
- Consumes: `ProgramService::runnable(program) -> Result<ProgramRun, Unusable>` (`ProgramRun::version: Option<semver::Version>`, as `ClaudeCodeHarness::turn_options` compares it); `runner::polishes_under`; `Refused::new(code, sentence)`.
- Produces: `harness::claude::MIN_UNATTENDED_POLISH_VERSION`, and a private `fn polish_version_refusal(version: Option<&semver::Version>) -> Option<Refused>`, which is `None` at or above the floor. One function, so the note and the call share the comparison; the note maps the same version to its own sentence.

- [ ] **Step 1: Write the failing tests.** Each test sets the version through the fake program status that the helpers already build. If no helper gives a version, add one, `with_claude_version(Option<&str>)`.
  - `an_automatic_intent_runs_from_the_recorded_claude_code`: version `2.1.346`, an alert opened. The call is not `not_run`, and an intent is made, as `three_automatic_intents_starting_hold_a_fourth` already sees one.
  - `an_older_claude_code_makes_no_automatic_intent`: version `2.1.345`. The call is `not_run` with `not run: ` plus the known-version sentence naming `2.1.345`. The note is the note's known-version sentence. Both are asserted as whole strings.
  - `an_unknown_claude_code_version_makes_no_automatic_intent`: the status is connected and runnable, with no version. Both not-known sentences are asserted.
  - `a_pre_release_of_the_floor_is_under_it`: `2.1.346-beta.1` gives `not_run`.
  - `a_chat_operation_never_reads_the_version`: version `2.1.0` and a `chat` operation that is otherwise allowed to run unattended. Its call is not refused for the version.
  - `a_call_by_hand_keeps_the_old_floor`: version `2.1.300`. A call by hand of the `intent` operation from the alert's row is accepted.
  - `with_no_program_status_the_floor_is_not_asked`: the helpers' default with no status. An automatic intent runs as before.
  - The default-is-on test: `OperationService::new` without `with_automatic_intents` lets an automatic intent run at `2.1.346`.
  - Keep `automatic_intents_switched_off_make_nothing` as it is (it passes `false`).

- [ ] **Step 2: Run them on the unchanged code and see each fail on its subject.** The switch is off, so the call is `not_run` with `NO_INTENTS`. Add the smallest stub so they compile. Quote each red in the report.

Run: `nice -n 10 cargo test -p smithagents-server --test operation_follow_ups --test operations_api`
Expected: the new tests FAIL on their assertions.

- [ ] **Step 3: Implement.**
  - The constant and the switch, with `AUTOMATIC_INTENTS`' doc comment rewritten: an automatic run makes an intent; its polish passes run on this computer in the repository's folder with nobody present, held there by Claude Code's restricted structured run, which was seen refusing a read outside that folder; `false` turns it off with its own sentence.
  - `polish_version_refusal`, used in `refusal_before_claim` at the place Review Focus 4 names. With `svc.agents.programs()` `None`, or `runnable` an error, it is not asked.
  - The note, in the order of the call's refusals.
  - Any test that relied on the default being off passes `false` by name. Search for `OperationService::new(` in the tests and the daemon's test helpers.

- [ ] **Step 4: The guides** (`docs/plugins.md`). Rewrite the four places so they describe what is built, naming no decision, run or recording:
  - **"No intent by itself"** becomes "**An intent from Claude Code 2.1.346 on.**" An automatic run of an `intent` operation makes its intent and polishes it at once, as the section says. Its polish passes run on this computer in the repository's folder with nobody present, and Claude Code's restricted run keeps their reads in that folder; it was seen refusing a read outside it from 2.1.346. With an older Claude Code, or a version not known, the call is `not_run` with its sentence, and the monitor's operation says so as soon as it is set. A call by hand makes an intent with any Claude Code that runs polish passes.
    - Drop the sentence "What this section says … holds once a build makes intents by itself."
  - **The `not_run` list:** replace the `makes no intent on this daemon` item with the floor's call sentence, in both forms, in the same place in the order.
  - **The `note` list:** for an `intent` operation, the note is the sentence of a default program that does not run polish passes, or the floor's note sentence. Drop "once a build makes intents by itself".
  - **"Where an automatic run's agent works"**, ~2431: "An automatic run's intent starts no agent: its polish passes read the repository's folder with read-only tools, and its agent starts only when you accept the intent."
  - Then search the guides for `no intent by itself` and `makes no intent`. Anchors to `#when-a-monitor-alerts` stay.

- [ ] **Step 5: Run the tests, then the full check.**

Run: `nice -n 10 cargo test -p smithagents-server --test operation_follow_ups --test operations_api`, then the workspace's `cargo test`, the clippy command above, `cargo fmt --check`, themegen and contractgen, as `.superpowers/roadmap/gate.sh` runs them.
Expected: every new test passes, `cargo test` exits 0, the four exits are 0, and clippy is at most 2923.

- [ ] **Step 6: Commit.**

```bash
git add crates/server/src/harness/claude.rs crates/server/src/operations docs/plugins.md crates/server/tests
git commit -m "feat(operations): an alert's automatic run makes its intent, from Claude Code 2.1.346"
```
