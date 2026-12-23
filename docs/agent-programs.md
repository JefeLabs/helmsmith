# Agent programs

An **agent program** is the command-line program that runs an agent's turns: Claude Code, agy or Codex. A **runtime** runs agents, and its daemon decides which program runs each of them, where that program is found, and whether it may run. This guide says how, for the part that is built. Each program is also an **agent provider**, a built-in plugin that declares it (see [agent providers](plugins.md#agent-providers)); the daemon's own code that runs one program is its **adapter**.

Contents: [what an agent's program is](#what-an-agents-program-is), [where a program is found](#where-a-program-is-found), [versions](#versions), [a program turned off](#a-program-turned-off), [model and effort](#model-and-effort), [each program's sign-in](#each-programs-sign-in), [agy](#agy), [the status of each program](#the-status-of-each-program), [git](#git), [the event](#the-event), [what is refused](#what-is-refused), [an intent's program](#an-intents-program), [when a program keeps refusing](#when-a-program-keeps-refusing), [under cargo](#under-cargo), [the client](#the-client), [in the app](#in-the-app), [going back](#going-back), [every sentence](#every-sentence), [Claude Code alone runs in a container](#claude-code-alone-runs-in-a-container), [Claude Code alone runs in a sandbox](#claude-code-alone-runs-in-a-sandbox), [skill packs](#skill-packs), [not built yet](#not-built-yet).

## What an agent's program is

- **This build runs Claude Code and agy.** agy runs an agent's turns as [agy](#agy) says, and never a polish pass. Codex is an agent provider too, with its own plugin (`codex`), flag and version check, but this build has no adapter that runs it: a turn or a polish pass that would run it is refused with `This daemon cannot run Codex yet.`, and none starts; only the plugin's own version check runs `codex --version`, unless the guard denies the look-up (and no flag gives a file) or a flag names a file that cannot run (see [where a program is found](#where-a-program-is-found)). A flag that names a file that can run does not stop the check: that file runs it.
- **An agent keeps its program for its whole life.** Every agent made before this build is Claude Code's. A new agent may name its program (`program` on `POST /v1/agents`), and so may an intent ([an intent's program](#an-intents-program)); with none named, the agent is given the runtime's default program. A program this build cannot run is refused ([what is refused](#what-is-refused)), so every agent this build makes is Claude Code's or agy's.
- **The default program belongs to a runtime.** It is the `program` of that runtime's agent defaults (`GET` and `PUT /v1/settings/agent-defaults`, see [model and effort](#model-and-effort)), Claude Code until it is set. Each runtime's daemon keeps its own. The polish passes, a new agent that names no program and an intent that names none read it; in the app, the Program menu of Settings, Agent defaults, sets it ([in the app](#in-the-app)).
- **A program's state** is derived from its plugin and from a check of the plugin's command: the file the check found is the file a turn or a pass runs, whether it was found by the lookup or given by a flag. So what a plugin's status says of the command and what runs are the same thing.

## Where a program is found

**The lookup.** With no flag, a program's command (`claude`, `agy`, `codex`) is found by its bare name in a fixed list of absolute folders, never through a shell: each folder of the daemon's `PATH`, mise's shims folder, `/opt/homebrew/bin`, `/usr/local/bin` and `~/.local/bin`, in that order ([commands](plugins.md#commands) has the exact list). The first file that passes the trust rule is the program. Where Claude Code's own installers put it is found: `~/.local/bin/claude` (its native installer, a link to a file under `~/.local/share/claude/versions`), Homebrew's `/opt/homebrew/bin` and `/usr/local/bin`, and npm's global `bin` folder when it is on the daemon's `PATH`.

**The trust rule** keeps the daemon from running something another user could have put there. It passes over, silently:

- a relative entry of `PATH` (it would depend on the daemon's working directory);
- a folder that others can write, a folder that its group can write, a folder that a user other than root or the daemon's user owns, and a folder below any such folder on its way from `/` (a link on the way is followed, and its target's folders must pass too). Two cases of a group-writable folder are kept: the daemon's user, who is not root, owns it and its group is that user's private group (as for a file below); and, on macOS, root or the daemon's user owns it and its group is `admin` or `wheel`, whose members can already run anything as root, so that group's write changes nothing. Homebrew's folders (`/opt/homebrew/bin`, `/usr/local/bin`, its `Cellar` and `Caskroom`) and `/Applications` are `0775` in `admin`, and are kept;
- a file that is not a regular executable file (links are followed, and the target is what counts), that a user other than root or the daemon's user owns, that others can write, or that its group can write.

One case of a group-writable file is kept: the daemon's user owns it, that user is not root, others cannot write it, and its group is the user's own group, one whose id is the user's id (a private group, as a Linux gives: an npm that ran under a `umask` of `002` leaves its programs so). Only the ids are compared, never who is in the group. A group-writable file of root's (also for a daemon that runs as root), or in a group with another id, is refused: on macOS the group is `staff`, which every account of the Mac is in, so any of them could change the file, and an npm under a `umask` of `002` there is not found.

- **The rule holds for every command the daemon runs**, not for `claude` alone: `gh`, a secrets provider's command (which runs with secrets), `node` and a placed mise too.
- **The narrow case above is the daemon's.** The remote "Check the machine" runs its own script, which still refuses every group-writable file, so it can say a program is not found that the daemon there would run.
- **A folder its group can write is refused** as a file is, also when root or the daemon's user owns it, unless it is one of the two kept cases above: where the group is shared (macOS's `staff`), any member of it could replace what is in the folder.
- **A refusal has no sentence on screen.** The file is passed over and a later one in the lookup's order, if any, runs instead. With none, the program reads `not installed` although its file is there, and the sentence says nothing of the rule. The daemon's log has one line when a program was passed over because its folder's group can write it: `found in a group-writable directory; tighten permissions with chmod g-w`, with the program's name and the folder.
- **Not found at all:** a `claude` that is a shell alias or function, or that is only in the `PATH` a login shell builds. A daemon that the app starts has the app's environment, whose `PATH` may lack what a login shell adds. It finds `claude` in mise's shims folder, in `/opt/homebrew/bin`, in `/usr/local/bin` or in `~/.local/bin` whatever its `PATH` is, so put or link the program in one of them (with the modes above), or start the daemon with a flag.

**The flags.** `--claude-bin`, `--agy-bin` and `--codex-bin` give a program's command to the daemon instead of the lookup.

- A value that holds a `/` is a file, made absolute against the daemon's working directory when the daemon starts. That file is the program, with no lookup and no check of who owns it or who can write it, when it is a regular file (links followed) with an execute bit. Otherwise the program is `not installed`: the folders are never searched in its place.
- Any other value, but the command's own name, is a name that is looked up as the command is, trust rule included. A flag's default is the command's own name, which changes nothing.
- While a flag gives a command, an install of it is refused with `command_overridden`.
- A turn and a polish pass run the file the check found, a flag's or the lookup's.

**mise.** A version is read from `/` (as every check is), so a mise shim answers with mise's global version of the program, whatever a repository pins. A repository that pins another version can therefore be refused as too old although the version it pins would run there, or run although its own pin is too old. A mise shim that is run is told never to install (see [each program's sign-in](#each-programs-sign-in)).

**How this differs from before.** Before, `claude` was the first `claude` on the daemon's `PATH`, whatever it was, and a relative `--claude-bin` was resolved from each agent's folder. Now:

- It is found in more places: a daemon whose `PATH` lacks `claude`, one the app started without the login shell's `PATH`, finds one in the folders above.
- The trust rule can refuse a file that used to run: one in a folder others can write, or owned by another user, or writable by its group or by others, as above. `--claude-bin` still runs any file as given, so such a daemon can be started with it.
- A relative flag is made absolute at the daemon's start, and a bare name is looked up as a command is.
- A `claude` older than its minimum no longer runs (see [versions](#versions)). Nothing else that ran stops.
- The command lines, the output and the events of Claude Code are what they were.

## Versions

- **When the check runs:** for a program whose plugin may run, a check runs `<command> --version` on the file the lookup finds or a flag names. It does not run when the guard (`HELMSMITH_NO_PROGRAM_LOOKUP=1`) denies the look-up and no flag gives the program, and not for a flag whose file cannot run (the program reads `not installed`). A flag that names a file that can run does not stop it.
- **The minimum is its manifest's:** the `min_version` of the program's command, `2.1.331` for Claude Code (`0.151.0` for Codex, `1.5.18` for agy). The first version in the first line of `<command> --version` is compared with it. An older one does not run: a turn or a pass says `Claude Code 2.1.200 is older than 2.1.331, the oldest version Helmsmith works with. Update it on this runtime, then Check again in Settings, Agent defaults.` (the versions are the found one's and the minimum). A `claude` older than 2.1.331 ran before this build and does not now.
- **A version that cannot be read** (no version in the first line, a check that takes more than 10 seconds, or one that prints more than 64 KiB) still runs, and the daemon logs once per run, at `warn`, `Claude Code did not say its version; Helmsmith runs it anyway.`, naming the program and its plugin and no path. A program's version line can change without notice, and that must never stop every agent.
- **An answer is used for 60 seconds.** A program that is usable is used on an answer less than 60 seconds old. One is refused as missing or too old only on an answer less than 10 seconds old, and else it is checked again first, so a program installed by hand runs at the next message once the refusal is 10 seconds old, with no Check again. The consequences:
  - a turn's start can wait for one `--version`, at most 10 seconds, whenever the last answer is 60 seconds old or more, and a `--version` that hangs costs one such start 10 seconds: the check that timed out is held as a version that cannot be read, which runs, so the next starts are not made to wait for 60 seconds;
  - a program removed inside the minute is still read as usable, so the turn fails when the daemon starts it: the agent's message is `Agent process failed: failed to spawn harness process: ` and the system's error, and a pass says `polish pass N could not start Claude Code; check that it is installed, then retry`.
- **Codex's check** is given `CODEX_HOME=/dev/null/codex`, a folder nothing can make, so that asking Codex its version writes nothing under the home. It is a setting of the check alone: a run of Codex is never given it, and neither the manifest nor the binding's `fixed_env` names it.

## A program turned off

Disabling a program's plugin (`POST /v1/plugins/claude-code/disable`, and `/enable` to turn it on again) turns the program off on that runtime: its turns and its polish passes are refused, and nothing runs. A turn says `Claude Code is turned off on this runtime (its plugin, claude-code, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.` and a polish pass `polish pass N could not start: Claude Code is turned off on this runtime (its plugin, claude-code, is disabled).`

A plugin that is not disabled but whose commands may not run (one that failed to load or was stopped, or a daemon that is shutting down) reads `This daemon cannot run Claude Code yet.`; the plugin's own status says why. A program whose command is simply not found is a different case and reads `not installed`. Only a disabled plugin is said to be turned off. A turned-off agy or Codex says it is turned off, not that this daemon cannot run it.

A message to an agent whose program is turned off is refused before it is kept ([what is refused](#what-is-refused)). A turn that is refused after its message was accepted, because the program was turned off in the moment between the message's question and the turn's own, is kept in the agent's chat as `Agent process failed: ` and the sentence, and the agent ends the turn `dead`, as for any turn that fails.

## Model and effort

The model and the effort of each program are part of a runtime's agent defaults, in the `programs` member beside `program` (and beside the queue limit and the limits, which are not shown):

```json
{
  "program": "claude_code",
  "programs": {
    "claude_code": { "model": "example-model", "effort": "high" },
    "agy": { "model": null, "effort": null },
    "codex": { "model": null, "effort": null }
  }
}
```

- **Per program and per runtime**, and read at the start of each turn and each polish pass: a change reaches the next one and never changes one that is running.
- **An agent may have its own** model and effort, which its turns use over the runtime's: the agent's `model` and `effort`, each `null` for the runtime's, set with `PATCH /v1/agents/{id}` ([below](#an-agents-own-model-and-effort)). They are read at the start of each of its turns too, each on its own: an agent with its own effort and no model of its own takes the runtime's model, and so does one whose own model is not a model name (only a database edited by hand holds one; it is logged as below). A polish pass has no agent and takes the runtime's.
- **None is the program's own.** A model left out is the provider's `default_model` when its manifest has one (agy's is `gemini-4-carbon-medium`; Claude Code and Codex have none), else the program's own model, and no `--model` is given. An effort left out gives no `--effort`.
- **A model is a model name:** 1 to 100 ASCII letters, digits and `. _ : / @ [ ] -`, and not starting with `-`. A `PUT` with a model that is not one, in any of the three programs, is refused with `400 invalid_model` (`A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.`), and nothing is stored.
- **A stored model that is not a model name is no model.** A model stored before the check existed, or a database edited by hand, can hold any text, and no such text reaches a command line: the harness leaves it out and logs, by its kind alone and never its value, `a model that is not a model name was left out of a turn's request` (`a polish pass's request`). The log line is a `warn` the first time that text is seen and a `debug` after, until the stored value changes. `GET /v1/settings/agent-defaults` reports such a model as absent, so the app's whole-record save writes it away instead of being refused with `400`. The provider's `default_model` then applies, as when the runtime names none. A model that a request itself carries and that is not a model name is no model either, and the provider's does not replace it. The harness that builds `--model` refuses one again (`a model that is not a model name was left out of claude's command line`).
- **`--effort`'s words** are `low`, `medium`, `high`, `xhigh` and `max`. Claude Code is given `--effort WORD` after its `--model`, in a turn and in a polish pass. agy is given none: its effort is its model's name's ending ([agy](#agy)).
- **`HELMSMITH_POLISH_MODEL`**, set in the daemon's environment (blank means none), wins over the model of the defaults for Claude Code's polish passes, and for Claude Code only.
- **A `PUT` keeps what it leaves out.** It replaces `queue_limit` and `limits` whole (a body without `limits` turns every limit off). `program` and `programs` each replace what is stored only when the body has them: a body without them keeps what is stored, so an older app's save, which sends the queue limit and the limits alone, keeps the default program and each program's model and effort. A body with `programs` replaces all three entries whole, and a program it leaves out goes back to its own. The read of what is stored and the write are one step, so two saves at once never lose one's settings. `"program": null` and `"programs": null` are refused with `400`: leave the member out to keep it.
- **A default program this build cannot run, `codex`, is stored as given.** Every polish pass of that runtime then fails with `polish pass N could not start: This daemon cannot run Codex yet.` and a New agent that names no program and an intent's start that names none are refused too, with 409 `program_unavailable` and `This daemon cannot run Codex yet.`. Agents already made keep their own program. A person reaches it through the API only.
- **With `agy` as a runtime's default program**, a New agent that names no program and an intent's start that names none run agy, and every polish pass of that runtime fails with `polish pass N could not start: agy is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. They run under this runtime's default program: choose Claude Code in Settings, Agent defaults, to polish.`, since a pass runs under the default program whatever the intent's. Retry fails the same way until the default program is changed. A person chooses it in the Program menu of Settings, Agent defaults, which then says under the menu that intents are not polished ([in the app](#in-the-app)).

### An agent's own model and effort

`PATCH /v1/agents/{id}` sets them. Its body has either member, both or neither:

```json
{ "model": "sonnet", "effort": "high" }
```

- **A member left out keeps what is stored, `null` returns the agent to the runtime's, and a value sets it.** So `{}` changes nothing, and `{"model": null}` clears the model and keeps the effort. Only the members a body names are written, in one step, so two patches at once never undo each other's.
- **The answer is the agent** (`200`), as `GET /v1/agents/{id}` then gives it, and the same agent is published as `agent_updated`.
- **A turn in flight is not refused.** It keeps what it started with, and the next turn uses the choice.
- **A model is a model name**, as above. One outside the models the program lists ([the status](#the-status-of-each-program)) is taken as it is, and runs.
- **Three refusals**, each before anything is stored:
  - **409 `agent_closed`**: the agent is closed, also when it closes while the patch is checked.
  - **400 `invalid_model`**: a model that is not a model name, with the sentence above.
  - **400 `effort_unsupported`**, `This agent's program has no thinking levels.`: an effort for an agent whose program lists none (`efforts` in [the status](#the-status-of-each-program)), so an agent of agy, of Codex or of a program with no agent provider. `"effort": null` is taken. A daemon with no program status connected refuses no effort.

  An agent that does not exist is 404 `agent_not_found`, as on every agent route.
- **The log holds no model:** a change and a refusal log nothing, and a store that fails logs its own error.

## Each program's sign-in

An agent program's sign-in is the variables that pick its account or where its requests go, and the variable that names its own folder. Each agent provider's manifest declares them (`sign_in_variables`, `sign_in_folder`), and the daemon reads its rules from the manifests alone. In the code the rule is a `ProgramSignIn`, where the sign-in design says `SignInRule`; the app keeps its own copy of Claude Code's, which a test holds equal to the manifest's list. The rules are in [the agent's environment](plugins.md#the-agents-environment). Whether a program is signed in, the check that asks Claude Code, and which sign-in a program's agents use (the machine's own, a folder of the daemon's own, or what `[agent_env]` names) are in [sign-ins](sign-ins.md#the-assignment); that check says a sign-in is set, never that it works, and a sign-in the service refuses is caught at a turn by [the program hold](#when-a-program-keeps-refusing).

An agent's process is given, in this order, the later winning: the daemon's environment, minus the program's own sign-in variables when `[agent_env]` assigns it a sign-in or its choice is `own_folder`; each variable of `[agent_env]`, and with `own_folder` the program's own folder variable, which the daemon adds; the binding's `fixed_env`; and `MISE_NOT_FOUND_AUTO_INSTALL=false`. A container agent is given none of the daemon's own environment: only the variables `[agent_env]` names for its program, the binding's `fixed_env` and `MISE_NOT_FOUND_AUTO_INSTALL=false`, and never the folder variable, which names a path of the runtime's machine.

- **A variable of another program named in `[agent_env]` reaches that program's agents only.** So these eight, which were given to every agent from `[agent_env]` before, no longer reach Claude Code's agents: `OPENAI_API_KEY`, `OPENAI_BASE_URL`, `CODEX_API_KEY`, `CODEX_ACCESS_TOKEN`, `CODEX_HOME`, `GEMINI_API_KEY`, `GOOGLE_GEMINI_BASE_URL` and `AGY_ADC_AUTH`. Such a variable is not resolved for another program's agent at all: its command or reference never runs for it, and one that cannot resolve refuses nothing there. One that the daemon's own environment holds still reaches every agent, since an agent may run another program as a tool.
- **The binding's `fixed_env` wins over `[agent_env]`.** Today only agy's binding has one (`AGY_CLI_DISABLE_AUTO_UPDATE=true`), which every agy process is given: its turns, its passes, its version check and its plan run.
- **`MISE_NOT_FOUND_AUTO_INSTALL=false` is on every agent's process**, wins over everything, and is the same variable the plugin host gives every command it runs. A program that is a mise shim never starts an install of a pinned version that is missing: it fails, and the version has to be installed beforehand (an Install through the route, or mise itself).

### agy's variables

- **agy's sign-in is three variables.** agy's manifest declares `AGY_ADC_AUTH` (whether agy signs in with the machine's Google Cloud credentials), `GEMINI_API_KEY` (a Gemini API key, used when Gemini is agy's model provider) and `GOOGLE_GEMINI_BASE_URL` (where its requests go). `GOOGLE_API_KEY` and the Google Cloud variables (`GOOGLE_CLOUD_PROJECT`, `GOOGLE_CLOUD_LOCATION`, `GOOGLE_CLOUD_QUOTA_PROJECT`, `GOOGLE_APPLICATION_CREDENTIALS`) are not among them: what the daemon's environment has of them reaches agy's agents as any variable of it does, a sign-in assigned in `[agent_env]` does not remove them, and agy's key use is never read from them. agy's own help (`agy --help`, `agy help login`) names no key variable, so whether agy reads `GOOGLE_API_KEY` is not known here; if it does, an agent given one bills it while the daemon still counts agy as on its login.
- **agy's key use is read from the names, never from a value or a run.** agy runs on a key when its process would be given a non-empty `GEMINI_API_KEY`: one named in `[agent_env]`, or one the daemon's own environment held when it started (an inherited key reaches agy's agents unless `[agent_env]` assigns agy a sign-in). On a key, agy's plan windows are shown and hold nothing; on its login, a spent window holds agy's intents ([the plan hold](limits.md#the-plans-windows)). The daemon works it out from the names alone at its start, at Check again (`POST /v1/programs/check`), and whenever Secrets change (`secrets_updated`); it reads its own environment once, as it starts, so a key exported in a shell afterwards counts only after a restart. Each turn of agy also writes its own answer as it builds its process's environment, before it starts, never at its end: the latest of these wins, and a turn's write publishes nothing. When the names' answer differs from the one the daemon last published, or from a turn's answer written since, the daemon publishes `limits_updated` at once and wakes the queue, so naming a key lifts a hold and removing it brings the hold back, without waiting for a turn. Before any answer a hold counts agy as on its login, so a daemon that starts on its login publishes nothing for it. Only the answer is logged, at debug, never a name or a value. The same reading of names tells agy's sign-in check whether agy's agents run on a key, on Google Cloud credentials (`AGY_ADC_AUTH`, any value but an empty one) or on its stored login; with either of the first two the check runs nothing ([sign-ins](sign-ins.md#agy-and-codex)).
- **A version check, and agy's plan run (`agy -p /usage`), get only named variables of the daemon's environment.** Each that the daemon has, and no other: `PATH`, `HOME`, `USER`, `LOGNAME` and `SHELL` (who the user is and where programs are found); `TMPDIR`, `TMP` and `TEMP` (temporary files); `LANG`, `LC_ALL`, `LC_CTYPE`, `TZ` and `TERM` (language, time and terminal); `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME` and `XDG_RUNTIME_DIR` (where a program keeps its files); `SSL_CERT_FILE`, `SSL_CERT_DIR`, `CURL_CA_BUNDLE`, `NODE_EXTRA_CA_CERTS`, `HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY`, `http_proxy`, `https_proxy` and `no_proxy` (certificates and proxies, so a request reaches its service); and the desktop session's. On macOS those are `SSH_AUTH_SOCK` (the SSH agent), `__CF_USER_TEXT_ENCODING` (the user's text encoding) and `SECURITYSESSIONID` (the user's security session); on Linux, `DBUS_SESSION_BUS_ADDRESS` and `GNOME_KEYRING_CONTROL` (the session's bus, and the keyring reached through it), `SSH_AUTH_SOCK`, and `DISPLAY` and `WAYLAND_DISPLAY` (the desktop). They are passed so that a program that keeps its sign-in in the system's keyring, as agy keeps its login, reaches it from a check as from a terminal: on macOS a plan run given these variables alone reads the plan of agy's login. The daemon itself never reads the keyring. Then come the binding's `fixed_env` (`AGY_CLI_DISABLE_AUTO_UPDATE=true`) and the check's own three, `MISE_NOT_FOUND_AUTO_INSTALL=false`, `MISE_DISABLE_UPDATE_WARNING=1` and `MISE_STATE_DIR=/dev/null/mise` ([plugins](plugins.md)). No key and no `[agent_env]` variable reaches them: the plan run reads the plan of agy's login, which is the plan a hold is about.

## agy

agy runs an agent's turns in a worktree or a plain folder. The daemon gives it a configuration folder of its own and a log of its own for each run, and reads its plan with a run of its own.

- **Its own folder.** Every run of agy the daemon starts (a turn, a polish pass, the plan run) is given `--gemini_dir <home>/agy-home`, a folder of the daemon's own (`0700`), where agy keeps its configuration and its conversations; a resumed turn needs the same folder. So an agent run by agy has none of the owner's MCP servers, plugins, hooks or settings, which stay in the owner's own folder of agy's, and none of its turns lands in the owner's history. A way to give a runtime's agy agents MCP servers is not built. Apart from its version check (`agy --version`), the daemon never runs agy without the flag.
- **Its sign-in is the machine's.** agy keeps its login in the system keyring, one for the whole user, shared with the owner's own agy and with Antigravity's app ([sign-ins](sign-ins.md#agy-and-codex)). A Gemini API key in Secrets (`GEMINI_API_KEY` in `[agent_env]`) gives a runtime one of its own: agy's turns then run on the key, and are given `"modelProvider": "gemini"` in their `--settings` ([agy's variables](#agys-variables)). agy's row in Sign-ins is checked by its plan run ([sign-ins](sign-ins.md#agy-and-codex)).
- **Its model** is the agent's own model ([an agent's own model and effort](#an-agents-own-model-and-effort)), else agy's model in Agent defaults (`programs.agy.model`), else its manifest's default, `gemini-4-carbon-medium`, so agy is always given `--model`; a stored model that is not a model name is left out, and agy is given the next of these. agy takes no `--effort`: its effort is the model's name's ending (`-low`, `-medium`, `-high` or `-xhigh`; the two orchestrator models, `gemini-pro-orchestrator` and `gemini-pro-orchestrator-neon`, name none), and an effort set for agy in the defaults is not given to it.
- **Its logs.** Each run writes agy's own log, which the daemon names with `--log-file`: a turn's in `<home>/logs/agy/`, where the 50 newest are kept, and a plan run's in `<home>/logs/agy/plan/`, where the 10 newest are kept, so plan runs never push out a log a chat names. Only files with a log's name (`20261129T120000Z-1a2b3c4d.log`) are removed, and nothing else in the folder is touched. agy's log names the Google account it runs under: Helmsmith never reads one, and the daemon's own log never holds a line of agy's. A copy of the home that leaves the machine should leave `logs/agy/` out.
- **A turn that starts no step.** agy can wait without a word. A turn of agy that has begun no step 2 minutes after it started is stopped, and the agent's chat says `Agent process failed: agy did not start the turn within 2 minutes. Its log is LOG on this runtime.`, where `LOG` is that turn's log. The daemon's log never names the file. The turn counts as a run that failed before it began ([when a program keeps refusing](#when-a-program-keeps-refusing)).
- **A refused key or sign-in.** A turn whose result is an error that holds `API key not valid` (the key was refused) or `authentication required` (agy is not signed in) holds agy `refused`, as a refused sign-in holds Claude Code ([sign-ins](sign-ins.md#when-a-programs-sign-in-fails)). A run that agy reports `interrupted` was stopped, and counts nothing.
- **A model whose plan group is used up.** An agent given a model of its own whose plan group is used up (or a model agy does not know) has its turns fail with agy's error, shown in its chat: pick another model for that agent. Such a failure does not hold agy for its other agents ([when a program keeps refusing](#when-a-program-keeps-refusing)).
- **Its plan.** After the daemon's start check, at Check again (`POST /v1/programs/check`) and after each turn of agy, the daemon runs `agy -p /usage` in `<home>/agy-plan`, an empty folder of its own, with the version check's environment ([agy's variables](#agys-variables)), so it reads the plan of the machine's login and never a key's. An answer is used again for a minute, for the same agy file and version only, so an agy updated in that minute is read again at once. The windows it reads, and the hold on agy's intents they make, are in [limits](limits.md#the-plans-windows). Its row's checks in Sign-ins that nobody asked for read agy's last version check and its last answer for that file and version, whatever their age, and check or run only when there is none; a person's check there (Check now, Check all, the check after an assignment of agy) runs it anew, unless that answer may have cost a model turn (then Check again beside agy's plan note in Settings, Limits, first). A run that fails with agy's own refusal of its sign-in (`API key not valid`, `authentication required`) reads `unknown` on agy's row, with its own sentence, and holds nothing, and its text is never logged.
- **An agy that refuses its own folder.** When the plan run ends with an error that names `gemini_dir`, that agy (its file and its version) is `unsupported`, with `This agy does not take --gemini_dir, which Helmsmith needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it on this runtime, then Check again in Settings, Agent defaults.`, and runs nothing: no turn and no pass. Another file or version is not refused for it, and once that answer is a minute old the next plan run (Check again, or the daemon's start) reads the same agy again.
- **A worktree or a plain folder, never a container or a sandbox.** An agent of agy works in a worktree or in its repository's folder, on the runtime's machine. agy does not run in a container or a sandbox yet, and New agent refuses one: `agy does not run in a container yet. Choose Claude Code, or a worktree.` (409 `container_program_unsupported`, [isolation](isolation.md)), and `LABEL does not run agy here yet. Choose Claude Code, or no sandbox.` (409 `sandbox_program_unsupported`, `LABEL` being Strands Box or Docker Sandboxes, [sandboxes](sandboxes.md#programs)).
- **No polish pass under agy.** A pass runs under the runtime's default program, whatever the intent names ([an intent's program](#an-intents-program)), and none runs under agy: with agy as the default program, every pass fails with `polish pass N could not start: agy is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. They run under this runtime's default program: choose Claude Code in Settings, Agent defaults, to polish.`, and nothing is started or counted. Why: a pass reads the repository's folder, and agy's pass is given settings that refuse writing a file, running a command, MCP and `execute_url`, but nothing yet shows that agy keeps its reads inside the folder, or that its network, browser and sub-agent tools are refused, so a pass could read a file outside the folder and send it out. An agy intent on a runtime whose default program is Claude Code is polished by Claude Code, as before.
- **Installing it.** An Install through `POST /v1/plugins/agy/commands/agy/install` runs `mise use --global agy` (mise's name for it, which mise installs from `aqua:google-antigravity/antigravity-cli`: a native program that needs no Node.js). The oldest version that runs is `1.5.18` ([versions](#versions)). Every agy process is given `AGY_CLI_DISABLE_AUTO_UPDATE=true`, so no run the daemon starts updates agy.

## A sidekick

A sidekick is a terminal in an agent's folder that runs a fresh, interactive session of Claude Code, whatever the agent's own program. It is not the agent: it shares only the folder's files, and it has no chat and no cards. In the app it is the second entry of a terminal's `+` menu, "Sidekick: Claude Code here", or the Sidekick button in the agent's chat tab, which opens one the same way and is off, with the reason as its tooltip, when the menu's `+` is (all 4 of the agent's terminal tabs open) or the rail's Terminal is (an agent in a container, a sandbox or a flow run's step). An agy or Codex sidekick is not built yet.

- **Its program and sign-in are a turn's.** The daemon runs the Claude Code a turn of it would run, found once at the daemon's start (under `HELMSMITH_NO_PROGRAM_LOOKUP=1`, only where `--claude-bin` names it), with no argument, in the agent's folder. Its process gets the environment a turn of Claude Code gets ([each program's sign-in](#each-programs-sign-in)), made from a shell's: the variables Claude Code's sign-in resolves to, an inherited sign-in variable of Claude Code's left out when a sign-in is assigned, no other program's sign-in, and `MISE_NOT_FOUND_AUTO_INSTALL=false`. A shell beside it never gets the sign-in. A daemon that found no Claude Code, or whose Claude Code sign-in is held or cannot be resolved, refuses it with 409 `sidekick_unavailable` (`claude code is not ready on this runtime`), and the app says `Claude Code is not ready on this runtime.`
- **Its output is not masked**, as a shell's is not: whatever the session prints reaches the tab as it is. The deny rules a turn's settings carry (decision 440) reach a sidekick's Claude Code later, through its settings file; until then a sidekick reads and runs what Claude Code itself allows.
- **It is a terminal.** It counts against an agent's 4 terminals and the daemon's 16, it ends with its agent, and its end is the program's (`ended` with Claude Code's exit code). The daemon's log names its kind and its id, never a variable, a folder or what was typed.

## CLI mode

CLI mode is for working in an agent's own Claude Code session by hand, as you would in a terminal, and having what you did there in the agent's chat afterwards. The chat's header has a toggle at its right, `Chat` | `CLI`: CLI swaps the chat for a terminal running that session, and Chat ends it and brings its work into the chat.

- **It is the agent's own session, in its folder.** The daemon runs Claude Code as a turn of the agent would run it: the agent's session (`--resume`), its folder (an agent with a set starts in its start copy, with its other folders beside it), its sign-in, its model and thinking level, the other folders' deny rules (`--settings`), the skill packs and the appended prompt. An agent with no session yet opens CLI on a new session the daemon names up front (`--session-id`), and goes on in it once CLI has written it. An intent's agent waits for its start's first message: `CLI mode opens once the agent has a session: send it a message first.` An agent a prompt-based operation started waits until its first turn has ended: `This agent is starting an automatic task; try CLI when it's done.`
- **It is Claude Code as you would run it.** It starts in Claude Code's own asking mode (no `-p`, no `--dangerously-skip-permissions`), and keeps your settings, hooks and MCP servers; Shift+Tab changes the mode. A `/model` there lasts for that CLI only: it is never written back to the agent. A `/login` or `/logout` there changes the sign-in for every agent that uses it, and the daemon checks Claude Code's sign-in again when CLI ends. Claude Code may ask you to trust a folder; answer in the terminal (the line above the terminal says so). If Claude Code ends before it writes a new session, the agent keeps the session it had.
- **The toggle is off** while a turn runs (`Stop the turn to open CLI`), and for agy and Codex (`CLI mode is for Claude Code agents for now.`), for an agent in a container or a sandbox (`CLI mode is not available for an agent in a container or a sandbox yet.`) and for a flow run's step agent (`A flow run's step agent has no CLI mode.`). A refused open keeps the chat and puts the daemon's sentence on the toggle, such as `CLI mode cannot open now: this runtime's limits are holding new work.`
- **One writer at a time.** While CLI is open, a message to the agent is refused with `{name} is in CLI mode.`, and a close with `End CLI first; its work is brought into the chat.` A sidekick and CLI do not run in the same folder at once: `A sidekick cannot open while this folder is in CLI mode.`, and `CLI mode cannot open while a sidekick runs in this folder.`
- **The window that opened CLI holds it.** Its chat tab of the agent draws the terminal, and attaches again when you come back to the tab. Another window shows `{name} is in CLI mode.` in the composer's place, its toggle off (`CLI is open in another window.`), and cannot take it over; it offers `Use here` only once no window of the app holds it.
- **What the terminal shows is not masked**, as a sidekick's is not. What reaches the chat is: everything brought in is masked before it is stored or shown. The deny rules of the other folders reach CLI as they reach a turn.
- **Every end brings the work into the chat**: Chat, `/exit`, Claude Code ending by itself, the 10-minute detach, and a restart of the daemon (a CLI a stopped daemon left open is ended by its process id, then brought in at the next start; until then the agent stays in CLI). The chat gets a divider, `In CLI, 14:02 to 14:31`, then what was typed and answered, each row marked `CLI`. A rewind in CLI adds `Rewound in CLI: the agent no longer remembers the messages above this line.`, a compaction `Context compacted in CLI`, and a reply cut by the end `CLI ended during a reply`. The chat is never rewritten: rows are only added, each once however often the import runs. An import that keeps failing is given up after 10 tries with `CLI's work could not be brought into the chat. The agent's session still holds it.`, and the agent keeps the session it had.
- **Only the agent's own sessions are brought in.** A `/clear` starts a new session whose log names the session cleared: its work is brought in too, after `Context cleared in CLI`. An in-CLI `/resume` to another session is followed the same way, by the link Claude Code writes in it where the work goes on. The next turn goes on in the session CLI was last in. A session in the agent's folder whose log names none of the agent's (a sidekick's, or one you ran yourself) is never brought in, nor its usage counted; such a log is looked through only for those links (up to its first 64 MiB), and nothing else of it is kept. A sub-agent's own log is not brought in.
- **It is a terminal.** It counts against an agent's 4 terminals and the daemon's 16, and ends after 10 minutes with nothing attached. Esc goes to the terminal, and ⌘⇧↩ leaves a zoom.
- **Its tokens count** in usage and budgets on the day it ended, a rewound branch's and a sub-agent's included, each message once; its cost is not known. A CLI whose log could not be read is not counted.

## The status of each program

A runtime's daemon says what each program is and whether it runs there, in two routes (both need the daemon's token, as every route does; they came with `PROTOCOL` 9):

- **`GET /v1/programs`** answers from the answers the daemon already holds. It runs nothing and waits for nothing, so it answers at once.
- **`POST /v1/programs/check`** (the client sends `{}`, which the daemon ignores) is "Check again". It checks every program whose plugin may run and that is looked up (agy and Codex too, as listing the plugins does), and git ([git](#git)), all at once. A program whose plugin already has a check running joins that check; else it starts one that takes no held answer. It answers after all of them, each check at most 10 seconds, and after agy's plan run, which reads agy's plan when agy runs here and takes at most 15 seconds more, or longer while other plan runs, a turn's or one for agy's row in Sign-ins, are in progress (the daemon waits for them to end, then makes its own), with the same body as the `GET`. A client that gives up does not end the checks: their answers are kept.

Both answer a `ProgramsStatus`: every program in the order Claude Code, agy, Codex, and `git`:

```json
{
  "programs": [
    { "program": "claude_code", "plugin_id": "claude-code", "name": "Claude Code", "command": "claude",
      "state": "ok", "path": "/path/to/claude", "version": "2.1.332", "minimum": "2.1.331",
      "installable": true, "install_url": "https://example.invalid/setup",
      "message": null, "checked_at": "2026-11-29T10:00:00Z", "hold": null,
      "modes": ["ask", "plan", "agent"],
      "models": [
        { "id": "opus", "label": "Claude Opus", "note": null },
        { "id": "sonnet", "label": "Claude Sonnet", "note": null },
        { "id": "haiku", "label": "Claude Haiku", "note": null },
        { "id": "opus[1m]", "label": "Claude Opus", "note": "1M context" },
        { "id": "sonnet[1m]", "label": "Claude Sonnet", "note": "1M context" }
      ],
      "efforts": ["low", "medium", "high", "xhigh", "max"],
      "sign_in_variables": ["CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX",
        "CLAUDE_CODE_USE_FOUNDRY", "CLAUDE_CODE_USE_MANTLE", "CLAUDE_CODE_USE_ANTHROPIC_AWS",
        "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY",
        "CLAUDE_CODE_OAUTH_TOKEN", "CLAUDE_CODE_OAUTH_REFRESH_TOKEN", "AWS_BEARER_TOKEN_BEDROCK",
        "ANTHROPIC_AWS_API_KEY", "ANTHROPIC_FOUNDRY_API_KEY", "ANTHROPIC_FOUNDRY_AUTH_TOKEN",
        "ANTHROPIC_IDENTITY_TOKEN_FILE", "ANTHROPIC_PROFILE", "ANTHROPIC_FEDERATION_RULE_ID",
        "ANTHROPIC_BASE_URL", "ANTHROPIC_CUSTOM_HEADERS"],
      "sign_in_folder": "CLAUDE_CONFIG_DIR" },
    { "program": "agy", "plugin_id": "agy", "name": "agy", "command": "agy",
      "state": "ok", "path": "/path/to/agy", "version": "1.5.18", "minimum": "1.5.18",
      "installable": true, "install_url": "https://example.invalid/agy-install",
      "message": null, "checked_at": "2026-11-29T10:00:00Z", "hold": null,
      "modes": ["agent"],
      "models": [
        { "id": "gemini-4-neon-high", "label": "Gemini Neon (High)", "note": null },
        { "id": "gemini-4-neon-xhigh", "label": "Gemini Neon (XHigh)", "note": null }
      ],
      "efforts": [],
      "sign_in_variables": ["AGY_ADC_AUTH", "GEMINI_API_KEY", "GOOGLE_GEMINI_BASE_URL"],
      "sign_in_folder": null },
    { "program": "codex", "plugin_id": "codex", "name": "Codex", "command": "codex",
      "state": "unsupported", "path": null, "version": null, "minimum": "0.151.0",
      "installable": true, "install_url": "https://github.com/openai/codex",
      "message": "This daemon cannot run Codex yet.", "checked_at": null, "hold": null,
      "modes": ["agent"], "models": [], "efforts": [],
      "sign_in_variables": ["CODEX_API_KEY", "OPENAI_API_KEY", "CODEX_ACCESS_TOKEN",
        "OPENAI_BASE_URL"],
      "sign_in_folder": "CODEX_HOME" }
  ],
  "git": { "state": "ok", "path": "/path/to/git", "version": "2.47.1", "message": null,
           "checked_at": "2026-11-29T10:00:00Z" }
}
```

- **`plugin_id` and `command`** are `null` for a program with no agent provider among the plugins the daemon honours (that program reads `unsupported`).
- **`path`** is a file on the runtime's machine: shown to the holder of the token, never logged. `version` and `minimum` are the version found and the command's `min_version`. `install_url` is the command's own, if it has one.
- **`message`** is the state's sentence ([every sentence](#every-sentence)); `ok` and `unchecked` have none.
- **`checked_at`** is when the last check of the program's plugin ended. It is `null` while the program is `unchecked`, and for a program the guard denies the look-up of (nothing was checked).
- **`hold`** is `null` while the program is not held on this runtime, and its hold while it is ([when a program keeps refusing](#when-a-program-keeps-refusing)). A reader that does not know the member ignores it, and a reading without it is not held.
- **`modes`** are the modes the program's turns can run in: the modes its agent provider's manifest names (`modes` in [agent providers](plugins.md#agent-providers)), in the order `ask`, `plan`, `agent`, whatever its state: all three for Claude Code, and `agent` alone for agy, Codex and a program with no agent provider. A reading without it, from an older daemon, lists none.
- **`models`** are the models a person may choose for the program's agents, in the order its agent provider's manifest lists them (`[[provides.agent.models]]` in [agent providers](plugins.md#agent-providers)), whatever its state: each its `id` (the name the program is given as its model), its `label` and its `note` (`null` when it has none). Claude Code's are the five above, whose ids are Claude Code's own aliases and name no version; agy's are its 24 under agy's own names (two shown above); Codex and a program with no agent provider list none. A reading without it, from an older daemon, lists none.
- **`efforts`** are the program's thinking levels, from `low` to `max`, of the words its manifest's `efforts` names: all five for Claude Code, and none for agy, Codex and a program with no agent provider, which have no thinking levels. A reading without it, from an older daemon, lists none.
- **`sign_in_variables` and `sign_in_folder`** are the sign-in variables and the folder variable its agent provider's manifest declares (`sign_in_variables` and `sign_in_folder` in [agent providers](plugins.md#agent-providers)), whatever its state: the rule the daemon itself goes by when it decides whose sign-in a variable of `[agent_env]` is. They are `[]` and `null` for a program with no agent provider. A reading without them, from an older daemon, lists none; the app then knows only the sign-in variables the sign-ins overview's agents rows name. Settings' Sandbox part reads them so that a name the daemon never gives a sandboxed agent, because a loaded provider declares it, never offers a route.

**The states, and when each is set.** One derivation gives them, and it is the one a message, New agent and an intent's start ask, so the status never says `ok` for a program they refuse. It reads these in order, and the first that applies is the state:

1. `unsupported`: the program has no agent provider, or its plugin cannot run its commands although it is not disabled (it failed to load or was stopped, or the daemon is shutting down).
2. `turned_off`: its plugin is disabled.
3. `unsupported`: this build has no adapter that runs it (Codex). It reads so before any check, and shows a `path` and a `version` once a check has found it.
4. `missing`: the guard denies the look-up and no flag gives the program (`checked_at` is `null`); or a check found no file; or the file a flag gave cannot run.
5. `unchecked`: it is looked up and may run, and no check of its plugin has ended.
6. `too_old`: the file found says a version older than `minimum` (`version` is the found one).
7. `unknown_version`: the file runs but its first line holds no version, so it runs anyway; its `message` is `PROGRAM did not say its version; Helmsmith runs it anyway.`
8. `ok`: it runs and its version is known.

`signed_out` is set by one thing in this build, a program's hold whose reason is a sign-in's (`refused`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in` or `gone`), and only while the hold stands (not while it probes) and only where the state would otherwise be `ok` or `unknown_version`. A program that is `missing`, `too_old`, `turned_off` or `unsupported` keeps that state: it cannot run at all, which is worse and more useful to say ([the status of a hold](#the-status-of-a-hold)).

`unsupported` is set for agy by one more thing: its last plan run, of the same file and version, ended with agy refusing `--gemini_dir` ([agy](#agy)). It is set only where the state would otherwise be `ok` or `unknown_version`; `path` and `version` are the ones found, and `message` is that refusal's sentence ([every sentence](#every-sentence)).

- **`unchecked` until a check ends.** `GET` never starts a check, so a program looked up and not yet checked reads `unchecked`, Claude Code among them while the check at the start runs.
- **`installable`** is true when the command has a mise package the install route can use, no flag gives the command, and the look-up is not denied: so it is false under a flag and under the guard. The install route's own refusals are as they were.
- **The ages.** The status reads whatever answer is held, of any age. A message uses a program that is usable on an answer less than 60 seconds old, and refuses a program as missing or too old only on one less than 10 seconds old, else it checks first ([versions](#versions)).
- **The check at the start.** The daemon checks, in the background and once, each program this build can run (Claude Code and agy), publishes what it found, then makes agy's plan run ([agy](#agy)). The start never waits for them, and git is not part of it. A message, a New agent or an intent's start that comes while it runs waits for it, joined, at most its 10 seconds: so on a machine where `claude --version` is slow, the first reply after a start begins that much later.
- **The app's connect.** The app reads this status at connect, beside the secrets and sign-ins overviews, and again at each `programs_updated`, and shows it as [in the app](#in-the-app) says; Settings' Isolation group draws the container engine's part of it. Its connect also reads the plugin list, which joins the start's check of Claude Code and agy while that check is still running, and runs Codex's `--version` itself, at once, at most 10 seconds, as it did. Reading this status did not change the plugin list's read, which still waits for them.
- **503 `programs_unavailable`.** A router built with no program status (only a router a test builds by hand) answers both routes `503 programs_unavailable` with `the program status is not connected`. A daemon connects one before it serves.

## git

git's line of the status is `state` (`ok`, `missing` or `unchecked`), `path`, `version`, `message` and `checked_at`.

- **git is checked when a person asks**, by `POST /v1/programs/check`, and by nothing else: not by `GET`, and not at the daemon's start. Where git is not installed, running it can open the system's dialog offering to install it, and a daemon whose repositories are all plain folders needs none; a check a person asks for may open that dialog, a start may not. git reads `unchecked` until the first check.
- **It is found as the daemon runs it.** A `--git-bin` value that holds a `/` is that file, made absolute against the daemon's working directory; any other value (`git`, by default) is looked up as the first file with an execute bit of that name in an absolute folder of the daemon's `PATH` (a relative entry is skipped). The file is run as every check runs a program: `<file> --version` from `/`, mise never allowed to install, at most 10 seconds. The daemon's own runs of git are unchanged.
- **`missing`** when no file is found, or its `--version` fails or prints nothing. Its `path` and `version` are `null`, and its `message` is `git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.`
- **`ok`** when `--version` printed a line. Its `version` is the first version in that line, and `null` when the line holds none: git is `ok` with no version.
- **git refuses nothing.** A message, New agent and an intent's start never ask it; the status only tells a person that agents on this runtime cannot work on a repository that has source control.

## The event

`programs_updated` (`{"type":"programs_updated","data":{}}`) carries nothing: a client that hears it reads `GET /v1/programs`.

- **It is published when the status changes**: a program's or git's `state`, `version`, `path`, `installable` or `message`. `checked_at` is set aside, so a check that finds what was found before publishes nothing.
- **Whoever's check found the change.** `POST /v1/programs/check`; the check at the start; a message's own check, so a program installed by hand and found when a message asks (once its refusal is 10 seconds old) is announced; a turn that was started on a file that is not there (the answer is forgotten, the program is checked again in the background, and the turn fails at once as before); a read of `GET /v1/programs` that finds a change in the answers held; agy's plan run (an agy that starts or stops refusing its own folder); and a program's plugin turned on or off, installed or given settings. Listing the plugins runs a check that publishes nothing of its own: the change is published by the next of those.
- **At a daemon's start.** The status the start compares with is derived before the start's check begins. A daemon given a flag publishes one event at its start (its program's line goes from `unchecked` to what the check found), and one under the guard with no flag checks nothing and publishes nothing.
- **Who listens.** The queue's scheduler runs a pass on it ([what is refused](#what-is-refused)). The app reads the status again on it.

## What is refused

A program that is not usable (`turned_off`, `unsupported`, `missing` or `too_old`) is refused where a person would otherwise start work under it. Every refusal is **409 `program_unavailable`**, its body `{"error": "program_unavailable", "message": SENTENCE}`, and **before anything is kept or made**.

- **A message or chat** (`POST /v1/agents/{id}/messages`, `POST /v1/agents/{id}/chat`) asks the agent's own program once the agent is claimed, and the sentence is the message's ([every sentence](#every-sentence)). Nothing is kept: no message, no turn, and the agent's state is left as it was (an agent that was `dead` is still `dead`). A refusal can take up to 10 seconds (a stale refusal is checked first), and the agent is claimed meanwhile: a second message to it in that time is `turn_in_progress`.
- **New agent** (`POST /v1/agents`) asks the program it names, else the runtime's default one, and the sentence is New agent's. No agent, branch or worktree is made. It is refused also for a `--claude-bin` whose file is gone, a `claude` older than 2.1.331, and a `claude` that is only a shell alias or function (found by neither lookup, as always). A program word the daemon does not know is `400 bad_request`, as any body that does not read.
- **An intent's start**, by the scheduler or by Send, asks the intent's program, else the default one, after the plain-folder check and before the agent's environment is resolved and before git runs. No agent, branch or worktree is made. Its stored start error is `could not start the agent: ` and the sentence of an intent's start, which a person reads in the intent.
- **Send** (`POST /v1/intents/{id}/send`) on a **Complete** intent that would start now is refused 409 `program_unavailable` with that sentence, and writes the start error; **the intent stays Complete**, and nothing starts it later: a person sends it again. A Send that queues the intent (it waits for a dependency, the queue limit, a hold or a folder) asks no program yet.
- **A held program** ([when a program keeps refusing](#when-a-program-keeps-refusing)) refuses a message or chat with **409 `program_held`**, before anything is kept, and a polish pass with `polish pass N could not start: ` and the hold's sentence. An intent's start does not fail for it: the intent stays Queued, with no start error and nothing made. Send on a Complete intent of a held program queues it. The hold's sentences are in [every sentence](#every-sentence).
- **A Queued intent waits and starts on its own** at a later pass, once the program is usable. Its start error is said once while it repeats. **No timer tries it again.** A pass runs on an agent's update or closing, an intent's resolve, a limit's sample while a limit keeps an intent waiting, a change of the secrets, a change of the queue limit, an intent's program being set, and `programs_updated`: a program turned back on, or installed by hand and found by a check, wakes it with nobody touching the intent. The end of a program's timed hold is a `programs_updated` too, so it starts the waiting intent the same way.
- **Feedback.** A feedback Submit, and an idea's "Create implementation intent", make an intent and never start its agent (the intent is sent as any other), so they are not refused: Send on that intent is.
- **A file that is gone after the answer.** A program that was found, and whose file is gone when the turn starts, is not refused: the message is accepted and the turn fails as before ([versions](#versions)).
- **A `claude` that is a mise shim** whose pinned version is not installed is not refused: its `--version` fails under the check's settings, so it is `unknown_version`, which runs; the turn fails and nothing is installed ([each program's sign-in](#each-programs-sign-in)).
- **"Not installed" for a file that is there.** A program whose file the look-up's trust rule refuses reads `not installed`, and the sentence says nothing of the rule; [where a program is found](#where-a-program-is-found) lists those files.
- **One race stays open.** A program turned off after an intent's start asked and before its agent's first message leaves an agent that was made, whose first turn fails: the agent is `dead`, the intent `Sent`, and the agent can be messaged again.
- **The log.** The daemon's log says `the program cannot run here` for every refusal above, and never the sentence, which can name the file a flag gave.

### A message's mode

A message or chat body may carry `mode`: `ask`, `plan` or `agent`. A body without it is `agent`, and a word that is none of them is `400 bad_request`, as any body that does not read. The person's message is kept with its mode, and its turn runs in that mode. An intent's turns run in `agent`. Once the agent is claimed, and before its program or anything else is asked, a mode is refused **before anything is kept** (no message, no turn, no process, and the agent's state left as it was):

- **400 `mode_unsupported`**, `Claude Code is the only program with Ask and Plan.`: a mode the program's agent provider does not name (`modes` in [the status](#the-status-of-each-program)), so Ask or Plan to an agent of agy or Codex. A daemon with no program status connected refuses no mode.
- **409 `mode_unavailable`**, `Ask and Plan are not available for an agent in a Strands Box yet.`: Ask or Plan to an agent in a Strands Box.
- **The log** says the code and the mode's word, at `debug`, never the sentence.

Ask and Plan leave out the person's own Claude Code settings, so a key or key helper set there reaches Agent turns only. When an Ask or Plan turn signed in another way than the agent's Agent turns, the chat says so after the turn's reply, in a line of the daemon's own: `This turn signed in another way than this agent's Agent turns. Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.` It is a message of kind `notice` whose part has the severity `warning` and the source `sign_in`, never a reply: the chat's stream carries it as that part (a `data-part`), never as text, and the app draws it as a row of its own, its sentence after a warning mark, once the turn has ended. It is said once for each pair of the Agent turns' way and another, until an Agent turn signs in another way; it is forgotten when the agent is closed or its program or sign-in (which of its sign-in variables the turn is given) changes, and is not kept across a daemon restart, so an Ask or Plan turn before the agent's next Agent turn says nothing. An Ask or Plan turn that found no sign-in at all never says it signed in another way, since it did not sign in: its failure in the chat gives Claude Code's own words, and a line of the daemon's own after it, a `notice` of the same kind, gives the reason alone, whether or not the agent's Agent turns found a key source (it says where a key set in those settings reaches, which is true however they sign in): `Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.` That line is said once for the agent, and once more after an Agent turn signs in another way than the Agent turns before it (the first Agent turn's way is no change) or the notice is forgotten as above; after a daemon restart, the first such turn says it again. An agent in a container or a sandbox is never told: its turns sign in with what the container or sandbox carries.

## An intent's program

`PUT /v1/intents/{id}/program` with `{"program": "claude_code"}` names the program the intent's agent runs under; `{"program": null}` gives back the runtime's default. The member must be there: a body without `program` (`{}`) is `400 bad_request`, since a missing member would otherwise clear it by mistake.

- **Until it is Sent.** A draft that is not being polished, a Complete intent and a Queued one accept it; a draft being polished is `409 polishing`, and a Sent or Resolved intent `409 invalid_state`. Setting it publishes the intent and wakes the scheduler, so a Queued intent that waited on a program is tried at once.
- **An intent names no program** by default: it follows the runtime's default program (`program` of the agent defaults) when it starts.
- **A polish pass is not the intent's.** It runs under the runtime's default program, whatever the intent names.

## When a program keeps refusing

Without a hold, a queue of intents would start one after another into a usage limit or a refused sign-in, each making an agent, a worktree and a branch that fails at once. The **program hold** stops that: when a program keeps refusing, the daemon holds it, and the program's new work waits until the hold ends. It is always on. It is not a limit anyone sets (it is not one of [the limits](limits.md)), it works with every limit off and with no limits monitor connected, and nothing turns it off.

**A hold is one program's on one runtime.** Each runtime's daemon keeps its own holds, as it keeps its own limits: a hold on one runtime says nothing of the same program on another, and nothing is shared or added up across runtimes.

**Who holds.** Two things hold a program. The program hold's own reading of a run counts the readings below (`limit`, `refused`, `failing`). The sign-in service, which knows which sign-in each program's agents were assigned ([sign-ins](sign-ins.md#when-a-programs-sign-in-fails)), sets and lifts the hold too, with reasons of its own: `account_on_hold` and `organization` (a turn found the account on hold, or that its organization does not allow the sign-in), `signed_out` (a check found the program not signed in), `other_sign_in` (a check or a turn found another credential than the one assigned) and `gone` (the sign-in assigned in Secrets was removed). It sets `refused` too, with the sign-in's own sentence. [Sign-ins](sign-ins.md#when-a-programs-sign-in-fails) says who sets and lifts each, and in which cases a check holds nothing.

**What counts.** A run of a program (a turn of any of its agents, or a polish pass under it) that ends failed is read as one of these:

| Reading | Claude Code | agy | Codex | Holds after |
| --- | --- | --- | --- | --- |
| `limit` | a `rate_limit_event` whose status is `rejected` during the run | none: agy's plan hold is the limits' own ([limits](limits.md#the-plans-windows)) | none: this build does not run it | one run |
| `refused` | an `assistant` line whose `error` is `authentication_failed`, `account_on_hold` or `oauth_org_not_allowed`, an `assistant` or `result` line whose `api_error` is `no_credential` (no sign-in at all; not counted in an Ask or Plan turn, below), or a `result` whose `is_error` is true and whose `api_error_status` is 401 | a `result` whose `status` is an error (not `SUCCESS` or `WAITING`) and whose `error` holds `API key not valid` or `authentication required` | none: this build does not run it | one run |
| cannot tell (`failing`) | a failed run with neither reading that printed no assistant text and used no tool: it never began its work, unless it refused one of the turn's own options, or it ran on its agent's own model and the program answered with its own error result (neither counted, below) | as Claude Code's, and a turn or a pass that starts no step within 2 minutes ([agy](#agy)); a run that agy reports `interrupted` (stopped) counts nothing | none: this build does not run it | two runs in a row |

- **A reading outranks the rest.** A refusal comes first, then a `rejected` plan reading, then the text: a run that used tools and then hit the usage limit holds the program for the limit.
- **A run that did its work and then failed answered.** A run that completed, or that printed assistant text or used a tool before it failed, shows the program itself works: it holds nothing and sets the count of runs that failed before they began back to 0. A run whose turn completed (a `result` that is not an error) and that then exits badly counts as answered too, whatever refusal or plan reading it showed earlier. A `result` line's 401 is read only when its `is_error` is true; a 401 on a result that is not an error is no refusal. The count is per program on one daemon, across all its agents and polish passes.
- **Not counted, and the count stays as it is:** a run the daemon stopped, a polish pass that timed out, a folder that is gone, a program that could not be started (that program is `missing`), and a turn whose Claude Code refused one of the turn's own options as unknown before it printed assistant text or used a tool, in any mode, Agent included: the turn fails with the daemon's sentence that names the option, and the runtime's other turns still run. Not counted in the same way: a turn whose agy refused its model as one it does not know (agy says so before any turn); a turn fails with `agy does not know the model MODEL. Choose another where this agent's model is set: on the agent, on the operation or flow step that started it, or for agy in Agent defaults.`, whether the model is the agent's own or agy's model in Agent defaults, and a polish pass with `agy does not know the model MODEL, agy's model in Agent defaults. Choose another there.`, so a model agy has dropped never holds agy. Only agy's refusal of the very model it was given, before the run began, reads so; any other failure is read as before. A turn that printed text or used a tool before such a refusal answered, as above. Not counted either: an Ask or Plan turn whose only refusal is no sign-in at all (an `api_error` of `no_credential`). Ask and Plan leave out the person's own Claude Code settings ([a message's mode](#a-messages-mode)), so a key or key helper set there reaches Agent turns only, and such a turn says nothing of the sign-in the Agent turns use: it fails with Claude Code's own words in its chat (and the reason after them, as [a message's mode](#a-messages-mode) says), the sign-in service is not told of it, and the program's Agent turns and queued intents still run. The same refusal in an Agent turn, or beside a refusal of another kind, holds as above. Not counted either, for any program: a turn on its agent's own model, one that differs from the program's default (Agent defaults' model for the program, else its manifest's default), whose program answered with its own error result and showed no refusal and no `rejected` plan reading. Such a failure is the model's (its plan group used up, or a model the program does not know), so the turn fails with the program's own error in its chat and the program's other agents still run. A crash, or a run that gave no result, on the agent's own model still counts, and so does every failure on the default model. With no default model named (neither in Agent defaults nor in the manifest; Claude Code's manifest names none), any model of the agent's own is its own choice and counts as its own, even one that names the model the program would run anyway.
- **A polish pass has no stream.** It shows only a 401 or an `api_error` of `no_credential` on an error result (`refused`), a completion (answered) or nothing, so every other failure of a pass counts nothing: a program whose turns work and whose passes only fail is not held by them.
- **A reset time** in the reading that the plan's own rule believes ([the plan's windows](limits.md#the-plans-windows): after the reading, and within 8 days of it) ends a `limit` hold at that time; with none believed the back-off below applies.

**What is held, on this runtime and for that program only.**

- Its **queued intents** stay Queued: the queue does not try them, so they get no start error and nothing is made. An intent counts as the program's by its own program, else the runtime's default program. The other programs' intents start as usual.
- A **message or chat** to one of its agents is refused before it is kept, with 409 `program_held`; the agent keeps its state.
- A **polish pass** under it does not start: `polish pass N could not start: ` and the hold's sentence.
- **Send** on a Complete intent of the program queues it (200, Queued).

A start asks the hold twice: when it begins, and again just before its worktree is made. A hold made while its environment resolves therefore stops it, and nothing is made: the intent stays Queued, with no start error. A hold made while the worktree is being made does not stop that start, which goes on as a running turn does; when its run ends, only a refusal changes the hold (it becomes `refused`).

**What is never held.** A turn that is running finishes as it would have. The hold never stops, closes or edits an agent, and starts nothing by itself. **New agent** still works, since it sends nothing. The other programs' agents, messages and passes go on.

**How long.**

| Reason | The hold ends |
| --- | --- |
| `limit` with a believed reset time | at that time |
| `limit` with none, and `failing` | after the back-off: 15 minutes the first time, twice the last each time a probe fails again, at most 4 hours (15, 30, 60, 120, 240 minutes, then 240 again) |
| `refused`, `account_on_hold`, `organization` | when a person presses Try again, or a check lifts it ([sign-ins](sign-ins.md#when-a-programs-sign-in-fails)), and never by time |
| `signed_out`, `other_sign_in`, `gone` | when the sign-in service lifts it ([sign-ins](sign-ins.md#when-a-programs-sign-in-fails)): never by time and never by Try again |

A timed hold ends at its time, or within a minute of the computer waking if it slept past it: the daemon's timer wakes at least once a minute and reads the clock again.

**Probing.** When a timed hold ends, the program is **probing**: the queue starts at most one intent of it until that run ends, and a person's message or a polish pass is let through and is a probe too. The first counted ending of a run of the program decides:

- it answered (completed, or failed after text or a tool): the hold is gone, and the next hold starts at 15 minutes again;
- it hit a `limit`, was `refused`, or failed before it began (one such run is enough while probing): the program is held again, until a believed reset time, else for the next back-off, and for a refusal until a person clears it. The hold's `since` is kept, since the program was not well in between;
- it was not counted (a stop, a timeout): it decides nothing.

The one start of a probe is claimed until the agent it makes ends its run, and a start that fails before its first turn gives the claim back. Another run of the program that ends without counting never frees a second start.

**Try again.** `POST /v1/programs/{program}/try-again` (no body; `{program}` is `claude_code`, `agy` or `codex`) ends the hold at once and the program is probing, then answers the status of every program ([the status of each program](#the-status-of-each-program)). It is **the person's**: nothing calls it by itself. The hold stays as a row marked probing, and the back-off is kept, so a probe that fails again doubles it. For a program that is not held it answers the same status and changes nothing, and so for a hold whose reason Try again does not lift: `signed_out`, `other_sign_in` and `gone`, which it never lifts because the program could then run a turn under another sign-in than the assigned one, and a reason this build does not know. It lifts `limit`, `refused`, `failing`, `account_on_hold` and `organization`. An unknown program is `400 unknown_program` with `The program is claude_code, agy or codex.`, which never repeats what was sent. **For a refused program, sign it in first:** Try again probes at once, and a program that is still signed out is refused again, at the cost of one run.

**What a restart keeps.** A row per held program is kept in the database (`program_holds`): its reason, when it began, its end, its back-off and whether it is probing. A restarted daemon holds the same programs:

- a timed hold whose end passed while the daemon was down loads probing, not held;
- a `refused` hold stays until a person clears it;
- the count of runs that failed before they began starts at 0 again.

**The idle exit.** A daemon that exits when it has no work does not exit while queued intents wait for a timed hold, and the hold's end wakes the queue with nobody touching the intent. A `refused` hold counts nothing, since a person must act: the daemon may exit, and the row brings the hold back when it starts.

**The log** says `a program is held` at `warn` when a hold begins, with the program's name and the reason's word, and `a program is no longer held` at `info` when it ends. A refusal for a hold is logged by its class, `the program is held`, never with the sentence or the program's own words.

### The status of a hold

A program's line of `GET /v1/programs` has a `hold` member, `null` when it is not held:

```json
"hold": { "reason": "failing", "since": "2026-11-29T14:10:00Z",
          "until": "2026-11-29T14:25:00Z", "probing": false }
```

- `reason` is `limit`, `refused`, `failing`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in` or `gone`; a word this build does not know reads `unrecognised` and never fails a read. The hold's `under` (where it came from, [sign-ins](sign-ins.md#what-is-kept-and-what-never-is)) is kept in the database and is not in this status.
- `until` is `null` for a hold a person must clear. `probing` is true from `until` on, until the probe's run ends (for a timed hold), and after Try again.
- **`signed_out`.** While a hold's reason is a sign-in's (`refused`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in` or `gone`) and the hold stands, the program's `state` is `signed_out` and its `message` is the hold's sentence. This is narrower than the hold itself: it is so only while the hold is not probing, and only where the state would otherwise be `ok` or `unknown_version`. A probing hold keeps the program's own state, and so does a program that is `missing`, `too_old`, `turned_off` or `unsupported`.
- Every change of a hold publishes `programs_updated` ([the event](#the-event)).
- **What the app shows of it.** The app reads every hold of the shown runtime from this status ([in the app](#in-the-app)): each held program's line is in its block in Settings, Agent defaults, with Try again there for `limit`, `refused`, `failing`, `account_on_hold` and `organization` while the hold is not being tried again, and in the runtime's popover; the runtime's line carries the mark while any program is held; a queued intent of a program held for its usage limit or for failing runs says so, and so does the popover's "Queue held:" line, and a queued intent of a program held in any other way says it is held ([limits](limits.md#what-the-app-shows)); an intent's card names its held program as an agent's row does ([an intent's Program menu](#an-intents-program-menu)); an agent's row names its held program in the warning colour, as far as the row has room ([an agent's row](#an-agents-row)). A program held by its sign-in (the six sign-in reasons: `refused`, `account_on_hold`, `organization`, `signed_out`, `other_sign_in` and `gone`) is also shown from the sign-ins overview, on its queued intents, in the popover's "Queue held:" line and in Sign-ins ([sign-ins](sign-ins.md#in-the-app)), with Try again on the program's row there for `refused`, `account_on_hold` and `organization`.

**For developers: the refusal's shape.** The fixture `claude_stream_auth_failed.jsonl`, which the tests read the refusal from, and `claude_stream_not_signed_in.jsonl`, `claude_polish_refused_401.json` and `claude_polish_not_signed_in.json` were made from the lines of the design's run R1 (a real run of Claude Code on 2026-12-05, nothing spent), with paths and ids replaced by made-up values. A refused key or sign-in token ended with the assistant line's `error` of `authentication_failed` and the result's `api_error_status` of 401; a run with no sign-in at all answered `api_error` `no_credential` with an `api_error_status` of `null`; both end as a failed run, with `is_error` true. A subscription sign-in that the server refuses (expired or revoked) was not recorded: if a real run shows another spelling, the parser's one function and its tests change.

## Under cargo

The repository's `.cargo/config.toml` sets `HELMSMITH_NO_PROGRAM_LOOKUP=1` for every program cargo runs: the tests, the daemons they start and `cargo run`. A daemon under it looks `claude`, `agy` and `codex` up nowhere and finds each only where its flag gives it. With no `--claude-bin` Claude Code is `missing`, nothing is looked up or run, and New agent, a message, an intent's start and a polish pass are each refused, with a sentence that says why (the first three as 409 `program_unavailable`, see [what is refused](#what-is-refused)):

`Claude Code does not run here: this daemon was started with HELMSMITH_NO_PROGRAM_LOOKUP=1 and no --claude-bin (the repository sets that variable for everything cargo runs). Start it with HELMSMITH_NO_PROGRAM_LOOKUP=0 to run Claude Code.`

It never says `not installed`. agy with no `--agy-bin` is `missing` the same way, with its own name and flag in the sentence, and no plan run of agy is made. The daemon logs once at its start that the variable is `1`, naming no path. Only the value `1` guards; another value leaves the lookup as it is. So the app run with `cargo run` makes no agent, and starts none for an intent, until the variable is `0`: cargo keeps a value that is already set, so start it with `HELMSMITH_NO_PROGRAM_LOOKUP=0 cargo run ...` to run agents, and add `HELMSMITH_NO_MISE_INSTALL=0` where an install is wanted.

## The client

The `helmsmith-client` crate's `Client` has five calls for this:

- `programs()` is `GET /v1/programs`: the status as held; it runs nothing.
- `check_programs()` is `POST /v1/programs/check`: every program and git are checked, each at most 10 seconds, then agy's plan run reads agy's plan when agy runs here, at most 15 seconds more (longer while other plan runs, a turn's or one for agy's row in Sign-ins, are in progress, which it waits for), then the status is answered.
- `create_agent_with_program(repo_id, program)` is `POST /v1/agents` with a `program`. It fails with code `program_unavailable` (409, the program's own sentence as the message) when that program cannot run, and nothing is made then.
- `set_intent_program(id, program)` is `PUT /v1/intents/{id}/program` (`None` is the default program). It fails with `invalid_state` (409) once the intent is Sent or Resolved.
- `try_again(program)` is `POST /v1/programs/{program}/try-again`: the program's hold ends and it is probing, then the status is answered ([when a program keeps refusing](#when-a-program-keeps-refusing)). A program that is not held, or whose hold Try again does not lift, is no error: the status comes back unchanged. A message to an agent of a held program fails with code `program_held` (409), and the hold's sentence as the message.

## In the app

The app shows the programs of the runtime it shows, as that runtime's daemon says them ([the status of each program](#the-status-of-each-program)), and of no other: a program's install, state and hold are that runtime's. Nothing changes on screen before the daemon says so: after a press, what the daemon answers, or the status the app reads again, brings the change.

**Codex is shown, never offered.** It reads `unsupported`, so every menu below draws it disabled with its line, and the app never sends `codex`.

### Settings, Agent defaults

Agent defaults opens with **Program** and the **Agent programs** group, above **Agents working at once**.

**Program** is the runtime's default program ([model and effort](#model-and-effort)). Its button names the stored default (`Unavailable` until the agent defaults are read), and its menu lists Claude Code, agy and Codex, the default checked. A program that cannot run agents (`turned_off`, `unsupported`, `missing` or `too_old`), or that the status does not list, is in the menu disabled, with its status line (when the status lists it) under its name and at the end of its accessible name (`Codex, This daemon cannot run Codex yet.`), and is never sent. A choice saves the whole agent defaults record with that program (`PUT /v1/settings/agent-defaults`), and a refusal shows under the menu. The button is disabled while the programs status or the agent defaults are not read, and while a change of the agent defaults is out. Under it: `New agents and intents use this program unless you choose another. An agent keeps the program it was made with.`, and while agy is the default, `agy is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. While agy is the default, intents are not polished: choose Claude Code to polish.` ([agy](#agy)).

**Agent programs** has a block for each program the status lists, in the order Claude Code, agy, Codex, then git's line and **Check again**. Without a programs status (an older daemon, or none read yet) it draws nothing. A block has the program's name, then each of these that applies:

- **its status line**, by its state:

  | State | Status line |
  | --- | --- |
  | `ok` | `Version 2.1.332 · /path/to/claude` (without a path, `Version 2.1.332`; without a version, none) |
  | `missing` | `Not installed on this computer.`; for a runtime on another machine, `Not installed on build.example.` (the machine of its SSH destination) |
  | `unknown_version` | `Installed at /path/to/agy. Its version could not be read; it runs anyway.` (without a path, `Its version could not be read; it runs anyway.`), after the warning mark |
  | `too_old` | `Version 2.1.200 is older than 2.1.331, the oldest Helmsmith works with. Update it, then Check again.` (the daemon's sentence when the status lacks the version or the minimum) |
  | `unsupported` | the daemon's sentence (`This daemon cannot run Codex yet.`, or agy's refusal of `--gemini_dir`, [every sentence](#every-sentence)); from a daemon that sends none, `This version of Helmsmith cannot run Codex yet.` |
  | `turned_off` | `Turned off on this runtime (its plugin is disabled).` |
  | `signed_out` | none of its own while the hold's line (below) says it; else `Claude Code's agents wait until its sign-in is fixed.`, after the warning mark |
  | `unchecked` | `Not checked yet.` |

- **Install…**, while the program is `missing` or `too_old`, `installable`, and its status names its plugin and its command, with under it `Installs Claude Code on this runtime with mise, and mise itself (in ~/.local/bin) when it is not there.`; or, when the daemon cannot install it and its status names an `install_url`, `Install PROGRAM by hand on this runtime: URL` with that address, a link (it opens only an `http` or `https` address);
- for agy, three lines: the sentence of Google's FAQ (`Google's Antigravity FAQ says that running agy inside another application is not supported on consumer plans. A Gemini API key (GEMINI_API_KEY in Secrets) keeps within it.`), agy's shared sign-in sentence when it applies ([below](#agys-shared-sign-in)), and `Helmsmith runs agy in a folder of its own, so agents run by agy do not use your MCP servers, plugins or hooks.`;
- **Model** and **Effort** (below);
- while the program is held, its hold's line and **Try again** (below).

A program that is `unsupported` (Codex, or an agy that refuses its own folder) has its status line alone, and agy its three lines too: no Install, Model, Effort or hold.

**Install.** **Install…** first asks the daemon what an install would install (`GET /v1/plugins/{id}/commands/{name}/install`, by the plugin and the command the status names), then asks the person with the answer: `Install on this runtime, with mise: mise 2026.11.9 (in ~/.local/bin), agy (agy)? It can take a few minutes.`, each item as the answer gives it (mise and Node.js only when they are in it, a command by its label and the spec mise is given), with **Install** and **Cancel**. Cancel has the focus, and Enter cancels. Only **Install** installs (the `POST` of the same route): while it runs the button reads `Installing…`, and Install, Check again and Try again cannot be pressed. When it ends, the block says what was installed, `Installed: mise 2026.11.9, agy.` (nothing when the answer names nothing, as an older daemon's), or the daemon's refusal; a refused question shows its refusal there and asks nothing. The app waits as long as the client lets an install run (30 minutes, or its command timeout when that is longer): with no answer by then, or a connection lost, the block says `The daemon did not answer`, and its status line tells how the install ended once the daemon publishes it. After an answer the app reads the status again, so the block changes without waiting for the event. This Install is an install through Helmsmith ([installing it](#agy), [commands](plugins.md#commands)): what the guides say of one holds for it, the plan run agy's row in Sign-ins makes for agy's new file or version included ([sign-ins](sign-ins.md#agy-and-codex)).

**Model and Effort.** A program that lists models has a **Model** menu, and one that lists thinking levels an **Effort** menu, with the composer's items: Model's first item is the program's own default, `Default` for Claude Code (whose manifest names none) and `Default (Gemini Carbon (Medium))` for agy (its manifest's `gemini-4-carbon-medium`), then the models the status lists, each as the composer shows it (`Claude Opus`, `Claude Opus · 1M context`), then a stored model the list lacks, by its id; Effort's first is `Default thinking`, then the levels the status lists (for Claude Code `Low thinking`, `Medium thinking`, `High thinking`, `Extra high thinking` and `Max thinking`). The stored choice is checked. A choice saves the whole record with that program's model or effort changed ([model and effort](#model-and-effort)), and a refusal shows under its menu. Both are disabled while the agent defaults are not read and while a change of them is out. agy has no Effort menu: under its Model menu, `agy's model names carry their effort, as gemini-4-carbon-medium does.`

**A held program** ([when a program keeps refusing](#when-a-program-keeps-refusing)) has its hold's line in its block, in the warning colour, and in the runtime's popover ([limits](limits.md#what-the-app-shows)):

| Hold | Line |
| --- | --- |
| `limit`, its end a believed reset | `Claude Code is held: its usage limit is reached, until it resets at 12:40 PM.` |
| `limit`, any other end | `Claude Code is held: its usage limit is reached, until 2:40 PM.` |
| `refused` | `Claude Code is held: it refused its sign-in.` |
| `failing` | `Claude Code is held: its last two runs failed before they began, until 2:40 PM.` |
| `account_on_hold`, `organization`, `signed_out`, `other_sign_in`, `gone` | `Claude Code's agents wait until its sign-in is fixed.` |
| a reason this build does not know | `Claude Code is held.` |
| being tried again (probing) | `Claude Code is being tried again with one intent.` |

A `limit` hold's end is a believed reset when it is the reset time of a plan window of the same program in the limits status ([the plan's windows](limits.md#the-plans-windows)); any other end is the daemon's own time to try the program again. A time on another day reads with its date (`until Nov 30 at 12:00 AM`). **Try again** follows the line while it lifts the hold (`limit`, `refused`, `failing`, `account_on_hold` and `organization`) and the program is not already being tried again. It sends `POST /v1/programs/{program}/try-again` ([Try again](#when-a-program-keeps-refusing)), and a failure shows under it.

**git and Check again.** At the group's foot, git's line: `git 2.47.1 · /path/to/git` (without a path `git 2.47.1`, without a version `git · /path/to/git`), the daemon's sentence after the warning mark while git is `missing` ([git](#git)), and `git: not checked yet.` until the first check. **Check again** (`Checking…` while it runs) sends `POST /v1/programs/check`, which checks every program and git and makes agy's plan run ([the status of each program](#the-status-of-each-program)): it is the same check as **Check again** beside agy's plan note in Settings, Limits, agy's plan run included ([limits](limits.md#what-the-app-shows)). Check again, Try again and Install run one at a time. A failure of Check again or Try again stays under its button, and an install's line under its block, until a status other than the one it stands against arrives.

### New agent

**New agent** makes an agent at once with the runtime's defaults: its program, model, effort, isolation and sandbox, none of them sent (`POST /v1/agents` names only the repository). It makes it on the runtime shown in the Runtime selector, in the repository last chosen in New agent's menu on that runtime, else the runtime's oldest repository with source control, else its oldest repository.

When it cannot make an agent, it says why: `Not connected to the daemon` while the app is not connected to the runtime's daemon, `Add a source repository first` while the runtime has no repository. In the expanded pane it is disabled then, with the sentence in its tooltip and on a line under the header; without a repository, that line opens Settings → Source repositories. In the compact pane it stays enabled, and its click shows the sentence (and, without a repository, opens Settings → Source repositories). A held program, or one that cannot run, does not disable it: the daemon makes the agent or says why it cannot.

Beside it (under it in the compact pane), a small menu button named `Choose the program and repository for a new agent` opens the menu that chooses. Its items are `New agent with Claude Code`, `New agent with agy` and `New agent with Codex`, the default's ending ` (default)`. A program that can run agents creates under that program (`program` on `POST /v1/agents`). Where there is a choice of repository (several repositories, or the entries [isolation](isolation.md) and [sandboxes](sandboxes.md) add), each such program heads the entries: New agent's repository first, the rest newest first, none of them checked. A choice there is remembered: New agent's next agent is made in that repository. A program that cannot run agents is one disabled item, with its status line under its name and at the end of its accessible name, and is never sent. The menu button is disabled while a new agent is being made, while New agent cannot make one, and while the programs status is not read.

### An agent's row

An agent's row names its program after the agent's name: in the warning colour, followed in it by "(held)" or "(cannot run)", as in `Claude Code (held)`, while the program is held or cannot run (whether or not it is the default); else muted while it is not the runtime's default program; else not at all. While the agent defaults are not read, only the warning is drawn. When the row has too little room for all of its first line, it leaves parts out in this order: the program's name (a warned program keeps `(held)` or `(cannot run)` alone, and a muted one shows nothing), then the mark (`Container`, `Strands Box` or `Docker Sandboxes`), then that warning; the agent's name always stays, cut short if it must be. The row's accessible name always names the program, after the agent's name: `Mercury, Codex, working`, and while it is warned of, `Mercury, Claude Code is held, working` or `Mercury, Codex cannot run, working`, so colour is never the only cue. A chat's header names the program the same way, in any state, before its model and thinking effort: `Claude Code (held) · …` or `Codex (cannot run) · …`. An idle or done agent's dot is red and cut across the middle while its program is held or cannot run; an agent at work stays green ([a runtime's shape](workspaces.md#a-runtimes-shape)). The agent's card, under the pointer, ends with its program's lines: the daemon's sentence of a program that did not say its version (`Claude Code did not say its version; Helmsmith runs it anyway.`), plain, then the held program's line or the status line of a program that cannot run, in the warning colour.

### An intent's Program menu

A Complete or Queued intent's action bar starts with `Program:` and a menu button that names the intent's program, or `Default (Claude Code)` (with the runtime's default program) while it names none. Its menu lists `Default (…)`, then Claude Code, agy and Codex, the intent's choice checked; a program that cannot run agents is disabled, with its status line under its name, and is never sent. A choice sends `PUT /v1/intents/{id}/program` ([an intent's program](#an-intents-program)); the button changes when the daemon's copy of the intent arrives, and a refusal shows on the pane's error line. It is disabled while a command of the pane runs and while the programs status is not read. A draft, Sent or Resolved intent has no Program menu.

An intent's card names a program that is fine after its state: a Queued intent its own, when it is not the runtime's default (`Nov 26, 2026, 6:15 AM | Queued | agy | 5m`); a Sent intent whose agent the app has, that agent's, before the agent's state (`Nov 26, 2026, 6:15 AM | Sent | Claude Code | done | 4h`). While that program is held or cannot run, the card names it as an agent's row does, also when a Queued intent's program is the runtime's default, and its line begins with it, then the intent's state, then the other parts in the same order (`Claude Code (held) | Queued | Nov 26, 2026, 6:15 AM | 5m`, `agy (held) | Sent | Nov 26, 2026, 6:15 AM | done | 4h`): a narrow card cuts its line from the right, so the warning and the state lead it as far as the card has room. Its accessible name says it after the intent's state: `Fix the zoom, Queued, Claude Code is held` or `Fix the zoom, Queued, Codex cannot run`. Such a Queued card, and a Sent card whose agent is idle or done, has the blocked agent's red dot; the Queued intent, opened, says why it waits in the same words, `Waiting: Claude Code is held.` or `Waiting: Codex cannot run.`, unless a sentence before them in its order applies ([limits](limits.md#what-the-app-shows)).

### Limits and the runtime's popover

The Now block of Settings, Limits, names each plan window's program, and the group of a window that has one: `Claude Code, 5-hour window: 82% used, resets at 12:40 PM, read 12m ago` and `agy, Gemini models, 5-hour window: 1% used, resets at 7:00 PM, read just now`. The runtime's popover lists each held program's line, where Try again is, each program that did not say its version, and git; a queued intent of a held program says why it waits; and the runtime's line carries the mark while a program is held ([limits](limits.md#what-the-app-shows)).

### agy's shared sign-in

agy keeps one login for the whole user, in the system keyring, shared with the owner's own agy and Antigravity's app ([agy](#agy)). The app cannot tell which Google account it is: the daemon never reads the keyring, nor agy's log, which names the account. So agy's row in Sign-ins and agy's block here say whose sign-in it is and who else uses it, while the sign-ins overview says agy's agents run on no sign-in of their own (agy's agents row names neither `GEMINI_API_KEY` nor `AGY_ADC_AUTH` among its variables, [agy's variables](#agys-variables)):

| Where the runtime is | Sentence |
| --- | --- |
| this computer, while another Workspace of the app's list has a runtime on this computer that this version can use | `Uses the Google sign-in stored for your user on this computer, the same as every runtime of yours here that uses agy without an API key, and Antigravity's own app.` |
| this computer, while none has | `Uses the Google sign-in stored for your user on this computer, shared with Antigravity's own app and any runtime you add here later.` |
| another machine, `dev@build.example` | `Uses the Google sign-in stored for dev on build.example, the same as every runtime that runs agy there as dev without an API key.` |
| another machine, a destination with no user | `Uses the Google sign-in stored for the user it signs in as on build.example, the same as every runtime that runs agy there as that user without an API key.` |

Each ends `To give this runtime a sign-in of its own, give it a Gemini API key (GEMINI_API_KEY in Secrets).` With the key or the Google Cloud credentials named, or before the overview is read, nothing is said. The app reads only the names Secrets assign (the row's variables): with a key or credentials the daemon inherited from its own environment, the sentence may still show, though agy runs on them. The app works out whether another Workspace of its list has such a runtime whenever it builds the open Workspace's window contents, and again after every saved change of the list.

## Going back

This build adds a migration, `0010_agent_programs.sql`: an `agents.program` column (every agent made before reads as `claude_code`) and an `intents.program` column (none reads as the default program). It adds and never rewrites. A daemon from before this build does not open a database this one has opened, as after the migrations before it: **copy the database first** if going back matters.

The program hold adds migration `0013_program_holds.sql`: a `program_holds` table (no row is a program that is not held), a `program` column on `run_usage` (every run recorded before reads as `claude_code`), and `plan_windows` keyed by the program and the window (every reading kept so far is Claude Code's). The old `plan_windows` table is copied into the new one and dropped, so `0013` rewrites that table, unlike `0010`. A daemon from before this build refuses a database this one has opened: **copy the database first** if going back matters.

**A hold's reason an older build does not know.** A database that a newer build wrote may hold a reason this build has no word for. This build holds the program with the plain sentence (`PROGRAM is held, so its agents wait.`) and never writes that row again: the row keeps the newer build's word and its times, whatever a run's end that counts nothing or a timer does. Only a newer build, or the row's removal, clears an untimed one (Try again does not lift it). A timed one probes at its time as any hold does, and a probe that answers removes the row. A reason this build knows, set for the program (a refusal, a limit, or a probe that fails again), replaces the row.

A database edited by hand with a program word that no program has, in an agent's row or an intent's, stops every list of agents (or of intents): the row cannot be read, and the daemon does not guess.

## Every sentence

The sentences the daemon says of a program. `PROGRAM` is its name (`Claude Code`, `agy`, `Codex`), `COMMAND` the command looked up, `FLAG` the flag as typed, `PATH` the file a flag gave, `PLUGIN_ID` the provider's plugin id, `N` the pass, `LOG` an agy turn's own log, `LABEL` a sandbox's name (`Strands Box`, `Docker Sandboxes`).

| Case | Text |
| --- | --- |
| missing, looked up by name, installable | `PROGRAM is not installed on this runtime: no COMMAND where the daemon looks for it. Install it in Settings, Agent defaults, then Check again there.` |
| missing, looked up by name, no mise package | `PROGRAM is not installed on this runtime: no COMMAND where the daemon looks for it. Install it there by hand (INSTALL_URL), then Check again in Settings, Agent defaults.` (without the parenthesis when the command has no `install_url`) |
| missing, a path given | `PROGRAM is not installed on this runtime: nothing can run at PATH, which the daemon was given with FLAG. Install it there, then Check again in Settings, Agent defaults.` |
| missing, never looked up (the guard) | `PROGRAM does not run here: this daemon was started with HELMSMITH_NO_PROGRAM_LOOKUP=1 and no FLAG (the repository sets that variable for everything cargo runs). Start it with HELMSMITH_NO_PROGRAM_LOOKUP=0 to run PROGRAM.` |
| version unreadable (it runs; logged once at `warn`) | `PROGRAM did not say its version; Helmsmith runs it anyway.` |
| too old | `PROGRAM VERSION is older than MINIMUM, the oldest version Helmsmith works with. Update it on this runtime, then Check again in Settings, Agent defaults.` |
| unsupported: no adapter (Codex), or a plugin that cannot run its commands | `This daemon cannot run PROGRAM yet.` (`This daemon cannot run Codex yet.`) |
| unsupported: agy refused `--gemini_dir` at its plan run | `This agy does not take --gemini_dir, which Helmsmith needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it on this runtime, then Check again in Settings, Agent defaults.` |
| turned off: a message (a turn) | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled), so this agent cannot run until it is turned on again. Turn the plugin on, then send again.` |
| turned off: an intent's start | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled). The intent starts once the plugin is turned on.` |
| turned off: a polish pass | `PROGRAM is turned off on this runtime (its plugin, PLUGIN_ID, is disabled).` |
| turned off: New agent | `PROGRAM is turned off on this runtime, so a new agent cannot be given it. Turn its plugin on, or choose another program.` |
| a message or chat refused (409 `program_unavailable`) | the program's sentence: for a program that is turned off, the turn's row; for each other state that is not usable, that state's row |
| an intent's start refused: the intent's stored start error | `could not start the agent: ` then the program's sentence, in the intent's start form when turned off (the other states' rows otherwise) |
| Send refused (409 `program_unavailable`) | the same sentence, without `could not start the agent: ` |
| New agent refused (409 `program_unavailable`) | the program's sentence, in New agent's form when turned off (the other states' rows otherwise) |
| git missing (`GET` and `POST /v1/programs/check` only; refuses nothing) | `git is not installed on this runtime: no git on the daemon's PATH. Agents need it for every repository that is not a plain folder. Install it there with the system's own installer, then Check again in Settings, Agent defaults.` |
| 503 `programs_unavailable` (a router built with no program status) | `the program status is not connected` |
| the daemon's log, for a refusal of a message, New agent or an intent's start | `the program cannot run here` |
| a polish pass cannot start it | `polish pass N could not start PROGRAM; check that it is installed, then retry` |
| a polish pass failed in it | `polish pass N failed in PROGRAM; retry` |
| a polish pass under a program that is not usable | `polish pass N could not start: ` then the program's sentence (the polish form for turned off) |
| a polish pass under agy | `polish pass N could not start: agy is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. They run under this runtime's default program: choose Claude Code in Settings, Agent defaults, to polish.` |
| an agy turn that starts no step within 2 minutes (in the agent's chat) | `Agent process failed: agy did not start the turn within 2 minutes. Its log is LOG on this runtime.` |
| New agent of agy in a container (409 `container_program_unsupported`) | `agy does not run in a container yet. Choose Claude Code, or a worktree.` |
| New agent of agy in a sandbox (409 `sandbox_program_unsupported`) | `LABEL does not run agy here yet. Choose Claude Code, or no sandbox.` |
| agy's plan could not be read (`plan_notes` of `GET /v1/limits`, and the Now block in Settings, Limits) | `agy's plan limits could not be read. Check again to try again.` |
| held, `limit` | `PROGRAM's usage limit is reached, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |
| held, `refused` | `PROGRAM refused its sign-in, so its agents wait. Sign it in again on this runtime, then press Try again in Settings, Agent defaults.` |
| held, `failing` | `PROGRAM's last two runs failed before they began, so its agents wait. Settings, Agent defaults, says when PROGRAM is tried again, and has Try again.` |
| held, a reason this build does not know (a database a newer daemon wrote) | `PROGRAM is held, so its agents wait.` |
| a message or chat to an agent of a held program (409 `program_held`) | the hold's sentence above |
| a polish pass under a held program | `polish pass N could not start: ` then the hold's sentence |
| 400 `unknown_program` (Try again) | `The program is claude_code, agy or codex.` |
| the daemon's log, for a refusal for a hold | `the program is held` |
| the daemon's log, when a hold begins (`warn`, with the program's name and the reason's word) and ends (`info`, with the name) | `a program is held`, `a program is no longer held` |
| 400 `invalid_model` (the agent defaults, or an agent's own) | `A model is 1 to 100 ASCII letters, digits and . _ : / @ [ ] -, and does not start with -.` |
| 400 `effort_unsupported` (an agent's own effort, for a program that lists none) | `This agent's program has no thinking levels.` |
| 400 `mode_unsupported` (a message or chat in a mode its program does not offer) | `Claude Code is the only program with Ask and Plan.` |
| 409 `mode_unavailable` (Ask or Plan to an agent in a Strands Box) | `Ask and Plan are not available for an agent in a Strands Box yet.` |
| the daemon's line in the chat after an Ask or Plan turn that signed in another way | `This turn signed in another way than this agent's Agent turns. Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.` |
| the daemon's line in the chat after an Ask or Plan turn that found no sign-in, once for the agent | `Ask and Plan leave out your own Claude Code settings, so a key or key helper set there reaches Agent turns only.` |
| the polish prompt's opening | `You are helping turn a rough request into a precise, reviewable work item for a coding agent. You may read the repository with read-only tools; you cannot change anything.` |

A message, New agent, an intent's start and a polish pass each say the sentences of their rows.

**A refusal is logged by its class, never its sentence:** the sentence of a flag's file names that file. A refused message, New agent or intent's start logs `the program cannot run here` (a message's at `warn` for the first since an environment last resolved, else at `debug`; an intent's start at `warn` unless the intent already holds that start error, then `debug`; New agent at `debug`). A polish pass that is refused logs `Claude Code cannot run here`; a turn refused after its message was accepted keeps its sentence in the agent's chat, and the daemon's log has no line with it.

## Claude Code alone runs in a container

An agent in a container ([isolation](isolation.md)) runs the `claude` that is in the image, so the image holds Claude Code only. agy keeps its login in the system keyring, which a container cannot use, and Codex is not supported yet. A container agent of either is refused with `agy does not run in a container yet. Choose Claude Code, or a worktree.` (`Codex does not run in a container yet. Choose Claude Code, or a worktree.`). A container agent's program is checked by its plugin's state only: the file the daemon found on its own machine is not the one that runs, since the image's `claude` is.

## Claude Code alone runs in a sandbox

A sandbox runs Claude Code only. Its sign-in must be a variable: `ANTHROPIC_API_KEY`, or for Strands Box `CLAUDE_CODE_OAUTH_TOKEN`. See [sandboxes](sandboxes.md).

## Skill packs

Claude Code's turns can take skill packs: plugins pinned to a commit, which each runtime fetches into its daemon's home once the person says Fetch, and which are never installed into a sign-in. agy, Codex and a sandboxed Claude Code take no plugin, and are given their role's skills as text instead. See [skill packs](skill-packs.md).

## Not built yet

- The app's connect waiting for agy's and Codex's checks through the plugin list: it reads `GET /v1/programs` too, but the plugin list's read was not changed to use it.
- The sign-in check of Codex: `codex login status`, built with its adapter. Until then Codex's row says `This daemon cannot run Codex yet.` and runs nothing.
- Codex: an agent provider this build cannot run yet, so it reads `unsupported`, and a message, a New agent or an intent's start under it is refused with `This daemon cannot run Codex yet.`.
- Polish passes under agy: every pass under agy fails with `polish pass N could not start: agy is not yet shown to keep its reads inside the repository's folder, so polish passes do not run under it. They run under this runtime's default program: choose Claude Code in Settings, Agent defaults, to polish.` ([agy](#agy)).
