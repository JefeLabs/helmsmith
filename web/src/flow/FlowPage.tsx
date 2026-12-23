// The flow page: one flow in flow-designer, given by the app and sent back after each edit. It reaches the
// app only through the bridge, holds no port, no token and no route to the daemon, and keeps no positions of
// its own: the app keeps them.
import type { Catalog, FlowDef } from "@helmsmith/flow-spec";
import {
  type AgentProgram,
  FlowDesigner,
  FlowPreview,
  type FlowLayout,
  type LayoutMap,
} from "@helmsmith/flow-designer";
import { Component, type ReactNode, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { drawable, type FlowPageEvent, type FlowPageMessage, Outbox, takeEdit, unwrap, wrap, isTextField } from "./contract";
import { differences } from "./differences";

/** The programs an agent step may run on, as Helmsmith runs them: a new step takes the first. */
const AGENT_PROGRAMS: readonly AgentProgram[] = [
  { adapter: "claude-code-cli", label: "Claude Code" },
  { adapter: "agy-cli", label: "agy" },
];

/** What the page says when a flow cannot be drawn. */
export const CANNOT_SHOW = "This flow's file cannot be drawn.";

/** What the page is given to speak to the app. */
export type Bridge = { ready(): void; send(message: FlowPageMessage): void };

type PageWindow = Window & { __helmsmithOnEvent?: (event: unknown) => void };

/** What the page shows: nothing yet, a flow (editable or not), or a flow it cannot draw. */
type Shown =
  | { kind: "nothing" }
  | { kind: "flow"; round: number; flow: FlowDef; layout: FlowLayout; readOnly: boolean }
  | { kind: "cannot"; round: number };

/** Catches what the designer throws on a flow it cannot draw. */
class Guard extends Component<{ onFailed(): void; children: ReactNode }, { failed: boolean }> {
  state = { failed: false };
  static getDerivedStateFromError() {
    return { failed: true };
  }
  componentDidCatch() {
    this.props.onFailed();
  }
  render() {
    return this.state.failed ? <p className="flow-page-note">{CANNOT_SHOW}</p> : this.props.children;
  }
}

/** The designer's own mark of JSON that does not parse, in a field of its. */
function unappliedText(): boolean {
  return document.querySelector(".flow-designer textarea.json.invalid") !== null;
}

/** Presses ⌘Z, or ⇧⌘Z, where the designer's own key handler takes it. */
const canvasKeys = {
  press(shift: boolean) {
    document.body.dispatchEvent(
      new KeyboardEvent("keydown", { key: "z", metaKey: true, shiftKey: shift, bubbles: true, cancelable: true }),
    );
  },
};

function Comparison({ mine, saved }: { mine: unknown; saved: unknown }) {
  const listed = drawable(mine) && drawable(saved) ? differences(mine, saved) : [];
  const side = (title: string, flow: unknown) => (
    <section className="flow-compare-side" aria-label={title}>
      <h2>{title}</h2>
      <div className="flow-compare-canvas">
        {drawable(flow) ? <FlowPreview flow={flow} /> : <p className="flow-page-note">{CANNOT_SHOW}</p>}
      </div>
    </section>
  );
  return (
    <div className="flow-compare" data-testid="flow-compare">
      <div className="flow-compare-sides">
        {side("Your edits", mine)}
        {side("The saved version", saved)}
      </div>
      <ul className="flow-compare-list">
        {listed.map((d) => (
          <li key={`${d.what} ${d.name}`}>
            <h3>
              {d.what} {d.name}
            </h3>
            <div className="flow-compare-texts">
              <pre aria-label="Your edits">{d.mine ?? "(not in your edits)"}</pre>
              <pre aria-label="The saved version">{d.saved ?? "(not in the saved version)"}</pre>
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}

export function FlowPage({ bridge }: { bridge: Bridge }) {
  const [shown, setShown] = useState<Shown>({ kind: "nothing" });
  const [compare, setCompare] = useState<{ mine: unknown; saved: unknown } | null>(null);
  const outbox = useMemo(() => new Outbox((message) => bridge.send(message)), [bridge]);
  const latest = useRef<FlowDef | null>(null);
  const shownRef = useRef<Shown>(shown);
  shownRef.current = shown;
  const compareRef = useRef(compare);
  compareRef.current = compare;
  const page = useRef<HTMLDivElement>(null);

  const cannotShow = useCallback(
    (round: number, ask: number | null) => {
      setShown({ kind: "cannot", round });
      outbox.cannotShow(ask);
    },
    [outbox],
  );

  const answer = useCallback(
    (ask: number) => {
      const now = shownRef.current;
      if (now.kind !== "flow") {
        outbox.cannotShow(ask);
        return;
      }
      const focused = document.activeElement;
      if (focused instanceof HTMLElement && focused !== document.body) focused.blur();
      // The field applies what it holds as it loses the focus; its flow is reported once React has drawn it.
      setTimeout(() => {
        const flow = latest.current ?? now.flow;
        outbox.answer(ask, flow, !now.readOnly && unappliedText());
      }, 0);
    },
    [outbox],
  );

  const onEvent = useCallback(
    (event: FlowPageEvent) => {
      const now = shownRef.current;
      const round = now.kind === "nothing" ? null : now.round;
      if (event.event === "open") {
        setCompare(null);
        latest.current = null;
        if (!drawable(event.flow)) {
          outbox.opened(event.round, event.flow);
          cannotShow(event.round, null);
          return;
        }
        outbox.opened(event.round, event.flow);
        latest.current = event.flow;
        setShown({
          kind: "flow",
          round: event.round,
          flow: event.flow,
          layout: event.layout,
          readOnly: event.read_only,
        });
        return;
      }
      if (event.round !== round) return;
      if (event.event === "ask") answer(event.ask);
      else if (event.event === "compare") setCompare({ mine: event.mine, saved: event.saved });
      else setCompare(null);
    },
    [answer, cannotShow, outbox],
  );

  // The app's events, then `ready`: the page listens before it says so.
  useEffect(() => {
    const target = window as PageWindow;
    target.__helmsmithOnEvent = (message: unknown) => {
      if (typeof message !== "object" || message === null) return;
      const { type, data } = message as { type?: unknown; data?: unknown };
      if (type !== "flow") return;
      if (typeof data !== "object" || data === null) return;
      onEvent(data as FlowPageEvent);
    };
    bridge.ready();
    return () => {
      target.__helmsmithOnEvent = undefined;
    };
  }, [bridge, onEvent]);

  // The engine's Undo and Redo: the canvas's own history, but in a text field, which undoes its own text.
  useEffect(() => {
    const onEdit = (event: Event) => {
      const command = (event as CustomEvent).detail;
      if (command !== "undo" && command !== "redo") return;
      const now = shownRef.current;
      if (compareRef.current || now.kind !== "flow" || now.readOnly) {
        event.preventDefault();
        return;
      }
      const focused = document.activeElement;
      if (isTextField(focused)) return;
      // A control the designer's handler skips (a select, a checkbox) gives up the keyboard first.
      if (focused instanceof HTMLElement && focused !== document.body) focused.blur();
      if (takeEdit(command, focused, canvasKeys)) event.preventDefault();
    };
    window.addEventListener("helmsmith-edit", onEdit);
    return () => window.removeEventListener("helmsmith-edit", onEdit);
  }, []);

  // Text being typed: its whole text once it rests; once the field applies it, nothing.
  useEffect(() => {
    const root = page.current;
    if (!root) return;
    // A field of the flow: in the designer, but not in its bottom panel, whose playgrounds hold
    // text that is never part of the flow.
    const inDesigner = (target: EventTarget | null): target is HTMLInputElement | HTMLTextAreaElement =>
      target instanceof Element &&
      isTextField(target) &&
      target.closest(".flow-designer") !== null &&
      target.closest("footer") === null;
    const onInput = (event: Event) => {
      if (inDesigner(event.target)) outbox.typing(event.target.value);
    };
    const onLeave = (event: Event) => {
      const field = event.target;
      if (!inDesigner(field)) return;
      // Heard before the field's own blur, which applies its text, or marks it not valid: so
      // read once it has, and after the flow it applies is reported.
      setTimeout(() => {
        if (!field.classList.contains("invalid")) outbox.typing(null);
      }, 0);
    };
    root.addEventListener("input", onInput, true);
    root.addEventListener("focusout", onLeave, true);
    return () => {
      root.removeEventListener("input", onInput, true);
      root.removeEventListener("focusout", onLeave, true);
    };
  }, [outbox]);

  const onCatalogChange = useCallback(
    (catalog: Catalog) => {
      const now = shownRef.current;
      if (now.kind !== "flow") return;
      const flow = unwrap(catalog, now.flow.id);
      if (!flow) return;
      latest.current = flow;
      if (!now.readOnly) outbox.flow(flow);
    },
    [outbox],
  );

  const onLayoutChange = useCallback(
    (layouts: LayoutMap) => {
      const now = shownRef.current;
      if (now.kind === "flow") outbox.layout(layouts[now.flow.id] ?? {});
    },
    [outbox],
  );

  return (
    <div ref={page} className="flow-page-body">
      {shown.kind === "cannot" && <p className="flow-page-note">{CANNOT_SHOW}</p>}
      {shown.kind === "flow" && (
        <div className="flow-page-canvas" inert={compare !== null}>
          <Guard key={shown.round} onFailed={() => cannotShow(shown.round, null)}>
            {shown.readOnly ? (
              <FlowPreview flow={shown.flow} layouts={{ [shown.flow.id]: shown.layout }} />
            ) : (
              <FlowDesigner
                key={shown.round}
                singleFlow
                initialCatalog={wrap(shown.flow)}
                initialLayouts={{ [shown.flow.id]: shown.layout }}
                onCatalogChange={onCatalogChange}
                onLayoutChange={onLayoutChange}
                serverBase={null}
                brand={null}
                agentPrograms={AGENT_PROGRAMS}
              />
            )}
          </Guard>
        </div>
      )}
      {compare && <Comparison mine={compare.mine} saved={compare.saved} />}
    </div>
  );
}
