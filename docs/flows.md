# Flows

A **flow** is a graph of steps (agents, gates, transforms, a pull request) that Helmsmith can run for an intent. Flows are written in flow-spec, the same format other flow-spec tools read, and the daemon keeps a runtime's flows: it lists, reads, checks, saves and deletes them, fetches them from your team's repository, and opens a pull request for a changed one. This guide covers how flows are kept, then how a run goes, and [making flows in the app](#making-flows-in-the-app).

Contents: [the format](#the-format), [checking](#checking), [making flows in the app](#making-flows-in-the-app), [where flows are kept](#where-flows-are-kept), [branches Helmsmith leaves alone](#branches-helmsmith-leaves-alone), [a flow this Helmsmith does not understand](#a-flow-this-helmsmith-does-not-understand), [fetch](#fetch), [the pull request](#the-pull-request), [without META](#without-meta), [limits](#limits), [what Helmsmith runs](#what-helmsmith-runs); then a run: [starting a run](#starting-a-run), [what the engine runs itself](#what-the-engine-runs-itself), [how a step's exit is routed](#how-a-steps-exit-is-routed), [retries, time limits, onError and side effects](#retries-time-limits-onerror-and-side-effects), [the numbers a flow may use](#the-numbers-a-flow-may-use), [a run's limits](#a-runs-limits), [how a run ends](#how-a-run-ends), [restarts](#restarts), [resolving the intent](#resolving-the-intent), [a run's pull request](#a-runs-pull-request); [for people writing tools](#for-people-writing-tools), [what comes next](#what-comes-next).

## The format

- A flow is one flow-spec `FlowDef`, in its own file `flows/<id>.flow.json`.
- Helmsmith writes it as two-space JSON with a final newline. Keys keep the order they were written in, as JavaScript writes them. No field of Helmsmith's own is ever added to the file, so any flow-spec tool reads it as it is.
- Saving writes the whole file again in that form, so the first save of a hand-written file may change its spacing.

## Checking

- Each flow is checked alone, with the same Rust port of flow-spec's checks the app uses: flow-spec's own validator first, then flow-spec's schema (which also refuses a field flow-spec does not know, such as a misspelled `systemprompt`), then the types.
- The first problem is shown, with its place (`flows[0].nodes[1].config.agent`) and flow-spec's sentence. Fixing it shows the next one.
- A flow file that is not a valid flow is still listed, marked as not valid, so you can see it and fix it.
- A flow that is valid but cannot run on this runtime (it names a program this runtime does not have, or a feature Helmsmith does not run yet) is kept, and marked with the reasons. See [what Helmsmith runs](#what-helmsmith-runs).

## Making flows in the app

- **Where:** the **Flows** button on the left, above the agents. Its view takes the place of the chats, the right rail and the panes until an agent, another tool or the button again is pressed; ⌘W leaves it too, and closes no chat. Nothing under it changes while it is open.
- **What it shows:** a card for each flow of the runtime the Workspace shows, after the **New flow…** card. A card shows the flow's steps (their ids, in the file's order, `3 steps: start · implement · review`), its lamp (`Runs here`, `Cannot run here (n)`, `Not valid`, `Deleted, not merged`, `Not saved yet`), and where it is kept, with `Unsaved changes` when this computer keeps edits of it. With no flows it says `A flow sets out the steps agents take, in order, such as implement and then review.` **Import…** and **Fetch** sit at the top right of the cards.
- **A flow's page:** a card opens its flow in flow-designer, one at a time. The header names it (`Flows › Flow: review-and-ship`); the first part goes back to the cards, and the flow's name opens a list of the flows with a search. ⌘] and ⌘[ show the next and the previous flow. A deleted flow's card opens nothing: it offers its pull request instead.
- **New flow…** asks for an id and a start: `Empty`, `Implement and review`, `Parts in parallel` or `The designer's sample`. On a flow's page, **Duplicate…**, **Import…** and **Export…**, **Fetch**, **Open pull request** and **Delete…** are under **More**. An entry that is off says why. After **Delete…** the view goes back to the cards.
- **Saving:** nothing is saved before **Save** (or ⌘S, also while the canvas has the keyboard). With META, Save writes the flow on the branch `flows/<id>` and leaves your checkout alone; the header then says `flows/<id> · Not merged` until the branch is merged. Without META, it is kept on the runtime: `This runtime only`.
- **Hints and answers:** the designer's own hints help while you edit; what counts is the daemon's answer on Save. A refusal is shown in the view in the daemon's words. A saved file that is not a valid flow is replaced only after `What the file holds now will be lost.` is answered with **Replace it**.
- **Cannot run here:** the lines under the header say why the flow cannot run on this runtime, as the last read or save found them. The designer's sample names `claude-sdk`, which Helmsmith does not run, so it reads `Cannot run here` until its steps' program is changed. An agent step offers Claude Code and agy; a new one takes Claude Code.
- **When a flow changes elsewhere:** with no edits, the new version is shown. With edits, `This flow changed since you opened it. Your edits and the saved version are shown side by side.`: **Keep mine** keeps your edits, and Save then replaces the version you were shown; **Take the new version** drops them.
- **What stays on this computer:** unsaved edits and canvas positions are kept on this computer, for each runtime, and never in META, so a colleague sees the computed arrangement. They are there again after another flow is shown, after the view is left, and after a restart; the view itself does not come back after a restart, the app opens on the agents. A second Helmsmith window on the same Workspace keeps no edits on disk: `Another Helmsmith window has this Workspace open, so edits here are not kept on this computer until it is closed.`
- **Text being typed:** a field applies its text when it is left, and Save, showing another flow, going back to the cards and leaving the view take it first. Text that is not valid yet stops Save: `A field holds text that is not valid yet, so it is not part of the flow. Fix it or undo it first.` A number the tag builder cannot read, or an id emptied, is not applied and not flagged. When the editor or the app stops while text is being typed, it is shown under `This text was being typed and is not part of the flow:` to copy, not put back. If the editor stops for good, `This flow's editor stopped. Open it again to go on.` and **Open again** shows the flow anew, with every edit.
- **Import and export:** Import reads one flow file or a list of flows, keeps each as an unsaved flow and shows the first; it never replaces edits kept here. Export writes the flow as it is on screen, as `<id>.flow.json`, without positions.
- **The pull request:** **Open pull request** asks the daemon, and asks once before a public repository; its link opens only when you press **Open on GitHub**. A deleted flow's card offers it; pressing the card asks first, `This pushes branch flows/<id> and opens a pull request.`, and nothing is pushed until you confirm.

## Where flows are kept

Flows live in the `flows/` folder of META, the repository marked **Intents and feedback** in Settings → Source repositories (with a single repository under source control, that one).

- **What is shown.** Each flow is read from META's default branch as this computer has it, or from `origin`'s default branch once it has been fetched and is ahead of yours (a fast-forward). The list says which: `main` or `main_fetched`.
- **Saving.** A save is one commit on the flow's own branch, `flows/<id>`, starting from the default branch (or from the branch, while it is not merged). The commit is made with your git identity (`user.name` and `user.email` of META) and holds the flow's file and nothing else; the rest of META stays as the default branch has it.
- **Your checkout is never touched.** Saving and deleting never check anything out, never read or write your working tree or your index, and never move the default branch. No hook, filter or attribute of the repository runs. Nothing is pushed.
- **A hook git cannot switch off stops flows in META.** A hook configured under a name with a space, a quote or another character outside letters, digits, `.`, `_` and `-` (`hook.<name>.command`) cannot be switched off by its name, so Helmsmith does not run git in META at all. The list shows its `META` line with "A hook in META's git configuration has a name Helmsmith cannot switch off, so META is not read. Rename the hook to letters, digits, '.', '_' and '-'.", and saving, deleting and Fetch answer the same sentence (409 `meta_hook_not_switchable`). Rename the hook to fix it.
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

A `publish` step with an action other than `push-and-open-pr` and `merge-pr` is refused before the run: "Publish steps other than push-and-open-pr are not run by this Helmsmith yet."

## Starting a run

A run starts from a complete intent and a flow kept here. For now runs are reached through [the routes](#for-people-writing-tools); the app's run tab comes later, with the actions named below (Stop, Retry, Step done, Run step again, Open pull request). The checks come in this order, and the first that fails answers with its sentence; nothing is made before the last one passes.

1. The intent is there and `Complete` (`invalid_state` otherwise).
2. No goal: "A flow cannot run under a goal yet."
3. The flow is kept here (404), still at the revision it was read at ("This flow changed since it was read."), valid (`invalid_flow`, with its problem), and runnable here (`flow_not_runnable`, with every line: the table above, then what this Helmsmith does not run yet, then [the numbers](#the-numbers-a-flow-may-use)).
4. Every intent it depends on is resolved: "This intent depends on intents that are not resolved yet. Start its flow once they are."
5. Each of its repositories has source control: "A flow runs on repositories with source control. {name} has none."
6. The runtime's agents run without a sandbox: "Flow steps run as worktree agents for now, without a sandbox. This runtime's agents run in {sandbox}. Change the default, or send this intent without a flow."
7. Its base branch is there, as for any intent.

Then the intent's **integration copies** are made, one in every repository of its set, on the intent's branch: these are the run's copies, where its steps' work comes together. The intent becomes `Sent` with no agent of its own, and the run's first rows are written with it, in one transaction. The run keeps the flow as it was at the start: a later save of the flow changes no run already started. A `Sent` intent cannot start another run (`invalid_state`).

## What the engine runs itself

The daemon runs the trigger, gates, transforms and approvals itself, in the run. Agent and publish steps go to the daemon's **step runner**, which starts them and reports how they ended: see [agent steps](#agent-steps) and [publish steps](#publish-steps).

## How a step's exit is routed

A step ends with a success, an error (with its name, such as `Timeout`), or a reject (a gate turning the work down). Where it goes next follows flow-spec, in this order:

1. **A reject with a reject edge** goes back along it while its attempts last (`maxAttempts` on the edge, 3 when unset), then escalates as the edge says, or fails the run: "{step} turned the work down {n} times, the most the flow allows."
2. **An error** goes to the first error edge that names it, else the error edge that names none, else (with `onError: fallback`) the fallback edge; else the run fails: "{step} ended with {name}, and the flow has no path for it."
3. **Anything else** (a success, or a reject from a step with no reject edge) takes the first conditional edge whose condition holds, else every sequence edge, else the fallback edge, else ends its branch. So a last gate that rejects with no edge out ends its branch, and the run can still end `done`.

- **Joins.** A step with `joinStrategy` starts once, when `all`, `any` or `nOfM` (at most the number of sources) of the steps with an edge into it have completed. A step without one runs once for every arrival.
- **`$.output`** is the last output of any step. Under a fan-out it is whichever branch ended last.
- **A step's input** is made when the step is reached: its `input` mapping over the run's data then, or `$.output` then. So a step that starts later (it waits for a retry, or for [the run's agents at once](#a-runs-limits)) gets the input of its own arrival, not what `$.output` has become since.
- **`$.input`** is the run's input: the intent (`id`, `title`, `kind`, `current_behavior`, and its accepted `criteria`, `stories` and `preconditions`) and its `repositories` (each copy's `name`, `branch` and `base`). The trigger's output, the intent's brief as an agent of it would read it, is what a first step without an `input` mapping receives.

## Retries, time limits, onError and side effects

- **Retries.** `policy.retry.maxAttempts` is the tries one execution of a step may make (1 when unset). After an error, the next try waits its backoff: `fixed` waits `ms`; `exponential` waits `baseMs × multiplier^(n − 1)` after the n-th try (`multiplier` 2 when unset), at most `maxMs`; never more than 30 days. While it waits, the step says "Waiting to try again." The count is per execution: a new arrival, work sent back to the step, **Run step again** and **Retry** each start a new count.
- **Time limits.** `policy.timeout` is in milliseconds. A step past it is stopped, and ends with the error `Timeout`: "{step} ran past its time limit of {ms} ms.", routed as any error. A step that is waiting on you has no time limit while it waits.
- **`onError: continue`** turns an error into a success with no output: the run goes on, and the step counts as completed for a join.
- **`onError: fallback`** sends an error with no error edge along the fallback edge.
- **Side effects.** A step marked `effect: side-effecting` that already succeeded in this run is not run again when it is reached again: its output is used again and routed.

## The numbers a flow may use

flow-spec does not bound these, so Helmsmith checks each before a run, and a value outside its range refuses the start with its line ("{step}'s {field} must be {range}, not {value}."):

| Number | Range |
| --- | --- |
| `policy.timeout` | a whole number from 1 to 2,592,000,000 (30 days in ms) |
| `retry.maxAttempts`, a reject edge's `maxAttempts`, `joinStrategy.nOfM` | a whole number from 1 to 1,000 |
| `backoff.ms`, `backoff.baseMs`, `backoff.maxMs` | a whole number from 0 to 2,592,000,000 |
| `backoff.multiplier` | a finite number from 1 to 100 |

## A run's limits

Each is this runtime's own:

- **200 executions** of steps in one run: "This run stopped after 200 steps."
- **8 MB** of everything stored for a run, its data, its steps' rows and the flow's output together: "The run's data grew past 8 MB, so the run stopped." The engine's own steps keep a preview of 2,000 characters of their output on their row. A flow's output that would pass it ends the run `failed` with that sentence and no output.
- **Agents at once**, 1 to 16, 4 when not set (`/v1/settings/flow-runs`): how many agent steps of one run work at once, counting those waiting on you. A ready agent step past it waits in its place, with "Waiting: this run already has {n} agents working.", and starts when one ends, oldest first. A change applies to live runs at their next event. Other steps never wait on it.

## How a run ends

A run ends when nothing runs, nothing is ready and no retry waits:

- **`done`**, with the flow's output (its output contract applied);
- **`failed`**, with its failure's sentence (above), or "The flow ended at {step}, which ends the run as failed." at a `terminal: fail` step. After a failure nothing new starts; a step that was reached then waits: "Waiting: {step} failed, so nothing new starts until it is tried again.";
- **`stopped`**: **Stop** ends every step that runs ("Stopped with the run."), and the steps not reached stay so.

**Retry** from the failed step tries it again with the input it had, and lets the waiting steps go on. It answers, when it cannot:

- "Only a failed run can be tried again from a step."
- "{step} did not fail, so the run cannot be tried again from it."
- "{step} turned the work down {n} times, the most the flow allows, so the run cannot be tried again from it."
- "This run's intent is resolved, so the run cannot be tried again."
- "This run has used its 200 steps, so it cannot be tried again."

Stopping a run that has ended answers "This run has ended, so there is nothing to stop."

## Restarts

Runs are kept in the daemon's database and survive a restart. When the daemon starts, before it answers anything:

- every stop it could not send before is sent;
- each live run is taken up: the step runner is asked about each step that ran, a step it never started is started again with the same input, and an ending it reported meanwhile is applied;
- time limits and retries that came due while it was down fire at once. A run that only waits (for a retry, say) does not keep the daemon from exiting when it is idle.

A run this Helmsmith cannot read (from a newer one, or with a row that does not read) is kept as it is and never run: "This Helmsmith cannot read this run (it may be from a newer one)." Stop still ends it.

## Resolving the intent

The intent stays `Sent` while its run goes, and after: resolving it is yours. It is refused while the run is live ("This intent's flow is still running. Stop the run first."). When it is resolved, each integration copy that is clean is removed, with its branch kept. A copy is kept, with its sentence, when it has changes ("{name} was kept: it has changes that are not committed.") or could not be checked without running its repository's own programs ("{name} was kept: it could not be checked without running its repository's own programs."): its repository's hooks, filters and attributes never run while it is checked.

## A run's pull request

Once a run is done, failed or stopped, **Open pull request** delivers the work of one of its repositories: it pushes the run's branch there to `origin`, never forced, and opens a draft pull request into the copy's base branch with `gh`, or answers the one already open for that commit. It needs what [the flow's pull request](#the-pull-request) needs. Its title is the intent's; its body says which flow made it on which branch; a mention notifies no one.

It is refused, before anything is pushed:

- while the run goes: "This run is still going, so its work cannot be delivered yet.";
- for a repository the run has no copy in: "No working copy {name} is in this run." (`invalid_repository`);
- for a branch with nothing past its base: "{name}'s branch {branch} has no commits to deliver.";
- when the commit the copy was cut from is not on `origin`, whatever its base branch says now: "{name}'s copy was cut from commits that are not on origin. Push {base} first, so they are not published with the run's work." (a copy Helmsmith has no record of the cut for is not delivered: "{name}'s copy has no record of the commit it was cut from, so its work is not delivered from here.");
- when the branch holds commits `origin` has not got that another ref, a reflog or another worktree also holds: "{name}'s branch {branch} holds commits that are not on origin and are not this run's own (on another branch, a tag, the stash or a reflog). Publish them first, so they are not published with the run's work.";
- when the base has commits `origin` has not got: "{name}'s branch {base} has commits that are not on origin. Push them first, so they are not published with the run's work.";
- for a repository that is public (or may be), until you confirm, on every press: "This repository is public. The run's work will be visible to anyone. Confirm that before opening the pull request."

## Agent steps

Each agent step runs as a **step intent**: an intent of its own, made by the run without polish, titled "{role} · {the intent's title}", with its own slug and branch (`intent/<the intent's slug>--<the step>`). It is read-only for you: changing it answers "Made by the flow {id}. Change the flow, not this intent." Its copies are cut from the run's branch in every repository of the run, with no hook or filter of the repository run on them, and never in a sandbox. It is sent through the queue like any intent, so the queue's slots, limits and program holds apply to it.

- **The model** is the first binding of `accepts` whose model the program offers here; else the step's start fails: "{step} accepts no model {program} offers here." `config.model` and `config.effort` are checked before the run.
- **A repository with nested repositories** is refused at the step's start: "{step} cannot run here: {repository} holds a nested repository, so its work could not be merged."
- **The time limit** counts only the agent's turns: never a wait in the queue, a program hold, a wait on you or a merge.

## What a step agent is told

- **The brief** says it is one of several agents working on parts of the intent, which step and part is its own, to commit on its branch in each repository it changes, and not to push or open a pull request: the flow merges its branch and delivers the work. The step's `systemPrompt` and its output contract are added.
- **The first turn** is "Your part: {role}." with the step's input.
- **Later turns** say why the step runs again: "Your last attempt at this step ended with {error}. Try again.", "Your work on this step was sent back." with the reason and the findings, or "The person asked for this step to be run again."
- **Your guidance**, given at an approval, ends every later turn: "Guidance from the person: …".
- **The `NEEDS YOU:` line.** An agent that needs you to decide something ends its message with one line that begins `NEEDS YOU:` and asks it.

## When a step ends

- **A turn's end.** When a turn ends, its last message is the step's output, unless its last line begins `NEEDS YOU:`: then the step waits on you, with the question as its item ("{step}'s agent asks for you in its chat." when the line is empty). Your answer in the agent's chat is its next turn, judged the same way.
- **`AgentStopped`**: "{step}'s agent stopped before its part was done." (its turn died, or a restart cut it short) or "{step}'s agent was closed before its part was done." A turn the flow stops itself (Stop, a time limit, Run step again) ends with the line "The flow stopped this step." and leaves its agent open to you.
- **Outputs.** A text output is cut at 256,000 characters, with a marker saying how many were left out; a JSON output is at most 1 MB ("{step}'s output is {n} bytes; a JSON output may be at most 1 MB."). The output is masked as all agent text is.
- **Step done** ends the step with the agent's last reply, which is not judged by the `NEEDS YOU:` rule; it is refused while the agent's turn runs. **Run step again** stops the agent's turn and sends it the next one.
- **Retries and send-backs** are new turns of the same agent, in the same copies. A new agent is made only when the step's agent was closed; it is told its part, its input and the attempt's line.

## Merges

A step's work is merged into the run's branch only once its success is accepted: its output checked by its contract, and, when it has an approval, approved.

- **The merge** is a merge commit in every repository the step changed, with the message "flow {flow}: merge step {step}"; one merge at a time per repository; never a rebase.
- **No program of the repository runs:** no hook, filter or merge driver, one its configuration names included; git's own text merge is used for every file. A branch with a nested repository is not merged.
- **Only the run's own commits.** A commit `origin` has not got is the run's own unless another ref also reaches it: another local branch, a tag, the stash, or another remote's branch, or the reflog of a local branch or of the stash. Two things stay out of reach: a repository with reflogs turned off is checked by its refs alone, and a branch you deleted or a detached `HEAD` of yours is not seen.
- **`MergeConflict`**: "{step} could not be merged into {branch} in {repository}: the same lines changed in another step." The merge stops at the first repository that conflicts; the ones before it stay merged, and the sentence then ends "Its work is merged in {repositories} already." It is routed only by an error edge that names it, an error edge that names none, or `onError: continue`; otherwise the step waits on you, its output held, with two actions: ask the agent (`ask_agent`), which tells it "Merge {branch} into your branch in {repository}, resolve the conflicts, and commit.", and I merged it (`merged_by_me`), which checks the run's branch again ("{step}'s branch is not merged into {branch} in {repository} yet."). A check that cannot read what it needs is refused, never passed: "{step}'s working copies could not be read, so your merge was not checked.", "{repository} could not be read, so your merge was not checked." or "{step}'s branch in {repository} is gone, so your merge was not checked."
- **`MergeRefused`**: "{step}'s branch in {repository} holds commits that are not on origin and are not this run's own, so it was not merged.", "{repository} could not be merged without running its own programs, so {step} was not merged.", "{repository} has no git identity for the merge, so {step} was not merged.", and, when something the merge needs cannot be read, "{step}'s working copies could not be read, so it was not merged.", "{repository} could not be read, so {step} was not merged." or "{step}'s branch in {repository} is gone, so it was not merged." A merge that cannot read its inputs never counts as done. **Retry** from it merges again without a new turn.
- **`onError: continue`** leaves the work on the step's branch: "{step}'s work was not merged: it stays on its own branch.", or, when the merge stopped partway, "{step}'s work was merged in {repositories} only: the rest stays on its own branch."
- **A copy with changes, or a merge left unfinished,** holds the step on you: "{step} could not be merged into {branch} in {repository}: its integration copy has changes that are not committed." or "… a merge there was left unfinished."

## Approvals

A step with the `approval` tag waits on you once it succeeds ("Approve {step} of {flow}"), with its output, the role the tag names, the guidance fields it asks for, and its deadline, `slaMs` after it began to wait. An agent step's changed files are its branch against its base.

- **Approve** merges an agent step's work and goes on; each guidance field is kept and given to later turns.
- **Reject**, or the deadline ("No one decided within {hours} hours."), merges nothing: the run's branch is left as it was, and the work stays on the step's branch. The step's reject exit is routed with your guidance as its reason, or "The person turned this down." A later approval of the same step merges its earlier attempts' commits too.
- **Guidance** names only the approval's fields ("{step} asks for no {field}."), and gives each required one ("{step} needs {field}.").
- **Where Helmsmith differs from flow-spec:** the step's errors are routed by the step's own error edges; the reject counter is the step's own, so a gate with the tag shares one counter for its rejects and its approval's; a reject's reason is your guidance; a text output is cut as above, where flow-spec caps only the evidence it keeps.

## Publish steps

A `push-and-open-pr` step delivers the run's work as [a run's pull request](#a-runs-pull-request) does, while the run goes:

- **The repository** is the one its `repo` names, else the only one the run changed; else it ends `PullRequestFailed`: "{step} names no repository, and this run changed more than one: {names}.", "{step} names {name}, which is not a repository of this run." or "{step} found no repository of this run with commits to deliver."
- **Its output** is `{"prUrl": …, "prNumber": …, "branchName": …}`; a second publish of the same commit answers the pull request already open.
- **`title`, `body`, `base`** replace the run's own; **`draft: false`** opens a pull request that is not a draft.
- **A public repository** waits on you: approve publishes it, reject ends the step `PushRejected` ("You chose not to publish {repository}."). The question takes no guidance ("This question takes no guidance.").
- **The run's own branches** are its branch and its step agents' branches: a commit only they hold is pushed; one another ref holds refuses the push (`PushRejected`).
- **An approval on a publish step** is asked after the step has run, as for any step: when you are asked, the branch is pushed and the draft pull request is open. Approve lets the run go on; Reject, or the deadline, routes the step's reject exit and leaves both as they are. It is not a way to approve before anything is pushed.

**What the check of the run's own work guards against.** Before a publish step or **Open pull request** pushes, and before a step's work is merged, Helmsmith checks that the branch holds no commit `origin` has not got that is not the run's own. That stops a run from publishing your local work by accident: a step agent that merges, fast-forwards or resets onto another branch's commits, a base that moved, a tag or the stash. Anything the check cannot read refuses. It is not a guard against a step agent that edits git's own files on purpose (reflogs, a worktree's `HEAD`, git's settings) to hide where a commit came from: an agent working in a copy of your repository can write those files. The boundary against such an agent is isolation: run it in a container or a sandbox, whose copy is not in your repository.

## The run's end

- **`done`:** each step agent whose work is merged into the run's branch is closed, its chat ending with "Closed when the flow ended: its work is on {branch}.", and its clean copies removed (branches kept). An agent with work that is not merged stays open. Every step intent is resolved.
- **`stopped`:** every step intent is resolved; every agent stays open.
- **`failed`:** everything stays, so Retry can give a step another turn. When you resolve the run's intent, its step intents are resolved too, and the agents stay open.

## For people writing tools

| Route | Answer |
| --- | --- |
| `GET /v1/flows` | The list: `flows` (each with `id`, `description`, `where`, `branch`, `revision`, `valid`, `problem`, `not_run`, `deleted`, `read_only`, `steps`: the ids of its first six steps in the file's order, and `step_count`), `left_out`, `unreadable` (`file`, `reason`) and `kept` (`meta` or `runtime`). |
| `POST /v1/flows/fetch` | Fetches, then answers the list. |
| `GET /v1/flows/{id}` | The flow as its file holds it (`flow`), with `where`, `branch`, `revision`, `problem`, `not_run` and `read_only`. |
| `PUT /v1/flows/{id}` | Saves `{"flow": …, "base_revision": <the revision read, or null for a new flow>}`; `"replace": true` replaces a saved version that is not valid, from its revision or from null. Answers the new record. |
| `DELETE /v1/flows/{id}` | Deletes `{"base_revision": <the revision read, or null for a file named in unreadable>}`; answers 204. |
| `POST /v1/flows/{id}/pull-request` | `{"public_acknowledged": true}` once the person confirmed; answers `{"url": …}`. |

A refusal answers `{"error": <code>, "message": <sentence>}`, and for `invalid_flow` also `problem` (`path` and `message`). A flow whose id is `fetch` is read, saved and deleted at `/v1/flows/fetch` like any other.

A run's routes:

| Route | Answer |
| --- | --- |
| `POST /v1/intents/{id}/flow-run` | Starts `{"flow_id": …, "revision": <the revision read, or null>, "goal_id": null}`; answers 201 with the run. |
| `GET /v1/flow-runs?intent={id}` | The intent's runs, newest first: `{"runs": […]}`. |
| `GET /v1/flow-runs/{id}` | The run: its `state`, every step of its flow with its attempts, `needs_you`, `output`, `failure`, `executions`, `copies` and `branch`; with `?nodes=1`, every step's full output in `nodes`. |
| `POST /v1/flow-runs/{id}/stop` | Stops it; answers the run. |
| `POST /v1/flow-runs/{id}/retry` | `{"step": …}`: Retry from that step; answers the run. |
| `POST /v1/flow-runs/{id}/steps/{step}/done`, `…/again` | **Step done** and **Run step again**; answer the run. |
| `POST /v1/flow-runs/{id}/steps/{step}/merge` | `{"how": "ask_agent"}` or `"merged_by_me"`, for a step waiting on a merge. |
| `POST /v1/flow-runs/{id}/steps/{step}/decision` | `{"decision": "approve"}` or `"reject"`, with `steering` (at most 4,000 characters), for an approval or a publish step's public question (which takes none). |
| `POST /v1/flow-runs/{id}/pull-request` | `{"repository": <a copy's name>, "public_acknowledged": true}` once the person confirmed; answers `{"url": …}`. |
| `GET`, `PUT /v1/settings/flow-runs` | `{"agents_at_once": 1 to 16}`. |

A run's refusal is the same body, and for `flow_not_runnable` also `not_run`, every line (`id`, `step`, `message`). The event `flow_run_updated` carries the run as `GET` answers it, without `nodes`; it is published after every change of a run, in the order the changes were made.

The event `flows_changed` carries nothing: read `GET /v1/flows` again. It is published after a save or a delete, and when a read finds that what it reads from changed since the last read, whoever changed it: a pull, a fetch, a commit, a branch moved, or a runtime file edited by hand.

## What comes next

- **Running them in the app:** the run tab, with its steps, what waits on you, and its actions.
- **Later:** scheduled flows, tool and script steps, subflows, loops, and flows that make new work.
