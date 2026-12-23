import { readFileSync } from "node:fs";
import path from "node:path";
import type { FlowDef } from "@helmsmith/flow-spec";
import { afterEach, describe, expect, test, vi } from "vitest";
import {
  drawable,
  type FlowPageEvent,
  type FlowPageMessage,
  isTextField,
  MAX_FLOW_MESSAGE,
  MAX_TYPED_CHARS,
  Outbox,
  takeEdit,
  unwrap,
  wrap,
} from "./contract";

const A: FlowDef = {
  id: "review-and-ship",
  nodes: [{ id: "start", kind: "trigger", config: { kind: "manual" } }],
  edges: [],
};
const B: FlowDef = {
  ...A,
  nodes: [...A.nodes, { id: "build", kind: "agent", config: { agent: { id: "build", role: "Builder", adapter: "claude-code-cli" } } }],
  edges: [{ from: "start", to: "build", type: "sequence" }],
};

// @ts-expect-error a flow's id is a string: this line fails to compile while FlowDef is `any`
const notAny: FlowDef["id"] = 1;
void notAny;

function outbox() {
  const sent: FlowPageMessage[] = [];
  return { sent, box: new Outbox((m) => sent.push(m)) };
}

afterEach(() => {
  vi.useRealTimers();
});

describe("the page's contract", () => {
  test("only a changed flow is sent", () => {
    const out = outbox();
    out.box.opened(3, A);
    out.box.flow(structuredClone(A));
    expect(out.sent).toEqual([]);
    out.box.flow(B);
    out.box.flow(structuredClone(B));
    expect(out.sent).toEqual([{ kind: "flow", round: 3, flow: B, ask: null, unapplied: false }]);
  });

  test("a flow with its keys in another order is no change", () => {
    const out = outbox();
    out.box.opened(1, A);
    out.box.flow({ edges: [], nodes: A.nodes, id: A.id } as FlowDef);
    expect(out.sent).toEqual([]);
  });

  test("an answer is always sent", () => {
    const out = outbox();
    out.box.opened(2, A);
    out.box.answer(7, A, false);
    out.box.answer(8, A, true);
    expect(out.sent).toEqual([
      { kind: "flow", round: 2, flow: A, ask: 7, unapplied: false },
      { kind: "flow", round: 2, flow: A, ask: 8, unapplied: true },
    ]);
  });

  test("positions are sent once, after they rest", () => {
    vi.useFakeTimers();
    const out = outbox();
    out.box.opened(1, A);
    out.box.layout({ start: { x: 1, y: 1 } });
    vi.advanceTimersByTime(100);
    out.box.layout({ start: { x: 2, y: 1 } });
    vi.advanceTimersByTime(249);
    expect(out.sent).toEqual([]);
    vi.advanceTimersByTime(1);
    expect(out.sent).toEqual([{ kind: "layout", round: 1, layout: { start: { x: 2, y: 1 } } }]);
  });

  test("text being typed is sent once it rests, cut, and taken back at once", () => {
    vi.useFakeTimers();
    const out = outbox();
    out.box.opened(1, A);
    out.box.typing(null);
    expect(out.sent).toEqual([]); // nothing was sent: nothing to take back
    out.box.typing("{ ");
    out.box.typing("{ \"a\": ");
    vi.advanceTimersByTime(250);
    out.box.typing("é".repeat(MAX_TYPED_CHARS + 5));
    vi.advanceTimersByTime(250);
    out.box.typing(null);
    expect(out.sent).toEqual([
      { kind: "typing", round: 1, text: "{ \"a\": " },
      { kind: "typing", round: 1, text: "é".repeat(MAX_TYPED_CHARS) },
      { kind: "typing", round: 1, text: null },
    ]);
  });

  test("a message over the limit says so instead", () => {
    const out = outbox();
    out.box.opened(1, A);
    const huge: FlowDef = {
      ...A,
      nodes: [
        {
          id: "big",
          kind: "agent",
          config: { agent: { id: "big", role: "Big", adapter: "claude-code-cli", systemPrompt: "é".repeat(MAX_FLOW_MESSAGE) } },
        },
      ],
    };
    out.box.answer(4, huge, false);
    out.box.flow(huge);
    expect(out.sent).toEqual([
      { kind: "too_large", round: 1, ask: 4 },
      { kind: "too_large", round: 1, ask: null },
    ]);
  });

  test("unwrap refuses none, two, or another flow", () => {
    expect(unwrap(wrap(A), A.id)).toEqual(A);
    expect(unwrap({ flows: [] }, A.id)).toBeNull();
    expect(unwrap({ flows: [A, B] }, A.id)).toBeNull();
    expect(unwrap(wrap(A), "other")).toBeNull();
  });

  test("drawable refuses what the designer throws on", () => {
    expect(drawable(A)).toBe(true);
    for (const value of [
      {},
      null,
      [],
      { id: "a", nodes: [] },
      { id: "a", nodes: [{ id: "s", kind: "trigger" }], edges: [] },
      { id: "a", nodes: [{ id: "s", kind: "wait", config: {} }], edges: [] },
      { id: "a", nodes: [], edges: [{ from: "s", type: "sequence" }] },
      { id: 1, nodes: [], edges: [] },
    ]) {
      expect(drawable(value)).toBe(false);
    }
  });

  test("the fixture's messages are this contract's", () => {
    const fixture = JSON.parse(readFileSync(path.join(__dirname, "fixtures/messages.json"), "utf8")) as {
      events: FlowPageEvent[];
      messages: FlowPageMessage[];
    };
    const events = new Set(fixture.events.map((e) => e.event));
    const kinds = new Set(fixture.messages.map((m) => m.kind));
    expect([...events].sort()).toEqual(["ask", "compare", "end_compare", "open"]);
    expect([...kinds].sort()).toEqual(["cannot_show", "flow", "layout", "too_large", "typing"]);
    for (const message of fixture.messages) {
      expect(typeof message.round).toBe("number");
      if (message.kind === "flow") expect(drawable(message.flow)).toBe(true);
    }
    const open = fixture.events.find((e) => e.event === "open");
    expect(open && open.event === "open" && drawable(open.flow)).toBe(true);
  });

  test("a text field is a textarea or an input that holds text", () => {
    const make = (html: string) => {
      const host = document.createElement("div");
      host.innerHTML = html;
      return host.firstElementChild;
    };
    expect(isTextField(make("<textarea></textarea>"))).toBe(true);
    for (const type of ["text", "search", "number"]) expect(isTextField(make(`<input type="${type}">`))).toBe(true);
    expect(isTextField(make("<input>"))).toBe(true);
    for (const html of ["<select></select>", '<input type="checkbox">', "<button></button>"]) {
      expect(isTextField(make(html))).toBe(false);
    }
    expect(isTextField(null)).toBe(false);
  });

  test("an edit is the canvas's unless a text field has the keyboard", () => {
    const presses: boolean[] = [];
    const canvas = { press: (shift: boolean) => presses.push(shift) };
    expect(takeEdit("undo", document.createElement("textarea"), canvas)).toBe(false);
    expect(takeEdit("undo", document.body, canvas)).toBe(true);
    expect(takeEdit("redo", null, canvas)).toBe(true);
    expect(presses).toEqual([false, true]);
  });
});
