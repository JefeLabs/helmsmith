# Flows

A **flow** is a graph of steps (agents, gates, transforms, a pull request) that Helmsmith can run for an intent. Flows are written in flow-spec, the same format other flow-spec tools read, and the daemon keeps a runtime's flows: it lists, reads, checks, saves and deletes them, fetches them from your team's repository, and opens a pull request for a changed one. This guide covers how flows are kept. Running a flow and the editor come later (see [what comes next](#what-comes-next)).

Contents: [the format](#the-format), [checking](#checking), [where flows are kept](#where-flows-are-kept), [branches Helmsmith leaves alone](#branches-helmsmith-leaves-alone), [a flow this Helmsmith does not understand](#a-flow-this-helmsmith-does-not-understand), [fetch](#fetch), [the pull request](#the-pull-request), [without META](#without-meta), [limits](#limits), [what Helmsmith runs](#what-helmsmith-runs), [for people writing tools](#for-people-writing-tools), [what comes next](#what-comes-next).

## The format

- A flow is one flow-spec `FlowDef`, in its own file `flows/<id>.flow.json`.
- Helmsmith writes it as two-space JSON with a final newline. Keys keep the order they were written in, as JavaScript writes them. No field of Helmsmith's own is ever added to the file, so any flow-spec tool reads it as it is.
- Saving writes the whole file again in that form, so the first save of a hand-written file may change its spacing.

## Checking

- Each flow is checked alone, with the same Rust port of flow-spec's checks the app uses: flow-spec's own validator first, then flow-spec's schema (which also refuses a field flow-spec does not know, such as a misspelled `systemprompt`), then the types.
- The first problem is shown, with its place (`flows[0].nodes[1].config.agent`) and flow-spec's sentence. Fixing it shows the next one.
- A flow file that is not a valid flow is still listed, marked as not valid, so you can see it and fix it.
- A flow that is valid but cannot run on this runtime (it names a program this runtime does not have, or a feature Helmsmith does not run yet) is kept, and marked with the reasons. See [what Helmsmith runs](#what-helmsmith-runs).

## Where flows are kept

Flows live in the `flows/` folder of META, the repository marked **Intents and feedback** in Settings → Source repositories (with a single repository under source control, that one).

- **What is shown.** Each flow is read from META's default branch as this computer has it, or from `origin`'s default branch once it has been fetched and is ahead of yours (a fast-forward). The list says which: `main` or `main_fetched`.
- **Saving.** A save is one commit on the flow's own branch, `flows/<id>`, starting from the default branch (or from the branch, while it is not merged). The commit is made with your git identity (`user.name` and `user.email` of META) and holds the flow's file and nothing else; the rest of META stays as the default branch has it.
- **Your checkout is never touched.** Saving and deleting never check anything out, never read or write your working tree or your index, and never move the default branch. No hook, filter or attribute of the repository runs. Nothing is pushed.
- **A hook git cannot switch off stops flows in META.** A hook configured under a name with a space, a quote or another character outside letters, digits, `.`, `_` and `-` (`hook.<name>.command`) cannot be switched off by its name, so Helmsmith does not run git in META at all. The list shows its `META` line, and saving, deleting and Fetch answer "git could not read META". Rename the hook to fix it.
- **Not merged.** While `flows/<id>` holds something the default branch does not, the flow is shown from that branch, "Not merged". A deleted flow is listed as deleted until its branch is merged.
- **Merged.** Once the default branch has the branch's version (merged with a merge commit, or squashed), the flow is shown from the default branch again, and the next save starts from there.
- **A save of the same content** makes no commit.
- **A flow changed since you read it** is refused: "This flow changed since it was read." A commit that does not touch the flow (a pull, another flow merged) does not count as a change.
- **META's folder must be its repository's root.** A META that is a subfolder of a larger repository, or one whose `.git` is gone, reads as one line: "git could not read META. Check that its folder is still a git repository." The flows kept on this runtime alone are still listed beside it.

## Branches Helmsmith leaves alone

Helmsmith moves a `flows/<id>` branch only when it is the flow's own. Each of these is a line in the list, with its reason, and the flow is shown from the default branch:

| The branch | The line | A save or delete answers |
| --- | --- | --- |
| A link to another branch (`git symbolic-ref`) | "This branch is a link to another branch, so Helmsmith leaves it alone." | the same sentence |
| One with other work on it (a commit that changes anything but the flow's file) | "This branch changes more than its flow, so Helmsmith leaves it alone." | "The branch flows/<id> changes more than this flow, so Helmsmith does not move it." |
| One with more than 200 commits since it left the default branch | "This flow's branch has reached its commit limit, so Helmsmith leaves it alone." | "The branch flows/<id> has reached its commit limit of 200 commits, so Helmsmith does not move it. Merge or delete it first." |
| A branch named `flows/<name>` where `<name>` is not an id | "A flow's id is lowercase letters, digits and hyphens, at most 63." | |

Saving and deleting also refuse a branch that is **checked out**, in your checkout or in a linked worktree: "The branch flows/<id> is checked out, so Helmsmith does not move it. Switch to another branch first." The list still reads it. A branch named `flows` (or `flows/<id>/…`) keeps git from making the flow's branch, and a file named `flows` on the default branch keeps flows from being kept there; each answers with its own sentence.

## A flow this Helmsmith does not understand

A flow file carries no version. A newer Helmsmith may know a field at the flow's top or a step kind this one does not, so either marks the flow **read-only**: it is shown, with "This Helmsmith does not understand part of this flow (it may be from a newer one): the field <name>. It is shown here and never changed." (or "the step kind <kind>"), and saving over it or deleting it is refused. The problem names the field or kind, so a misspelled one at the top (`descripton`, `agnet`) reads the same way: fix it in the file by hand.

A flow that is not valid for any other reason is not saved over by an ordinary save either: the app asks first, because the saved version is replaced ("The saved version of this flow is not a valid flow, so saving replaces it. Confirm to replace it.").

A file the list names under `unreadable` at a flow's id (not JSON, larger than 512 KB, a link or a submodule entry) has no revision, so it is replaced, or deleted, with no revision at all: the confirmation is the act. A link is replaced or removed itself; what it points to is never touched. A flow the list shows is never deleted without the revision it was read at.

## Fetch

**Fetch** fetches META's `origin`. It always uses its own refspec, `+refs/heads/*:refs/remotes/origin/*`, and turns off the configured one, so a `remote.origin.fetch` of yours that maps into local branches never moves them. It writes no `FETCH_HEAD` and fetches no submodule. Credentials come from your own setup; nothing is asked for. A failure answers git's first error line, with any user name or password in an address and any path of this computer taken out.

## The pull request

**Open pull request** pushes `flows/<id>` to `origin` and opens a draft pull request into the default branch with the GitHub CLI `gh`, or answers the pull request already open for that commit. It needs what [Feedback's pull requests](feedback.md#what-submitting-needs) need: `origin` on github.com, `gh` installed and signed in, and git able to push without asking.

- Only the flow's own branch, not merged, is pushed, and only when every commit on it changes the flow alone and what it starts from is already on `origin`. So your unpushed work is never published with a flow: "META's default branch has commits that are not on origin. Push them first, so they are not published with this flow."
- A repository that is public (or may be, when `gh` cannot tell) asks on every press: "This repository is public. The flow will be visible to anyone. Confirm that before opening the pull request."
- The title is "Flow <id>" and the body says where it was saved, then the flow's description. A deleted flow's pull request is "Delete the flow <id>". A mention in the description notifies no one.
- **After a squash merge on GitHub**, GitHub keeps the merged branch unless the repository deletes head branches on merge (off by default). The next save starts from the default branch, so pushing it is not a fast-forward of the old branch, and the next Open pull request answers `push_not_fast_forward`. Delete the merged branch on GitHub, or turn on **Automatically delete head branches** in the repository's settings. A merge with a merge commit needs neither.
- The push is never forced, and Helmsmith never merges.

## Without META

Without META, flows are files in the runtime's own folder, `flows/` of its home, owner-only. A link there is never followed. The list says `kept: runtime`, and the app shows "Kept on this runtime only. Name a META repository to share flows."

Once META is named, the flows already kept on the runtime stay listed and are saved where they are; a new flow goes to META. An id kept in both places is shown from META, and the runtime's copy is a line: "A flow of this id is kept in META too, and META's is used."

## Limits

- At most 200 flows are read, by id; the rest are counted.
- A flow's file is at most 512 KB.
- A flow has at most 1,000 steps and 10,000 connections. These are Helmsmith's own limits (flow-spec has none), checked with its port of flow-spec's checks, with the sentences "This flow has N steps; Helmsmith runs flows of at most 1,000 steps." and "… connections".
- A flow's id is lowercase letters, digits and hyphens, starting with a letter or digit, at most 63 characters. It is its file's name: `flows/<id>.flow.json`.

## What Helmsmith runs

`Runs` means Helmsmith runs it as flow-spec says; `Runs as` gives Helmsmith's meaning. `Later` and `Never` are refused before a run, with the id and sentence shown. A flow using them is still valid: it is kept, and marked as one that cannot run here.

| Feature | Verdict | Id | Sentence |
| --- | --- | --- | --- |
| trigger `manual` | Runs: you send the intent with the flow | | |
| trigger `schedule` | Later | `trigger-schedule` | A scheduled flow is not run by Helmsmith yet. |
| trigger `webhook`, `event`, `message` | Never | `trigger-ingress` | Helmsmith starts a flow from an intent. It never listens for webhooks, events or messages. |
| `agent` step | Runs, as a step agent | | |
| `AgentDef.adapter` | Runs as a program: `claude-code-cli` is Claude Code, `agy-cli` is agy | `agent-adapter` | Helmsmith has no program for {adapter}. |
| a program this runtime does not have | Not here | `agent-program-missing` | This runtime has no {program}. |
| `adapter` `copilot-cli`, `codex-cli` | Later | `agent-program-later` | Helmsmith does not run {program} yet. |
| `systemPrompt` | Runs: added to the step agent's brief | | |
| `accepts` | Runs as the model: the first binding whose model the program lists | | |
| `fallbackOn` | Later: no fall-through to another binding during a run | `agent-fallback` | Moving to another model when a turn fails is not run by Helmsmith yet. |
| `config` | Runs for `model` and `effort` only | `agent-config` | Helmsmith reads only model and effort from an agent's config, not {key}. |
| `skillz` | Later: choose skill packs in Settings | `agent-skillz` | Skills named in a flow are not run by Helmsmith yet. Choose skill packs in Settings. |
| `bootstrap` | Later | `agent-bootstrap` | Commands before an agent's first turn are not run by Helmsmith yet. |
| `gate`, `transform` | Runs, in the daemon | | |
| `publish` `push-and-open-pr` | Runs, on the run's branch | | |
| `publish` `merge-pr` | Never | `merge-pr` | Helmsmith never merges a pull request. Merging stays your step. |
| `tool`, `script` | Later | `step-command` | Tool and script steps are not run by Helmsmith yet. |
| `subflow` | Later | `step-subflow` | Subflows are not run by Helmsmith yet. |
| edges: sequence, conditional, error, fallback, reject; `joinStrategy` | Runs | | |
| `input`, `output`, `effect`, `terminal`, `policy` | Runs | | |
| tag `approval` | Runs, as a Waiting on you item | | |
| tag `loop` | Later | `tag-loop` | Loops are not run by Helmsmith yet. |
| tag `suspend` | Later | `tag-suspend` | Pauses that wait for a time or an event are not run by Helmsmith yet. |
| flow `kind` `work`; output `agent-text`, `structured` | Runs | | |
| flow `kind` `job-definition`, `post-job`; output `job-intent`, `job-intents`, `flow-spec` | Later | `flow-makes-work` | A flow that makes new work is not run by Helmsmith yet. |
| expression `js` | Never | `expression-js` | JavaScript expressions are not run. Compose compare, all, any, not and exists. |

**`fallbackOn: []`** runs: an empty list asks for no fall-through, which is what Helmsmith does. With `fallbackOn` unset, flow-spec falls through on its default set of failures; Helmsmith does not.

## For people writing tools

| Route | Answer |
| --- | --- |
| `GET /v1/flows` | The list: `flows` (each with `id`, `description`, `where`, `branch`, `revision`, `valid`, `problem`, `not_run`, `deleted`, `read_only`), `left_out`, `unreadable` (`file`, `reason`) and `kept` (`meta` or `runtime`). |
| `POST /v1/flows/fetch` | Fetches, then answers the list. |
| `GET /v1/flows/{id}` | The flow as its file holds it (`flow`), with `where`, `branch`, `revision`, `problem`, `not_run` and `read_only`. |
| `PUT /v1/flows/{id}` | Saves `{"flow": …, "base_revision": <the revision read, or null for a new flow>}`; `"replace": true` replaces a saved version that is not valid, from its revision or from null. Answers the new record. |
| `DELETE /v1/flows/{id}` | Deletes `{"base_revision": <the revision read, or null for a file named in unreadable>}`; answers 204. |
| `POST /v1/flows/{id}/pull-request` | `{"public_acknowledged": true}` once the person confirmed; answers `{"url": …}`. |

A refusal answers `{"error": <code>, "message": <sentence>}`, and for `invalid_flow` also `problem` (`path` and `message`). A flow whose id is `fetch` is read, saved and deleted at `/v1/flows/fetch` like any other.

The event `flows_changed` carries nothing: read `GET /v1/flows` again. It is published after a save or a delete, and when a read finds that what it reads from changed since the last read, whoever changed it: a pull, a fetch, a commit, a branch moved, or a runtime file edited by hand.

## What comes next

- **Running a flow:** an intent sent with a flow runs its steps, with step agents, gates and approvals, on the run's own branch.
- **The editor:** flows made, changed and checked in the app, with the problems and the reasons a flow cannot run shown in place.
