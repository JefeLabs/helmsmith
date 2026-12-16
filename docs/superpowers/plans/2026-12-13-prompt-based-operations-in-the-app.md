# Prompt-Based Operations, Plan 2: the App's Side, Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Status, 2026-12-13.** Written against `main` at `42ee511c`, which holds plan 1 (the daemon's side, `docs/superpowers/plans/2026-12-09-prompt-based-operations.md`) with its same-day fix (over a shape, a placeholder reads its role): not built. Revised after its two pre-flights: every finding is fixed as ruled. This is the SECOND of two plans for part D7 of the roadmap. It builds plan 1's status note, items (1) to (9): the editor of a person's operation and the list of every operation; the buttons on a table, on a record's detail and on an alert's row; the call sheet; a monitor's operation and run cap, with the follow-up's note, and an alert's line; a notice for each automatic run; the two caps' defaults in Settings; an agent's info naming the operation and records that started it; the link's calls, their fakes and the app's log; and the guide's part. Item by item: (1) Tasks 6 and 7; (2) Tasks 5 and 9; (3) Task 8; (4) Task 10; (5) Task 4; (6) Task 11; (7) Task 4; (8) Tasks 1 to 3, the log steps of Tasks 4, 7, 8 and 10; (9) Task 12. It changes no daemon, client, core or wire file: `PROTOCOL` stays `23`, no migration, no generated wire file is touched. The app that ships is the native one (`crates/app`, GPUI and the Kit); nothing in `web/` changes. E1 plan 6 (agent programs in the app) is planned beside it: the files both edit are listed in Decision 18.

