# Helmsmith web

Three pages for the desktop app's center tabs (Vite, TypeScript, Tailwind v4):

- `index.html`: the chat (React 19).
- `document.html`: a read-only viewer of one file, or of one file's diff, with Monaco (see "The document page").
- `flow.html`: one flow in flow-designer (see "The flow page").

The flow page reads flow-designer's library build from this repository, so build it once per checkout before any
`npm` command here, from the repository's root:

```
pnpm install --frozen-lockfile --ignore-scripts --filter @helmsmith/flow-designer... --filter helmsmith
pnpm --filter @helmsmith/flow-designer run build:lib
```

```
npm install
npm run dev         # dev server
npm test            # vitest (jsdom); does not build
npm run typecheck
npm run build       # outputs dist/
npm run test:build  # build, then assert the built pages and the built CSS
npm run build:live  # the throughput test's page alone, into live/dist (see below)
npm run lint:colors # cargo themegen lint (no literal colors in web source)
```

## Theme

The theme files are generated into `../design/generated/` and consumed in place, never copied:

- `src/styles.css` imports `design/generated/theme.css` (Tailwind tokens such as `bg-background`).
- `vite.config.ts` inlines `design/generated/theme-bootstrap.js` as the first `<script>` in `<head>` (dev and build), so `data-theme`, `data-font` and `--text-scale` are set before styles paint. The host may set `window.__SMITH_THEME__` first.

Use only token-backed utilities; no literal colors. Add shadcn components with `npx shadcn@latest add <name>` (do not run `shadcn init`) and review the diff.

## Content-Security-Policy

The built `dist/index.html` carries a CSP `<meta>` (charset, CSP, then the inlined theme bootstrap, whose sha256 is computed in `vite.config.ts`). It is not applied in dev. The `'self'` sources (script, style, img, font) must be re-verified under the custom scheme the desktop host uses to load the page (plan Task 16).

## Host contract

The desktop host provides the first two globals (and optionally the last) before the page script runs; the page itself defines `__helmsmithApplyTheme`, which the host calls:

- `window.__SMITH_HOST__ = { baseUrl: "http://127.0.0.1:<port>", token: "<token>", agentId: "<uuid>" }`. `baseUrl` must be exactly that form: no trailing slash and no path (`localhost` is also accepted).
- `window.__SMITH_THEME__ = { theme, appearance, text_scale, font }`.
- `window.__helmsmithApplyTheme(state)` is defined by the page's inlined bootstrap; the host calls it to apply live theme changes (only if it exists yet).
- Optional `window.__helmsmithOpenExternal(href)` (http/https only). Without it the page falls back to `window.open(href, "_blank", "noopener,noreferrer")`.

Inject these at document start through an embedder API (CEF's renderer context-created hook, or a CDP document-start script), never as an inline `<script>`: the built page's CSP blocks other inline scripts.

The built page does not load from `file://` (absolute `/assets` paths and module scripts). Serve it from a custom scheme origin or an HTTP origin.

The page makes one harmless `script-src eval` CSP report at load (a dependency's capability probe).

## The document page

`document.html` and `src/document/`. It asks for nothing but its own document, and holds no route to the daemon:

- The host sets `window.__SMITH_THEME__` and `window.__SMITH_BRIDGE__ = { ready() }` before the page's script runs. The page calls `ready()` once, when it can take a document.
- The host then calls `window.__helmsmithOnEvent({ type: "document", data })`, where `data` is a `DocumentContent` (`src/document/view.ts`). Any other event is ignored.
- A theme change is `window.__helmsmithApplyTheme(state)`, as for the chat. The editor's colours are `--center-pane-hex` and `--center-pane-foreground-hex`, which `themegen` writes: Monaco takes no `oklch()`.

Its policy is the one line of `src/document/csp.ts`. The built page's `<meta>` carries it, and the desktop app sends the same text as a header with every file, so the editor's worker is held to it too. No script is inline: the theme bootstrap is `/theme-bootstrap.js`. Styles may be, since Monaco writes its own `<style>` elements.

Monaco is pinned and bundled, with its licence beside the pages; only the editor, its icon font and the languages' colouring are taken, no language service.

## The flow page

`flow.html` and `src/flow/`. It holds one flow in `@helmsmith/flow-designer` and nothing else of Helmsmith's.
It asks for nothing but its own flow, and holds no port, no token and no route to the daemon.

- **Where the designer comes from.** `web/` is outside the pnpm workspace. Both Vite configs alias
  `@helmsmith/flow-designer` (and its `styles.css`) to the package's own library build,
  `platform/harness/flow-designer/dist-lib`, and `@helmsmith/flow-spec` to flow-spec's source; `tsconfig.json`'s
  `paths` name the same, so `FlowDef` is flow-spec's own type. `scripts/designer.mjs` refuses a build that is
  missing or older than the package's or flow-spec's sources. React is always this package's own copy.
- **The bridge.** The host sets `window.__SMITH_THEME__` and `window.__SMITH_BRIDGE__ = { ready(), send(message) }`
  before the page's script runs. The page calls `ready()` once it listens. The app's events come as
  `window.__helmsmithOnEvent({ type: "flow", data })`; any other type is ignored. The events and messages are
  `src/flow/contract.ts`'s, mirrored by `helmsmith_protocol::flow_page`; `src/flow/fixtures/messages.json` holds one of
  each and is read by both sides' tests.
- **What it sends.** A flow only when it differs from the last one sent (the designer reports its catalog on mount,
  on each selection and on each step of a drag); an answer to each `ask` always, after taking the focus off the
  field being typed in so that it applies its text, with `unapplied` when a JSON field holds text that does not
  parse; positions and the text being typed 250 ms after they rest. A message over 1 MiB is sent as `too_large`.
  A flow the designer cannot draw is `cannot_show`, and the page says so.
- **Undo and Redo.** The canvas's own history: ⌘Z there reaches the designer's key handler. The engine's
  `helmsmith-edit` event (the Edit menu) is taken for the canvas and cancelled, except in a text field, which undoes
  its own text. The page draws its own right-click menu (`__helmsmithOwnMenu`).
- **The programs.** The designer is given `agentPrograms`: Claude Code (`claude-code-cli`), then agy (`agy-cli`).
  An agent step's form offers those two, and a new agent step takes the first.
- **Both versions.** `compare` covers the designer, which stays mounted and inert, with two read-only canvases and
  each step, connection or field that differs; `end_compare` uncovers it.
- **The theme.** `src/flow/flow.css` sets every `--flow-*` token of the designer, its fonts, the grid and the zoom
  buttons from the theme's own variables, and pins the root's font size: Larger Text is the engine's page zoom.
  The build drops the package's Google Fonts request, and fails if its stylesheet holds other than one.
- **Its policy** is the document page's (`src/document/csp.ts`), and the theme bootstrap is the same file. The
  licences of what flow-designer bundles (React Flow, dagre) are `dist/flow-designer-LICENSES.txt`.

## The throughput page

`live/` is a measure, not a page of the app: it is built apart, into `live/dist`, and uPlot is a development dependency. The desktop's bare window streams made-up ticks into it and into a native view, side by side:

```
cargo run --release -p helmsmith-web-host --example bare -- --live 5000
```
