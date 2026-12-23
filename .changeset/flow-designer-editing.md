---
"@helmsmith/flow-designer": minor
---

Editing no longer breaks a flow, and an agent step has a form. Backspace or Delete on a step removes its connections with it, as one undo entry. Clicking a connection while a step is selected now selects it. A step cannot be renamed to an id in use, and a rename carries through to every expression that reads the step, to an escalation to it, and to its agent's id when that was the step's. An agent step's role, program, model, effort and instructions are fields instead of JSON; what the form does not show is kept and named, and the JSON editor stays one click away. `agentPrograms` lets a host name the programs on offer, and `skillPacks` the skill packs an agent may name. The buttons of the top right are now at the top of the left panel, `relayout` is `tidy up`, `server ⇩` and `server ⇧` are `load from server` and `save to server`, and a `singleFlow` embed without a brand has no title bar.