**Goal:** On the runtime shown, a person makes and edits their own prompt-based operations (and sees a plugin's, which they cannot edit), calls one on a record, a selection, a table's view or an alert after reading the exact message the daemon will send, sets the operation a monitor runs when it alerts and its run cap, sets the two caps' defaults, is told of each automatic run, and sees on an agent which operation and records started it.

**Architecture:** The app follows the pattern of the Alerts entry (D5's app plan). A GPUI-free `OperationsModel` (`operations.rs`) holds the daemon's operations, the monitors' operations ("follow-ups"), the caps' defaults and the newest calls, inside `ShellModel` and `PluginsState` beside `MonitorsModel`, fed by `Action`s and by the events `prompt_operations_updated`, `operation_call_updated`, `plugin_updated` and `monitor_updated`. A new command trait `OperationCommands` (the link, and a fake in the tests) carries every route. A view-less `OperationsWatch` reads at connect and again when an event marks a list stale (one read at a time, one start every two seconds), and tells each automatic run once in a window notification. Pure view models make every sentence and choice: `call_vm.rs` (what a call says), `operations_vm.rs` (which operations a place offers, and the call's target) and `operation_form_vm.rs` (the editor's draft, menus and checks). The views reuse what the app has: the table's toolbar and selection bar, the Record panel's action rows, the Alerts entry's rows, `InputForm` for the editor's two texts, the composer's model and thinking menus (`chat_vm`), Settings' sections and "Agents working at once", the run sheet's kept wait (`ShellCommandHost`), and the record sheet's focus and Escape rules.

**Tech Stack:** Rust stable, edition 2021; GPUI through `gpui-kit` (pinned `=0.11.0`), `smithagents-core` and `smithagents-client` types as they are; chrono, serde_json, futures, tracing. **No new crate dependency.**

**Spec:** `docs/superpowers/specs/2026-11-27-plugin-tools-views-actions-design.md`: 4.11 ("One table view ... The actions and prompt-based operations that apply show as buttons in the toolbar, the selection bar and on the row, with a menu for those that do not fit"), 4.13 (all of "Prompt-based operations" and "The two caps"), 4.7's "Follow-ups", 9 (the open question on holding automatic runs to `intent`) and section 10 (the corrections from plan 1). Read with it: plan 1 whole (its Decisions, its Texts table, its routes, events and client calls), `docs/plugins.md` "Prompt-based operations" and "Alerts and monitors in the app", `docs/limits.md` "The caps of prompt-based operations", decisions 348, 350 (the fix-list 131 rulings) and 351 in `.superpowers/roadmap/decisions.md`, and `docs/superpowers/plans/2026-12-06-monitors-in-the-app.md` (the pattern this plan copies).

## Global Constraints

- **Words.** A **prompt-based operation** ("operation" for short where the meaning is plain) is a prompt triggered on records or by an alert. It is never called a routine: **Workspace routines** are another thing, not built here. A **Workspace** is never a "Space" and never "runs" anywhere; where agents run is a **runtime**; the app says "the daemon on `<runtime>`", where `<runtime>` is `WorkspaceMeta::runtime_name()` (`services.meta.read(cx).runtime_name()`), as the Alerts entry does. A sandbox or a container is never a runtime. The project's older name is never used. `crates/app/tests/vocabulary.rs` reads every sentence of the app and the guides; it runs in every gate.
- **Sentences.** Every sentence a person reads is the design's, plan 1's (a daemon's refusal or reason, shown as the daemon gave it), one in this plan's Texts table, or one the app already has and this plan names. A task invents no other sentence. Guides and code comments name no decision, plan, task, branch or review item.
- **Nothing a plugin, a person or a service typed is drawn raw.** An operation's label, a plugin's name, a resource's label, a call's reason, a follow-up's note, a monitor's label and a record's id are text the app does not control: each is shown through `crate::tools_vm::shown_text` (one line, hidden characters made spaces, cut to `MAX_SHOWN_LABEL_CHARS` or `MAX_SHOWN_MESSAGE_CHARS`). The call sheet's message is the one exception, drawn line by line as Task 8 says.
- **Money.** A real run of `claude`, `agy` or `codex` spends the owner's money: no test, check or step runs one. Every test daemon passes `--claude-bin`, `--agy-bin` and `--codex-bin`; never clear `SMITHAGENTS_NO_PROGRAM_LOOKUP` or `SMITHAGENTS_NO_MISE_INSTALL`; no `#[ignore]` test that would run a real program. No test runs a real `gh`, `mise`, `work`, `docker`, `sbx` or `box`. No task of this plan starts a daemon or a stand-in at all: every test drives the shell's model and headless windows with fakes.
- **The call sheet shows what will be sent before Start**, as the daemon's `preview: true` answers it, and Start is the only thing that starts a call by hand. Nothing in the app starts an operation by itself: no press of anything else, no event, no load, no reconnect. `OperationCommands::start_call` has exactly one caller, the call sheet's Start (a source scan in Task 8 pins it).
- **Automatic intents stay off.** The daemon makes no intent from an automatic run (`AUTOMATIC_INTENTS` is `false`). The app says so where an operation's outcome is chosen (Task 7) and where a monitor's operation is chosen (Task 10), and offers nothing that turns them on: no control, no setting, no hidden key.
- **An operation's agent never starts a remote action by itself**; every run of a remote action is approved by the person on the action's own sheet. This plan adds no caller of any approve command and no way for a call to propose, start or approve an action.
- **Limits are each daemon's own.** The shell is connected to the shown runtime's daemon and to no other. The operations, follow-ups, caps, calls, run counts and notices the app holds are that daemon's; nothing is summed, merged or copied across runtimes. A switch of runtime drops the shell and with it everything held here.
- **Never the "none" of an unknown list, never a default for an unread value.** The app never says "no operations" while the list is not known (not connected, loading, unreadable): it says which. A cap that was not read shows `Unavailable`, never 2000 or 5. A place offers no operation button while the operations are not known.
- **The app's log** holds counts and codes only: never a prompt's text, a record's field value, an operation's or an agent's name or label, a monitor's label, a follow-up's note, a call's reason, a path, a model's text, a message or a label a person typed, and never a refusal's sentence (it can quote a value). Ids are allowed (an operation's, a call's, a monitor's, an alert's, an agent's, an intent's, a repository's), with a scope, an outcome, a state, counts and a refusal's status and code (`LinkError::logged`). Task 3 writes `crates/app/tests/operations_log.rs`, a binary with ONE test (the process's global `tracing` subscriber can be set once, as `monitors_log.rs` explains); Tasks 4, 7, 8 and 10 add steps to that one test, and the file's header lists every flow.
- **Tests never** capture the screen, open a native dialog, post an operating-system notification, list windows or launch the app outside the harness. The app's tests drive its model, its view models and the headless windows the tests already open (`common::ui::open_shell_options`). An in-window notification (`window.push_notification`) is part of the headless window and is allowed. No test opens the real `~/.smithagents`.
- **Colours are theme tokens** through `theme_adapter::token_paint` (`status-ok`, `status-warn`, `status-error`, `muted-foreground`, `destructive`, `card`, `card-foreground`); no view holds a colour value. `themegen check` is part of the gate.
- **No daemon change.** Plan 2 changes no file under `crates/core`, `crates/client`, `crates/server`, `crates/smithagentsd`, `tools/` or `web/`. `smithagents_core::PROTOCOL` stays `23`; no migration. A task that finds it needs either stops and reports BLOCKED.
- **The lints.** The six counted lints (`unwrap_used`, `expect_used`, `cast_possible_wrap`, `missing_errors_doc`, `too_many_lines`, `cognitive_complexity`) are kept as warnings and counted; this plan never raises the count (the builder reads it on the commit it starts from), and each task's report gives it before and after. Code outside tests has no `.unwrap()` and no `.expect()`; a helper in a `tests/` file never calls them (it returns a `Result` the test unwraps, uses `unwrap_or_else(|e| panic!("…: {e}"))`, or sits in a `#[cfg(test)]` module); every public function returning a `Result` has a `# Errors` section; no new function is over about 100 lines (split it into named helpers). Render and build functions of views are where this bites: split them as `views/alerts.rs` does.
- **Kit names in tests** are imported one by one: with `test-support` on, a glob import brings in GPUI's `test` attribute and shadows the built-in `#[test]`.
- **The repository is public:** made-up values that look made up (`octo/alpha`, `tickets`, `Triage this issue`); no personal names, emails, tokens, home-directory paths or private repository names in code, tests, fixtures, comments or docs.
- **Agents that build this never install system software** (no `brew`, Xcode or global `rustup update`) and never run a global tool install. `unsafe` stays forbidden.
- **The full check**, the last step before each task's commit, from the worktree's root: `bash ../../.superpowers/roadmap/gate.sh "$PWD"`, run in the foreground with the longest timeout available and judged by `cargo test exit 0` and the three other exits it prints (clippy, fmt, themegen), never by adding up pass counts. If it prints `GATE BUSY` (exit 75), run the very same command again, as often as it says so. Three unclean runs in a row: stop and report BLOCKED. (Decision 136: where the coordinator's dispatch says the builder does not run the full check, the builder runs `cargo fmt --all --check`, clippy with the six lints and the tests of the crates it touched, and the coordinator runs the gate on the commit.)
- **One commit per task**, message in the style of `git log` (`feat(app): …`), ending with the co-author trailer your session gives. Never push, never open a pull request, never run `gh`, never merge, never force, never amend, never `git reset --hard`, never a bare `git stash`.

## Review Focus

1. **Start spends money, once.** Start is the only starter; Enter never starts (on the sheet, or on a focused Start); a second press while one is out sends nothing; a Start that got no answer (time-out, or the connection dropped) may have made an agent, so the sheet says to look and never offers Start again; a sheet closed while Start waits keeps the wait and tells its answer in a notification. Pinned in Task 8 (`start_is_sent_once_and_never_by_enter`, `a_silent_start_never_offers_start_again`, `a_sheet_closed_while_start_waits_tells_the_answer`, `only_the_call_sheet_starts_a_call`).
2. **What is started is what was shown.** Start sends the operation, the target and the repository the preview answered for, never a target rebuilt from a table that moved since; a message holding a character the sheet cannot show withholds Start; every line of a long message is drawn (scrolled, never cut); a preview still out, refused or stale (its operation edited or deleted since) offers no Start. Pinned in Task 1 (`a_read_begun_before_the_mark_never_makes_the_list_current`) and Task 8 (`start_sends_the_target_and_repository_previewed`, `an_event_withholds_start_until_the_list_is_read_again`, `a_read_begun_before_the_event_never_offers_start`, `an_edited_operation_withholds_start_until_read_again`, `a_hidden_character_withholds_start`, `a_long_message_is_drawn_whole`, `no_start_before_the_preview_answers`) and Task 9 (`a_dataset_call_takes_the_table_s_query`).
3. **A storm of automatic runs.** A monitor whose filter suddenly matches 500 records gives 500 `operation_call_updated` events of automatic calls, most `not_run`. The person gets at most three notices and one that counts the rest; a load, a reconnect, a replayed event, a call `starting`, a person's call and a second update of a call already told tell nothing. The two events are routed through `ShellDispatcher::dispatch_all`, not only `ShellModel::apply`. Pinned in Task 1 (`the_events_reach_the_plugins_domain_through_the_dispatcher`, `only_an_automatic_call_s_end_is_news_and_once`) and Task 4 (`a_storm_tells_three_and_counts_the_rest`, `a_load_and_a_reconnect_tell_nothing`).
4. **Never a default or a "none" for what was not read.** A cap not read shows `Unavailable` and cannot be changed; a change writes both caps, the other as it was read; the operations' list says why it is not known; a place offers no operation while the list is not known; the monitor's operation sheet saves nothing over a follow-up it could not read. Pinned in Task 3 (`a_failed_read_leaves_the_lists_unknown`), Task 7 (`the_list_never_says_none_while_it_is_not_known`), Task 10 (`an_unread_follow_up_is_never_written_over`) and Task 11 (`an_unread_cap_is_unavailable_and_never_two_thousand`, `a_change_writes_both_caps_as_read`).
5. **The log.** A save, a delete, a preview, a Start, a refusal, an automatic run's notice and a monitor's operation set or taken off leave no prompt, label, record value, reason, note, path, model or message in the app's log, only ids, counts and codes. Pinned in Task 3's `operations_log.rs`, extended by Tasks 4, 7, 8 and 10.

## Decisions made while planning

Each is what the plan builds; what it costs if wrong follows.

1. **A `row` operation is on the record's detail, not on a table's row (a departure from the status note's "a `row` one on the row"; ruled yes).** The table (`ToolTable`) draws no per-row buttons: a row-scope plugin action shows on the Record panel's plugin actions row (`record_pane/plugin_actions.rs`, `RECORD_PLUGIN_ACTIONS_ID`), which is where a selected row's record is acted on. A `row` operation goes in a row of its own under that one, for the record the panel shows. *The literal alternative:* a button in every row of the table, a new cell type in the kit's table with its own focus and key handling, and the same for row-scope actions to stay consistent: about two tasks more, past twelve. *If wrong:* a row button is added later and calls the same sheet.
2. **A monitor's operation is set in a sheet of its own, opened from each monitor's row (a departure from the status note's "in the monitor sheet"; ruled yes).** `When it alerts…` on every monitor's row in the Alerts entry opens it. Reasons: a plugin's monitor has no sheet today (it cannot be edited), yet takes an operation (plan 1, Decision 17); "Save this filter as a monitor…" makes a monitor that has no id until it is saved, and an operation is set by the monitor's id (`PUT /v1/monitors/{id}/on-alert`), so one save would become two commands with a half-saved state; and the monitor sheet stays as it is. *The literal alternative:* the monitor sheet gains the two menus for a person's monitor, its save sends the monitor and then the operation (with a second failure line), a plugin's monitor gets a read-only monitor sheet for the operation alone: one more task, and two partial-failure states. *If wrong:* the two menus move into the monitor sheet; the commands and the model stay.
3. **Every operation is listed in a Settings section of its own, `Prompt-based operations`, last in the pane** (`SettingsSection::PromptOperations`, persisted as `prompt_operations`, index 6, so no other section's index moves; ruled yes). The Settings test windows grow by its room (Task 7). The design keeps operations "in the Workspace's settings" (corrected by plan 1 to each daemon's). A person's own has `Edit…` and `Delete…`; a plugin's is listed with its plugin's name and has neither. A new operation is made from a table (`New prompt-based operation…`), as the design says, so it starts with a resource and its fields. *If wrong:* the list moves; the editor stays.
4. **A selection is the table's marks, at most 50** (`actions_vm::MAX_SELECTION`), though the daemon takes up to 10,000 ids. The marks are offered while the view's resource has a selection action or a `selection` operation. The full selection's sentence names no action any more (`A selection takes at most 50 records. Clear some to select another.`), since an operation also takes one. The bar's count at 50 becomes `<n> selected, the most a selection takes`, for the same reason. *If wrong:* a person who wants more than 50 records uses a `dataset` operation over a filtered view; the bound is a constant.
5. **Three buttons per place, the rest in a menu.** In the toolbar, the selection bar, the Record panel's row and an alert's row, the first three operations that apply are buttons and the rest are entries of a `More operations` menu, in the daemon's order (a person's own by label, then each plugin's), which is the design's "the user's own come before a plugin's". Plugin actions keep their own buttons, before the operations, as today. *If wrong:* a constant.
6. **How the lists are kept.** `OperationsModel` is held by `ShellModel` and `PluginsState`, as `MonitorsModel` is, and driven by new `Action`s; `dispatch_all` routes the two operation events to the plugins domain. The watch reads four lists at a connect (operations, follow-ups, caps, the newest 200 calls) and three on a re-read (not the calls, which events keep). A list's failed read leaves that list unknown, a re-read's too, as the Alerts watch drops what it holds when a read fails; a connect, the next event or `Try again` reads again. A re-read of every list is marked by `prompt_operations_updated`, by a drop of the connection (a reconnect replays no event published while the app was away), and by a `plugin_updated` that changes a plugin's `enabled`, state kind or `version` (`moves_operations`). That is every change a plugin's listed operations can have on `main`: `PluginManager::operation_inputs` lists a plugin's operations only while `can_run()` and `enabled`; `can_run()` reads the load's result, `unapproved_commands` (set at load only) and an unreadable stored state, and each of these shows as a state kind (`raw_state`: `LoadFailed`, `NeedsSetup`); the manifest is read once, at the daemon's start (`PluginStatus::for_event`: "None of what it leaves out changes while the daemon runs"). A sync's `plugin_updated` (at a run's start, give-up and end) changes none of these and reads nothing. The follow-ups alone are marked by `monitor_updated` (the daemon publishes it when a monitor's operation is set or taken off, and at every evaluation that changes a monitor), by an automatic call's end (its monitor's run count moved) and by a change of the agent defaults (Task 10); these leave the operations current, since the operations depend on neither. The model holds the newest 500 calls; an answer never undoes an event that came while its read was out. A mark of every list also makes the operations not current (`operations_current`), and only the answer of a read begun after the mark makes them current again: a read in flight at the mark never does (the watch numbers its reads, as `shell_state/chats.rs` guards a read with `number > before`). While they are not current a call sheet withholds Start (Decision 13). *If wrong:* one more read every two seconds at most.
7. **The commands are a trait of their own, `OperationCommands`,** as `MonitorCommands` is: the link implements it, `ShellOptions::operation_commands` injects a fake. *If wrong:* none found.
8. **An automatic run is told in a notification of the window,** as a plugin action's run is (`action_runs_watch::notify_run`), not by the operating system (the alert that started it was already told there). One notice per call, keyed by the call, for a live `operation_call_updated` of an automatic call (`started_by` an alert with `automatic: true`) that reached `started`, `not_run` or `failed`, and only once per call. A tell pass posts the newest three and one `More automatic runs` notice counting the rest. *If wrong:* the notices move to the `Notifier` seam.
9. **An agent's info names its operation from the calls the model holds** (the newest 200 read at a connect, and every call an event brings since). An agent whose call is older than those has no `Operation` line. A record is named by its resource's label and its id: `RecordRef` carries no title (a daemon-side question, Decision 19). *If wrong:* the card reads `GET /v1/operation-calls?agent=<id>` when it opens.
10. **The editor.** A sheet opened from a table's `New prompt-based operation…` (that table's resource filled in) or from `Edit…` in Settings. `Label` and `Prompt` are an `InputForm` (one form renderer); the other choices are the sheet's own menus, because they change one another (a program's models, a scope's placeholders). `Applies to` offers the operation's resource and, when that resource has a shape, `Every <shape>`; an edit of a shape operation offers its shape alone. `Insert a field` puts a placeholder at the prompt's caret: `{row.<key>}` (built-ins, then the resource's fields, or for a shape the roles its resources give) for `One record`, `{count}` for the others. The app checks only that `Label` and `Prompt` are given; the daemon judges the rest and its sentence is shown as it gave it. *If wrong:* the app also checks placeholders before sending; the daemon still does.
11. **The programs offered** are `Default (<the runtime's default program>)`, `Claude Code` and `agy`. Codex stays parked (decision 65): it is not offered, and an operation that already names it shows `Codex`, checked. Model and thinking menus show only once a program is chosen (the daemon: "a model or a thinking level needs a program"), are built by the composer's code (`chat_vm`, factored so one function builds both, Task 6) and are cleared by a change of program. *If wrong:* Codex is offered once it is unparked.
12. **What the editor says of an intent.** Under `Outcome`, always: `A monitor never runs an operation that makes an intent by itself: start it from a table or an alert's row.` (automatic intents are off; no field on the wire says so, so the sentence is fixed, Decision 19). And while `Make an intent` is chosen with a model or a thinking level: `An intent keeps the program only: its agent takes the program's default model and thinking level.` (plan 1, Decision 9). The monitor's operation sheet lists only operations that open a chat, and says why (Texts). *If wrong:* the sentences change when the daemon turns automatic intents on.
13. **The call sheet.** It reads the preview when it opens (`preview: true`, the target and no repository). It shows the operation, what it is called on, the repository the preview names, how many records and how many were left out, whether they go in a file, and the message. Start sends the same target and `repository: Some(preview.repository)`, so the repository shown is the one used. The records are read again at every Start, one record's too, and the sheet says so for every target. The daemon reads the operation again at Start too: an edit in this app is answered at once (`OperationUpserted`); another client's edit, or a plugin's operations coming or going (its `enabled`, state kind or `version`), reaches the model by an event and a re-read, and a reconnect by the connect's read; from the event or the drop to that answer Start waits (`operations_current`, Decision 6), then the sheet says the operation changed and reads the preview again. The message is drawn whole, a line per row of a virtual list (as the record sheet draws its entries): each tab becomes four spaces, then `keep_lines`, then the lines. A message holding a hidden character other than `\n`, `\r` and `\t` (the daemon lets a prompt hold those three and no other; record values reach the message with line breaks only) withholds Start with a sentence. *If wrong:* within the event's own delay a person reads one message and the agent gets another; the daemon-side tie is on the fix list (Decision 19 (b)).
14. **Start's wait** is a create's: for `chat`, `create_wait_placed(None, None, true, defaults, command_timeout)` (a container's clone can take minutes); for `intent`, the command timeout. The wait is kept on `services.command_host` (`ShellCommandHost::track`), as the run sheet keeps an approval's, so a sheet closed while it waits still tells the answer. After a Start that got no answer, Start stays off for good. *If wrong:* a plain repository's agent with a container default waits longer than it needs to before the sheet says so.
15. **What opens after Start.** With the sheet still open at the answer, it closes and `chat` opens the new agent's chat once the model has the agent (`call_sheet::open_when_known`, kept on the shell's command host, since its `agent_created` event may come before the answer or after), `intent` opens the intent (`ChromeState::open_intent`). With the sheet closed by then, a notification says where it is (`Agent created` or `Intent created`, the Record panel's texts) and nothing opens by itself. *If wrong:* none found.
16. **The caps' defaults in Settings** are a group of `Agent defaults`, right under "Agents working at once" and its help line: `Record cap` and `Run cap` menus of fixed choices with `No limit` first, a stored value off the list shown as its own checked entry, and the ceiling's sentence. `PUT` takes both members: a change sends the one chosen and the other as it was read. *If wrong:* the group moves; the menus stay.
17. **A `dataset` call's target is the table's own query**: `CallTarget::View { plugin_id, resource, q: None, sort: Some("<by>:<dir>"), filter, parent: None }`, from `ToolTable::query_sort` and `ToolTable::filter` (which starts from the view's preset `where`), exactly what `TableModel::rows_fetch` sends; `table_vm::sort_param` becomes `pub(crate)` for it. A shape operation on a resource's table is called on that `View` (the daemon's `applies` accepts a resource of the shape). An alert's call is `CallTarget::Alert { alert_id }`; a record's and a selection's are `CallTarget::Records`. *If wrong:* a dataset call differs from the rows shown by what the daemon's query reads differently.
18. **Files shared with E1 plan 6** (agent programs in the app: New agent, Agent defaults' rows, the status lines, Sign-ins' rows, the Now block, the intent editor's menu, the composer's row). Every existing file this plan edits, so the coordinator can match them against E1 plan 6's. *Source:* `crates/app/src/lib.rs` and `crates/app/src/views/mod.rs` (new modules, Tasks 1 to 10); `model.rs` (Task 1: `Action` variants and event arms); `shell_state/domains.rs` and `shell_state/facade.rs` (Tasks 1 and 2: the plugins domain's model, the dispatcher's arms, a command trait); `link.rs` (Task 2); `shell.rs` (Tasks 2, 3, 4 and 7: `ShellOptions`, the watch, its tell, the Settings pane's argument); `agent_card_vm.rs` and `views/agents/mod.rs` (Task 4: one detail line, `CardSources` gains the plugins domain); `table_vm.rs` (Task 5: `sort_param`'s visibility); `chat_vm.rs` (Task 6: the bodies of `model_menu` and `effort_menu` move into two per-program functions; their answers do not change); `plugins_model.rs` (Task 6: `shape_roles`); `views/input_form.rs` (Task 7: `insert_text`); `view_models.rs` (Task 7: a `SettingsSection` variant); `views/settings/mod.rs` (Tasks 7 and 11: the section, the caps group, `SettingsPane::new`'s argument); `views/settings/agent_defaults.rs` (Task 11: one child after the queue limit's help line; `AgentDefaultsSection::new` takes the group); `actions_vm.rs`, `views/tool_view.rs` and `views/record_pane.rs` (Task 9); `views/alerts.rs` and `views/alerts/buttons.rs` (Tasks 9 and 10). *Tests:* `tests/common/mod.rs` (Task 1); `agents_pane.rs` (Task 4); `chat_vm.rs` (Task 6); `view_models.rs` (Task 7); `actions_vm.rs` and `selection_bar.rs` (Task 9); `alerts_pane.rs` (Task 10); and the Settings test windows Tasks 7 and 11 grow: `settings_pane.rs`, `agent_defaults.rs` (where E1 plan 6's Agent defaults rows are tested), `common/sandbox_part.rs`, `secrets_pane.rs`, `sign_ins_pane.rs`, `secrets_log.rs`, `sign_ins_log.rs`, `hosts_log.rs`, `isolation_log.rs`, `settings_clone.rs`, `meta_repo.rs`, `rail.rs`, `feedback_rail.rs`, `common/page.rs` and `app_root.rs` (its resize and its comment). *Guides:* `docs/plugins.md` and `docs/limits.md` (Task 12). E1 plan 6's composer, New agent and Agent defaults rows come nearest: Task 6 only moves two functions' bodies, Task 11 adds one child to Agent defaults, and a window that plan grows grows by this plan's rooms too. Each later merge keeps both sides; neither plan reorders another's lines. *If wrong:* a merge conflict in a list of fields or a window's height.
19. **Missing on the daemon's side (on the coordinator's fix list; no task here builds them).** (a) Whether automatic intents are on is a constant of the daemon, `AUTOMATIC_INTENTS`, on no route: the app's sentences say "off" (Decision 12). Fix list: a field on a route that says it, before it is ever turned on. (b) Nothing ties a Start to its preview: the daemon reads the operation, the records, the cap, the place and the program again at Start. Fix list: Start carries the inputs the preview answered for (the operation as stored, the record ids and values, the cap, the place, the program and the repository), and the daemon refuses when they now differ; never a digest of the whole message, since the records file's folder changes at every prepare. Meanwhile the app narrows the case that matters, an operation changed by another client, to the event's own delay (Decisions 6 and 13). (c) A follow-up's `runs_last_day` falls as runs age out of 24 hours, and its `note` follows the operation and the agent defaults, with no event. Fix list as worded. Meanwhile the monitor's operation sheet's read brings the row up to date, and a change of the agent defaults reads the follow-ups again (Task 10). (d) `RecordRef` carries no title, so an agent's info names records by their ids (Decision 9). Fix list as worded. (e) A change of a plugin's vocabulary overrides publishes `plugin_updated` only, not `prompt_operations_updated`, and need not: the list does not depend on the vocabulary, and a placeholder that no longer resolves is refused at the call with the daemon's sentence, which the call sheet shows. No fix. (f) The caps' defaults change with no event: `PUT /v1/settings/operation-caps` publishes nothing. Fix list: publish on that `PUT`. Meanwhile Settings reads the caps again each time Agent defaults comes into view (Task 11).
20. **No daemon change.** Every route, event and field the app reads exists on `main` (plan 1, Task 9 and Task 10): no migration, no `PROTOCOL` change, no wire file regenerated. *If wrong:* a task stops and reports BLOCKED.

## Texts

Every sentence a person reads that this plan adds or reuses. `<runtime>` is `WorkspaceMeta::runtime_name()`. `<label>` is an operation's label, `<plugin>` a plugin's name, `<resource>` a resource's label, `<monitor>` a monitor's label, each through `shown_text(…, MAX_SHOWN_LABEL_CHARS)`; `<reason>` and `<note>` are the daemon's sentences through `shown_text(…, MAX_SHOWN_MESSAGE_CHARS)`; `<repository>` is `view_models::repo_title`. Numbers are digits with no separator.

| Where | Text |
| --- | --- |
| A table's toolbar button (Task 9) | `New prompt-based operation…` |
| An operation's button (Task 9) | `<label>…` |
| The menu of the rest (Task 9) | `More operations` |
| A full selection (Task 9; replaces the actions' sentence) | `A selection takes at most 50 records. Clear some to select another.` |
| The selection bar's count at 50 (Task 9; replaces `the most one action takes`) | `<n> selected, the most a selection takes` |
| The editor's titles (Task 7) | `New prompt-based operation` · `Edit prompt-based operation` |
| The editor's captions (Tasks 6 and 7) | `Label` · `Applies to` · `Scope` · `Prompt` · `Outcome` · `Repository` · `Program` · `Model` · `Thinking` · `Record cap` |
| `Applies to` choices | `<resource> in <plugin>` · `Every <shape>` |
| `Scope` choices | `One record` (`row`) · `Selected records` (`selection`) · `The records of the view` (`dataset`) |
| `Outcome` choices | `Open a chat` (`chat`) · `Make an intent` (`intent`) |
| Under `Outcome`, always | `A monitor never runs an operation that makes an intent by itself: start it from a table or an alert's row.` |
| Under `Outcome`, with `Make an intent` and a model or a thinking level | `An intent keeps the program only: its agent takes the program's default model and thinking level.` |
| `Repository` choices | `As the records say, else the last used` (none) · `<repository>` · a stored one the model does not hold: `A repository no longer added` |
| `Program` choices | `Default (<program>)`, or `Default` while the runtime's defaults are not read · `Claude Code` · `agy` · `Codex` only when the operation names it |
| Under `Program`, with none chosen | `Choose a program to choose its model and thinking level.` |
| `Model` and `Thinking` | the composer's menus' own texts (`chat_vm::program_model_menu`, `program_effort_menu`) |
| `Record cap` choices | `Default (<n>)`, `Default (No limit)`, or `Default` while the caps are not read · `No limit` · `100` `500` `1000` `2000` `5000` `10000` `50000` `100000` · a stored number off the list |
| Under `Record cap` | `How many records one call hands its agent at most; the call sheet says how many were left out.` |
| The insert button and its entries | `Insert a field` · `<field label> {row.<key>}` (built-ins: `Id {row.id}`, `Title {row.title}`, `Link {row.url}`, `Updated {row.updated_at}`; a shape's role: `<role> {row.<role>}`) · `Number of records {count}` |
| The editor's problems | `Label is required.` · `Prompt is required.` (`form_values`' own) |
| The editor's buttons | `Save operation` (new) · `Save changes` (an edit) · `Cancel` |
| Saved, status bar | `Saved the prompt-based operation <label>.` |
| A save that got no answer | `The daemon did not answer in time. Look in Settings, Prompt-based operations, to see whether the operation was saved.` |
| Settings section heading (Task 7) | `Prompt-based operations` |
| Its first line | `The prompt-based operations of the daemon on <runtime>. Make one with New prompt-based operation… on a table.` |
| A row's lines | `<label>` · `<applies to> · <scope> · <outcome>` (the choices' texts above) · `Yours` or `From <plugin>` |
| A row's buttons | `Edit…` · `Delete…` |
| None | `No prompt-based operations yet.` |
| Not known | `Prompt-based operations could not be read: <reason>` · `Not connected to the daemon` (`NOT_CONNECTED_TEXT`) · `Loading…` (`LOADING_TEXT`) |
| Delete question | title `Delete this prompt-based operation?` · text `It is removed from the daemon on <runtime>. This cannot be undone.` · buttons `Delete`, `Cancel` |
| A delete that got no answer | `The daemon did not answer in time. Look at the list to see whether the operation was deleted.` |
| The call sheet's title (Task 8) | `<label>` |
| What it is called on | `On <resource> <record id>` · `On <n> selected records of <resource>` · `On the records of this view of <resource>` · `On this alert of <monitor>` · `On this alert` (a monitor the model does not hold) |
| While the preview is read | `Loading…` |
| A preview refused or silent | `The message could not be composed: <reason>` (with `Try again`) |
| The repository | `Runs in <repository>.` · one the model does not hold: `Runs in a repository the daemon chose.` |
| The records | `1 record goes to the agent.` · `<n> records go to the agent.` · `No record goes to the agent.` · `<n> more are left out; the message says why.` · `The records go in a file the agent reads; the message says where.` |
| What Start does | `Start makes a new agent on <runtime> and sends it this message.` · `Start makes a new intent on <runtime>, seeded with this message.` · `The records are read again when you press Start.` |
| The message's heading | `Message` |
| A message that cannot be shown | `This message holds a character that cannot be shown, so it cannot be started from here.` |
| The operation changed or went while the sheet is open | `The operation changed after this message was composed. Press Try again to read the new message.` · `This operation is no longer listed, so it cannot be started.` · while the list is not known, the Settings list's own sentences |
| The sheet's buttons | `Start` · `Cancel` · `Try again` |
| A Start that got no answer | `chat`: `The daemon did not answer in time. The agent may still have been made: look in the Agents list before you start this again.` · `intent`: `The daemon did not answer in time. The intent may still have been made: look in the Intents list before you start this again.` |
| A Start refused | the daemon's sentence (`command_error_text`) |
| Started after the sheet closed | `Agent created` / `It is in the Agents list.` (`AGENT_STARTED_TITLE`, `AGENT_STARTED_TEXT`) · `Intent created` / `It is in the Intents list.` (`INTENT_CREATED_TITLE`, `INTENT_CREATED_TEXT`) · a refusal: title `Could not start <label>`, the daemon's sentence |
| An automatic run's notice (Task 4) | title `Started by an alert: <label>` with `It is in the Agents list.` or `It is in the Intents list.` · title `Not run: <label>` with `<reason>` · title `Failed: <label>` with `<reason>` · with no reason: `The daemon gave no reason.` |
| A burst's count | title `More automatic runs` · text `<n> more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts.` |
| An agent's info (Task 4) | label `Operation` · value `<label>, on <resource> <record id>` · `<label>, on <n> records of <resource>` · `<label>, on <n> records` · followed, for an automatic run, by `, when an alert opened` |
| An alert's line (Task 10) | `Operation <label>: starting.` · `Operation <label>: started an agent.` · `Operation <label>: made an intent.` · `Operation <label>: <reason>` · with no reason: `Operation <label>: not run.`, `Operation <label>: failed.` |
| A monitor's row (Task 10) | button `When it alerts…` · `When it alerts: <label>` · an operation the model does not hold: `When it alerts: a prompt-based operation this app does not list` · `Run cap: <cap>. Automatic runs in the last 24 hours: <k>.` (`<cap>`: `<n>`, `No limit`, `Default (<n>)`, `Default (No limit)`, `Default`) · `<note>` |
| The monitor's operation sheet (Task 10) | title `When <monitor> alerts` · `The operation runs once for each alert this monitor raises, with no call sheet first, and you are told what it started.` · `An operation that opens a chat runs by itself only while the runtime's new agents work in a container, or in a sandbox as worktree agents.` · `Whatever the run cap, No limit included, the daemon on <runtime> starts at most 50 automatic runs in 24 hours, and 3 at once.` · `An operation that makes an intent is not listed: a monitor never makes an intent by itself.` |
| Its captions and choices | `Operation`: `None`, then each operation's `<label>`, then the one set when it is none of those: its `<label>` when the app holds it (an intent one set through the API), else `A prompt-based operation this app does not list` · `Run cap`: `Default (<n>)` / `Default (No limit)` / `Default`, `No limit`, `1` `2` `3` `5` `10` `20` `50` `100` `1000`, a stored number off the list |
| Its reads and buttons | `Loading…` · `What this monitor runs could not be read: <reason>` with `Try again` · `Save`, `Cancel` |
| Saved, status bar | `Saved what <monitor> runs when it alerts.` · `<monitor> runs no operation when it alerts now.` |
| A save that got no answer | `The daemon did not answer in time. Look at the monitor's row in Alerts to see whether it changed.` |
| The caps in Settings (Task 11) | captions `Record cap`, `Run cap` · help `How many records a prompt-based operation hands its agent in one call, unless the operation says otherwise.` · `How many times a monitor's operation runs by itself in 24 hours, unless the monitor says otherwise.` · `Whatever the run cap, No limit included, the daemon on <runtime> starts at most 50 automatic runs in 24 hours, and 3 at once.` · `Record cap` choices `No limit`, `100` `500` `1000` `2000` `5000` `10000` `50000` `100000` · `Run cap` choices `No limit`, `1` `2` `3` `5` `10` `20` `50` `100` `1000` · a stored number off the list · not read: `Unavailable` (`UNAVAILABLE_LABEL`) and `Not connected to the daemon` or `The caps could not be read: <reason>` · a change refused: the daemon's sentence · no answer: `The daemon did not answer` (`DAEMON_SILENT_TEXT`) |

## File map

| File | What |
| --- | --- |
| `crates/app/src/operations.rs` (new), `model.rs`, `shell_state/domains.rs`, `shell_state/facade.rs`, `lib.rs` | `OperationsModel`, the `Action`s, the events' routing (Task 1) |
| `crates/app/src/link/operations.rs` (new), `link.rs`, `shell.rs`, `shell_state/domains.rs`, `shell_state/facade.rs` | `OperationCommands`, `ShellOptions::operation_commands` (Task 2) |
| `crates/app/src/views/operations_watch.rs` (new), `views/mod.rs`, `shell.rs` | `OperationsWatch`: the reads, the re-read (Task 3), the notices of automatic runs (Task 4) |
| `crates/app/src/call_vm.rs` (new), `agent_card_vm.rs`, `views/agents/mod.rs` | what a call says; an agent's `Operation` line (Task 4) |
| `crates/app/src/operations_vm.rs` (new), `table_vm.rs`, `plugins_model.rs` | which operations a place offers, a call's target (Task 5) |
| `crates/app/src/operation_form_vm.rs` (new), `chat_vm.rs` | the editor's draft, menus and checks (Task 6) |
| `crates/app/src/views/operation_sheet.rs` (new), `views/settings/operations.rs` (new), `views/settings/mod.rs`, `view_models.rs`, `views/input_form.rs` | the editor, the Settings section (Task 7) |
| `crates/app/src/views/call_sheet.rs` (new), `call_vm.rs` | the call sheet, and opening a started agent's chat once it is known (Task 8) |
| `crates/app/src/views/operation_buttons.rs` (new), `views/tool_view.rs`, `views/record_pane.rs`, `views/record_pane/operations.rs` (new), `views/alerts/buttons.rs`, `actions_vm.rs` | the buttons, the marks (Task 9) |
| `crates/app/src/on_alert_vm.rs` (new), `views/on_alert_sheet.rs` (new), `views/alerts.rs`, `views/alerts/buttons.rs`, `views/operations_watch.rs` | a monitor's operation, an alert's line, a re-read after an agent-defaults change (Task 10) |
| `crates/app/src/views/settings/operation_caps.rs` (new), `views/settings/agent_defaults.rs`, `views/settings/mod.rs`, `operation_form_vm.rs` | the caps' defaults (Task 11) |
| `docs/plugins.md`, `docs/limits.md` | the guide (Task 12) |
| `crates/app/tests/…` | `operations_model.rs`, `operations_commands.rs`, `operations_watch.rs`, `operations_log.rs`, `operation_notices.rs`, `call_vm.rs`, `operations_vm.rs`, `operation_form_vm.rs`, `operation_sheet.rs`, `operations_settings.rs`, `call_sheet.rs`, `operation_buttons.rs`, `on_alert_vm.rs`, `on_alert_sheet.rs`, `operation_caps.rs`, `operations_guide.rs`, and `tests/common/operations.rs`; existing tests that list `SettingsSection::ALL` (`view_models.rs`, `secrets_pane.rs`, `sign_ins_pane.rs`, `settings_pane.rs`) take the new section; `actions_vm.rs` and `selection_bar.rs` take the selection's new sentences; `agents_pane.rs`, `alerts_pane.rs` and `chat_vm.rs` gain tests; every Settings test window grows by the new section's and the caps group's rooms (Tasks 7 and 11; the files are listed in Decision 18) |

Nothing in `crates/core`, `crates/client`, `crates/server`, `crates/smithagentsd`, `tools/` or `web/` changes.

---

### Task 1: The operations in the model

**Files:**
- Create: `crates/app/src/operations.rs`, `crates/app/tests/operations_model.rs`, `crates/app/tests/common/operations.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod operations;`), `crates/app/src/model.rs` (the `Action`s, `ShellModel`'s field and accessor, `ShellModel::apply`, `apply_event`'s two arms and its `PluginUpdated` and `MonitorUpdated` arms), `crates/app/src/shell_state/domains.rs` (`PluginsState`'s field, accessor, `seed_from_model` and `apply_action`; `ShellDispatcher::dispatch_all` routes `PromptOperationsUpdated` and `OperationCallUpdated` to the plugins domain, and its `Action` match sends the nine new `Action`s to the plugins arm, beside `Action::MonitorsStale`), `crates/app/src/shell_state/facade.rs` (`ShellState::operations()`), `crates/app/tests/common/mod.rs` (`pub mod operations;`)
- Test: `crates/app/tests/operations_model.rs`

**Interfaces:**
- Consumes: `smithagents_core::prompt_operation::{PromptOperation, MonitorFollowUp, OperationCaps, OperationCall, CallState, CallStarter, OperationScope, OperationOutcome, OperationTarget, OperationAppliesTo, PromptOperationOrigin, CapSetting}`, `smithagents_core::event::EventKind`, `smithagents_core::plugin::PluginStatus`, `smithagents_core::ids::{AgentId, AlertId, OperationCallId}`; `MonitorsModel` (`monitors.rs`) as the model of a model held twice.
- Produces (`crates/app/src/operations.rs`):
  ```rust
  /// The most calls the model holds, newest first.
  pub const MAX_CALLS_HELD: usize = 500;
  /// The most news held for the watch; older news is dropped once told or not.
  pub const MAX_CALL_NEWS: usize = 64;

  /// A live end of an automatic call, numbered as it came.
  #[derive(Debug, Clone, PartialEq)]
  pub struct CallNews { pub serial: u64, pub call: OperationCall }

  /// What one read of the watch brought: each list, or `None` when its read
  /// was refused or got no answer.
  #[derive(Debug, Clone, PartialEq, Default)]
  pub struct OperationsRead {
      /// The watch's number of this read, counted from 1 (`Action::OperationsReadStarted` carries the same).
      pub number: u64,
      pub operations: Option<Vec<PromptOperation>>,
      pub follow_ups: Option<Vec<MonitorFollowUp>>,
      pub caps: Option<OperationCaps>,
      /// Read at a connect; `None` on a re-read, which keeps the calls held.
      pub calls: Option<Vec<OperationCall>>,
      /// Why the operations' read failed, as a person reads it, when `operations` is `None`.
      pub failure: Option<String>,
  }

  #[derive(Debug, Clone, Default)]
  pub struct OperationsModel { /* private */ }

  impl OperationsModel {
      /// The operations' list was read, and not forgotten since.
      pub fn known(&self) -> bool;
      /// In the daemon's order (a person's own by label, then each plugin's); empty while not known.
      pub fn operations(&self) -> &[PromptOperation];
      pub fn operation(&self, id: &str) -> Option<&PromptOperation>;
      pub fn follow_ups_known(&self) -> bool;
      pub fn follow_up(&self, monitor_id: &str) -> Option<&MonitorFollowUp>;
      /// `None` while not read.
      pub fn caps(&self) -> Option<OperationCaps>;
      /// Newest first (by `created_at`, then id), at most `MAX_CALLS_HELD`.
      pub fn calls(&self) -> &[OperationCall];
      /// The newest call whose `agent_id` is `agent`.
      pub fn call_of_agent(&self, agent: AgentId) -> Option<&OperationCall>;
      /// The newest call started from `alert`, by hand or automatically.
      pub fn newest_call_of_alert(&self, alert: AlertId) -> Option<&OperationCall>;
      pub fn news(&self) -> &[CallNews];
      pub fn last_serial(&self) -> u64;
      /// A list may be wrong: the watch should read again.
      pub fn reread_wanted(&self) -> bool;
      /// The watch began read `number`: the marks are cleared, and the calls events change from now on are kept over the answer's.
      pub fn read_started(&mut self, number: u64);
      /// The operations as held are the daemon's as far as the app can know: false from a mark until
      /// the answer of a read begun after that mark (the rule below).
      pub fn operations_current(&self) -> bool;
      /// A read began and its answer has not been loaded.
      pub fn reading(&self) -> bool;
      /// Why the operations' last read failed, while they are not known (the last load's `failure`).
      pub fn failure(&self) -> Option<&str>;
      /// Marks the lists to be read again and makes the operations not current; whether the mark or
      /// `operations_current()` changed, so a call sheet is told whenever `current` flips.
      pub fn mark_stale(&mut self) -> bool;
      /// Marks the lists to be read again for the follow-ups' sake and leaves `operations_current()` as it is
      /// (the operations depend on neither a monitor nor the agent defaults); whether the mark changed.
      pub fn mark_follow_ups_stale(&mut self) -> bool;
      /// Takes a read's lists; a list that is `None` becomes unknown, the calls (`None`) stay. Never news.
      pub fn load(&mut self, read: OperationsRead) -> bool;
      pub fn upsert_operation(&mut self, operation: PromptOperation) -> bool;
      pub fn remove_operation(&mut self, id: &str) -> bool;
      pub fn set_follow_up(&mut self, follow_up: MonitorFollowUp) -> bool;
      pub fn remove_follow_up(&mut self, monitor_id: &str) -> bool;
      pub fn set_caps(&mut self, caps: OperationCaps) -> bool;
      /// `PromptOperationsUpdated` calls `mark_stale`; `MonitorUpdated` calls `mark_follow_ups_stale`;
      /// `OperationCallUpdated` upserts the call and, for news, see the rule below.
      pub fn apply_event(&mut self, kind: &EventKind) -> bool;
  }

  /// Whether a `plugin_updated` of `new` may change the operations listed: a
  /// plugin not held before, or a change of `enabled`, of the state's kind or of `version`.
  /// A change of a resource's count alone does not.
  pub fn moves_operations(old: Option<&PluginStatus>, new: &PluginStatus) -> bool;
  ```
  and in `crates/app/src/model.rs`:
  ```rust
  // Action:
  OperationsReadStarted(u64),
  OperationsStale,
  /// The follow-ups may be wrong (`mark_follow_ups_stale`): the watch's agent-defaults observer and a monitor's
  /// operation sheet that got no answer dispatch it.
  FollowUpsStale,
  OperationsRead(OperationsRead),
  OperationUpserted(PromptOperation),
  OperationRemoved(String),
  FollowUpSet(MonitorFollowUp),
  FollowUpRemoved(String),
  OperationCapsSet(OperationCaps),
  // ShellModel, PluginsState and ShellState:
  pub fn operations(&self) -> &OperationsModel;
  ```
- **The news rule, once, here.** A call is news only when it comes by a live `operation_call_updated` (never by a load), while `known()`, its `started_by` is `CallStarter::Alert { automatic: true, .. }`, its `state` is `Started`, `NotRun` or `Failed` (never `Starting`), and no news was made for its id before (the model keeps the ids it made news for while it holds the call). Such a call also calls `mark_follow_ups_stale` (its monitor's run count moved), which leaves an open call sheet's Start alone. The model has no way to drop every list at once and needs none: a drop of the connection marks them (`OperationsStale`), and a refused read makes that list unknown (a `None` list).
- **The current rule, once, here** (as `shell_state/chats.rs` guards a read with `number > before`). The model keeps `last_begun` (the number `read_started` was given last) and `stale_at`. `mark_stale` sets `current` false and `stale_at = last_begun`; nothing else does but a load whose operations are `None`. A drop of the connection is a `mark_stale` too (the watch dispatches `OperationsStale`, Task 3), so after a reconnect only the connect's read, begun after the mark, makes the list current again: a reconnect replays no event published while the app was away. `load` sets `current` true only when its `operations` is `Some` and `read.number > stale_at`: a read already in flight at the mark never makes the list current, even when it answers after it; a load whose operations are `None` sets `current` false. A new model is not current.
- **The routing, once, here.** `ShellModel::apply_event` and `PluginsState::apply_action`'s `Action::Event` arm: `PromptOperationsUpdated {}` and `OperationCallUpdated(_)` go to `self.operations.apply_event`; `MonitorUpdated(_)` goes to `self.monitors.apply_event` and to `self.operations.apply_event` (both, the result `||`ed); `PluginUpdated(status)` first reads `moves_operations(self.plugins.plugin(&status.id), &status)`, then applies the update, then calls `mark_stale` when it moved (Decision 6 says why that is every change a plugin's listed operations can have). `ShellDispatcher::dispatch_all` moves `PromptOperationsUpdated {}` and `OperationCallUpdated(_)` from the arm that drops them to the plugins domain's arm. The comment "The app does not show operations yet." goes.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/operations_model.rs`), with the builders of `tests/common/operations.rs`: `operation(id: &str, scope: OperationScope) -> PromptOperation` (a person's, over `github`'s `issue`, `chat`, label `Triage <id>`), `plugin_operation(plugin: &str, id: &str, scope: OperationScope) -> PromptOperation`, `call(n: u128, state: CallState, started_by: CallStarter) -> OperationCall` (id from `n`, `created_at` `CALL_TIME` plus `n` seconds, label `Triage this issue`, one record: `42` of `github`'s `issue`), `automatic(alert: u128) -> CallStarter`, `by_hand_on(alert: u128) -> CallStarter`, `follow_up(monitor: &str, operation: &str) -> MonitorFollowUp`, `caps(record: Option<u32>, run: Option<u32>) -> OperationCaps`, and `loaded() -> OperationsRead` (number 1, two operations, no follow-up, caps 2000 and 5, no call):

  ```rust
  #[test]
  fn a_load_sets_each_list_and_a_failed_one_stays_unknown() {
      let mut model = OperationsModel::default();
      assert!(!model.known() && model.caps().is_none());
      model.load(OperationsRead { operations: None, ..loaded() });
      assert!(!model.known());
      assert!(model.operations().is_empty());
      assert_eq!(model.caps(), Some(caps(Some(2000), Some(5))));
  }

  #[test]
  fn only_an_automatic_call_s_end_is_news_and_once() {
      let mut model = OperationsModel::default();
      model.load(loaded());
      let ev = |c: OperationCall| EventKind::OperationCallUpdated(c);
      model.apply_event(&ev(call(1, CallState::Starting, automatic(1))));
      model.apply_event(&ev(call(2, CallState::Started, CallStarter::Person)));
      model.apply_event(&ev(call(3, CallState::NotRun, by_hand_on(3))));
      assert!(model.news().is_empty());
      model.apply_event(&ev(call(1, CallState::Started, automatic(1))));
      model.apply_event(&ev(call(1, CallState::Started, automatic(1))));
      model.apply_event(&ev(call(4, CallState::NotRun, automatic(4))));
      let told: Vec<_> = model.news().iter().map(|n| n.call.id).collect();
      assert_eq!(told, vec![call(1, CallState::Started, automatic(1)).id, call(4, CallState::NotRun, automatic(4)).id]);
      assert_eq!(model.last_serial(), 2);
      assert!(model.reread_wanted(), "an automatic run moves its monitor's count");
  }

  #[test]
  fn a_load_tells_nothing_and_events_before_it_are_no_news() {
      let mut model = OperationsModel::default();
      model.apply_event(&EventKind::OperationCallUpdated(call(1, CallState::NotRun, automatic(1))));
      model.load(OperationsRead { calls: Some(vec![call(2, CallState::NotRun, automatic(2))]), ..loaded() });
      assert!(model.news().is_empty());
      assert_eq!(model.calls().len(), 2, "the event's call is kept beside the answer's");
  }

  #[test]
  fn a_read_that_began_before_an_event_does_not_undo_it() {
      let mut model = OperationsModel::default();
      model.load(OperationsRead { calls: Some(vec![call(1, CallState::Starting, automatic(1))]), ..loaded() });
      model.read_started(2);
      model.apply_event(&EventKind::OperationCallUpdated(call(1, CallState::Started, automatic(1))));
      model.load(OperationsRead { number: 2, calls: Some(vec![call(1, CallState::Starting, automatic(1))]), ..loaded() });
      assert_eq!(model.calls()[0].state, CallState::Started);
  }

  #[test]
  fn the_events_mark_the_lists_stale() {
      let mut model = OperationsModel::default();
      model.load(loaded());
      assert!(!model.reread_wanted());
      model.apply_event(&EventKind::PromptOperationsUpdated {});
      assert!(model.reread_wanted());
      model.read_started(2);
      assert!(!model.reread_wanted());
      model.apply_event(&EventKind::MonitorUpdated(common::monitors::monitor("m1")));
      assert!(model.reread_wanted());
  }

  #[test]
  fn a_read_begun_before_the_mark_never_makes_the_list_current() {
      let mut model = OperationsModel::default();
      assert!(!model.operations_current());
      model.read_started(1);
      model.load(loaded());
      assert!(model.operations_current());
      model.read_started(2);
      model.apply_event(&EventKind::PromptOperationsUpdated {});
      assert!(!model.operations_current());
      model.load(OperationsRead { number: 2, ..loaded() });   // in flight at the mark
      assert!(!model.operations_current());
      model.read_started(3);
      assert!(model.reading());
      model.load(OperationsRead { number: 3, operations: None, failure: Some("a stored prompt-based operation cannot be read".into()), ..loaded() });
      assert!(!model.operations_current() && !model.known() && !model.reading());
      assert_eq!(model.failure(), Some("a stored prompt-based operation cannot be read"));
      model.read_started(4);
      model.load(OperationsRead { number: 4, ..loaded() });
      assert!(model.operations_current() && model.failure().is_none());
  }

  #[test]
  fn a_monitor_s_change_reads_again_and_leaves_the_operations_current() {
      let mut model = OperationsModel::default();
      model.read_started(1);
      model.load(loaded());
      assert!(model.apply_event(&EventKind::MonitorUpdated(common::monitors::monitor("m1"))));
      assert!(model.reread_wanted() && model.operations_current());
      model.read_started(2);
      model.apply_event(&EventKind::OperationCallUpdated(call(1, CallState::NotRun, automatic(1))));
      assert!(model.reread_wanted() && model.operations_current());
      assert!(model.mark_stale(), "the mark was set already, but current flips");
      assert!(!model.operations_current());
      assert!(!model.mark_stale(), "nothing changed");
  }

  #[test]
  fn a_plugin_s_count_change_reads_nothing_again() {
      let old = github_status();
      let mut synced = old.clone();
      synced.resources[0].item_count += 1;
      assert!(!moves_operations(Some(&old), &synced));
      let mut off = old.clone();
      off.enabled = false;
      assert!(moves_operations(Some(&old), &off));
      let mut newer = old.clone();
      newer.version = "9.9.9".into();
      assert!(moves_operations(Some(&old), &newer));
      assert!(moves_operations(None, &old));
  }

  #[test]
  fn the_calls_held_stop_at_five_hundred_newest_first() {
      let mut model = OperationsModel::default();
      model.load(loaded());
      for n in 1..=501 {
          model.apply_event(&EventKind::OperationCallUpdated(call(n, CallState::Started, CallStarter::Person)));
      }
      assert_eq!(model.calls().len(), MAX_CALLS_HELD);
      assert_eq!(model.calls()[0].id, call(501, CallState::Started, CallStarter::Person).id);
      assert!(model.calls().iter().all(|c| c.id != call(1, CallState::Started, CallStarter::Person).id));
  }

  #[test]
  fn the_newest_call_of_an_agent_and_of_an_alert() {
      // two calls naming one agent: call_of_agent gives the newer; a by-hand call on alert 3 and
      // an automatic one on alert 3: newest_call_of_alert(alert_id(3)) gives the newer of the two.
  }

  #[gpui_kit::test]
  fn the_events_reach_the_plugins_domain_through_the_dispatcher(cx: &mut TestAppContext) {
      // open_shell_options(ShellOptions::default()), connected; dispatch_all an Action::OperationsRead(loaded()),
      // then Action::Event(event(1, EventKind::OperationCallUpdated(call(1, CallState::NotRun, automatic(1))))).
      // services.plugins.read(cx).operations().news().len() == 1, and the facade's ShellState::operations() agrees;
      // then Action::Event(event(2, EventKind::PromptOperationsUpdated {})): reread_wanted() in both.
      // A replay of seq 1 changes nothing (dispatch_all drops it).
  }
  ```

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test operations_model` (compile error: `smithagents_app::operations` unknown).
- [ ] **Step 3: Implement** `operations.rs` as the interfaces say (the calls kept in a `Vec` sorted newest first and cut at `MAX_CALLS_HELD`; the calls touched by events since `read_started` kept by id over a load's; the news ids in a `BTreeSet<OperationCallId>` pruned to the calls held), the nine `Action`s and their arms in `ShellModel::apply`, `PluginsState::apply_action` and `dispatch_all`'s `Action` match (the plugins arm, beside `Action::MonitorsStale`; each as the monitors' arms are), the routing above, and `PluginsState::seed_from_model` copying `operations`. `OperationsModel` holds no GPUI type.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, `cargo fmt --all --check`, clippy with the six lints; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): the prompt-based operations in the model`.

---

### Task 2: The operation commands of the link

**Files:**
- Create: `crates/app/src/link/operations.rs`, `crates/app/tests/operations_commands.rs`
- Modify: `crates/app/src/link.rs` (`mod operations; pub use operations::OperationCommands;`), `crates/app/src/shell.rs` (`ShellOptions::operation_commands`, taken out in `Shell::new`'s exhaustive `ShellOptions` destructure and handed to the connection and the facade in `Shell::new`'s two blocks, beside `monitor_commands`'), `crates/app/src/shell_state/domains.rs` (`ConnectionState`: the field, `operation_commands()`, `set_operation_commands`), `crates/app/src/shell_state/facade.rs` (the same on `ShellState`), `crates/app/tests/common/operations.rs` (`FakeOperations`, `OpCommand`)
- Test: `crates/app/tests/operations_commands.rs`

**Interfaces:**
- Consumes: the client's calls `prompt_operations()`, `create_prompt_operation(&NewPromptOperation)`, `update_prompt_operation(id, &NewPromptOperation)`, `delete_prompt_operation(id)`, `preview_prompt_operation(id, &CallTarget, Option<RepoId>)`, `call_prompt_operation(id, &CallTarget, Option<RepoId>)`, `operation_calls(&OperationCallsQuery)`, `operation_caps()`, `set_operation_caps(&OperationCaps)` (`crates/client/src/api/operations.rs`), and `monitor_follow_ups()`, `monitor_on_alert(id)`, `set_monitor_on_alert(id, &OnAlert)`, `remove_monitor_on_alert(id)` (`crates/client/src/api/monitors.rs`); `DaemonLink`'s `self.cmd.clone().run(move |c, _| async move { … }).boxed_local()` as `link/monitors.rs` uses it.
- Produces:
  ```rust
  pub trait OperationCommands {
      fn prompt_operations(&self) -> LocalBoxFuture<'static, Result<Vec<PromptOperation>, LinkError>>;
      fn create_prompt_operation(&self, new: NewPromptOperation)
          -> LocalBoxFuture<'static, Result<PromptOperation, LinkError>>;
      fn update_prompt_operation(&self, id: String, new: NewPromptOperation)
          -> LocalBoxFuture<'static, Result<PromptOperation, LinkError>>;
      fn delete_prompt_operation(&self, id: String) -> LocalBoxFuture<'static, Result<(), LinkError>>;
      /// `preview: true`: the message and the counts; nothing is started.
      fn preview_call(&self, id: String, target: CallTarget, repository: Option<RepoId>)
          -> LocalBoxFuture<'static, Result<CallPreview, LinkError>>;
      /// Starts the call. Only the call sheet's Start calls it.
      fn start_call(&self, id: String, target: CallTarget, repository: Option<RepoId>)
          -> LocalBoxFuture<'static, Result<OperationCall, LinkError>>;
      fn operation_calls(&self, query: OperationCallsQuery)
          -> LocalBoxFuture<'static, Result<Vec<OperationCall>, LinkError>>;
      fn operation_caps(&self) -> LocalBoxFuture<'static, Result<OperationCaps, LinkError>>;
      fn set_operation_caps(&self, caps: OperationCaps)
          -> LocalBoxFuture<'static, Result<OperationCaps, LinkError>>;
      fn monitor_follow_ups(&self) -> LocalBoxFuture<'static, Result<Vec<MonitorFollowUp>, LinkError>>;
      fn monitor_on_alert(&self, monitor_id: String)
          -> LocalBoxFuture<'static, Result<Option<MonitorFollowUp>, LinkError>>;
      fn set_monitor_on_alert(&self, monitor_id: String, on_alert: OnAlert)
          -> LocalBoxFuture<'static, Result<MonitorFollowUp, LinkError>>;
      fn remove_monitor_on_alert(&self, monitor_id: String) -> LocalBoxFuture<'static, Result<(), LinkError>>;
  }
  impl OperationCommands for DaemonLink { /* each sends the client's call through `self.cmd` */ }
  // ShellOptions:
  pub operation_commands: Option<Rc<dyn OperationCommands>>,
  // ConnectionState and ShellState:
  pub fn operation_commands(&self) -> Option<&dyn OperationCommands>;
  pub(crate) fn set_operation_commands(&mut self, commands: Rc<dyn OperationCommands>);
  ```
  and in `tests/common/operations.rs`:
  ```rust
  /// Records each call and answers it from a queue of answers per command, in order.
  #[derive(Clone, Default)]
  pub struct FakeOperations { /* Rc<RefCell> state, as FakeMonitors */ }
  impl FakeOperations {
      /// The daemon's refusal with this status, code and message (as `FakeMonitors::api_error`).
      pub fn api_error(status: u16, code: &str, message: &str) -> LinkError;
      pub fn answer_operations(&self, result: Result<Vec<PromptOperation>, LinkError>);
      pub fn answer_operation(&self, result: Result<PromptOperation, LinkError>); // create and update
      pub fn answer_delete(&self, result: Result<(), LinkError>);
      pub fn answer_preview(&self, result: Result<CallPreview, LinkError>);
      pub fn answer_start(&self, result: Result<OperationCall, LinkError>);
      pub fn answer_calls(&self, result: Result<Vec<OperationCall>, LinkError>);
      pub fn answer_caps(&self, result: Result<OperationCaps, LinkError>); // read and set
      pub fn answer_follow_ups(&self, result: Result<Vec<MonitorFollowUp>, LinkError>);
      pub fn answer_on_alert(&self, result: Result<Option<MonitorFollowUp>, LinkError>);
      pub fn answer_set_on_alert(&self, result: Result<MonitorFollowUp, LinkError>);
      pub fn answer_remove_on_alert(&self, result: Result<(), LinkError>);
      /// Answers the four reads of a connect: `loaded()`'s lists and no call.
      pub fn answer_connect(&self);
      pub fn hold_answers(&self);
      pub fn release(&self);
      pub fn sent(&self) -> Vec<OpCommand>;
  }
  #[derive(Debug, Clone, PartialEq)]
  pub enum OpCommand {
      Operations, Create(NewPromptOperation), Update { id: String, new: NewPromptOperation }, Delete(String),
      Preview { id: String, target: CallTarget, repository: Option<RepoId> },
      Start { id: String, target: CallTarget, repository: Option<RepoId> },
      Calls(OperationCallsQuery), Caps, SetCaps(OperationCaps), FollowUps, OnAlert(String),
      SetOnAlert { monitor: String, on_alert: OnAlert }, RemoveOnAlert(String),
  }
  ```
  A held call never completes until `release` (a test of a time-out advances the executor's clock); a call with no answer queued and no hold answers `Err(FakeOperations::api_error(500, "internal", "no answer queued"))`.
- The link's methods are thin: each builds its owned arguments and returns the client's call. `start_call` uses the same `cmd.run` as the others; how long it is waited for is its caller's timer (Task 8), as for `create_agent_placed`.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/operations_commands.rs`):

  ```rust
  #[gpui_kit::test]
  fn a_shell_given_operation_commands_uses_them(cx: &mut TestAppContext) {
      // open_shell_options with options.operation_commands = Some(Rc::new(fake.clone())), connected:
      // services.connection.read(cx).operation_commands().is_some(), and the facade's too;
      // a call through it reaches the fake: OpCommand::Operations.
  }

  #[gpui_kit::test]
  fn a_shell_with_no_commands_and_no_link_has_none(cx: &mut TestAppContext) {
      // ShellOptions::default(): operation_commands() is None on both.
  }

  #[test]
  fn the_fake_holds_answers_until_released_and_records_what_was_sent() {
      let fake = FakeOperations::default();
      fake.hold_answers();
      drop(fake.prompt_operations());
      let target = CallTarget::Alert { alert_id: common::monitors::alert_id(1) };
      drop(fake.preview_call("op-1".into(), target.clone(), None));
      assert_eq!(fake.sent(), vec![
          OpCommand::Operations,
          OpCommand::Preview { id: "op-1".into(), target, repository: None },
      ]);
  }
  ```

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test operations_commands` (compile error: `OperationCommands` unknown).
- [ ] **Step 3: Implement** the trait and the link's impl in `link/operations.rs` (module doc as `link/monitors.rs`'s: the commands tell the model nothing; nothing here logs, since a label, a prompt and a message are text the app does not control), and the plumbing as `monitor_commands`' is. `FakeOperations` in `tests/common/operations.rs`.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): the operation commands of the link`.

---

### Task 3: The watch that reads the operations

**Files:**
- Create: `crates/app/src/views/operations_watch.rs`, `crates/app/tests/operations_watch.rs`, `crates/app/tests/operations_log.rs`
- Modify: `crates/app/src/views/mod.rs` (`pub mod operations_watch;`), `crates/app/src/shell.rs` (the `operations_watch: Entity<OperationsWatch>` field, made in `Shell::new` before the Settings pane, since Task 7 hands it to `SettingsPane::new`, and `pub fn operations_watch(&self) -> &Entity<OperationsWatch>`)
- Test: `crates/app/tests/operations_watch.rs`, `crates/app/tests/operations_log.rs`

**Interfaces:**
- Consumes: `OperationCommands` (Task 2), `Action::{OperationsReadStarted, OperationsRead, OperationsStale}` and `OperationsModel::reread_wanted` (Task 1); `crate::views::answered`; `alerts_watch::REREAD_GAP` (the same two seconds); `command_error_text`, `DAEMON_SILENT_TEXT`, `LinkError::logged`.
- Produces:
  ```rust
  /// How many calls a connect reads.
  pub const CALLS_READ: u32 = 200;

  /// Where the last read stands.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum OperationsReadState {
      Idle,
      Reading,
      /// The operations' read was refused or got no answer: the reason as a person reads it.
      Failed(String),
  }

  /// Reads the shell's operations, follow-ups, caps and calls; made by the shell.
  pub struct OperationsWatch { /* private */ }
  impl OperationsWatch {
      pub(crate) fn new(services: ShellServices, cx: &mut Context<Self>) -> Self;
      pub fn read(&self) -> &OperationsReadState;
      /// Why the caps' last read failed, as a person reads it; `None` once they are read.
      pub fn caps_failure(&self) -> Option<&str>;
      /// Reads now (`Try again`): nothing while a read is out, not connected, or with no commands.
      pub fn read_again(&mut self, cx: &mut Context<Self>);
  }
  ```
- The rules, once, here:
  - At a connect (and when the watch is made connected), the four reads at once, each given up after the command timeout: `prompt_operations()`, `monitor_follow_ups()`, `operation_caps()`, `operation_calls(OperationCallsQuery { limit: Some(CALLS_READ), ..Default::default() })`. A re-read sends the first three only. The watch numbers its reads from 1: a read begins with `Action::OperationsReadStarted(n)`, and when all answered or gave up, one `Action::OperationsRead` with `number: n` carries each list that answered `Ok` and `None` for the rest (`calls: None` on a re-read), and in `failure` the operations' failure as its state says it.
  - The state is `Failed(reason)` when the operations' read failed (refused: `command_error_text`; no answer: `DAEMON_SILENT_TEXT`), else `Idle`. The caps' failure is kept apart, the same way (`caps_failure`), for Settings' caps (Task 11); a read that answers them clears it.
  - It reads again when the model asks (`reread_wanted`), only while connected, never while a read is out, and no sooner than `REREAD_GAP` after the last read began (one timer waits it out), as `AlertsWatch::wake` does.
  - When the connection drops, the reads in flight are given up and the watch dispatches `Action::OperationsStale` (as `alerts_watch.rs`' `on_connection_dropped` gives up its reads): what the model holds stays, not current, and only the next connect's read, begun after the mark, makes it current again. A reconnect replays no event published while the app was away. While disconnected the watch reads nothing; at `Connected` its read's `read_started` clears the mark.
  - The log: `debug` "reading the prompt-based operations" with `calls` (whether the calls are read); `debug` "prompt-based operations read" with the counts of each list (`operations`, `follow_ups`, `calls`, each a number or absent); `warn` "cannot read the prompt-based operations" with `list` (`operations`, `follow_ups`, `caps` or `calls`) and `error = %e.logged()`. Nothing else.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/operations_watch.rs`; the shell opened with `FakeOperations`, connected):

  ```rust
  #[gpui_kit::test]
  fn a_connected_shell_reads_the_four_lists(cx: &mut TestAppContext) {
      // sent(), as a set: Operations, FollowUps, Caps, Calls(OperationCallsQuery { limit: Some(200), .. }).
      // After the answers: operations().known(), follow_ups_known(), caps() == Some(caps(Some(2000), Some(5))).
  }

  #[gpui_kit::test]
  fn a_failed_read_leaves_the_lists_unknown(cx: &mut TestAppContext) {
      // operations answer Err(api_error(500, "internal", "a stored prompt-based operation cannot be read")),
      // caps answer Ok: !operations().known(), caps() is Some, and the watch's read() is
      // Failed("a stored prompt-based operation cannot be read"), caps_failure() is None.
      // Then a re-read whose caps answer Err(api_error(500, "internal", "internal error")) (a store failure's fixed sentence):
      // caps_failure() == Some("internal error") and caps() is None (a list a read could not get is unknown).
  }

  #[gpui_kit::test]
  fn an_event_reads_again_once_after_the_gap(cx: &mut TestAppContext) {
      // After the connect's read, two prompt_operations_updated within one second:
      // nothing is sent until REREAD_GAP has passed since the first read began (advance the clock),
      // then exactly Operations, FollowUps and Caps once more, and no Calls.
  }

  #[gpui_kit::test]
  fn a_re_read_keeps_the_calls_held(cx: &mut TestAppContext) {
      // The connect's calls answer one call; a re-read answers its three lists: calls().len() == 1.
  }

  #[gpui_kit::test]
  fn a_dropped_connection_gives_up_the_reads(cx: &mut TestAppContext) {
      // hold_answers(); connect; drop the connection: read() is Idle, the model's lists unchanged;
      // release(): nothing is dispatched for the reads given up.
      // And from a connected, read shell: drop: operations().operations_current() is false, the lists unchanged;
      // connect again: one read of the four lists, and its answer makes operations_current() true.
  }

  #[test]
  fn the_watch_reads_and_starts_nothing_else() {
      // Reads crates/app/src/views/operations_watch.rs: no "start_call", "preview_call",
      // "set_operation_caps", "set_monitor_on_alert" or "create_prompt_operation".
  }
  ```

  And `crates/app/tests/operations_log.rs`, ONE test, its header as `monitors_log.rs`'s, listing the flows ("Flows so far: the watch's read, and a read the daemon refuses with a sentence that names a value"):

  ```rust
  #[gpui_kit::test]
  fn the_log_holds_ids_counts_and_codes_only(cx: &mut TestAppContext) {
      // The global subscriber at TRACE, as monitors_log.rs sets it. A connect whose operations' read answers
      // one operation labelled "Secret Label Triage" with prompt "Secret prompt {row.title}", and whose
      // follow-ups' read is refused with the store's fixed sentence: api_error(500, "internal", "a stored prompt-based operation cannot be read").
      // The log holds "internal" and "500"; it holds none of "Secret Label", "Secret prompt", "cannot be read".
  }
  ```

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test operations_watch --test operations_log`.
- [ ] **Step 3: Implement** `OperationsWatch` (module doc as `alerts_watch.rs`'s, saying the rules above), made in `Shell::new` before `SettingsPane::new` and held by the shell.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): the watch that reads the prompt-based operations`.

---

### Task 4: What an automatic run tells, and an agent's operation

**Files:**
- Create: `crates/app/src/call_vm.rs`, `crates/app/tests/call_vm.rs`, `crates/app/tests/operation_notices.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod call_vm;`), `crates/app/src/views/operations_watch.rs` (the tell), `crates/app/src/shell.rs` (the plugins observer also calls `operations_watch.tell_news`), `crates/app/src/agent_card_vm.rs` (`OPERATION_LABEL`, `operation_detail`), `crates/app/src/views/agents/mod.rs` (`CardSources` gains `plugins: Entity<PluginsState>`; `card_of` adds the detail), `crates/app/tests/operations_log.rs` (one more flow)
- Test: `crates/app/tests/call_vm.rs`, `crates/app/tests/operation_notices.rs`, `crates/app/tests/agents_pane.rs` (one test)

**Interfaces:**
- Consumes: `OperationsModel::{news, last_serial, known, call_of_agent}` (Task 1); `alerts_watch::TELL_WINDOW` (250 ms, the same burst window); `Notification::new().id1::<Key>(…)`/`window.push_notification` as `action_runs_watch::Push::send` uses them; `record_actions_vm::{AGENT_STARTED_TEXT, INTENT_CREATED_TEXT}`; `PluginsModel::resource`; `shown_text`.
- Produces (`crates/app/src/call_vm.rs`):
  ```rust
  /// How many automatic runs one tell posts on their own; the rest are one count.
  pub const MAX_RUN_NOTICES: usize = 3;
  pub const MORE_RUNS_TITLE: &str = "More automatic runs";
  pub const NO_REASON_TEXT: &str = "The daemon gave no reason.";

  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum CallNoticeKind { Started, NotRun, Failed }

  #[derive(Debug, Clone, PartialEq, Eq)]
  pub struct CallNotice { pub kind: CallNoticeKind, pub title: String, pub text: String }

  /// What an automatic run's end says; `None` for a call still `starting`.
  pub fn automatic_notice(call: &OperationCall) -> Option<CallNotice>;
  /// `<n> more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts.`
  pub fn more_runs_text(n: u64) -> String;
  /// What a call was given, as the agent's info says it: `<resource> <id>`, `<n> records of <resource>`, `<n> records`.
  pub fn records_text(call: &OperationCall, plugins: &PluginsModel) -> String;
  ```
  in `crates/app/src/agent_card_vm.rs`:
  ```rust
  pub const OPERATION_LABEL: &str = "Operation";
  /// `("Operation", "<label>, on <records>[, when an alert opened]")` for the call that made the agent.
  pub fn operation_detail(call: &OperationCall, plugins: &PluginsModel) -> (&'static str, String);
  ```
  in `crates/app/src/views/operations_watch.rs`:
  ```rust
  /// The text of an automatic run's notice, a `Label`, keyed by the call.
  pub fn call_notice_id(call: OperationCallId) -> ElementId;   // "operation-call-notice-<id>"
  /// The text of the one notice that counts a burst's rest.
  pub const MORE_RUNS_NOTICE_ID: &str = "operation-call-notice-more";
  impl OperationsWatch {
      /// Starts the one burst timer when the model has news not told; when it fires, tells it in `window`.
      pub(crate) fn tell_news(&mut self, window: &mut Window, cx: &mut Context<Self>);
  }
  ```
- **The tell, once, here** (as `AlertsWatch`'s, with the window's notifications in place of the status bar and the operating system): the watch keeps `told`, the last serial told. While the operations' list is not known, `told` moves to the model's last serial and nothing is told. On news above `told`, one timer of `TELL_WINDOW` starts (`cx.spawn_in(window, …)`, so it tells in the window that called it; a second call while it waits starts nothing); when it fires, the total is the last serial minus `told`, the newest `MAX_RUN_NOTICES` of the news held above `told` (the model holds at most `MAX_CALL_NEWS`) are posted each as its own notification keyed by its call (`Started` as `NotificationType::Success`, `NotRun` as `Warning`, `Failed` as `Error`), and when the total is more, one `MORE_RUNS_TITLE` notification (keyed once, so a later count replaces it) says `more_runs_text(total - MAX_RUN_NOTICES)`; then `told` moves to the last serial. Texts: `Started by an alert: <label>` with `AGENT_STARTED_TEXT` (or `INTENT_CREATED_TEXT` for the `intent` outcome); `Not run: <label>` and `Failed: <label>` with the reason, or `NO_REASON_TEXT`. The log: `debug` "automatic runs told" with `total` and `posted`, and for each posted, `debug` "an automatic run told" with `call` and `state`. Nothing else.
- **The agent's line.** `card_of` adds `operation_detail(call, plugins)` after the folder's line when `operations().call_of_agent(agent.id)` holds one. `records_text`: one record (`record_count == 1`) is `<resource> <id>` (the resource's label from the model, else its kind; the id through `shown_text`); more, all of one resource among the records the call lists, `<n> records of <resource>`; else `<n> records`. A call `started_by` an alert with `automatic: true` adds `, when an alert opened`.

- [ ] **Step 1: Write the failing tests.** `tests/common/operations.rs` gains `plugins_with_github() -> PluginsModel`, holding `tools::github_status()`; `with_records(call: OperationCall, ids: &[&str], count: u64) -> OperationCall`, records of `github`'s `issue`; and `with_mixed_resources(call: OperationCall) -> OperationCall`, three records of two resources. `crates/app/tests/call_vm.rs`:

  ```rust
  #[test]
  fn an_automatic_run_says_what_it_did() {
      let started = automatic_notice(&call(1, CallState::Started, automatic(1))).unwrap();
      assert_eq!(started.title, "Started by an alert: Triage this issue");
      assert_eq!(started.text, "It is in the Agents list.");
      let mut not_run = call(2, CallState::NotRun, automatic(2));
      not_run.reason = Some("not run: this daemon already started 50 automatic runs in the last 24 hours, the most it starts".into());
      let said = automatic_notice(&not_run).unwrap();
      assert_eq!((said.kind, said.title.as_str()), (CallNoticeKind::NotRun, "Not run: Triage this issue"));
      assert!(said.text.starts_with("not run: this daemon already started 50"));
      let mut failed = call(3, CallState::Failed, automatic(3));
      failed.reason = None;
      assert_eq!(automatic_notice(&failed).unwrap().text, NO_REASON_TEXT);
      assert_eq!(automatic_notice(&call(4, CallState::Starting, automatic(4))), None);
  }

  #[test]
  fn a_reason_is_one_clean_line() {
      let mut c = call(1, CallState::NotRun, automatic(1));
      c.reason = Some("not run:\nfirst\u{202e} second".into());
      c.label = "Tri\u{200b}age\nthis".into();
      let said = automatic_notice(&c).unwrap();
      assert!(!said.text.contains('\n') && !said.text.contains('\u{202e}'));
      assert!(!said.title.contains('\n') && !said.title.contains('\u{200b}'));
  }

  #[test]
  fn an_agent_s_info_names_its_operation_and_records() {
      let plugins = plugins_with_github();   // github's `issue`, labelled "Issues"
      let one = call(1, CallState::Started, CallStarter::Person);   // one record, id "42", of github's issue
      assert_eq!(operation_detail(&one, &plugins), ("Operation", "Triage this issue, on Issues 42".to_owned()));
      let many = with_records(call(2, CallState::Started, automatic(2)), &["1", "2", "3"], 3);
      assert_eq!(operation_detail(&many, &plugins).1, "Triage this issue, on 3 records of Issues, when an alert opened");
      let mixed = with_mixed_resources(call(3, CallState::Started, CallStarter::Person));
      assert_eq!(operation_detail(&mixed, &plugins).1, "Triage this issue, on 3 records");
      assert_eq!(more_runs_text(497), "497 more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts.");
  }
  ```

  `crates/app/tests/operation_notices.rs` (the shell opened with `FakeOperations`, connected and loaded; events through `ShellDispatcher::dispatch_all`; a notice's text read as `run_notices.rs`'s `text` helper reads one, by `call_notice_id` and `MORE_RUNS_NOTICE_ID`):

  ```rust
  #[gpui_kit::test]
  fn an_automatic_run_s_end_is_told_once(cx: &mut TestAppContext) {
      // operation_call_updated of call 1 Started automatic: after TELL_WINDOW, the notice of call 1 says
      // "It is in the Agents list."; the same event again (a new seq) posts nothing more.
  }

  #[gpui_kit::test]
  fn a_storm_tells_three_and_counts_the_rest(cx: &mut TestAppContext) {
      // 500 NotRun automatic calls in five dispatches of 100, inside TELL_WINDOW: the notices of calls 498, 499, 500
      // exist, call 497's and call 1's do not, and MORE_RUNS_NOTICE_ID says
      // "497 more automatic runs of monitors' operations ended. Look at the alerts' rows in Alerts."
  }

  #[gpui_kit::test]
  fn a_load_and_a_reconnect_tell_nothing(cx: &mut TestAppContext) {
      // The connect's calls answer three automatic NotRun calls: no notice. Drop and connect again,
      // the calls answer them again: no notice. An event replayed at a seq already seen: no notice.
  }

  #[gpui_kit::test]
  fn a_person_s_call_and_a_starting_call_tell_nothing(cx: &mut TestAppContext) {
      // Started by CallStarter::Person, NotRun by hand on an alert, and Starting automatic: no notice.
  }
  ```

  And in `crates/app/tests/agents_pane.rs`, beside the card's tests and with its `card_texts` helper:

  ```rust
  #[gpui_kit::test]
  fn the_card_of_an_operation_s_agent_names_it(cx: &mut TestAppContext) {
      // An agent, and the model holding a call whose agent_id is that agent's: hovering its row,
      // card_texts holds "Operation" and "Triage this issue, on Issues 42". Another agent's card holds no "Operation".
  }
  ```

  And in `operations_log.rs`'s one test, a step: a storm of three automatic calls whose labels are "Secret Label" and whose reasons are "not run: Secret reason": the log holds their call ids and "not_run"; it holds neither "Secret Label" nor "Secret reason".

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test call_vm --test operation_notices --test agents_pane --test operations_log`.
- [ ] **Step 3: Implement** `call_vm.rs`, the tell in the watch (its `told`, its one timer, the notifications keyed by marker types as `action_runs_watch`'s `RunNoticeKey` and `MoreDoneKey` are), the shell's call in its plugins observer (beside `runs_watch.tell_news`), and the card's line.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): automatic runs are told, and an agent names its operation`.

---

### Task 5: Which operations a place offers

**Files:**
- Create: `crates/app/src/operations_vm.rs`, `crates/app/tests/operations_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod operations_vm;`), `crates/app/src/table_vm.rs` (`sort_param` becomes `pub(crate)`)
- Test: `crates/app/tests/operations_vm.rs`

**Interfaces:**
- Consumes: `PromptOperation`, `OperationTarget`, `OperationScope`, `OperationOutcome`, `PromptOperationOrigin`, `CallTarget`; `Monitor`, `MonitorKind`, `MonitorTarget`, `Alert`; `ResourceStatus::shape`; `PluginsModel::{plugin, resource}`; `SortInfo`; `table_vm::sort_param`; `shown_text`.
- Produces:
  ```rust
  /// How many operations a place shows as buttons; the rest are in the menu.
  pub const MAX_BUTTONS: usize = 3;
  pub const MORE_OPERATIONS_LABEL: &str = "More operations";
  /// The toolbar's button that opens the editor.
  pub const NEW_OPERATION_LABEL: &str = "New prompt-based operation…";

  /// The operations of a place, split as drawn, in the daemon's order.
  #[derive(Debug, Clone, PartialEq)]
  pub struct Placed<'a> { pub buttons: Vec<&'a PromptOperation>, pub menu: Vec<&'a PromptOperation> }
  pub fn placed(operations: Vec<&PromptOperation>) -> Placed<'_>;

  /// What a call is made on, as the call sheet says it.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum CalledOn {
      Record { resource: String, id: String },
      Selection { resource: String, count: usize },
      View { resource: String },
      /// The monitor's label; `None` when the model does not hold the monitor.
      Alert { monitor: Option<String> },
  }
  /// `On <resource> <id>`, `On <n> selected records of <resource>`, `On the records of this view of <resource>`, `On this alert of <monitor>`, `On this alert`.
  pub fn on_text(on: &CalledOn) -> String;

  /// Whether `operation` applies to `resource` of `plugin`: bound to it, or to its shape.
  pub fn applies(operation: &PromptOperation, plugin: &str, resource: &ResourceStatus) -> bool;
  /// The operations of `scope` that apply to `resource` of `plugin`, in the daemon's order.
  pub fn resource_operations<'a>(operations: &'a [PromptOperation], plugin: &str, resource: &ResourceStatus, scope: OperationScope) -> Vec<&'a PromptOperation>;
  /// An alert's: an `each` monitor's alert takes `row` operations that apply to the record that alerted (by its plugin's
  /// resource, or that resource's shape); a `count` monitor's takes `dataset` operations that apply to what the monitor
  /// watches (its resource or that resource's shape; for a shape monitor, that shape's operations alone). Both outcomes.
  pub fn alert_operations<'a>(operations: &'a [PromptOperation], monitor: &Monitor, alert: &Alert, plugins: &PluginsModel) -> Vec<&'a PromptOperation>;
  /// A monitor's, for when it alerts: as `alert_operations` by the monitor's kind and target, `chat` ones only.
  pub fn follow_up_operations<'a>(operations: &'a [PromptOperation], monitor: &Monitor, plugins: &PluginsModel) -> Vec<&'a PromptOperation>;

  /// `<label>…`.
  pub fn button_label(operation: &PromptOperation) -> String;
  /// The label as shown, or its id when nothing is left of it.
  pub fn operation_name(operation: &PromptOperation) -> String;
  /// `<resource> in <plugin>`, or `Every <shape>`.
  pub fn applies_to_text(target: &OperationTarget, plugins: &PluginsModel) -> String;
  pub fn scope_text(scope: OperationScope) -> &'static str;     // "One record", "Selected records", "The records of the view"
  pub fn outcome_text(outcome: OperationOutcome) -> &'static str; // "Open a chat", "Make an intent"

  /// A table's `dataset` call: the table's own query, as `TableModel::rows_fetch` sends it.
  pub fn dataset_target(plugin: &str, resource: &str, sort: &SortInfo, filter: &Map<String, Value>) -> CallTarget;
  /// A record's or a selection's call: the ids in the table's order.
  pub fn records_target(plugin: &str, resource: &str, ids: Vec<String>) -> CallTarget;
  ```
  `dataset_target` is `CallTarget::View { plugin_id, resource, q: None, sort: Some(sort_param(sort)), filter: (!filter.is_empty()).then(|| Value::Object(filter.clone())), parent: None }`.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/operations_vm.rs`; `tests/common/operations.rs` gains `github_issue_resource() -> ResourceStatus`, `tools::github_status()`'s `issue` (labelled `Issues`, shape `ticket`), `shape_operation(id: &str, scope: OperationScope, shape: &str) -> PromptOperation`, `other_resource_operation(id: &str, scope: OperationScope) -> PromptOperation`, over `github`'s `pull_request`, `issue_monitor(id: &str, label: &str, kind: MonitorKind) -> Monitor` (a person's, on, over `github`'s `issue`, as `common::monitors::monitor` builds one over `pulls`) and `issue_alert(n: u32, monitor_id: &str, record_id: &str) -> Alert` (an open alert of that monitor whose `record` is that id of `github`'s `issue`; `common::monitors::alert` has no record); Tasks 9 and 10 use them too):

  ```rust
  #[test]
  fn a_resource_offers_its_own_and_its_shape_s_operations_of_the_scope() {
      let issue = github_issue_resource();
      let ops = vec![
          operation("own-row", OperationScope::Row),
          shape_operation("tickets", OperationScope::Row, "ticket"),
          operation("own-dataset", OperationScope::Dataset),
          other_resource_operation("pulls", OperationScope::Row),
      ];
      let ids = |v: Vec<&PromptOperation>| v.into_iter().map(|o| o.id.clone()).collect::<Vec<_>>();
      assert_eq!(ids(resource_operations(&ops, "github", &issue, OperationScope::Row)), ["own-row", "tickets"]);
      assert_eq!(ids(resource_operations(&ops, "github", &issue, OperationScope::Dataset)), ["own-dataset"]);
  }

  #[test]
  fn three_buttons_then_the_menu_in_the_daemon_s_order() {
      let ops: Vec<PromptOperation> = ["a", "b", "c", "d", "e"].iter().map(|id| operation(id, OperationScope::Dataset)).collect();
      let placed = placed(ops.iter().collect());
      assert_eq!(placed.buttons.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
      assert_eq!(placed.menu.iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["d", "e"]);
  }

  #[test]
  fn an_each_alert_offers_row_operations_and_a_count_alert_dataset_ones() {
      // issue_monitor("m1", "Stale issues", MonitorKind::Each) with issue_alert(1, "m1", "42"): own-row and tickets;
      // issue_monitor("m2", "Open issues", MonitorKind::Count) with its alert: own-dataset.
  }

  #[test]
  fn a_shape_monitor_offers_only_its_shape_s_operations() { /* a count monitor over shape "ticket": only shape dataset ones */ }

  #[test]
  fn a_monitor_lists_only_chat_operations_for_when_it_alerts() {
      // issue_monitor("m1", "Stale issues", MonitorKind::Each), with a row chat operation and a row intent operation:
      // follow_up_operations gives the chat one alone.
  }

  #[test]
  fn the_dataset_target_is_the_table_s_query() {
      let sort = SortInfo { by: "updated_at".into(), dir: "desc".into() };
      let mut filter = Map::new();
      filter.insert("state".into(), json!({"in": ["open"]}));
      assert_eq!(dataset_target("github", "issue", &sort, &filter), CallTarget::View {
          plugin_id: "github".into(), resource: "issue".into(), q: None,
          sort: Some("updated_at:desc".into()), filter: Some(json!({"state": {"in": ["open"]}})), parent: None,
      });
      assert_eq!(dataset_target("github", "issue", &sort, &Map::new()), CallTarget::View {
          plugin_id: "github".into(), resource: "issue".into(), q: None,
          sort: Some("updated_at:desc".into()), filter: None, parent: None,
      });
  }

  #[test]
  fn a_label_is_one_clean_line_and_an_empty_one_reads_as_the_id() {
      let mut op = operation("triage", OperationScope::Row);
      op.label = "Tri\u{202e}age\nthis".into();
      assert!(!button_label(&op).contains('\n') && button_label(&op).ends_with('…'));
      op.label = "\u{200b}".into();
      assert_eq!(operation_name(&op), "triage");
  }

  #[test]
  fn the_texts_of_applies_to_scope_outcome_and_on() {
      assert_eq!(applies_to_text(&OperationTarget::Shape { shape: "ticket".into() }, &plugins_with_github()), "Every ticket");
      assert_eq!(applies_to_text(&OperationTarget::Resource { plugin_id: "github".into(), resource: "issue".into() }, &plugins_with_github()), "Issues in GitHub");
      assert_eq!(scope_text(OperationScope::Selection), "Selected records");
      assert_eq!(outcome_text(OperationOutcome::Intent), "Make an intent");
      assert_eq!(on_text(&CalledOn::Selection { resource: "Issues".into(), count: 4 }), "On 4 selected records of Issues");
      assert_eq!(on_text(&CalledOn::Alert { monitor: Some("Stale issues".into()) }), "On this alert of Stale issues");
      assert_eq!(on_text(&CalledOn::Alert { monitor: None }), "On this alert");
  }
  ```

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test operations_vm`.
- [ ] **Step 3: Implement** `operations_vm.rs` (pure, no GPUI). `applies` reads the operation's `applies_to.target`: `Resource` equal to `(plugin, resource.kind)`, or `Shape` equal to `resource.shape`.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): which prompt-based operations a place offers`.

---

### Task 6: What the editor asks, checks and sends

**Files:**
- Create: `crates/app/src/operation_form_vm.rs`, `crates/app/tests/operation_form_vm.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod operation_form_vm;`), `crates/app/src/chat_vm.rs` (`program_model_menu`, `program_effort_menu`; `model_menu` and `effort_menu` call them), `crates/app/src/plugins_model.rs` (`shape_roles`)
- Test: `crates/app/tests/operation_form_vm.rs`, `crates/app/tests/chat_vm.rs` (one test)

**Interfaces:**
- Consumes: `form_vm::{FormField, FieldKind}`; `operations_vm::{applies_to_text, scope_text, outcome_text}` (Task 5); `chat_vm::{Menu, model_menu, effort_menu}` and their private `model_item`, `effort_item`; `AgentDefaults::{program, programs}`; `ProgramStatus`; `AgentProgram::{ALL, name}`; `Repo`, `view_models::repo_title`; `NewPromptOperation`, `CapSetting`, `OperationCaps`.
- Produces (`crates/app/src/operation_form_vm.rs`):
  ```rust
  pub const NEW_TITLE: &str = "New prompt-based operation";
  pub const EDIT_TITLE: &str = "Edit prompt-based operation";
  pub const KEY_LABEL: &str = "label";
  pub const KEY_PROMPT: &str = "prompt";
  pub const APPLIES_TO_LABEL: &str = "Applies to";   // and SCOPE_LABEL "Scope", OUTCOME_LABEL "Outcome",
  // REPOSITORY_LABEL "Repository", PROGRAM_LABEL "Program", MODEL_LABEL "Model", THINKING_LABEL "Thinking",
  // RECORD_CAP_LABEL "Record cap", INSERT_LABEL "Insert a field", SAVE_NEW_LABEL "Save operation",
  // SAVE_EDIT_LABEL "Save changes", CANCEL_LABEL "Cancel"
  pub const INTENT_OFF_TEXT: &str = "A monitor never runs an operation that makes an intent by itself: start it from a table or an alert's row.";
  pub const INTENT_MODEL_TEXT: &str = "An intent keeps the program only: its agent takes the program's default model and thinking level.";
  pub const CHOOSE_PROGRAM_TEXT: &str = "Choose a program to choose its model and thinking level.";
  pub const RECORD_CAP_HELP: &str = "How many records one call hands its agent at most; the call sheet says how many were left out.";
  pub const SAVE_SILENT_TEXT: &str = "The daemon did not answer in time. Look in Settings, Prompt-based operations, to see whether the operation was saved.";
  pub const NO_LIMIT_LABEL: &str = "No limit";
  pub const REPOSITORY_DEFAULT_LABEL: &str = "As the records say, else the last used";
  pub const REPOSITORY_GONE_LABEL: &str = "A repository no longer added";
  pub const RECORD_CAP_CHOICES: [u32; 8] = [100, 500, 1000, 2000, 5000, 10000, 50000, 100000];
  pub const RUN_CAP_CHOICES: [u32; 9] = [1, 2, 3, 5, 10, 20, 50, 100, 1000];

  /// What the editor holds besides its two texts.
  #[derive(Debug, Clone, PartialEq)]
  pub struct OperationDraft {
      /// The operation's id, for an edit.
      pub edit_of: Option<String>,
      /// What `Applies to` offers: the resource, then its shape when it has one; a shape operation's own shape alone.
      pub targets: Vec<OperationTarget>,
      pub applies_to: OperationAppliesTo,
      pub outcome: OperationOutcome,
      pub repository: Option<RepoId>,
      pub program: Option<AgentProgram>,
      pub model: Option<String>,
      pub effort: Option<Effort>,
      pub record_cap: CapSetting,
      /// The boxes' starting texts.
      pub label: String,
      pub prompt: String,
  }
  /// A table's: its resource, `One record`, `Open a chat`, every other choice its default, the boxes empty.
  pub fn draft_from_table(plugin: &str, resource: &ResourceStatus) -> OperationDraft;
  /// An edit of `operation` (a person's), with what it holds.
  pub fn draft_from_operation(operation: &PromptOperation, plugins: &PluginsModel) -> OperationDraft;
  /// `Label` (a line, required) and `Prompt` (an area, required).
  pub fn form_fields() -> Vec<FormField>;
  /// The insert menu: (entry text, placeholder) for the draft's target and scope.
  pub fn placeholders(draft: &OperationDraft, plugins: &PluginsModel) -> Vec<(String, String)>;
  /// Sets the program; a change of program clears the model and the thinking level.
  pub fn set_program(draft: &mut OperationDraft, program: Option<AgentProgram>);
  /// `Default (<program>)` (`Default` with no defaults read), `Claude Code`, `agy`, and `Codex` only when chosen.
  pub fn program_items(chosen: Option<AgentProgram>, defaults: Option<&AgentDefaults>) -> Vec<(Option<AgentProgram>, String)>;
  pub fn repository_items(chosen: Option<RepoId>, repos: &[Repo]) -> Vec<(Option<RepoId>, String)>;
  /// `Default (<n>)`/`Default (No limit)`/`Default`, `No limit`, the choices, and a chosen number off them.
  pub fn cap_items(chosen: CapSetting, choices: &[u32], default: Option<Option<u32>>) -> Vec<(CapSetting, String)>;
  /// What a cap setting reads as: `<n>`, `No limit`, or the default's text.
  pub fn cap_text(setting: CapSetting, default: Option<Option<u32>>) -> String;
  /// `Whatever the run cap, No limit included, the daemon on <runtime> starts at most 50 automatic runs in 24 hours, and 3 at once.`
  pub fn ceiling_text(runtime: &str) -> String;
  /// `INTENT_MODEL_TEXT` while `Make an intent` is chosen with a model or a thinking level.
  pub fn intent_note(draft: &OperationDraft) -> Option<&'static str>;
  /// The operation sent: the draft, and the label and prompt `InputForm::values` gave.
  pub fn new_operation(draft: &OperationDraft, values: &serde_json::Value) -> NewPromptOperation;
  /// `Saved the prompt-based operation <label>.`
  pub fn saved_text(label: &str) -> String;
  ```
  in `crates/app/src/chat_vm.rs`:
  ```rust
  /// `model_menu` of a program rather than an agent: what `model_menu(agent, …)` gives is
  /// `program_model_menu(agent.program, agent.model.as_deref(), …)`.
  pub fn program_model_menu(program: AgentProgram, chosen: Option<&str>, status: Option<&ProgramStatus>, defaults: Option<&AgentDefaults>) -> Option<Menu<String>>;
  pub fn program_effort_menu(program: AgentProgram, chosen: Option<Effort>, status: Option<&ProgramStatus>, defaults: Option<&AgentDefaults>) -> Option<Menu<Effort>>;
  ```
  in `crates/app/src/plugins_model.rs`:
  ```rust
  /// The roles the resources of `shape` give their fields, each once, in plugin order then field order.
  pub fn shape_roles(&self, shape: &str) -> Vec<String>;
  ```
- The placeholders: for `One record` over a resource, `Id {row.id}`, `Title {row.title}`, `Link {row.url}`, `Updated {row.updated_at}`, then each of the resource's fields `<label> {row.<key>}` in its order (the label through `shown_text`); over a shape, the four built-ins then each role `<role> {row.<role>}`; for the other scopes, `Number of records {count}` alone.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/operation_form_vm.rs`; `tests/common/operations.rs` gains `defaults_with(program: AgentProgram) -> AgentDefaults`, `repo_at(path: &str, n: u128) -> Repo` and `repo_id(n: u128) -> RepoId`):

  ```rust
  #[test]
  fn a_table_s_draft_applies_to_its_resource_or_its_shape() {
      let mut issue = github_issue_resource();
      issue.shape = Some("ticket".into());
      let draft = draft_from_table("github", &issue);
      assert_eq!(draft.targets, vec![
          OperationTarget::Resource { plugin_id: "github".into(), resource: "issue".into() },
          OperationTarget::Shape { shape: "ticket".into() },
      ]);
      assert_eq!(draft.applies_to.scope, OperationScope::Row);
      assert_eq!((draft.outcome, draft.record_cap), (OperationOutcome::Chat, CapSetting::Default));
      assert!(draft.edit_of.is_none() && draft.label.is_empty() && draft.prompt.is_empty());
  }

  #[test]
  fn an_edit_starts_from_the_operation() { /* edit_of, label, prompt, program, model, effort, record cap as the operation holds them */ }

  #[test]
  fn one_record_offers_its_fields_and_more_offer_the_count() {
      let mut draft = draft_from_table("github", &github_issue_resource());
      let entries = placeholders(&draft, &plugins_with_github());
      assert_eq!(entries[0], ("Id {row.id}".to_owned(), "{row.id}".to_owned()));
      assert!(entries.contains(&("Status {row.status}".to_owned(), "{row.status}".to_owned())));
      draft.applies_to.scope = OperationScope::Dataset;
      assert_eq!(placeholders(&draft, &plugins_with_github()), vec![("Number of records {count}".to_owned(), "{count}".to_owned())]);
  }

  #[test]
  fn a_shape_offers_its_roles() { /* a Shape target: the built-ins, then "status {row.status}" from a field whose role is status */ }

  #[test]
  fn a_change_of_program_clears_model_and_thinking() {
      let mut draft = draft_from_table("github", &github_issue_resource());
      set_program(&mut draft, Some(AgentProgram::ClaudeCode));
      draft.model = Some("opus".into());
      draft.effort = Some(Effort::High);
      set_program(&mut draft, Some(AgentProgram::ClaudeCode));
      assert_eq!(draft.model.as_deref(), Some("opus"));
      set_program(&mut draft, Some(AgentProgram::Agy));
      assert_eq!((draft.model.as_deref(), draft.effort), (None, None));
  }

  #[test]
  fn the_programs_offered_leave_codex_out_unless_named() {
      let texts = |items: Vec<(Option<AgentProgram>, String)>| items.into_iter().map(|(_, t)| t).collect::<Vec<_>>();
      assert_eq!(texts(program_items(None, None)), ["Default", "Claude Code", "agy"]);
      assert_eq!(texts(program_items(Some(AgentProgram::Codex), Some(&defaults_with(AgentProgram::Agy)))),
          ["Default (agy)", "Claude Code", "agy", "Codex"]);
  }

  #[test]
  fn the_cap_menu_says_the_default_it_reads_and_never_guesses() {
      let texts = |items: Vec<(CapSetting, String)>| items.into_iter().map(|(_, t)| t).collect::<Vec<_>>();
      assert_eq!(texts(cap_items(CapSetting::Default, &RECORD_CAP_CHOICES, None))[0], "Default");
      assert_eq!(texts(cap_items(CapSetting::Default, &RECORD_CAP_CHOICES, Some(Some(2000))))[0], "Default (2000)");
      assert_eq!(texts(cap_items(CapSetting::Default, &RECORD_CAP_CHOICES, Some(None)))[0], "Default (No limit)");
      let off_list = texts(cap_items(CapSetting::Limit(1234), &RECORD_CAP_CHOICES, None));
      assert_eq!(off_list.last().map(String::as_str), Some("1234"));
      assert_eq!(cap_text(CapSetting::NoLimit, Some(Some(5))), "No limit");
      assert_eq!(ceiling_text("Build box"), "Whatever the run cap, No limit included, the daemon on Build box starts at most 50 automatic runs in 24 hours, and 3 at once.");
  }

  #[test]
  fn a_repository_no_longer_added_is_said() {
      let items = repository_items(Some(repo_id(9)), &[repo_at("/path/to/alpha", 1)]);
      let texts: Vec<_> = items.iter().map(|(_, t)| t.as_str()).collect();
      assert_eq!(texts, ["As the records say, else the last used", "alpha", "A repository no longer added"]);
  }

  #[test]
  fn the_operation_sent_is_the_draft_and_the_two_texts() {
      let mut draft = draft_from_table("github", &github_issue_resource());
      set_program(&mut draft, Some(AgentProgram::ClaudeCode));
      draft.record_cap = CapSetting::Limit(500);
      let sent = new_operation(&draft, &json!({"label": "Triage this issue", "prompt": "Triage {row.title}"}));
      assert_eq!(sent, NewPromptOperation {
          label: "Triage this issue".into(), applies_to: draft.applies_to.clone(), prompt: "Triage {row.title}".into(),
          outcome: OperationOutcome::Chat, repository: None, program: Some(AgentProgram::ClaudeCode),
          model: None, effort: None, record_cap: CapSetting::Limit(500),
      });
  }

  #[test]
  fn an_intent_with_a_model_says_it_keeps_the_program_only() {
      let mut draft = draft_from_table("github", &github_issue_resource());
      draft.outcome = OperationOutcome::Intent;
      assert_eq!(intent_note(&draft), None);
      set_program(&mut draft, Some(AgentProgram::ClaudeCode));
      draft.effort = Some(Effort::High);
      assert_eq!(intent_note(&draft), Some(INTENT_MODEL_TEXT));
  }
  ```

  And in `crates/app/tests/chat_vm.rs`:

  ```rust
  #[test]
  fn the_composer_s_menus_are_the_program_s_menus() {
      // For an agent with a model and an effort, and the status and defaults the existing tests use:
      // model_menu(&agent, s, d) == program_model_menu(agent.program, agent.model.as_deref(), s, d), and the same for effort.
  }
  ```
  Every existing test of `model_menu` and `effort_menu` passes unchanged.

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test operation_form_vm --test chat_vm`.
- [ ] **Step 3: Implement** `operation_form_vm.rs` (pure), the two `chat_vm` functions (the bodies of `model_menu` and `effort_menu` move into them; the two old functions become one-line calls), and `PluginsModel::shape_roles`.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): what the editor of a prompt-based operation asks and sends`.

---

### Task 7: The editor's sheet, and the list in Settings

**Files:**
- Create: `crates/app/src/views/operation_sheet.rs`, `crates/app/src/views/settings/operations.rs`, `crates/app/tests/operation_sheet.rs`, `crates/app/tests/operations_settings.rs`
- Modify: `crates/app/src/views/mod.rs` (`pub mod operation_sheet;`), `crates/app/src/views/input_form.rs` (`InputForm::insert_text`), `crates/app/src/view_models.rs` (`SettingsSection::PromptOperations`: `ALL` gains it last, `title` "Prompt-based operations", `as_str` "prompt_operations", `index` 6), `crates/app/src/views/settings/mod.rs` (`mod operations;`; `SettingsPane::new(services, operations_watch: Entity<OperationsWatch>, window, cx)` builds and draws the section; `observe_child_sections` names it too), `crates/app/src/shell.rs` (hands the watch to `SettingsPane::new`), `crates/app/tests/operations_log.rs` (one more flow), and the tests that list `SettingsSection::ALL`: `crates/app/tests/view_models.rs`, `secrets_pane.rs`, `sign_ins_pane.rs`, `settings_pane.rs` (each gains the new section last); and every Settings test window grows by `OPERATIONS_SECTION_ROOM` (600 px), the repository's rule for a Settings part (`sandbox_settings.rs`' `SANDBOX_PART_ROOM`): `settings_pane.rs` (its `Setup`'s 1200 × 4200, the card test's 4400 and the rail test's 3900), `agent_defaults.rs` (4300 and 4200), `common/sandbox_part.rs` (4200), `secrets_pane.rs` and `sign_ins_pane.rs` (their `TALL`), `secrets_log.rs`, `sign_ins_log.rs`, `hosts_log.rs`, `isolation_log.rs` and `settings_clone.rs` (one each), and, where they show Settings, `meta_repo.rs`, `rail.rs` (two), `feedback_rail.rs` and `common/page.rs`, and `app_root.rs`' resize to 1200 × 4400 before it clicks in Sign-ins. Each window's comment names the new section's room too, and `settings_pane.rs`' "Limits, the last and tallest" becomes "Prompt-based operations, the last".
- Test: `crates/app/tests/operation_sheet.rs`, `crates/app/tests/operations_settings.rs`

**Interfaces:**
- Consumes: `operation_form_vm` (Task 6), `operations_vm::{applies_to_text, scope_text, outcome_text, operation_name}` (Task 5), `OperationCommands::{create_prompt_operation, update_prompt_operation, delete_prompt_operation}` (Task 2), `Action::{OperationUpserted, OperationRemoved, OperationsStale}` (Task 1), `OperationsWatch::{read, read_again}` (Task 3); `InputForm::{with_entries, values, show_problems, focus_first}`; `CommandSlot`, `CommandMap`; `question::{ask, Question}`; `overlay::{open_dialog, dropdown_menu}`; `chat_vm::{program_model_menu, program_effort_menu}`; the monitor sheet as the model of a sheet that saves.
- Produces:
  ```rust
  // crates/app/src/views/operation_sheet.rs
  pub const OPERATION_SHEET_ID: &str = "operation-sheet";
  pub const OPERATION_SHEET_TITLE_ID: &str = "operation-sheet-title";
  /// The menus' buttons, each labelled by its choice.
  pub const OP_APPLIES_TO_ID: &str = "operation-applies-to";
  pub const OP_SCOPE_ID: &str = "operation-scope";
  pub const OP_OUTCOME_ID: &str = "operation-outcome";
  pub const OP_REPOSITORY_ID: &str = "operation-repository";
  pub const OP_PROGRAM_ID: &str = "operation-program";
  pub const OP_MODEL_ID: &str = "operation-model";
  pub const OP_THINKING_ID: &str = "operation-thinking";
  pub const OP_RECORD_CAP_ID: &str = "operation-record-cap";
  pub const OP_INSERT_ID: &str = "operation-insert";
  /// INTENT_OFF_TEXT, INTENT_MODEL_TEXT, CHOOSE_PROGRAM_TEXT and RECORD_CAP_HELP, each a line of its own.
  pub const OP_INTENT_OFF_ID: &str = "operation-intent-off";
  pub const OP_INTENT_NOTE_ID: &str = "operation-intent-note";
  pub const OP_PROGRAM_HELP_ID: &str = "operation-program-help";
  pub const OP_RECORD_CAP_HELP_ID: &str = "operation-record-cap-help";
  /// A refusal's sentence, or what no answer says.
  pub const OP_SAID_ID: &str = "operation-said";
  pub const OP_SAVE_ID: &str = "operation-save";
  pub const OP_CANCEL_ID: &str = "operation-cancel";
  /// Entry `index` of menu `menu` (one of the ids above).
  pub fn op_choice_id(menu: &str, index: usize) -> ElementId;
  pub fn open(services: ShellServices, draft: OperationDraft, window: &mut Window, cx: &mut App);

  // crates/app/src/views/input_form.rs
  impl InputForm {
      /// Puts `text` at the caret of field `key`'s box (a line or an area) and moves the caret after it;
      /// nothing for a field with no box.
      pub fn insert_text(&mut self, key: &str, text: &str, window: &mut Window, cx: &mut Context<Self>);
  }

  // crates/app/src/views/settings/operations.rs
  pub const OPERATIONS_LINE_ID: &str = "operations-line";
  /// None, not connected, loading, or unreadable (with Try again).
  pub const OPERATIONS_NOTE_ID: &str = "operations-note";
  pub const OPERATIONS_TRY_AGAIN_ID: &str = "operations-try-again";
  pub fn operation_row_id(id: &str) -> ElementId;      // a group named by the row's lines
  pub fn operation_edit_id(id: &str) -> ElementId;
  pub fn operation_delete_id(id: &str) -> ElementId;
  pub fn operation_failure_id(id: &str) -> ElementId;
  pub const OPERATION_DELETE_TITLE_ID: &str = "operation-delete-title";
  pub const OPERATION_DELETE_TEXT_ID: &str = "operation-delete-text";
  pub const OPERATION_DELETE_CANCEL_ID: &str = "operation-delete-cancel";
  pub const OPERATION_DELETE_CONFIRM_ID: &str = "operation-delete-confirm";
  pub(super) struct OperationsSection { /* services, the watch, CommandMap<String> of deletes, the failures by id */ }
  impl OperationsSection {
      pub(super) fn new(services: ShellServices, watch: Entity<OperationsWatch>, cx: &mut Context<Self>) -> Self;
  }
  ```
  `InputForm::insert_text` calls the kit's `insert` of the box's state (`InputState` or `TextareaState`, both `gpui_base`'s `InputBaseState::insert`, which puts the text at the caret and moves the caret after it).
- **The sheet's rules** (the monitor sheet's, `views/monitor_sheet.rs`): the first box (`Label`) has the focus when the sheet opens, once; Enter saves nothing and an outside click closes nothing; Escape and `Cancel` close it, except while a save is out (then `Cancel` is off and Escape does nothing). **Save checks first** (`InputForm::values`: every problem under its field, nothing sent), then one create (or, for an edit, one update) goes out with the command timeout, Save off while it is out. The answer closes the sheet, is dispatched (`Action::OperationUpserted`) and said in the status bar (`saved_text`). A refusal stays in the sheet as the daemon gave it (`command_error_text`, at `OP_SAID_ID`), every box and menu as it was. A create that got no answer says `SAVE_SILENT_TEXT`, stays open, dispatches `OperationsStale`, and its Save stays off for good; an update may be sent again. The draws: `Applies to` (its choices `applies_to_text` of the draft's `targets`; a change keeps the scope and clears nothing typed), `Scope`, `Prompt` with `Insert a field` (the entries of `placeholders`; a press calls `insert_text(KEY_PROMPT, placeholder)`), `Outcome` with `INTENT_OFF_TEXT` under it always and `intent_note` when it says one, `Repository`, `Program` (with `CHOOSE_PROGRAM_TEXT` while none is chosen), `Model` and `Thinking` only while a program is chosen and the program's menu is `Some`, `Record cap` with `RECORD_CAP_HELP`. The models and thinking levels come from `services.intents`' programs status and agent defaults, as the composer's do; the record cap's default from `operations().caps()`.
- **The section's rules.** Its first line names the runtime (`<runtime>` as the Global Constraints say). While `operations().known()`, one row per operation in the daemon's order: the label, `<applies to> · <scope> · <outcome>`, `Yours` or `From <plugin>` (the plugin's name from the model, else its id); a person's own has `Edit…` (opens the sheet with `draft_from_operation`) and `Delete…` (asks first, `question::ask` with `confirm_ignores_enter: true`; then one delete per row at a time, its failure on the row; the answer dispatches `OperationRemoved`; no answer says the delete's silent sentence on the row and dispatches `OperationsStale`). Not known: `NOT_CONNECTED_TEXT` while not connected or with no operation commands (as the Alerts entry says with no commands); `Prompt-based operations could not be read: <reason>` with `Try again` (`OperationsWatch::read_again`) only while the watch's state is `Failed(reason)`; else `LOADING_TEXT`. Known and empty: `No prompt-based operations yet.`. Never "none" while not known.

- [ ] **Step 1: Write the failing tests.** `crates/app/tests/operation_sheet.rs` (the shell connected and loaded with `FakeOperations`; the sheet opened by `operation_sheet::open(services, draft_from_table("github", &issue), window, cx)`):

  ```rust
  #[gpui_kit::test]
  fn a_table_s_sheet_opens_with_its_resource_and_fields(cx: &mut TestAppContext) {
      // OP_APPLIES_TO_ID reads "Issues in GitHub"; the Label box has the focus; the insert menu lists "Title {row.title}".
  }

  #[gpui_kit::test]
  fn save_checks_first_and_sends_one_create(cx: &mut TestAppContext) {
      // Save with both boxes empty: form_problem_id("label") says "Label is required.", nothing sent.
      // Type a label and a prompt, Save twice quickly: sent() holds exactly one Create(NewPromptOperation { label, prompt, .. }).
      // The answer closes the sheet, the model holds the operation, the status bar says "Saved the prompt-based operation Triage this issue."
  }

  #[gpui_kit::test]
  fn a_refusal_stays_in_the_sheet_as_the_daemon_said_it(cx: &mut TestAppContext) {
      // answer_operation(Err(api_error(400, "invalid_operation", "the prompt names {count}, but an operation on one record has no count"))):
      // OP_SAID_ID says that sentence; the boxes still hold what was typed; Save is on.
  }

  #[gpui_kit::test]
  fn a_create_that_got_no_answer_never_creates_twice(cx: &mut TestAppContext) {
      // hold_answers(); Save; advance past the command timeout: OP_SAID_ID says SAVE_SILENT_TEXT, Save is off,
      // a press sends nothing more, and the model's operations are marked stale.
  }

  #[gpui_kit::test]
  fn insert_a_field_puts_the_placeholder_at_the_caret(cx: &mut TestAppContext) {
      // Type "Look at " in the prompt, choose "Title {row.title}": the prompt holds "Look at {row.title}".
      // Scope "The records of the view": the menu holds "Number of records {count}" alone.
  }

  #[gpui_kit::test]
  fn the_outcome_says_a_monitor_never_makes_an_intent(cx: &mut TestAppContext) {
      // OP_INTENT_OFF_ID says INTENT_OFF_TEXT with either outcome; no element offers to turn automatic intents on.
      // Make an intent, Program Claude Code, Thinking High: OP_INTENT_NOTE_ID says INTENT_MODEL_TEXT.
  }

  #[gpui_kit::test]
  fn model_and_thinking_wait_for_a_program(cx: &mut TestAppContext) {
      // No program: OP_MODEL_ID and OP_THINKING_ID are not drawn, OP_PROGRAM_HELP_ID says CHOOSE_PROGRAM_TEXT.
      // Claude Code (its status lists models and efforts): both drawn with the composer's items.
  }

  #[gpui_kit::test]
  fn enter_saves_nothing_and_a_save_out_cannot_be_closed(cx: &mut TestAppContext) {
      // Enter in the Label box: nothing sent. hold_answers(); Save; Escape: the sheet is still open; Cancel is off.
  }
  ```

  `crates/app/tests/operations_settings.rs`. It opens the shell with `open_shell_options(cx, ShellOptions { operation_commands: Some(…FakeOperations), intent_commands: Some(…), .. }, (1200., 4800.))` (the Settings windows' 4200 and `OPERATIONS_SECTION_ROOM`; its tests leave the agent defaults unread, as `settings_pane.rs`' `Setup` does, and a test that loads them starts from `agent_defaults.rs`' 4300 instead), reveals Settings through the rail's Settings entry as `sign_ins_pane.rs`' `reveal` does, and expands the section. It holds the room:

  ```rust
  /// The height every Settings test window gives the Prompt-based operations section beyond what it gave
  /// before. A section taller than this pushes a control out of some window: grow this and every Settings
  /// test window by the same height.
  const OPERATIONS_SECTION_ROOM: f32 = 600.;

  #[gpui_kit::test]
  fn the_section_fits_the_room_the_settings_windows_give_it(cx: &mut TestAppContext) {
      // Two operations, a person's with a refused delete's line on its row and a plugin's: the height of
      // section_id(SettingsSection::PromptOperations) is at most OPERATIONS_SECTION_ROOM, as sandbox_settings.rs checks its part.
  }
  #[gpui_kit::test]
  fn the_list_shows_a_person_s_with_edit_and_a_plugin_s_without(cx: &mut TestAppContext) {
      // operation("triage", Row) and plugin_operation("github", "summarize", Dataset): two rows in that order;
      // the first says "Issues in GitHub · One record · Open a chat" and "Yours", with Edit… and Delete…;
      // the second says "From GitHub", and operation_edit_id / operation_delete_id of it are not drawn.
  }

  #[gpui_kit::test]
  fn the_list_never_says_none_while_it_is_not_known(cx: &mut TestAppContext) {
      // Not connected: OPERATIONS_NOTE_ID says "Not connected to the daemon". hold_answers(); connect: "Loading…".
      // A shell connected with no operation commands (as settings_pane.rs' Setup opens it) says "Not connected to the daemon" too.
      // The read refused: "Prompt-based operations could not be read: …" with Try again, which reads again.
      // Answered with none: "No prompt-based operations yet.".
  }

  #[gpui_kit::test]
  fn delete_asks_first_and_a_refusal_is_said_on_the_row(cx: &mut TestAppContext) {
      // Delete… opens the question (its title and text as the Texts table says, with the runtime's name);
      // Cancel sends nothing; Delete sends Delete("triage"); answer_delete(Err(api_error(409, "operation_in_use",
      // "a monitor runs this operation when it alerts: take it off that monitor first"))): operation_failure_id("triage") says it.
  }

  #[gpui_kit::test]
  fn edit_opens_the_sheet_with_the_operation(cx: &mut TestAppContext) {
      // Edit…: OPERATION_SHEET_TITLE_ID says "Edit prompt-based operation"; Save changes sends Update { id: "triage", .. }.
  }
  ```

  And in `operations_log.rs`'s one test, a step: a create of an operation labelled "Secret Label" with prompt "Secret prompt {count}" and scope One record, refused with the daemon's own sentence, which quotes the prompt: api_error(400, "invalid_operation", "the prompt names {count}, but an operation on one record has no count"): the log holds "invalid_operation" and "400", and none of "Secret Label", "Secret prompt", "names {count}". Then a delete of operation `secret-op` refused with api_error(409, "operation_in_use", "a monitor runs this operation when it alerts: take it off that monitor first"): the log holds "secret-op" and "operation_in_use", and not "take it off".

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test operation_sheet --test operations_settings --test operations_log`.
- [ ] **Step 3: Implement** the sheet (module doc saying its rules, as `monitor_sheet.rs`'s does), `insert_text`, the new `SettingsSection` and its section, and the four existing tests' lists. The log: the sheet logs `debug` "an operation's sheet opens" with `edit` (whether an edit); a save `debug` with the operation's id once answered; a refusal `warn` with status and code only; the section logs a delete's id and a refusal's status and code.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): the editor of a prompt-based operation, and the list in Settings`.

---

### Task 8: The call sheet

**Files:**
- Create: `crates/app/src/views/call_sheet.rs`, `crates/app/tests/call_sheet.rs`
- Modify: `crates/app/src/views/mod.rs` (`pub mod call_sheet;`), `crates/app/src/call_vm.rs` (the preview's lines, the message's lines, Start's wait and silent sentences), `crates/app/tests/call_vm.rs`, `crates/app/tests/operations_log.rs` (one more flow)
- Test: `crates/app/tests/call_sheet.rs`, `crates/app/tests/call_vm.rs`

**Interfaces:**
- Consumes: `OperationCommands::{preview_call, start_call}` (Task 2); `OperationsModel::{known, operations_current, reading, failure, operation}` and `Action::OperationsStale` (Task 1); `operations_vm::{CalledOn, on_text, operation_name}` (Task 5); `CallPreview`, `CallTarget`, `OperationCall`; `view_models::{create_wait_placed, repo_title, command_error_text, NOT_CONNECTED_TEXT}`; `record_actions_vm::{AGENT_STARTED_TITLE, AGENT_STARTED_TEXT, INTENT_CREATED_TITLE, INTENT_CREATED_TEXT}`; `smithagents_core::text::{keep_lines, hidden}`; `ShellCommandHost::track` (`services.command_host`) as `run_sheet.rs` keeps an approval's wait; `keys::without_enter`; `record_sheet.rs`'s focus rules and its virtual `list` of entries; `Action::OpenTab`; `ChromeState::open_intent`.
- Produces (`crates/app/src/call_vm.rs`, beside Task 4's):
  ```rust
  pub const MESSAGE_LABEL: &str = "Message";
  pub const START_LABEL: &str = "Start";
  pub const READ_AGAIN_TEXT: &str = "The records are read again when you press Start.";
  pub const FILE_TEXT: &str = "The records go in a file the agent reads; the message says where.";
  pub const HIDDEN_MESSAGE_TEXT: &str = "This message holds a character that cannot be shown, so it cannot be started from here.";
  pub const OPERATION_CHANGED_TEXT: &str = "The operation changed after this message was composed. Press Try again to read the new message.";
  pub const OPERATION_GONE_TEXT: &str = "This operation is no longer listed, so it cannot be started.";
  /// `The message could not be composed: <reason>`.
  pub fn preview_failed_text(reason: &str) -> String;
  /// `Runs in <repository>.`, or `Runs in a repository the daemon chose.` for one `repos` does not hold.
  pub fn repository_line(repository: RepoId, repos: &[Repo]) -> String;
  /// `1 record goes to the agent.`, `<n> records go to the agent.`, `No record goes to the agent.`
  pub fn records_line(preview: &CallPreview) -> String;
  /// `<n> more are left out; the message says why.` when `left_out` is more than 0.
  pub fn left_out_line(preview: &CallPreview) -> Option<String>;
  /// What Start does, on `runtime`.
  pub fn start_text(outcome: OperationOutcome, runtime: &str) -> String;
  /// The message as drawn, in this order: each tab becomes four spaces, then `keep_lines`, then one entry per line
  /// (`keep_lines` alone would turn a tab into one space).
  pub fn message_lines(message: &str) -> Vec<String>;
  /// Whether the message holds a hidden character other than `\n`, `\r` and `\t`: `hidden(c) && !matches!(c, '\n' | '\r' | '\t')`,
  /// the daemon's own rule for a prompt.
  pub fn message_hidden(message: &str) -> bool;
  /// How long Start is waited for: a create's wait for `chat`, the command timeout for `intent`.
  pub fn start_wait(outcome: OperationOutcome, defaults: Option<&AgentDefaults>, command_timeout: Duration) -> Duration;
  pub fn start_silent_text(outcome: OperationOutcome) -> &'static str;
  /// `Could not start <label>`.
  pub fn start_failed_title(label: &str) -> String;
  ```
  (`crates/app/src/views/call_sheet.rs`):
  ```rust
  pub const CALL_SHEET_ID: &str = "call-sheet";
  pub const CALL_SHEET_TITLE_ID: &str = "call-sheet-title";
  pub const CALL_ON_ID: &str = "call-on";
  pub const CALL_REPOSITORY_ID: &str = "call-repository";
  pub const CALL_RECORDS_ID: &str = "call-records";
  pub const CALL_LEFT_OUT_ID: &str = "call-left-out";
  pub const CALL_FILE_ID: &str = "call-file";
  pub const CALL_START_TEXT_ID: &str = "call-start-text";
  pub const CALL_READ_AGAIN_ID: &str = "call-read-again";
  /// The message's box: a virtual list of its lines, which takes Up, Down, Page Up, Page Down, Home and End.
  pub const CALL_MESSAGE_ID: &str = "call-message";
  pub const CALL_HIDDEN_ID: &str = "call-hidden";
  /// Loading, a refusal's sentence, a Start's refusal, or what no answer says.
  pub const CALL_SAID_ID: &str = "call-said";
  pub const CALL_TRY_AGAIN_ID: &str = "call-try-again";
  pub const CALL_START_ID: &str = "call-start";
  pub const CALL_CANCEL_ID: &str = "call-cancel";
  /// The text of a notification, after the sheet closed.
  pub const CALL_NOTICE_ID: &str = "call-notice";
  /// Line `n` of the message, a `Label`.
  pub fn message_line_id(n: usize) -> ElementId;

  /// A call as its button was drawn.
  #[derive(Clone)]
  pub struct CallRequest {
      pub operation: PromptOperation,
      pub target: CallTarget,
      pub on: CalledOn,
      /// Called once when a Start answers with a call, the sheet open or closed (the selection bar clears its marks).
      pub on_started: Option<Rc<dyn Fn(&mut App)>>,
  }
  pub fn open(services: ShellServices, request: CallRequest, window: &mut Window, cx: &mut App);
  /// Opens agent `agent`'s chat once the agents domain holds it (now, if it does); given up when the
  /// connection drops. Kept on `services.command_host`, so it outlives the sheet.
  pub(crate) fn open_when_known(services: &ShellServices, agent: AgentId, cx: &mut App);
  ```
- **The sheet's rules, once, here** (write them as its module doc):
  - It opens on one preview: `preview_call(operation.id, target, None)`, given up after the command timeout; `LOADING_TEXT` while it is out; a refusal or no answer says `preview_failed_text` with `Try again` (one preview at a time). The preview's answer is kept with the request it answered: Start sends exactly that request's `operation.id` and `target`, and `Some(preview.repository)`.
  - It draws the title (`operation_name`), `on_text`, then, once answered, `repository_line`, `records_line`, `left_out_line`, `FILE_TEXT` when `records_in_file`, `start_text` (with `<runtime>`), `READ_AGAIN_TEXT` for every target (every Start gathers its records again, one record's too), then `Message` and every line of `message_lines` in a virtual list as tall as 45% of the window (the record sheet's rule: in a window too short, the list gives up what the rest needs, so the buttons stay in the dialog). Nothing of the message is cut.
  - **Start is offered** only while: the preview answered, `message_hidden` is false (else `HIDDEN_MESSAGE_TEXT` at `CALL_HIDDEN_ID`), the shell is connected with operation commands, the model knows the operations, they are current (`operations_current()`), the model holds the request's operation as it was when the preview was read, no Start is out, and no Start went unanswered before. It acts on a click, or on Space once the person moved the focus to it: `without_enter` stops Enter on it. Its press checks these conditions again, as the buttons' presses check theirs, and sends nothing when one no longer holds (the model may have changed since the frame was drawn).
  - **The sheet follows the operation.** It observes the plugins domain, and `CALL_SAID_ID` says the first of these that holds, Start withheld for each: not connected, `NOT_CONNECTED_TEXT`; the list not known while a read is out (`reading()`), `LOADING_TEXT`; the list not known after a failed read, `Prompt-based operations could not be read: <reason>` (`failure()`) with `Try again`, which dispatches `Action::OperationsStale`, so the watch reads again as Task 3 has it read when the model asks (no sooner than `REREAD_GAP`); the list known but not current (an event, a plugin's `moves_operations` update or a drop of the connection marked it, and no read begun after the mark has answered), `LOADING_TEXT`; the model no longer holds that id, `OPERATION_GONE_TEXT`, for good; the model's operation of that id differs from the one previewed, `OPERATION_CHANGED_TEXT` with `Try again`, which reads the preview again for the operation as the model holds it now (the title follows it). An edit in this app is answered at once (`OperationUpserted`); another client's edit or a plugin's new version reaches the model only through the re-read, so between the event and that answer Start waits.
  - **Keys.** `Cancel` has the focus when the sheet opens, and only then. Enter (the dialog's `Confirm`) and Escape close the sheet and do nothing else; an outside click closes nothing. When the control that has the keyboard is no longer drawn (the preview's answer replaces `Try again`), the keyboard goes to the sheet itself (`on_focus_lost` and `focus_lost_restore_target`, as `record_sheet.rs`), so Escape and Tab never stop working.
  - **Start's wait** is `start_wait(operation.outcome, agent defaults, command timeout)`, kept on `services.command_host` (`ShellCommandHost::track`) with the connection's drop as its end, so the sheet may be closed while it waits (`Cancel` stays on; it closes the sheet, never the call). At the answer: with the sheet still open, a call made calls `on_started` once, closes the sheet and opens what it made (`chat`: `open_when_known(agent_id)`; `intent`: `ChromeState::open_intent(intent_id)`); a refusal is said in the sheet (`command_error_text`) and Start is offered again (nothing was started); no answer says `start_silent_text` in the sheet and Start is never offered again. With the sheet closed: a call made calls `on_started` once, and a notification in the window (`CALL_NOTICE_ID`) says `AGENT_STARTED_TITLE`/`AGENT_STARTED_TEXT`, `INTENT_CREATED_TITLE`/`INTENT_CREATED_TEXT`, `start_failed_title(label)` with the refusal's sentence, or `start_failed_title(label)` with `start_silent_text`; nothing opens by itself.
  - The log: `debug` "a call sheet opens" with `operation` (its id) and the target's kind (`records` with a count, `view`, `alert`); "a call's message previewed" with `records`, `left_out`, `in_file`, `lines`; "a call started" with `call`, `agent` or `intent`; `warn` with status and code for a refusal, and "the daemon did not answer a call's start in time". Never the message, a label, a record's id or a reason.

- [ ] **Step 1: Write the failing tests.** `tests/common/operations.rs` gains `preview(records: u64, left_out: u64, in_file: bool) -> CallPreview`, repository `repo_id(1)`, and `container_defaults() -> AgentDefaults`, isolation default `Container`. In `crates/app/tests/call_vm.rs`:

  ```rust
  #[test]
  fn the_preview_s_lines() {
      let mut p = preview(3, 0, false);   // three records, none left out, in the message
      assert_eq!(records_line(&p), "3 records go to the agent.");
      assert_eq!(left_out_line(&p), None);
      p.records = 1; p.left_out = 1997;
      assert_eq!(records_line(&p), "1 record goes to the agent.");
      assert_eq!(left_out_line(&p).as_deref(), Some("1997 more are left out; the message says why."));
      assert_eq!(repository_line(repo_id(9), &[]), "Runs in a repository the daemon chose.");
      assert_eq!(start_text(OperationOutcome::Intent, "Build box"), "Start makes a new intent on Build box, seeded with this message.");
  }

  #[test]
  fn the_message_is_drawn_line_by_line_and_a_hidden_character_is_found() {
      assert_eq!(message_lines("a\r\nb\tc\u{2028}d"), vec!["a", "b    c", "d"]);
      assert!(!message_hidden("line one\n\tline two"));
      assert!(!message_hidden("one\r\ntwo"));
      assert!(message_hidden("look\u{202e}here"));
      assert!(message_hidden("zero\u{200b}width"));
  }

  #[test]
  fn start_waits_as_a_create_does() {
      let t = Duration::from_secs(10);
      assert_eq!(start_wait(OperationOutcome::Intent, Some(&container_defaults()), t), t);
      assert_eq!(start_wait(OperationOutcome::Chat, Some(&container_defaults()), t), CONTAINER_COMMAND_TIMEOUT.max(t));
      assert_eq!(start_wait(OperationOutcome::Chat, None, t), t);
  }
  ```

  `crates/app/tests/call_sheet.rs` (the shell connected and loaded with `FakeOperations`; the sheet opened by `call_sheet::open` with `CallRequest { operation: operation("triage", Row), target: records_target("github", "issue", vec!["42".into()]), on: CalledOn::Record { resource: "Issues".into(), id: "42".into() }, on_started: None }`):

  ```rust
  #[gpui_kit::test]
  fn no_start_before_the_preview_answers(cx: &mut TestAppContext) {
      // hold_answers(): CALL_SAID_ID says "Loading…", CALL_START_ID is disabled. Release with a refusal:
      // "The message could not be composed: …" and Try again, Start still disabled; Try again sends a second Preview.
  }

  #[gpui_kit::test]
  fn start_sends_the_target_and_repository_previewed(cx: &mut TestAppContext) {
      // The preview answers repository repo_id(1): Start sends exactly
      // OpCommand::Start { id: "triage", target: <the request's target>, repository: Some(repo_id(1)) }.
  }

  #[gpui_kit::test]
  fn start_is_sent_once_and_never_by_enter(cx: &mut TestAppContext) {
      // hold_answers(). Enter with the focus on Cancel closes the sheet and sends nothing (open it again).
      // Tab to Start, Enter: nothing sent, the sheet stays. Space: one Start. A second press: still one.
  }

  #[gpui_kit::test]
  fn a_silent_start_never_offers_start_again(cx: &mut TestAppContext) {
      // hold_answers(); Start; advance past start_wait: CALL_SAID_ID says the chat's silent sentence; Start is disabled for good.
  }

  #[gpui_kit::test]
  fn a_refusal_is_said_and_start_is_offered_again(cx: &mut TestAppContext) {
      // answer_start(Err(api_error(409, "no_repository", "there is no repository to run this in: the operation names none, the records name no repository added to this daemon, and none was used before"))):
      // CALL_SAID_ID says it; Start is on.
  }

  #[gpui_kit::test]
  fn a_started_chat_opens_once_its_agent_is_known(cx: &mut TestAppContext) {
      // answer_start(Ok(call with agent_id A)): the sheet closes; no tab yet; then an agent_created event of A:
      // A's tab opens and is selected. And the other order: agent_created first, then the answer: the tab opens at once.
  }

  #[gpui_kit::test]
  fn a_started_intent_opens_the_intent(cx: &mut TestAppContext) {
      // An `intent` operation; answer_start(Ok(call with intent_id I)): ChromeEvent::OpenIntent(I) is emitted.
  }

  #[gpui_kit::test]
  fn a_sheet_closed_while_start_waits_tells_the_answer(cx: &mut TestAppContext) {
      // hold_answers(); Start; Cancel: the sheet closes, nothing more is sent; release with Ok(call):
      // CALL_NOTICE_ID says "It is in the Agents list."; no tab opens by itself.
  }

  #[gpui_kit::test]
  fn a_one_record_sheet_says_the_records_are_read_again(cx: &mut TestAppContext) {
      // The sheet of the one-record request above: CALL_READ_AGAIN_ID says READ_AGAIN_TEXT.
  }

  #[gpui_kit::test]
  fn a_reconnect_withholds_start_until_the_connect_read_answers(cx: &mut TestAppContext) {
      // Preview answered, Start on. Drop the connection: CALL_SAID_ID says "Not connected to the daemon", Start disabled.
      // hold_answers(); connect: Start is disabled and CALL_SAID_ID says "Loading…". release(): Start is on.
  }

  #[gpui_kit::test]
  fn a_sheet_opened_on_a_stale_list_waits_for_the_read(cx: &mut TestAppContext) {
      // An event prompt_operations_updated, then the sheet opens (the buttons need known() only); the preview answers:
      // Start is disabled and CALL_SAID_ID says "Loading…" until the re-read answers, then Start is on.
  }

  #[gpui_kit::test]
  fn a_monitor_s_change_leaves_start_on(cx: &mut TestAppContext) {
      // Preview answered, Start on. An event monitor_updated, and an automatic call's end: Start stays on
      // (the follow-ups are read again; the operations stay current).
  }

  #[gpui_kit::test]
  fn an_event_withholds_start_until_the_list_is_read_again(cx: &mut TestAppContext) {
      // Preview answered, Start on. An event prompt_operations_updated: Start is disabled and CALL_SAID_ID says "Loading…".
      // Advance past REREAD_GAP; the re-read answers the same operation: Start is on again.
  }

  #[gpui_kit::test]
  fn a_read_begun_before_the_event_never_offers_start(cx: &mut TestAppContext) {
      // Preview answered. hold_answers(); a first event, then past REREAD_GAP a re-read is out; a second event while it is out:
      // release that read with the old operation: Start stays disabled ("Loading…"). The read the second event asked for
      // (past REREAD_GAP) answers: Start is on.
  }

  #[gpui_kit::test]
  fn a_failed_re_read_says_why_and_reads_again(cx: &mut TestAppContext) {
      // Preview answered; an event; the re-read's operations answer Err(api_error(500, "internal", "a stored prompt-based operation cannot be read")):
      // CALL_SAID_ID says "Prompt-based operations could not be read: a stored prompt-based operation cannot be read" with CALL_TRY_AGAIN_ID;
      // Start disabled. Try again: past REREAD_GAP the watch sends Operations again; its answer offers Start.
  }

  #[gpui_kit::test]
  fn an_edited_operation_withholds_start_until_read_again(cx: &mut TestAppContext) {
      // Preview answered; dispatch OperationUpserted of "triage" with a new prompt: Start is disabled, CALL_SAID_ID says
      // OPERATION_CHANGED_TEXT; Try again sends a second Preview, whose answer offers Start again.
      // Then OperationRemoved("triage"): Start is disabled and CALL_SAID_ID says OPERATION_GONE_TEXT.
  }

  #[gpui_kit::test]
  fn a_hidden_character_withholds_start(cx: &mut TestAppContext) {
      // The preview's message holds "\u{202e}": CALL_HIDDEN_ID says HIDDEN_MESSAGE_TEXT; Start is disabled.
  }

  #[gpui_kit::test]
  fn a_long_message_is_drawn_whole(cx: &mut TestAppContext) {
      // A message of 5000 lines: the list holds 5000 entries; End scrolls the box until message_line_id(4999)
      // is drawn with "line 5000"; Cancel is still within the dialog's bounds.
  }

  #[gpui_kit::test]
  fn escape_closes_and_the_keyboard_is_never_lost(cx: &mut TestAppContext) {
      // Focus Try again, then the preview answers (Try again is no longer drawn): Escape still closes the sheet.
  }

  #[test]
  fn only_the_call_sheet_starts_a_call() {
      // Every file under crates/app/src: "start_call(" appears in link/operations.rs (the trait and the impl)
      // and views/call_sheet.rs only. And no file this plan adds names "approve".
  }
  ```

  And in `operations_log.rs`'s one test, a step: a sheet whose message is "Secret message" over record "secret-id" of an operation labelled "Secret Label", previewed and started (answered with call id C and agent id A): the log holds C and A and "records"; it holds none of "Secret message", "secret-id", "Secret Label".

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test call_vm --test call_sheet --test operations_log`.
- [ ] **Step 3: Implement** the `call_vm` additions and the sheet (`CallRequest` holds an `Rc` callback, so it derives `Clone` only) (`SHEET_WIDTH` from `run_sheet.rs`; `.overlay_closable(false)`, `.close_button(false)`; its build functions split under about 100 lines each), and `open_when_known` (an observer of `services.agents` and a subscription to the connection, both moved into one task kept on `services.command_host`, as `run_sheet.rs` keeps `conn_sub`).
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): the call sheet of a prompt-based operation`.

---

### Task 9: The buttons on a table, a record and an alert's row

**Files:**
- Create: `crates/app/src/views/operation_buttons.rs`, `crates/app/src/views/record_pane/operations.rs`, `crates/app/tests/operation_buttons.rs`
- Modify: `crates/app/src/views/mod.rs` (`pub mod operation_buttons;`), `crates/app/src/views/tool_view.rs` (the toolbar, the selection bar, `offer_marks`, `New prompt-based operation…`), `crates/app/src/views/record_pane.rs` (`mod operations;`, the row under the plugin actions' row, `RECORD_OPERATIONS_ID`), `crates/app/src/views/alerts/buttons.rs` (`alert_buttons` draws an alert's operations, with or without its mute), `crates/app/src/actions_vm.rs` (`SELECTION_FULL_TEXT`'s words and `selection_count_text`'s at 50)
- Test: `crates/app/tests/operation_buttons.rs`, `crates/app/tests/actions_vm.rs` (the two sentences), `crates/app/tests/selection_bar.rs` (the count's literal at 50)

**Interfaces:**
- Consumes: `operations_vm::{resource_operations, alert_operations, placed, button_label, dataset_target, records_target, CalledOn, MORE_OPERATIONS_LABEL, NEW_OPERATION_LABEL}` (Task 5); `call_sheet::{open, CallRequest}` (Task 8); `operation_sheet::open` and `draft_from_table` (Tasks 6 and 7); `ToolTable::{plugin, view, filter, query_sort, marked, clear_marks, set_marks_offered}`; `tool_view.rs`' `press_selection` (its drawn-ids check) and its focus before a sheet; `record_pane/plugin_actions.rs`' `sync_action_focus`; `selection_actions`; `overlay::dropdown_menu`; `PluginsModel::resource`; `SelectedRecord`; `MonitorsModel::monitor`.
- Produces:
  ```rust
  // crates/app/src/views/operation_buttons.rs
  /// Where a button is drawn.
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum Place { Toolbar, Selection, Record, Alert(AlertId) }
  /// An operation's button in `place`: "operation-<place>-<id>" (an alert's place names its id).
  pub fn operation_button_id(place: Place, operation: &str) -> ElementId;
  /// The `More operations` menu's button in `place`, and its entries.
  pub fn more_operations_id(place: Place) -> ElementId;
  pub fn more_operation_entry_id(place: Place, operation: &str) -> ElementId;
  /// Keeps one `FocusHandle` per operation button drawn in a place, as `record_pane/plugin_actions.rs`'
  /// `sync_action_focus` keeps a plugin action's: made outside `render`, pruned to the ids drawn.
  pub(crate) fn sync_operation_focus(ids: &[String], focus: &mut HashMap<String, FocusHandle>, cx: &mut App);
  /// The buttons of `placed.buttons` (each tracking its kept handle), then the menu of `placed.menu` when it has
  /// any, each press handing its operation's id and the handle of the button pressed (the menu's button's for an
  /// entry) to `press`; all disabled while `disabled`.
  pub(crate) fn operation_buttons(
      place: Place,
      placed: Placed<'_>,
      disabled: bool,
      focus: &HashMap<String, FocusHandle>,
      press: Rc<dyn Fn(&str, &FocusHandle, &mut Window, &mut App)>,
  ) -> Vec<AnyElement>;

  // crates/app/src/views/tool_view.rs
  pub const NEW_OPERATION_ID: &str = "tool-new-operation";
  // crates/app/src/views/record_pane.rs
  pub const RECORD_OPERATIONS_ID: &str = "record-operations";
  ```
- The rules, once, here:
  - **Offered** only while the shell is connected, has operation commands and `operations().known()`, and the model holds the place's resource. The toolbar: the plugin's actions as today, then the `dataset` operations (`placed`), then `Save this filter as a monitor…`, then `New prompt-based operation…` (same conditions as Save this filter, with operation commands instead of monitor commands). The selection bar: the count, the selection actions, the `selection` operations, Clear. The Record panel: a row of its own under the plugin actions' row with the `row` operations of the record's plugin and resource. An alert's row: the alert's operations (`alert_operations`) after its mute, drawn even while its monitor is muted (that mute covers telling, not acting).
  - **The marks** are offered while the view's resource has a selection action or a `selection` operation (`offer_marks`). The full selection's sentence becomes `A selection takes at most 50 records. Clear some to select another.`, and the bar's count at 50 `<n> selected, the most a selection takes` (`selection_count_text`).
  - **A press focuses its button first** (its kept handle, as `tool_view.rs` focuses an action's button before its sheet opens), so the keyboard comes back to the button when the sheet closes.
  - **The selection bar's press compares the marks drawn**, as `press_selection` does: it is handed the ids drawn, and when `table.marked()` now differs from them, or the operation no longer applies to the view's resource as a `selection` one, it opens nothing and logs `debug` "the marks or the operations changed since the button was drawn; nothing started".
  - **A call clears the marks.** The selection bar's request carries `on_started`, which clears the table's marks (a `WeakEntity` of the table; nothing when it is gone), as a plugin action's start clears them once its runs exist. A Start refused or unanswered, or a sheet cancelled, keeps them.
  - **A press acts on what is there at the press**: it finds the operation by id in the model and checks it still applies to the place (else it does nothing and logs `debug` "an operation's button was pressed after it was no longer offered"); then it builds the `CallRequest` and opens the call sheet. The toolbar's target is `dataset_target(table.plugin(), &table.view().resource, table.query_sort(), table.filter())` and `CalledOn::View`; the selection bar's is `records_target` of `table.marked()`'s ids in the table's order and `CalledOn::Selection` (an empty selection opens nothing); the Record panel's is `records_target` of the shown record's id and `CalledOn::Record` (its id through `shown_text`); an alert's is `CallTarget::Alert { alert_id }` and `CalledOn::Alert { monitor }` (the monitor's label, or `None` when the model lacks the monitor, which reads `On this alert`).
  - `New prompt-based operation…` opens `operation_sheet::open(services, draft_from_table(plugin, resource))` with the model's resource.

- [ ] **Step 1: Write the failing tests** (`crates/app/tests/operation_buttons.rs`; the github tool open in the bottom pane as `selection_bar.rs` opens it, with `FakeTools` and `FakeOperations`, connected and loaded):

  ```rust
  #[gpui_kit::test]
  fn the_toolbar_offers_dataset_operations_then_new_operation(cx: &mut TestAppContext) {
      // Operations: own-dataset (Dataset), own-row (Row). TOOL_ACTIONS_ID holds, in order, the plugin's action buttons,
      // operation_button_id(Toolbar, "own-dataset") labelled "Triage own-dataset…", SAVE_AS_MONITOR_ID, NEW_OPERATION_ID
      // labelled "New prompt-based operation…"; no button of own-row.
  }

  #[gpui_kit::test]
  fn four_operations_give_three_buttons_and_a_menu(cx: &mut TestAppContext) {
      // Four Dataset operations: three buttons; more_operations_id(Toolbar) labelled "More operations" whose menu
      // holds the fourth's entry.
  }

  #[gpui_kit::test]
  fn marks_are_offered_for_a_selection_operation_alone(cx: &mut TestAppContext) {
      // A plugin with no selection action and one Selection operation: the table's marks are offered; marking
      // two rows shows the bar with operation_button_id(Selection, …). Taking the operation away (a read without it)
      // takes the marks away.
  }

  #[gpui_kit::test]
  fn a_dataset_call_takes_the_table_s_query(cx: &mut TestAppContext) {
      // Set a filter chip; then press the toolbar's operation: the call sheet's Preview is sent with
      // target == dataset_target("github", "issue", <the sort>, <the filter>) and its sort and filter are those of the
      // last rows read: FakeTools::items_params()'s last PluginItemsParams' sort and filter.
  }

  #[gpui_kit::test]
  fn a_selection_call_takes_the_marks_in_the_table_s_order(cx: &mut TestAppContext) {
      // Mark rows 3 then 1: Preview's target is Records { ids: [row 1's id, row 3's id] }; the sheet says "On 2 selected records of Issues".
  }

  #[gpui_kit::test]
  fn a_call_on_a_selection_clears_the_marks(cx: &mut TestAppContext) {
      // Mark two rows; press the Selection operation; the preview answers; Start answered with Err(api_error(409, "no_repository", …)):
      // both rows are still marked. Start again, answered Ok(call): no row is marked and the bar is gone.
  }

  #[gpui_kit::test]
  fn a_selection_press_after_the_marks_changed_opens_nothing(cx: &mut TestAppContext) {
      // Mark rows 1 and 2 and draw; unmark row 2 before the press is handled: no Preview is sent and no sheet opens.
  }

  #[gpui_kit::test]
  fn the_keyboard_comes_back_to_the_button(cx: &mut TestAppContext) {
      // Press operation_button_id(Toolbar, "own-dataset"): the call sheet opens; Escape closes it; the button's kept handle is focused.
  }

  #[gpui_kit::test]
  fn the_record_panel_offers_row_operations(cx: &mut TestAppContext) {
      // Select a row: RECORD_OPERATIONS_ID holds operation_button_id(Record, "own-row"); its press previews
      // Records { ids: [that record's id] }.
  }

  #[gpui_kit::test]
  fn an_alert_s_row_offers_its_operations_even_while_its_monitor_is_muted(cx: &mut TestAppContext) {
      // issue_monitor("m1", "Stale issues", MonitorKind::Each), muted, with issue_alert(1, "m1", "42") open: its row has no Mute and has
      // operation_button_id(Alert(id), "own-row"); its press previews CallTarget::Alert { alert_id }.
  }

  #[gpui_kit::test]
  fn no_button_while_the_operations_are_not_known(cx: &mut TestAppContext) {
      // The operations' read refused: no operation button in any place; New prompt-based operation… is still offered.
  }

  #[gpui_kit::test]
  fn new_prompt_based_operation_opens_the_editor_with_the_table_s_resource(cx: &mut TestAppContext) {
      // Press NEW_OPERATION_ID: OPERATION_SHEET_TITLE_ID says "New prompt-based operation", OP_APPLIES_TO_ID "Issues in GitHub".
  }

  #[gpui_kit::test]
  fn a_press_after_the_operation_went_does_nothing(cx: &mut TestAppContext) {
      // Draw, then the model loses the operation (a read without it) before the press is handled: no Preview is sent.
  }
  ```
  And in `crates/app/tests/actions_vm.rs`, the assertion that reads `SELECTION_FULL_TEXT` now expects `"A selection takes at most 50 records. Clear some to select another."` and `the_selection_bars_words` expects `selection_count_text(50) == "50 selected, the most a selection takes"`; in `selection_bar.rs` the count's literal at 50 becomes `"50 selected, the most a selection takes"` (its full-selection check reads the constant).

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test operation_buttons`.
- [ ] **Step 3: Implement** `operation_buttons.rs` (each button an outline small `Button`, as `tool_view.rs` draws an action's; the menu a `dropdown_menu` whose entries are `menu_entry`-style rows named by their text), the four places, and the sentence. Keep `tool_view.rs`'s functions under about 100 lines: the operations' part of the toolbar and of the selection bar are functions of their own.
- [ ] **Step 4: Run** `cargo test -p smithagents-app` (the existing `selection_bar.rs`, `record_plugin_actions.rs` and `alerts_actions.rs` pass unchanged), fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): prompt-based operations on tables, records and alerts`.

---

### Task 10: A monitor's operation, and what an alert's operation did

**Files:**
- Create: `crates/app/src/on_alert_vm.rs`, `crates/app/src/views/on_alert_sheet.rs`, `crates/app/tests/on_alert_vm.rs`, `crates/app/tests/on_alert_sheet.rs`
- Modify: `crates/app/src/lib.rs` (`pub mod on_alert_vm;`), `crates/app/src/views/mod.rs` (`pub mod on_alert_sheet;`), `crates/app/src/views/alerts.rs` (`monitor_row` draws the follow-up's lines, `alert_row` the alert's line; the ids below), `crates/app/src/views/alerts/buttons.rs` (`monitor_buttons` gains `When it alerts…`), `crates/app/src/views/operations_watch.rs` (it observes `services.intents`), `crates/app/tests/operations_log.rs` (one more flow)
- Test: `crates/app/tests/on_alert_vm.rs`, `crates/app/tests/on_alert_sheet.rs`, `crates/app/tests/alerts_pane.rs` (three tests beside the rows' tests)

**Interfaces:**
- Consumes: `OperationCommands::{monitor_on_alert, set_monitor_on_alert, remove_monitor_on_alert}` (Task 2); `Action::{FollowUpSet, FollowUpRemoved, FollowUpsStale}` and `OperationsModel::{follow_ups_known, follow_up, operation, caps, newest_call_of_alert}` (Task 1); `operations_vm::{follow_up_operations, operation_name}` (Task 5); `operation_form_vm::{cap_items, cap_text, ceiling_text, RUN_CAP_CHOICES, NO_LIMIT_LABEL}` (Task 6); `MonitorsModel::monitor`; `alerts.rs`'s `named_line`; `command_error_text`, `LOADING_TEXT`, `NOT_CONNECTED_TEXT`; `record_sheet.rs`'s focus rules; `overlay::{open_dialog, dropdown_menu}`; `ChromeState::set_status`.
- Produces (`crates/app/src/on_alert_vm.rs`):
  ```rust
  pub const WHEN_IT_ALERTS_LABEL: &str = "When it alerts…";
  pub const OPERATION_LABEL: &str = "Operation";
  pub const RUN_CAP_LABEL: &str = "Run cap";
  pub const NO_OPERATION_LABEL: &str = "None";
  pub const SAVE_LABEL: &str = "Save";
  pub const ON_ALERT_TEXT: &str = "The operation runs once for each alert this monitor raises, with no call sheet first, and you are told what it started.";
  pub const CONTAINER_TEXT: &str = "An operation that opens a chat runs by itself only while the runtime's new agents work in a container, or in a sandbox as worktree agents.";
  pub const NO_INTENT_TEXT: &str = "An operation that makes an intent is not listed: a monitor never makes an intent by itself.";
  pub const UNLISTED_TEXT: &str = "A prompt-based operation this app does not list";
  pub const ON_ALERT_SILENT_TEXT: &str = "The daemon did not answer in time. Look at the monitor's row in Alerts to see whether it changed.";
  /// `When <monitor> alerts`.
  pub fn sheet_title(monitor: &str) -> String;
  /// `What this monitor runs could not be read: <reason>`.
  pub fn unread_text(reason: &str) -> String;
  /// `Saved what <monitor> runs when it alerts.`
  pub fn saved_text(monitor: &str) -> String;
  /// `<monitor> runs no operation when it alerts now.`
  pub fn removed_text(monitor: &str) -> String;
  /// A monitor row's lines: `When it alerts: <label>` (or `When it alerts: a prompt-based operation this app does not list`),
  /// `Run cap: <cap>. Automatic runs in the last 24 hours: <k>.`, then the note when there is one.
  pub fn follow_up_lines(follow_up: &MonitorFollowUp, operations: &OperationsModel) -> Vec<String>;
  /// An alert's line from the newest call started from it: `Operation <label>: starting.`, `…: started an agent.`,
  /// `…: made an intent.`, `…: <reason>`, or with no reason `…: not run.` / `…: failed.`
  pub fn alert_line(call: &OperationCall) -> String;
  /// The `Operation` menu: `None`, the operations offered, then the one `chosen` when it is none of them: its label
  /// when the model holds it (`held`, an `intent` one set through the API among them), checked and offered only as
  /// it is; `UNLISTED_TEXT` when the model does not hold it.
  pub fn operation_items(chosen: Option<&str>, offered: &[&PromptOperation], held: Option<&PromptOperation>) -> Vec<(Option<String>, String)>;
  /// What Save sends, from what the sheet read and what is chosen now.
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum OnAlertChange { Set(OnAlert), Remove, Nothing }
  pub fn change(read: Option<&OnAlert>, chosen: Option<&str>, run_cap: CapSetting) -> OnAlertChange;
  ```
  (`crates/app/src/views/on_alert_sheet.rs`):
  ```rust
  pub const ON_ALERT_SHEET_ID: &str = "on-alert-sheet";
  pub const ON_ALERT_TITLE_ID: &str = "on-alert-title";
  /// ON_ALERT_TEXT, CONTAINER_TEXT, the ceiling's sentence and NO_INTENT_TEXT, each a line of its own.
  pub const ON_ALERT_TEXT_ID: &str = "on-alert-text";
  pub const ON_ALERT_CONTAINER_ID: &str = "on-alert-container";
  pub const ON_ALERT_CEILING_ID: &str = "on-alert-ceiling";
  pub const ON_ALERT_NO_INTENT_ID: &str = "on-alert-no-intent";
  pub const ON_ALERT_OPERATION_ID: &str = "on-alert-operation";
  pub const ON_ALERT_RUN_CAP_ID: &str = "on-alert-run-cap";
  /// Entry `index` of the menu `menu` (one of the two ids above).
  pub fn on_alert_choice_id(menu: &str, index: usize) -> ElementId;
  /// Loading, the read's failure, a refusal's sentence, or what no answer says.
  pub const ON_ALERT_SAID_ID: &str = "on-alert-said";
  pub const ON_ALERT_TRY_AGAIN_ID: &str = "on-alert-try-again";
  pub const ON_ALERT_SAVE_ID: &str = "on-alert-save";
  pub const ON_ALERT_CANCEL_ID: &str = "on-alert-cancel";
  pub fn open(services: ShellServices, monitor_id: String, window: &mut Window, cx: &mut App);
  ```
  in `crates/app/src/views/alerts.rs`:
  ```rust
  pub fn monitor_on_alert_id(id: &str) -> ElementId;          // the `When it alerts…` button
  pub fn monitor_follow_up_line_id(id: &str, n: usize) -> ElementId;
  pub fn alert_operation_line_id(id: AlertId) -> ElementId;
  ```
- The rules, once, here (the sheet's module doc says them):
  - **`When it alerts…`** is on every monitor's row, a person's and a plugin's, on or off, muted or not, while the shell is connected, has operation commands and `operations().known()`. It opens the sheet of that monitor; nothing when the model no longer holds the monitor.
  - **The sheet reads first.** It sends `monitor_on_alert(monitor_id)` when it opens, given up after the command timeout; `LOADING_TEXT` while it is out. Until it answers, both menus and Save are off. A refusal or no answer says `unread_text(reason)` (no answer: `DAEMON_SILENT_TEXT`) with `Try again`, and nothing can be saved: what the monitor runs is never written over unread. `Ok(None)` chooses `None` and dispatches `Action::FollowUpRemoved(monitor_id)`; `Ok(Some(f))` chooses `f.on_alert` and dispatches `Action::FollowUpSet(f)`, so the row shows the count and the note as read now (the daemon publishes no event when they change).
  - **What it lists.** `Operation`: `None`, then `follow_up_operations(operations, monitor, plugins)` by `operation_name`, then the operation read when it is none of those: its label when the model holds it (an `intent` operation set through the API, whose note says it will not run), else `UNLISTED_TEXT` (`operation_items`). `Run cap`: `cap_items(chosen, &RUN_CAP_CHOICES, caps.map(|c| c.run_cap))`; off while `None` is chosen. The lines: `sheet_title`, `ON_ALERT_TEXT`, `CONTAINER_TEXT`, `ceiling_text(<runtime>)`, `NO_INTENT_TEXT`.
  - **Save** is on once read, while `change(read, chosen, run_cap)` is not `Nothing`, and no save is out. `Set(on_alert)` sends `set_monitor_on_alert`; its answer is dispatched (`Action::FollowUpSet`), closes the sheet and says `saved_text(<monitor>)` in the status bar. `Remove` sends `remove_monitor_on_alert`; its answer dispatches `Action::FollowUpRemoved(monitor_id)`, closes the sheet and says `removed_text(<monitor>)`. A refusal stays in the sheet as the daemon gave it (`command_error_text`), the choices as they were. No answer says `ON_ALERT_SILENT_TEXT`, dispatches `FollowUpsStale` (the operations are not touched, so an open call sheet keeps its Start) and leaves Save on (both commands may be sent again: a second one changes nothing more).
  - **Keys** (the monitor sheet's and the record sheet's): `Cancel` has the focus when the sheet opens, and only then; Enter saves nothing; an outside click closes nothing; Escape and `Cancel` close it, except while a save is out (then `Cancel` is off and Escape does nothing). When the control that has the keyboard is no longer drawn (the read's answer replaces `Try again`), the keyboard goes to the sheet itself.
  - **A change of the agent defaults reads the follow-ups again.** A follow-up's note follows the runtime's agent defaults, and the daemon publishes nothing when they change. The watch observes `services.intents`; when `agent_defaults()` goes from one record to a different one (a change answered in Settings, never the first read), it dispatches `Action::FollowUpsStale`, which leaves the operations current.
  - **The monitor's row** draws `follow_up_lines` (each a `named_line` by `monitor_follow_up_line_id`) after its notes while `follow_ups_known()` and the model holds a follow-up for it; nothing while the follow-ups are not known, and nothing when it has none. **An alert's row** draws `alert_line` of `newest_call_of_alert(alert.id)` (a `named_line` by `alert_operation_line_id`) under its `open for` line when the model holds one. The rows' names (`accessible_label`) do not change.
  - The log: `debug` "a monitor's operation sheet opens" with `monitor` (its id); "a monitor's operation read" with `set` (whether it has one); "a monitor's operation saved" with `monitor` and `operation` (ids), or "taken off" with `monitor`; `warn` with status and code for a refusal, and "the daemon did not answer a monitor's operation in time". Never a label, a note or a reason.

- [ ] **Step 1: Write the failing tests.** `tests/common/operations.rs` gains `loaded_with(operations: Vec<PromptOperation>, caps: OperationCaps) -> OperationsModel` (loaded, no follow-up, no call) (it uses Task 5's `issue_monitor` and `issue_alert`). `crates/app/tests/on_alert_vm.rs`:

  ```rust
  #[test]
  fn a_monitor_s_lines_say_what_it_runs_and_how_often() {
      let mut model = loaded_with(vec![operation("triage", OperationScope::Row)], caps(Some(2000), Some(5)));
      let mut f = follow_up("m1", "triage");
      f.runs_last_day = 3;
      assert_eq!(follow_up_lines(&f, &model), vec![
          "When it alerts: Triage triage".to_owned(),
          "Run cap: Default (5). Automatic runs in the last 24 hours: 3.".to_owned(),
      ]);
      f.on_alert.run_cap = CapSetting::NoLimit;
      f.note = Some("an automatic run of this operation will not run: it starts an agent only in a container, or in a sandbox as a worktree agent".into());
      let lines = follow_up_lines(&f, &model);
      assert_eq!(lines[1], "Run cap: No limit. Automatic runs in the last 24 hours: 3.");
      assert_eq!(lines[2], "an automatic run of this operation will not run: it starts an agent only in a container, or in a sandbox as a worktree agent");
      model.remove_operation("triage");
      assert_eq!(follow_up_lines(&f, &model)[0], "When it alerts: a prompt-based operation this app does not list");
  }

  #[test]
  fn the_run_cap_line_never_guesses_a_default() {
      let mut model = loaded_with(vec![operation("triage", OperationScope::Row)], caps(Some(2000), Some(5)));
      // A re-read whose caps' read failed:
      model.load(OperationsRead { number: 2, operations: Some(vec![operation("triage", OperationScope::Row)]), follow_ups: Some(vec![]), caps: None, calls: None, failure: None });
      assert_eq!(follow_up_lines(&follow_up("m1", "triage"), &model)[1], "Run cap: Default. Automatic runs in the last 24 hours: 0.");
  }

  #[test]
  fn an_alert_s_line_says_what_its_operation_did() {
      assert_eq!(alert_line(&call(1, CallState::Starting, automatic(1))), "Operation Triage this issue: starting.");
      assert_eq!(alert_line(&call(1, CallState::Started, automatic(1))), "Operation Triage this issue: started an agent.");
      let mut intent = call(2, CallState::Started, by_hand_on(1));
      intent.agent_id = None;
      intent.intent_id = Some(IntentId::new());
      assert_eq!(alert_line(&intent), "Operation Triage this issue: made an intent.");
      let mut not_run = call(3, CallState::NotRun, automatic(1));
      not_run.reason = Some("not run: this monitor's operation reached its run cap of 5 in the last 24 hours".into());
      assert_eq!(alert_line(&not_run), "Operation Triage this issue: not run: this monitor's operation reached its run cap of 5 in the last 24 hours");
      not_run.reason = None;
      assert_eq!(alert_line(&not_run), "Operation Triage this issue: not run.");
  }

  #[test]
  fn the_menu_keeps_an_operation_it_does_not_list() {
      let ops = [operation("triage", OperationScope::Row)];
      let offered: Vec<&PromptOperation> = ops.iter().collect();
      let texts = |items: Vec<(Option<String>, String)>| items.into_iter().map(|(_, t)| t).collect::<Vec<_>>();
      assert_eq!(texts(operation_items(None, &offered, None)), ["None", "Triage triage"]);
      assert_eq!(texts(operation_items(Some("gone"), &offered, None)), ["None", "Triage triage", "A prompt-based operation this app does not list"]);
      let mut make = operation("make", OperationScope::Row);
      make.outcome = OperationOutcome::Intent;
      assert_eq!(texts(operation_items(Some("make"), &offered, Some(&make))), ["None", "Triage triage", "Triage make"]);
  }

  #[test]
  fn save_sends_only_what_changed() {
      let read = OnAlert { operation_id: "triage".into(), run_cap: CapSetting::Default };
      assert_eq!(change(Some(&read), Some("triage"), CapSetting::Default), OnAlertChange::Nothing);
      assert_eq!(change(Some(&read), Some("triage"), CapSetting::Limit(10)),
          OnAlertChange::Set(OnAlert { operation_id: "triage".into(), run_cap: CapSetting::Limit(10) }));
      assert_eq!(change(Some(&read), None, CapSetting::Default), OnAlertChange::Remove);
      assert_eq!(change(None, None, CapSetting::Default), OnAlertChange::Nothing);
  }
  ```

  `crates/app/tests/on_alert_sheet.rs` (the shell connected and loaded with `FakeOperations`, `FakeMonitors` holding `issue_monitor("m1", "Stale issues", MonitorKind::Each)` and a plugin's monitor `p1` (the same with `origin: MonitorOrigin::Plugin { plugin_id: "github" }`); the Alerts entry open; operations `triage` (row, chat), `make` (row, intent) and `sum` (dataset, chat)):

  ```rust
  #[gpui_kit::test]
  fn the_sheet_lists_chat_operations_that_apply_and_says_why(cx: &mut TestAppContext) {
      // Press monitor_on_alert_id("m1"); answer_on_alert(Ok(None)): ON_ALERT_TITLE_ID says "When Stale issues alerts";
      // the Operation menu holds "None" and "Triage triage" only; ON_ALERT_NO_INTENT_ID says NO_INTENT_TEXT;
      // ON_ALERT_CEILING_ID says the ceiling's sentence with the runtime's name; no element offers to turn automatic intents on.
  }

  #[gpui_kit::test]
  fn an_unread_follow_up_is_never_written_over(cx: &mut TestAppContext) {
      // hold_answers(); press When it alerts…: ON_ALERT_SAID_ID says "Loading…"; both menus and Save are disabled.
      // Release with Err(api_error(500, "internal", "internal error")): "What this monitor runs could not be read: internal error" and Try again;
      // Save still disabled; sent() holds no SetOnAlert and no RemoveOnAlert. Try again answers Ok(Some(follow_up("m1", "triage"))):
      // the Operation menu's button reads "Triage triage" and Save is disabled until a choice changes.
  }

  #[gpui_kit::test]
  fn save_sets_and_none_takes_it_off(cx: &mut TestAppContext) {
      // Read Ok(None); choose triage, Run cap 10; Save: sent() holds
      // SetOnAlert { monitor: "m1", on_alert: OnAlert { operation_id: "triage", run_cap: CapSetting::Limit(10) } };
      // the answer closes the sheet, follow_up("m1") is held, the status bar says "Saved what Stale issues runs when it alerts."
      // Open again, read Ok(Some(…)); choose None; Save: RemoveOnAlert("m1"); the model holds no follow-up for m1;
      // the status bar says "Stale issues runs no operation when it alerts now."
  }

  #[gpui_kit::test]
  fn a_refusal_stays_in_the_sheet(cx: &mut TestAppContext) {
      // Read Ok(None); choose triage; Save answered
      // Err(api_error(400, "invalid_on_alert", "an each monitor runs an operation on one record")):
      // ON_ALERT_SAID_ID says it; the choices are as they were; Save is on.
  }

  #[gpui_kit::test]
  fn a_silent_save_says_to_look_and_reads_the_follow_ups_again(cx: &mut TestAppContext) {
      // hold_answers(); Save; advance past the command timeout: ON_ALERT_SAID_ID says ON_ALERT_SILENT_TEXT; Save is on;
      // Escape was ignored while the save was out; the follow-ups are re-read within REREAD_GAP, and
      // operations().operations_current() stays true throughout (FollowUpsStale, not OperationsStale).
  }

  #[gpui_kit::test]
  fn a_plugin_s_monitor_takes_an_operation_too(cx: &mut TestAppContext) {
      // monitor_on_alert_id("p1") is drawn though p1 has no Edit…; its sheet opens and saves as m1's does.
  }

  #[gpui_kit::test]
  fn the_sheet_s_read_brings_the_row_up_to_date(cx: &mut TestAppContext) {
      // The model holds follow_up("m1", "triage") with runs_last_day 4; the sheet's read answers it with runs_last_day 1:
      // the row's line 1 says "… Automatic runs in the last 24 hours: 1." The next sheet's read answers Ok(None): the row has no follow-up line.
  }

  #[gpui_kit::test]
  fn an_intent_operation_set_through_the_api_shows_its_label(cx: &mut TestAppContext) {
      // The read answers follow_up("m1", "make") (make is an intent operation the model holds): the Operation menu's
      // button reads "Triage make" and the menu's entries are "None", "Triage triage", "Triage make"; UNLISTED_TEXT is not drawn.
  }

  #[gpui_kit::test]
  fn a_change_of_the_agent_defaults_reads_the_follow_ups_again(cx: &mut TestAppContext) {
      // Connected and read; then the intents model's agent defaults change to another record (as a change answered in
      // Settings stores it): past REREAD_GAP the watch sends FollowUps again, and operations().operations_current() stays
      // true throughout. The first load of the defaults sends nothing.
  }
  ```

  And in `crates/app/tests/alerts_pane.rs`:

  ```rust
  #[gpui_kit::test]
  fn a_monitor_s_row_says_what_it_runs(cx: &mut TestAppContext) {
      // follow_up("m1", "triage") with runs_last_day 2 and caps run 5: monitor_follow_up_line_id("m1", 0) says
      // "When it alerts: Triage triage"; line 1 says "Run cap: Default (5). Automatic runs in the last 24 hours: 2."
  }

  #[gpui_kit::test]
  fn nothing_is_said_of_a_monitor_s_operation_while_it_is_not_known(cx: &mut TestAppContext) {
      // The follow-ups' read refused: no monitor_follow_up_line_id("m1", 0); When it alerts… is still drawn.
  }

  #[gpui_kit::test]
  fn an_alert_s_row_says_what_its_operation_did(cx: &mut TestAppContext) {
      // An operation_call_updated of a NotRun automatic call from alert A with reason "not run: …":
      // alert_operation_line_id(A) says "Operation Triage this issue: not run: …".
  }
  ```

  And in `operations_log.rs`'s one test, a step: a monitor `m1` labelled "Secret Monitor" set to run an operation labelled "Secret Label", whose follow-up note is "Secret note": the log holds "m1" and the operation's id; it holds none of "Secret Monitor", "Secret Label", "Secret note".

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test on_alert_vm --test on_alert_sheet --test alerts_pane --test operations_log`.
- [ ] **Step 3: Implement** `on_alert_vm.rs` (pure), the sheet (`SHEET_WIDTH` from `run_sheet.rs`; `.overlay_closable(false)`, `.close_button(false)`, `.on_ok(|_, _, _| false)` so Enter saves nothing, and an `on_cancel` that answers `false` while a save is out so Escape closes nothing then, as `monitor_sheet.rs` does), the button, the lines, and the watch's observer of `services.intents`.
- [ ] **Step 4: Run** `cargo test -p smithagents-app` (the existing `alerts_pane.rs` and `alerts_actions.rs` tests pass unchanged), fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): a monitor's prompt-based operation, and what an alert's operation did`.

---

### Task 11: The caps' defaults in Settings

**Files:**
- Create: `crates/app/src/views/settings/operation_caps.rs`, `crates/app/tests/operation_caps.rs`
- Modify: `crates/app/src/views/settings/mod.rs` (`mod operation_caps;`, the group made in `SettingsPane::new` beside `IsolationGroup`, with the watch and the window it was given, its ids re-exported as the other groups' are), `crates/app/src/views/settings/agent_defaults.rs` (`AgentDefaultsSection::new` takes `caps: Entity<OperationCapsGroup>`, observes it, and draws it right after the queue limit's help line), `crates/app/src/operation_form_vm.rs` (the two help texts, `default_cap_items`, `default_cap_text`, `caps_unread_text`), every Settings test window (Task 7's list, and `operations_settings.rs`), grown by `OPERATION_CAPS_ROOM`
- Test: `crates/app/tests/operation_caps.rs`, `crates/app/tests/operation_form_vm.rs` (one test)

**Interfaces:**
- Consumes: `OperationsModel::caps` and `Action::{OperationCapsSet, OperationsStale}` (Task 1); `OperationCommands::{operation_caps, set_operation_caps}` (Task 2); `OperationsWatch::{read, caps_failure, read_again}` (Task 3); `operation_form_vm::{RECORD_CAP_CHOICES, RUN_CAP_CHOICES, NO_LIMIT_LABEL, RECORD_CAP_LABEL, ceiling_text}` (Task 6); `on_alert_vm::RUN_CAP_LABEL` (Task 10); `agent_defaults::{UNAVAILABLE_LABEL, menu_entry}`; `NOT_CONNECTED_TEXT`, `LOADING_TEXT`, `DAEMON_SILENT_TEXT`, `command_error_text`; `CommandSlot`.
- Produces (`crates/app/src/operation_form_vm.rs`, beside Task 6's):
  ```rust
  pub const RECORD_CAP_DEFAULT_HELP: &str = "How many records a prompt-based operation hands its agent in one call, unless the operation says otherwise.";
  pub const RUN_CAP_DEFAULT_HELP: &str = "How many times a monitor's operation runs by itself in 24 hours, unless the monitor says otherwise.";
  /// `The caps could not be read: <reason>`.
  pub fn caps_unread_text(reason: &str) -> String;
  /// `No limit`, the choices, and `chosen` when it is none of them.
  pub fn default_cap_items(chosen: Option<u32>, choices: &[u32]) -> Vec<(Option<u32>, String)>;
  /// `<n>` or `No limit`.
  pub fn default_cap_text(cap: Option<u32>) -> String;
  ```
  (`crates/app/src/views/settings/operation_caps.rs`):
  ```rust
  /// The group, for its bounds.
  pub const OPERATION_CAPS_GROUP_ID: &str = "operation-caps-group";
  pub const RECORD_CAP_DEFAULT_ID: &str = "operation-record-cap-default";
  pub const RUN_CAP_DEFAULT_ID: &str = "operation-run-cap-default";
  pub const RECORD_CAP_DEFAULT_HELP_ID: &str = "operation-record-cap-default-help";
  pub const RUN_CAP_DEFAULT_HELP_ID: &str = "operation-run-cap-default-help";
  pub const CAPS_CEILING_ID: &str = "operation-caps-ceiling";
  /// Not connected, loading, or the caps' failure (with Try again).
  pub const CAPS_NOTE_ID: &str = "operation-caps-note";
  pub const CAPS_TRY_AGAIN_ID: &str = "operation-caps-try-again";
  /// A change's refusal, or what no answer says.
  pub const CAPS_ERROR_ID: &str = "operation-caps-error";
  /// Entry `cap` of menu `menu` (one of the two button ids): "<menu>-none" or "<menu>-<n>".
  pub fn cap_default_item_id(menu: &str, cap: Option<u32>) -> ElementId;
  pub(super) struct OperationCapsGroup { /* services, the watch, one CommandSlot, the error */ }
  impl OperationCapsGroup {
      /// Made in `SettingsPane::new` with the watch it was given (Task 7) and its window (for `observe_in`).
      pub(super) fn new(services: &ShellServices, watch: Entity<OperationsWatch>, window: &mut Window, cx: &mut Context<Self>) -> Self;
  }
  ```
- The rules, once, here:
  - The group draws `Record cap` (its button, `RECORD_CAP_DEFAULT_HELP` under it), `Run cap` (its button, `RUN_CAP_DEFAULT_HELP`), then `ceiling_text(<runtime>)`. Each button reads `default_cap_text` of the cap as read; its menu is `default_cap_items` with the cap read checked.
  - **Not read** (`operations().caps()` is `None`): both buttons read `Unavailable` and are off; `CAPS_NOTE_ID` says `NOT_CONNECTED_TEXT` while not connected or with no operation commands (as the Alerts entry says with no commands); `caps_unread_text(caps_failure)` with `Try again` (`OperationsWatch::read_again`) only while `caps_failure()` is `Some`; else `LOADING_TEXT`. Never `2000`, `5` or `No limit` for what was not read.
  - **A change** sends `set_operation_caps(OperationCaps { … })` with the cap chosen and the other as it was read, given up after the command timeout; one change at a time (both buttons off, the one changed loading). The answer is dispatched (`Action::OperationCapsSet`). A refusal says the daemon's sentence at `CAPS_ERROR_ID`; no answer says `DAEMON_SILENT_TEXT` there and dispatches `OperationsStale`, so the caps are read again. A new change clears the line.
  - **Read again when it comes into view.** The daemon publishes nothing when the caps change, so another client's change is not seen until a read. Each time Agent defaults comes into view while connected (Settings open on the right and that section expanded: the three conditions of `sign_ins.rs`' `is_in_view`, with `SettingsSection::AgentDefaults`, written in this file; observed with `observe_in` on `services.chrome`, as `SignInsSection::notice_in_view` does), the group sends `operation_caps()` once, given up after the command timeout, and dispatches `Action::OperationCapsSet` with its answer. A refusal or no answer changes nothing shown (the caps held were read) and logs `warn` with status and code, as Sign-ins' read again does.
  - The log: `debug` "the caps' defaults set" with `record_cap` and `run_cap` (numbers, or absent for no limit); `warn` with status and code for a refusal. Nothing else.

- [ ] **Step 1: Write the failing tests.** In `crates/app/tests/operation_form_vm.rs`:

  ```rust
  #[test]
  fn the_defaults_menus_start_with_no_limit_and_keep_a_number_off_the_list() {
      let texts = |items: Vec<(Option<u32>, String)>| items.into_iter().map(|(_, t)| t).collect::<Vec<_>>();
      assert_eq!(texts(default_cap_items(Some(2000), &RECORD_CAP_CHOICES))[..3], ["No limit", "100", "500"]);
      assert_eq!(texts(default_cap_items(Some(7), &RUN_CAP_CHOICES)).last().map(String::as_str), Some("7"));
      assert_eq!(default_cap_text(None), "No limit");
      assert_eq!(caps_unread_text("internal error"), "The caps could not be read: internal error");
  }
  ```

  `crates/app/tests/operation_caps.rs`. It opens Settings as `operations_settings.rs` does, at (1200., 5250.) (4200, `OPERATIONS_SECTION_ROOM` and `OPERATION_CAPS_ROOM`), with Agent defaults expanded and the agent defaults left unread, as `settings_pane.rs`' `Setup` leaves them (a test that loads them starts from `agent_defaults.rs`' 4300 instead). It holds the room:

  ```rust
  /// The height every Settings test window gives the caps group beyond what it gave before; grow this and
  /// every Settings test window by the same height.
  const OPERATION_CAPS_ROOM: f32 = 450.;

  #[gpui_kit::test]
  fn the_group_fits_the_room_the_settings_windows_give_it(cx: &mut TestAppContext) {
      // The tallest state: caps read; hold_answers(); a change goes silent (the error line says DAEMON_SILENT_TEXT) and the
      // re-read's caps are refused, so CAPS_NOTE_ID says the unread sentence with Try again, beside the help lines and the
      // ceiling: the height of OPERATION_CAPS_GROUP_ID is at most OPERATION_CAPS_ROOM.
  }

  #[gpui_kit::test]
  fn the_read_group_fits_the_room_too(cx: &mut TestAppContext) {
      // Caps read, a refused change's line shown ("a run cap is 1 to 1000, or null for no limit"): the height of
      // OPERATION_CAPS_GROUP_ID is at most OPERATION_CAPS_ROOM.
  }

  #[gpui_kit::test]
  fn the_caps_are_read_again_when_agent_defaults_comes_into_view(cx: &mut TestAppContext) {
      // Connected and read; collapse Agent defaults, expand it again: sent() holds one more Caps, and its answer
      // caps(Some(500), Some(5)) makes RECORD_CAP_DEFAULT_ID read "500". A refusal of that read changes nothing shown.
  }
  #[gpui_kit::test]
  fn the_caps_sit_under_agents_working_at_once(cx: &mut TestAppContext) {
      // Connected and read caps(Some(2000), Some(5)): RECORD_CAP_DEFAULT_ID reads "2000", RUN_CAP_DEFAULT_ID "5";
      // their bounds are below QUEUE_LIMIT_HELP_ID's and above the isolation group's first control;
      // CAPS_CEILING_ID says the ceiling's sentence with the runtime's name.
  }

  #[gpui_kit::test]
  fn an_unread_cap_is_unavailable_and_never_two_thousand(cx: &mut TestAppContext) {
      // Not connected: both buttons read "Unavailable" and are disabled; CAPS_NOTE_ID says "Not connected to the daemon".
      // Connected with no operation commands: the same.
      // Connected with the caps' read refused (api_error(500, "internal", "internal error")): still "Unavailable",
      // CAPS_NOTE_ID says "The caps could not be read: internal error", and no element says "2000" or "5".
      // Try again answers caps(None, Some(5)): the record cap reads "No limit".
  }

  #[gpui_kit::test]
  fn a_change_writes_both_caps_as_read(cx: &mut TestAppContext) {
      // Read caps(Some(2000), Some(5)); choose Run cap 10: sent() holds exactly
      // SetCaps(OperationCaps { record_cap: Some(2000), run_cap: Some(10) }); choose Record cap No limit after the answer:
      // SetCaps(OperationCaps { record_cap: None, run_cap: Some(10) }).
  }

  #[gpui_kit::test]
  fn one_change_at_a_time_and_a_refusal_is_said(cx: &mut TestAppContext) {
      // hold_answers(); choose Run cap 10: both buttons disabled; release with
      // Err(api_error(400, "invalid_caps", "a run cap is 1 to 1000, or null for no limit")): CAPS_ERROR_ID says it; the buttons read the caps as read.
  }

  #[gpui_kit::test]
  fn a_silent_change_reads_the_caps_again(cx: &mut TestAppContext) {
      // hold_answers(); choose Record cap 500; advance past the command timeout: CAPS_ERROR_ID says "The daemon did not answer";
      // after REREAD_GAP the watch sends Caps again.
  }
  ```
  Every Settings test window grows by `OPERATION_CAPS_ROOM` (450 px): the windows Task 7 grew (`app_root.rs`' resize among them), and `operations_settings.rs`' own.

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test operation_form_vm --test operation_caps`.
- [ ] **Step 3: Implement** the group and its place in `AgentDefaultsSection`. Keep `AgentDefaultsSection::render` under about 100 lines: the group is one child.
- [ ] **Step 4: Run** `cargo test -p smithagents-app`, fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `feat(app): the caps of prompt-based operations in Settings`.

---

### Task 12: The guide

**Files:**
- Modify: `docs/plugins.md` (a part `### Prompt-based operations in the app`, right before `### Going back` under `## Prompt-based operations`; the bullet "The daemon's side is built; the app's is not." replaced; the item of `## Not built yet` replaced; four sentences of the `**Marks.**` paragraph), `docs/limits.md` (one sentence)
- Create: `crates/app/tests/operations_guide.rs`
- Test: `crates/app/tests/operations_guide.rs`

**Interfaces:**
- Consumes: the constants of Tasks 4 to 11 that the part quotes; `monitors_guide.rs`'s helpers as its model (`repository`, `guide`, `words`, `fenced`).
- Produces: no code.

- The bullet under `## Prompt-based operations` becomes:

  > - **In the app** they are made, listed, called and set on monitors ([in the app](#prompt-based-operations-in-the-app)). Everything below can also be done through [the API](#the-api).

- The part, as written (each quoted sentence is the app's own; the test reads them from the constants):

  > ### Prompt-based operations in the app
  >
  > The app shows the prompt-based operations of the daemon on the runtime it is connected to. Another runtime's daemon keeps its own.
  >
  > - **Making one.** A table's toolbar has `New prompt-based operation…`. It opens the editor with that table's resource: `Label`, `Applies to` (the resource, or every resource of its shape), `Scope`, `Prompt` with `Insert a field` (the record's fields as placeholders, or `{count}`), `Outcome`, `Repository`, `Program`, `Model`, `Thinking` and `Record cap`. The app checks that `Label` and `Prompt` are given; the daemon checks the rest and its sentence is shown as it gave it. Settings has a section, `Prompt-based operations`, that lists them all, a person's own with `Edit…` and `Delete…`, and a plugin's with its plugin's name.
  > - **Calling one.** An operation is a button where it applies: a `dataset` one in the table's toolbar (on the records of the view, with its filter and sort), a `selection` one in the selection bar (at most 50 marked records), a `row` one in the Record panel, and on an alert's row the ones that apply to what alerted. The first three of a place are buttons and the rest are under `More operations`. A press opens the call sheet: it shows the message the agent will get, the repository it runs in and how many records go to it, and nothing starts until `Start` is pressed. Enter never presses `Start`. The records are read again at `Start`. When the operation changes while the sheet is open, `Start` waits until the app has read it again. A call made on a selection clears the marks.
  > - **After `Start`.** The new agent's chat opens (an intent's outcome opens the intent). An agent an operation made says so in its info: `Operation`, the operation's label and the records it was given.
  > - **A monitor's operation.** `When it alerts…` on a monitor's row in Alerts sets the operation the daemon runs, with no call sheet, for each alert that monitor raises, and its `Run cap`. Only operations that open a chat are listed: the sheet says "An operation that makes an intent is not listed: a monitor never makes an intent by itself." The row then says what the monitor runs and how many times it ran in the last 24 hours, and an alert's row says what its operation did. Each run is told once in the window; a burst tells three and counts the rest.
  > - **The caps.** Settings, `Agent defaults`, has `Record cap` and `Run cap` under "Agents working at once" ([the caps](limits.md#the-caps-of-prompt-based-operations)). A cap the app could not read shows `Unavailable` and cannot be changed.

- The item of `## Not built yet` becomes:

  > - In the app: a `row` operation on a table's row (it is on the Record panel), a monitor's operation in the monitor's own sheet (it is set from the monitor's row), a call per record over a selection, and an operation that proposes a plugin action.

- The `**Marks.**` paragraph under `## In the app`: its second and fifth sentences stay; the others become, in order:
  - first: "While the view's resource has an action or a prompt-based operation of scope `selection`, the first cell of each record row of a tool's table (not of a child row) has a checkbox."
  - third: "At most 50 records are marked: a 51st says `A selection takes at most 50 records. Clear some to select another.` in a notification."
  - fourth: "While a record is marked, a bar between the filter chips and the table says `<n> selected` (`<n> selected, the most a selection takes` at 50), offers the plugin's actions and the prompt-based operations of scope `selection` for the records marked, in the table's order, and has `Clear`."
  - last: "They are cleared once an action's runs exist, or once an operation's `Start` makes its call; a question or a call sheet that was cancelled keeps them."

- `docs/limits.md`: "They are not in the app yet." becomes "In the app they are in Settings, `Agent defaults`, under **Agents working at once** ([prompt-based operations in the app](plugins.md#prompt-based-operations-in-the-app))."

- [ ] **Step 1: Write the failing test** (`crates/app/tests/operations_guide.rs`, its module doc as `monitors_guide.rs`'s):

  ```rust
  const PART: &str = "### Prompt-based operations in the app";
  const OLD_SENTENCES: [&str; 6] = [
      "The daemon's side is built; the app's is not.",
      "An action takes at most 50 records.",
      "the most one action takes",
      "They are cleared once the runs exist;",
      "In the app: the editor of a prompt-based operation, its buttons on a table and an alert's row, the call sheet, a monitor's operation in its sheet, and the caps in Settings",
      "They are not in the app yet.",
  ];

  #[test]
  fn the_part_quotes_the_app_s_own_words() {
      let part = words(&part_of(&guide("plugins.md"), PART));
      let section = SettingsSection::PromptOperations.title();
      for said in [NEW_OPERATION_LABEL, MORE_OPERATIONS_LABEL, INSERT_LABEL, START_LABEL, WHEN_IT_ALERTS_LABEL,
                   NO_INTENT_TEXT, agent_card_vm::OPERATION_LABEL, RECORD_CAP_LABEL, RUN_CAP_LABEL, section] {
          assert!(part.contains(&words(said)), "the part does not say {said:?}");
      }
      let all = words(&guide("plugins.md"));
      assert!(all.contains(&words(SELECTION_FULL_TEXT)));
      assert!(all.contains(&words(&selection_count_text(MAX_SELECTION).replace("50", "<n>"))));
  }

  /// The lines of `text` from the line `heading` to the next `## ` or `### ` heading outside a fence
  /// (`fenced`, copied from `monitors_guide.rs` with `repository`, `guide` and `words`).
  fn part_of(text: &str, heading: &str) -> String {
      let lines: Vec<&str> = text.lines().collect();
      let inside = fenced(&lines);
      let start = lines
          .iter()
          .position(|line| *line == heading)
          .unwrap_or_else(|| panic!("the guide has no {heading:?}"));
      let end = (start + 1..lines.len())
          .find(|&i| !inside[i] && (lines[i].starts_with("## ") || lines[i].starts_with("### ")))
          .unwrap_or(lines.len());
      lines[start..end].join("\n")
  }

  #[test]
  fn the_old_sentences_are_gone() {
      for name in ["plugins.md", "limits.md"] {
          let text = words(&guide(name));
          for old in OLD_SENTENCES { assert!(!text.contains(&words(old)), "{name} still says {old:?}"); }
      }
  }

  #[test]
  fn the_part_has_its_anchor_and_both_guides_link_to_it() {
      // plugins.md has the heading once; plugins.md links to #prompt-based-operations-in-the-app and limits.md to
      // plugins.md#prompt-based-operations-in-the-app.
  }
  ```
  `monitors_guide.rs`'s check that every heading's anchor is unique and every link lands also reads the new part; `vocabulary.rs` reads it too.

- [ ] **Step 2: Run to fail**: `cargo test -p smithagents-app --test operations_guide`.
- [ ] **Step 3: Write** the part, the bullet, the item, the Marks paragraph's four sentences and `limits.md`'s sentence as above. A label the guide quotes and a constant may differ only by its code marks.
- [ ] **Step 4: Run** `cargo test -p smithagents-app` (`monitors_guide.rs`, `fields_guide.rs` and `vocabulary.rs` included), fmt, clippy; report the count before and after.
- [ ] **Step 5: The full check**, then commit: `docs: prompt-based operations in the app`.

---

## After the last task

Not a task: the coordinator's merge. What no check can see, for the owner's own run of a built app (a bundle from `bundle-macos.sh`, beside a running app, with the real home never opened by a feature-branch build):

1. On a table, `New prompt-based operation…` opens the editor with the table's resource; `Insert a field` puts a placeholder where the caret is; a saved operation is a button in the toolbar, the selection bar or the Record panel, by its scope.
2. A `row` operation's button opens the call sheet: the message, the repository and the count of records are there before `Start`; Enter and Escape close the sheet and start nothing; `Start` opens the new agent's chat, and the agent's info says `Operation`.
3. A long message scrolls inside the sheet, and the sheet's buttons stay in view in a short window.
4. `When it alerts…` on a monitor's row: only operations that open a chat are listed. With the runtime's new agents not in a container, an alert's row says the operation was not run and why; with them in a container, one notice says what it started, and a burst says at most three and one count.
5. Settings, `Agent defaults`: `Record cap` and `Run cap` under "Agents working at once"; disconnected, both say `Unavailable`.
