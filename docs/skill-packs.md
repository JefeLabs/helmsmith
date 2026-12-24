# Skill packs

A **skill pack** is a Claude Code plugin pinned to one commit of its repository. A Workspace chooses its skill packs; each of its runtimes fetches them into its daemon's home, and Claude Code's turns are pointed at them. A pack is **fetched, never installed**: nothing is written into a sign-in's configuration.

Contents: [the defaults](#the-defaults), [the list](#the-list), [fetching](#fetching), [the question](#the-question), [where packs reach](#where-packs-reach), [hooks, MCP and LSP servers](#hooks-mcp-and-lsp-servers), [the empty data folder](#the-empty-data-folder), [in Settings](#in-settings), [the Skills & Tools view](#the-skills--tools-view), [the gaps](#the-gaps), [the routes](#the-routes), [not built yet](#not-built-yet).

## The defaults

Two packs are on by default, in this order: **superpowers**, then **mattpocock-skills**, each at its release tag's commit from the official marketplace's address. A Workspace keeps no list of its own until the person changes it, so a later version of the app can bring newer defaults.

## The list

- **A pin** is a pack's name (its plugin's name, lower-case letters, digits and hyphens), its `https://` address, a version label (the tag, or the plugin manifest's version) and the full commit id. The folder is named by the commit, never by the version.
- **The list is the Workspace's.** The app keeps it with the Workspace (`skill_packs` in the list of Workspaces) and gives it to each runtime's daemon, which keeps its own copy. A list holds at most 16 packs.
- **A refused list changes nothing.** An address that is not plain `https://`, a name that is not a pack name, a commit that is not a full commit id, a version that is not a version, or two packs of one name: the daemon answers its first problem in one sentence, and keeps the list it had.
- **An answer belongs to a pin.** Changing a pack's commit or its address forgets the person's answer for it: the new pin is asked about again.

## Fetching

- A runtime fetches a pin only once the person says **Fetch** for it on that runtime, one pack at a time, in the list's order.
- The fetch reads none of the person's git configuration: no hooks, filters, credential helper or proxy setting of theirs, no `~/.netrc` login (git runs with an empty home of its own), and no address other than `https://`.
- A pack is refused, and nothing of it is kept, when it holds a symbolic link or a submodule, when its plugin manifest at the repository's top does not name the pack, when it is larger than 64 MiB, or when the checkout is not the commit asked for. Only a complete, checked copy is put in place, at `skill-packs/<pack>/<commit>/` in the runtime's home.
- A fetch that ends after its pin changed is dropped: it never counts for the new pin.
- When the daemon starts, it removes what an unfinished fetch left and the folders no pin names. It never follows a link there.

## The question

When the app sends a list and the runtime answers that some packs that are on were never asked about, the app asks once:

> Fetch 2 skill packs on Laptop? superpowers 7.0.2 and mattpocock-skills 1.4.0, from github.com. Packs give your Claude Code agents skills, and can run hooks in their turns.

(The versions are examples.) **Fetch** fetches exactly the packs named; **Not now** records that answer for those pins, and the question is not asked again for them. Closing the question any other way (Escape, or Enter) answers nothing, and the next connect asks again. The question is asked from the runtime's answer to the list the app sent, never from a read, so it always names the pins the runtime holds. If the list changed meanwhile, the app sends it again and may ask again.

A runtime whose daemon is older than skill packs is asked nothing; its info area says "This runtime's daemon is older: upgrade it to use skill packs.". A list the runtime refused is said in its info area until a list is taken.

## Where packs reach

- **Claude Code on this computer** or on another machine, through the runtime's daemon, when that Claude Code is 2.1.348 or newer: each pack that is on and fetched is named with `--plugin-dir`, in the list's order. An older Claude Code, or one whose version is not known, is given no pack, and its turns run as before.
- **Claude Code in a container** once its image's Claude Code takes packs: each pack is then mounted read-only at `/helmsmith/skill-packs/<pack>`. The built image's Claude Code is older than the version that loads a pack this way, and an image of your own is not known, so container agents get none yet.
- **Sandboxed agents and the other programs** (agy, Codex) take no plugin: they are given their role's skills as text, each skill's `SKILL.md` whole up to 12 KB, else its headings and first paragraphs.
- **Ask turns get no pack.** Their tools only read, so a pack would bring them nothing but its hooks.
- **Plan turns get only the packs that declare no MCP or LSP server**: no `.mcp.json` or `.lsp.json` at the top of the fetched copy, and no `mcpServers` or `lspServers` in its `plugin.json` (a `plugin.json` that cannot be read counts as declaring one). The two default packs declare none. **Agent turns get every pack.**

## Hooks, MCP and LSP servers

A pack's hooks are code. Ask and Plan turns run with every hook off. Agent turns, which already change files, run a pack's hooks. A pack's MCP and LSP servers are code too: a Plan turn is never given a pack that declares one, so whether such a server would start in a Plan turn does not arise. Whether a pack's servers start in Agent turns has not been observed.

## The empty data folder

Claude Code makes a folder for each pack, `plugins/data/<pack>-inline`, in the sign-in's configuration folder. With packs that keep nothing, it stays empty and is the only thing written there; a pack's hook in an Agent turn may keep data in it. After the last turn running on that configuration folder ends, the daemon removes the `<pack>-inline` folders of the packs those turns were given that appeared during them and are still empty, with a plain `rmdir`. A folder a pack kept data in is not empty, and is left for good. It never removes anything else, not even an empty `-inline` folder of a pack none of its turns was given.

## In Settings

**Settings, Skill packs** (right after Agent defaults) lists the Workspace's packs in order, each with "<pack> <version> · <host>", a box that turns it on or off, **Move up**, **Move down**, and **Remove** for a pack the person added (a default pack is turned off, not removed). Under each, what the runtime shown holds of it:

- "Fetched on <runtime>.";
- "Not fetched on <runtime>." with **Fetch**;
- "Fetching on <runtime>…";
- "Could not fetch on <runtime>: <sentence>" with **Fetch**;
- "<runtime>'s daemon is older: upgrade it to use skill packs."

**Add pack…** takes an address and a plugin name, finds the tags a pin can take (**Find versions**, newest first), and adds the version chosen. **Check for updates** reads each pack's tags and offers **Use <version>** for a newer one, which changes the pin; the runtime then asks to fetch it.

Every change is saved with the Workspace and sent to the runtime shown, and to the Workspace's other runtimes whose daemons are running.

## The Skills & Tools view

**Skills & Tools** is a button in the left menu's Configs list, before Flows. It opens a full view of what agents know and can use: for now, a card per skill pack of the runtime shown, with **New skill pack** first; command-line tools join later.

- each card says the pack's description, how many skills it holds (or why they are not read: the catalogue is still reading, the pack is off, or it is not fetched on this runtime), where it comes from ("Built-in" for a default pack at its own address, else "Added from <host>") with its version, and a chip for where it stands: Ready, Fetching, Not fetched, Not now, Fetch failed or Off;
- **New skill pack** opens Settings at Skill packs, where **Add pack…** is;
- a daemon older than the catalogue says so once, with no Try again, and the cards still show the list.

A card opens the pack's page, with the shared frame's breadcrumb, switcher, slim list and ⌘[ ⌘]:

- what a skill pack is, and where this one stands on the runtime;
- **Where it's used**: whether Claude Code agents get it, the open agents and the intents whose skills come from it (an intent's named skills, else its role's), and one line for flows: "A flow's steps cannot choose skill packs yet. Each Claude Code step gets every pack that is on and fetched.";
- its skills, each with its description. A skill opens its `SKILL.md` under it, read-only, without its front matter: every value of the runtime's Claude Code agent environment masked, cut at 256 KB, its images not drawn and its links opened only over HTTP. A pack that is off or not fetched says how to fetch it and reads no text.

Editing a skill in place comes later.

## The gaps

- **A runtime the app cannot reach keeps its old list** until it is reached. Its Agent turns may then still run the hooks of a pack the person turned off. Settings says: "Every runtime of this Workspace takes this list; one the app cannot reach now takes it when it next can."
- **A runtime listed in two Workspaces** keeps one list: the one sent to it last. Its next start removes the other list's folders, and the other Workspace's next connect asks to fetch again.

## The routes

| Route | Does | Errors |
|---|---|---|
| `GET /v1/skill-packs` | the list and where each pack stands | `503 skill_packs_unavailable` |
| `PUT /v1/skill-packs` | replaces the list | `422 invalid` |
| `POST /v1/skill-packs/fetch` | the person's answer, for the pins the question showed | `409 not_approved` |
| `POST /v1/skill-packs/tags` | a pack address's tags, newest first | `422 invalid`, `502 tags_failed` |
| `GET /v1/skill-packs/skills` | each pack of the list, with its description and skills, masked, and the roles that use each | `503 skill_packs_unavailable`, `504 skill_packs_timeout` |
| `GET /v1/skill-packs/skill-text?pack=…&skill=…` | a listed skill's `SKILL.md`, masked as an agent's document is, cut at 256 KB | `400 bad_request`, `404 skill_not_found`, `409` as the agent's environment refuses, `503 skill_packs_unavailable`, `504 skill_packs_timeout` |

Each change publishes `skill_packs_updated`, which carries nothing.
