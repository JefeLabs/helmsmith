// What the flow page and the app say to each other, and the rules of what the page sends. The app's side is
// `helmsmith_protocol::flow_page`; `fixtures/messages.json` holds one of each and is read by both.
import type { Catalog, FlowDef } from "@helmsmith/flow-spec";
import type { FlowLayout } from "@helmsmith/flow-designer";

export type { FlowLayout };

export type FlowPageEvent =
  | { event: "open"; round: number; flow: unknown; layout: FlowLayout; read_only: boolean }
  | { event: "ask"; round: number; ask: number }
  | { event: "compare"; round: number; mine: unknown; saved: unknown }
  | { event: "end_compare"; round: number };

export type FlowPageMessage =
  | { kind: "flow"; round: number; flow: FlowDef; ask: number | null; unapplied: boolean }
  | { kind: "layout"; round: number; layout: FlowLayout }
  | { kind: "typing"; round: number; text: string | null }
  | { kind: "too_large"; round: number; ask: number | null }
  | { kind: "cannot_show"; round: number; ask: number | null };

/** The most a message to the app may hold, in bytes of UTF-8. */
export const MAX_FLOW_MESSAGE = 1_048_576;
/** The most of a field's text sent while it is typed in; a longer one is cut. */
export const MAX_TYPED_CHARS = 65_536;
/** How long positions, and text being typed, rest before they are sent. */
export const REST_MS = 250;

/** The eight step kinds flow-spec knows. */
const KINDS = new Set(["trigger", "agent", "tool", "script", "transform", "gate", "subflow", "publish"]);

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** A textarea, or an input that holds text: of type text, search, number or none. */
export function isTextField(element: Element | null): boolean {
  if (!element) return false;
  const tag = element.tagName.toLowerCase();
  if (tag === "textarea") return true;
  if (tag !== "input") return false;
  const type = (element.getAttribute("type") ?? "text").toLowerCase();
  return ["text", "search", "number"].includes(type);
}

/**
 * The engine's Undo or Redo: `true` when the page took it for the canvas. A text field undoes its own text;
 * anywhere else the designer's own key handler is pressed, which takes it as one step.
 */
export function takeEdit(
  command: "undo" | "redo",
  focused: Element | null,
  canvas: { press(shift: boolean): void } | null,
): boolean {
  if (isTextField(focused)) return false;
  canvas?.press(command === "redo");
  return true;
}

/** One flow, as the designer's catalog. */
export function wrap(flow: FlowDef): Catalog {
  return { flows: [flow] };
}

/** The one flow of `catalog`, of id `id`; `null` unless there is exactly one, of that id. */
export function unwrap(catalog: Catalog, id: string): FlowDef | null {
  const [only, ...more] = catalog.flows;
  return only && more.length === 0 && only.id === id ? only : null;
}

/** Whether the designer can draw `value`: anything else is told as `cannot_show`. */
export function drawable(value: unknown): value is FlowDef {
  if (!isObject(value) || typeof value.id !== "string") return false;
  const { nodes, edges } = value;
  if (!Array.isArray(nodes) || !Array.isArray(edges)) return false;
  const stepsOk = nodes.every(
    (node) =>
      isObject(node) && typeof node.id === "string" && KINDS.has(node.kind as string) && isObject(node.config),
  );
  const edgesOk = edges.every(
    (edge) =>
      isObject(edge) && typeof edge.from === "string" && typeof edge.to === "string" && typeof edge.type === "string",
  );
  return stepsOk && edgesOk;
}

/** `value` as JSON with its keys sorted: two flows are the same when these are. */
export function canonical(value: unknown, indent?: number): string {
  const sorted = (v: unknown): unknown => {
    if (Array.isArray(v)) return v.map(sorted);
    if (isObject(v)) {
      return Object.fromEntries(
        Object.keys(v)
          .sort()
          .map((k) => [k, sorted(v[k])]),
      );
    }
    return v;
  };
  return JSON.stringify(sorted(value), null, indent);
}

const encoder = new TextEncoder();

/**
 * What the page sends, and what it does not: a flow only when it differs from the last one sent (the designer
 * reports its catalog when it mounts, on each selection and on each step of a drag); an answer always;
 * positions and text once they rest. A message over `MAX_FLOW_MESSAGE` becomes `too_large`.
 */
export class Outbox {
  private round = 0;
  private last: string | null = null;
  private layoutTimer: ReturnType<typeof setTimeout> | null = null;
  private typingTimer: ReturnType<typeof setTimeout> | null = null;
  private typed = false;

  constructor(private readonly send: (message: FlowPageMessage) => void) {}

  /** A new round opened with `flow`: the next flow equal to it is no change. */
  opened(round: number, flow: unknown): void {
    this.round = round;
    this.last = canonical(flow);
    this.clearTimers();
    this.typed = false;
  }

  /** The round shown. */
  shown(): number {
    return this.round;
  }

  /** A flow the designer reported: sent only when it differs from the last. */
  flow(flow: FlowDef): void {
    const text = canonical(flow);
    if (text === this.last) return;
    if (this.post({ kind: "flow", round: this.round, flow, ask: null, unapplied: false }, null)) {
      this.last = text;
    }
  }

  /** The answer to `ask`: always sent. */
  answer(ask: number, flow: FlowDef, unapplied: boolean): void {
    if (this.post({ kind: "flow", round: this.round, flow, ask, unapplied }, ask)) {
      this.last = canonical(flow);
    }
  }

  /** The answer to `ask` while nothing is drawn. */
  cannotShow(ask: number | null): void {
    this.send({ kind: "cannot_show", round: this.round, ask });
  }

  /** Positions: sent once they rest. */
  layout(layout: FlowLayout): void {
    if (this.layoutTimer) clearTimeout(this.layoutTimer);
    const round = this.round;
    this.layoutTimer = setTimeout(() => {
      this.layoutTimer = null;
      this.send({ kind: "layout", round, layout });
    }, REST_MS);
  }

  /** A field's whole text once it rests, cut to `MAX_TYPED_CHARS`; `null` at once, if a text was sent. */
  typing(text: string | null): void {
    if (this.typingTimer) clearTimeout(this.typingTimer);
    this.typingTimer = null;
    if (text === null) {
      if (this.typed) this.send({ kind: "typing", round: this.round, text: null });
      this.typed = false;
      return;
    }
    const round = this.round;
    const cut = Array.from(text).slice(0, MAX_TYPED_CHARS).join("");
    this.typingTimer = setTimeout(() => {
      this.typingTimer = null;
      this.typed = true;
      this.send({ kind: "typing", round, text: cut });
    }, REST_MS);
  }

  /** Sends `message`, or `too_large` in its place when it is over the limit; whether it was sent. */
  private post(message: FlowPageMessage, ask: number | null): boolean {
    if (encoder.encode(JSON.stringify(message)).length > MAX_FLOW_MESSAGE) {
      this.send({ kind: "too_large", round: this.round, ask });
      return false;
    }
    this.send(message);
    return true;
  }

  private clearTimers(): void {
    if (this.layoutTimer) clearTimeout(this.layoutTimer);
    if (this.typingTimer) clearTimeout(this.typingTimer);
    this.layoutTimer = null;
    this.typingTimer = null;
  }
}
