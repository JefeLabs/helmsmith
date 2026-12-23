# Artifacts

An **artifact** is a typed record an intent or a group of intents keeps: a manifest and the files it lists. Each runtime keeps its own, in its daemon's data folder: `artifacts/<id>/` in the runtime's home holds the artifact's `manifest.json` and its files, and the daemon's database holds a row for each. Agents leave artifacts in a folder of their unit, token holders add them through a route, and the daemon makes a few kinds of its own.

Contents: [the kinds](#the-kinds), [the artifacts folder](#the-artifacts-folder), [which agents are read](#which-agents-are-read), [what the daemon says](#what-the-daemon-says), [how an artifact was made](#how-an-artifact-was-made), [the limits](#the-limits), [the file types](#the-file-types), [the bodies](#the-bodies), [the routes](#the-routes), [in the data folder](#in-the-data-folder).

## The kinds

| Kind | From an agent's folder | Through the route | By the daemon | Must hold |
| --- | --- | --- | --- | --- |
| `design` | yes | yes | | `design.md` |
| `plan` | yes | yes | | `plan.md` |
| `review` | yes | yes | | `findings.md` |
| `check_result` | yes | yes | | `result.json` |
| `code_tour` | yes | yes | | `tour.json` |
| `architecture_diagram` | yes | yes | | a `.mmd` file |
| `visual_comparison` | | yes | | an image |
| `performance_report` | | yes | | an `.html` file |
| `walkthrough` | | yes | | a video |
| `decision` | | | yes | `decision.md` |
| `spending` | | | yes | `spending.json` |
| `review_summary` | | | yes | |

The first six kinds keep text only. A visual comparison keeps images and text; a performance report keeps HTML, images and text; a walkthrough keeps videos, images and text. A kind the daemon makes is never filed from a folder or taken through the route.

## The artifacts folder

An agent leaves its artifacts in `.artifacts/` in its unit's `worktree/` folder, beside its working copies (never inside one). The daemon reads it when the agent's turn ends: when the agent leaves `working` or `quiet`. Two shapes are filed:

- **The bare documents** at the folder's top: `design.md` (a `design`), `plan.md` (a `plan`) and `findings.md` (a `review`). The title is the document's first `# ` heading, else "Design", "Plan" or "Review findings".
- **A sub-folder with a `manifest.json`**, one artifact each, at most 32 sub-folders per turn's end, in name order. The manifest says:

  ```json
  {
    "kind": "code_tour",
    "title": "Where the flow list is drawn",
    "step": "s3",
    "criterion": "add-flows/AC-2",
    "files": [{ "name": "tour.json" }]
  }
  ```

  `step` and `criterion` may be left out. A title is one line of 1 to 200 characters. `step` names a step of a plan (`s3`), never a flow's step or one of its attempts: a flow step's agent's artifacts carry no step unless its manifest names one, and a flow's own records never read it. `criterion` is `<slug>/AC-<n>`. A manifest lists 1 to 64 files, and is read up to 64 KiB.

Anything else in the folder is ignored, and a folder's listing stops after 4096 entries. Only a sub-folder that holds a `manifest.json` counts toward the 32. Artifacts are copied in one at a time. A turn's end copies at most an artifact's limit (256 MiB) in all, counted as it copies; an artifact that does not fit what is left waits for the next turn's end, and smaller ones after it go on. An artifact larger than that limit on its own is refused. An artifact whose files are unchanged since it was last filed or refused (the same sizes and times on disk) is not copied again. When the runtime's artifacts are at their limit, nothing is copied. The same content is filed once: an artifact of the same intent (or group) and the same document or sub-folder, whose content is unchanged since the same agent filed it, files nothing; a changed one is filed again and **supersedes** the earlier one, which is kept. The same content from another agent is that agent's own artifact, which supersedes the earlier one. A second agent started on the same intent works in the same folder, and while the daemon runs it does not file its predecessor's documents again.

**The folder is left where it is.** The daemon never writes, moves or removes anything in it. When a flow step's working copies are removed, the unit's folder stays while its `.artifacts/` folder is in it.

## Which agents are read

- **Read:** an agent of an intent, with a set of working copies, on this runtime's computer, in no sandbox. A flow step's agent is one.
- **Not read:** an agent in a container (its work is in a volume); a sandboxed agent (its work is in the sandbox tool's own copy); an agent working in place in a folder, and an agent with no set (an `.artifacts/` there would sit among the person's files); an agent with no intent.
- **A working copy named `.artifacts`**, in any case, stops filing for that agent: that folder is a repository's checkout. The route still takes its artifacts.

**No link is ever followed.** The folder, a sub-folder or a file that is a symbolic link is never read: a linked folder is skipped, and a linked file is listed as refused, "a link, not a file". A file with more than one hard link is refused the same way, before a byte of it is read. A FIFO or anything else that is not a regular file is refused too. **Names are compared without case**: `manifest.json` is never a listed file in any case, two names that differ only in case are "listed twice", and a disk that takes two such names as one never lets one overwrite the other.

## What the daemon says

The daemon fills every fact a manifest could claim, and ignores the manifest's own: the artifact's id, its intent and group, who made it and when, how it was made, and each file's type, size and where it is kept. A listed file that cannot be kept is listed under `refused` with why, and the rest is kept. A manifest that does not read, or whose kind's must-hold file is refused, files nothing; the daemon logs that, by the agent and a fixed sentence, never a name the agent chose.

## How an artifact was made

`made_from` says it: `folder` (filed from an agent's folder; `made_by.agent` is that agent), `route` (added through the route by a holder of the runtime's token; `made_by.agent` is empty), or `daemon` (made by the daemon itself).

## The limits

- A file is at most 64 MiB, and an artifact's files are at most 256 MiB together.
- The artifacts of a group, or of an intent with no group, are at most 4 GiB together. Past that, the oldest walkthroughs lose their videos first, each listed under `refused` with "Dropped to keep these artifacts within 4 GiB."; when that is not enough, the new artifact is not kept ("These artifacts are at their 4 GiB limit.").
- A runtime's artifacts are at most 32 GiB in all; past that, nothing more is kept, and no video is dropped for it.

## The file types

A file's type comes from its name, and its bytes must match it: Markdown (`.md`), plain text (`.txt`), JSON (`.json`), Mermaid (`.mmd`), HTML (`.html`), PNG, JPEG (`.jpg`, `.jpeg`), GIF, WebP, MP4 and WebM. Text must be UTF-8 with no NUL byte; JSON must read as JSON nested no deeper than 128; an image or a video must start as its type does. **SVG is never kept**: a file opened as SVG runs script. Anything else is refused as "not an image, a video, text or HTML". A file name is 1 to 100 of `A-Z a-z 0-9 . _ -`, never starting with `.`.

## The bodies

Three kinds carry a body the daemon reads from their files:

- **`check_result`**: `result.json` is `{"command": "cargo test", "exit": 0, "summary": "412 passed"}` (a command of 1 to 2000 characters, an exit code, a summary of at most 4000). One that does not read so is not kept.
- **`review`**: the findings of `findings.md`, each a line of the form

  ```text
  - [major] src/flows/store.rs:42: the lock is held across an await
  - [note] fine otherwise
  ```

  The bullet is `-` or `*`; the severity is `blocking`, `major`, `minor` or `note`, in any case; the place (`path:line:`) may be left out. A bracketed bullet that does not read so is counted as unread; every other line is ignored. At most 500 findings are kept, the rest counted; the file is read to its first MiB.
- **`spending`**: the day's report: the counted tokens (input, output and cache-write), the runs, and each agent's share. A dollar figure is the programs' own estimate, marked "est.", and is absent when no run reported one.

A `code_tour`'s `tour.json` is checked, not read into a body: `{"steps": [{"repo": "shop-web", "file": "src/a.rs", "lines": [12, 40], "note": "…"}]}`, 1 to 200 steps, each naming one plain repository name and a path inside it.

## The routes

- **`GET /v1/artifacts?intent=<id>`** or **`?group=<id>`** (exactly one) answers the artifacts, newest first, at most 1000, each **without its body**.
- **`GET /v1/artifacts/{id}`** answers one artifact with its body. `404 artifact_not_found`.
- **`GET /v1/artifacts/{id}/files/{name}`** answers one file's bytes. Every answer carries `X-Content-Type-Options: nosniff`, `Content-Security-Policy: sandbox; default-src 'none'` and `Cache-Control: no-store`, and HTML is sent as a download (`Content-Disposition: attachment`), so no artifact runs as a page of the daemon. `404 artifact_not_found` or `file_not_found`.
- **`POST /v1/artifacts`** takes `multipart/form-data`: the `manifest` part first, the manifest's fields and the artifact's `intent` (and its `group`, which must be the intent's), then one part per listed file, named exactly as listed. It needs an intent. Any refusal refuses the whole request: `422 bad_manifest` with the first problem, `422 invalid` for its owner, `413 too_large` past a limit. It answers `201` with the artifact.
- Every artifact kept publishes **`artifact_added`**, without its body; a client reads the body from `GET /v1/artifacts/{id}`.
- A runtime whose daemon could not open its artifacts runs without them: every route answers `503 artifacts_unavailable`, "The artifacts could not be read on this runtime.", and nothing is filed.

## In the data folder

When the daemon starts, it removes what an unfinished upload or filing left. An artifact folder that no row names (after a crash between the two, or with an older database put back) is **set aside, never deleted**: it is moved to `artifacts/.orphaned/` and the daemon logs how many. Clear that folder by hand once you have looked.
