import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { Catalog, FlowDef } from "@helmsmith/flow-spec";
import { createElement, useEffect, useState } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { FlowPageEvent, FlowPageMessage } from "./contract";
import { CANNOT_SHOW, FlowPage } from "./FlowPage";

/** How the mocked package draws: a stub that shows its props, or the real designer. */
const designer = vi.hoisted(() => ({
  real: false,
  mounts: 0,
  props: [] as Record<string, unknown>[],
  invalid: false,
}));

vi.mock("@helmsmith/flow-designer", async () => {
  const actual = await vi.importActual<typeof import("@helmsmith/flow-designer")>("@helmsmith/flow-designer");
  /** A stand-in designer: one field that applies on blur, as most of the designer's fields do. */
  function Stub(props: {
    initialCatalog: Catalog;
    onCatalogChange?: (catalog: Catalog) => void;
  }) {
    const flow = props.initialCatalog.flows[0] as FlowDef;
    if (flow.id === "throws") throw new Error("the designer cannot draw this");
    const [text, setText] = useState("");
    useEffect(() => {
      designer.mounts += 1;
    }, []);
    designer.props.push(props as unknown as Record<string, unknown>);
    const apply = () => {
      if (!text) return;
      props.onCatalogChange?.({
        flows: [{ ...flow, nodes: [...flow.nodes, { id: text, kind: "agent", config: {} }] } as FlowDef],
      });
    };
    return createElement(
      "div",
      { className: "flow-designer", "data-testid": "designer" },
      createElement("input", {
        "data-testid": "field",
        value: text,
        onChange: (e: { target: { value: string } }) => setText(e.target.value),
        onBlur: apply,
      }),
      designer.invalid ? createElement("textarea", { className: "json invalid", readOnly: true }) : null,
    );
  }
  return {
    ...actual,
    FlowDesigner: (props: Parameters<typeof actual.FlowDesigner>[0]) =>
      designer.real ? <actual.FlowDesigner {...props} /> : createElement(Stub, props as never),
    FlowPreview: (props: { flow: FlowDef }) =>
      designer.real
        ? createElement(actual.FlowPreview, props)
        : createElement("div", { "data-testid": "preview" }, props.flow.id),
  };
});

const A: FlowDef = {
  id: "review-and-ship",
  nodes: [{ id: "start", kind: "trigger", config: { kind: "manual" } }],
  edges: [],
};

function stepIds(message: FlowPageMessage | undefined): string[] {
  return message?.kind === "flow" ? message.flow.nodes.map((n) => n.id) : [];
}

/** The page with a recording bridge. */
function page() {
  const sent: FlowPageMessage[] = [];
  const ready = vi.fn();
  render(createElement(FlowPage, { bridge: { ready, send: (m: FlowPageMessage) => sent.push(m) } }));
  const tell = (data: FlowPageEvent) =>
    act(() => {
      (window as unknown as { __helmsmithOnEvent(e: unknown): void }).__helmsmithOnEvent({ type: "flow", data });
    });
  return { sent, ready, tell };
}

const open = (round: number, flow: unknown = A, readOnly = false): FlowPageEvent => ({
  event: "open",
  round,
  flow,
  layout: {},
  read_only: readOnly,
});

/** Lets the page's `setTimeout(0)` and React's work run. */
const settle = () => act(() => new Promise((resolve) => setTimeout(resolve, 5)));

beforeEach(() => {
  designer.real = false;
  designer.mounts = 0;
  designer.props = [];
  designer.invalid = false;
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("the flow page", () => {
  test("an_open_shows_the_flow_and_says_nothing_back", async () => {
    const p = page();
    expect(p.ready).toHaveBeenCalledTimes(1);
    p.tell(open(1));
    await settle();
    expect(screen.getByTestId("designer")).toBeTruthy();
    const props = designer.props.at(-1);
    expect(props?.singleFlow).toBe(true);
    expect(props?.serverBase).toBeNull();
    expect(props?.brand).toBeNull();
    expect(props?.initialLayouts).toEqual({ "review-and-ship": {} });
    expect(p.sent).toEqual([]);
  });

  test("the_designer_is_given_the_programs_helmsmith_runs", async () => {
    const p = page();
    p.tell(open(1));
    await settle();
    expect(designer.props.at(-1)?.agentPrograms).toEqual([
      { adapter: "claude-code-cli", label: "Claude Code" },
      { adapter: "agy-cli", label: "agy" },
    ]);
  });

  test("a_new_round_makes_the_designer_anew", async () => {
    const p = page();
    p.tell(open(1));
    p.tell(open(2, { ...A, nodes: [...A.nodes] }));
    await settle();
    expect(designer.mounts).toBe(2);
  });

  test("an_event_of_an_old_round_is_ignored", async () => {
    const p = page();
    p.tell(open(1));
    p.tell(open(2));
    p.tell({ event: "ask", round: 1, ask: 5 });
    p.tell({ event: "compare", round: 1, mine: A, saved: A });
    await settle();
    expect(p.sent).toEqual([]);
    expect(screen.queryByTestId("flow-compare")).toBeNull();
  });

  test("an_ask_applies_the_field_being_typed_in", async () => {
    const p = page();
    p.tell(open(1));
    const field = screen.getByTestId("field");
    act(() => field.focus());
    fireEvent.change(field, { target: { value: "typed" } });
    p.tell({ event: "ask", round: 1, ask: 7 });
    await settle();
    const answers = p.sent.filter((m) => m.kind === "flow" && m.ask === 7);
    expect(answers).toHaveLength(1);
    expect(stepIds(answers[0])).toEqual(["start", "typed"]);
    expect(answers[0]).toMatchObject({ ask: 7, unapplied: false, round: 1 });
  });

  test("text_not_applied_is_told", async () => {
    designer.invalid = true;
    const p = page();
    p.tell(open(1));
    p.tell({ event: "ask", round: 1, ask: 3 });
    await settle();
    expect(p.sent).toEqual([{ kind: "flow", round: 1, flow: A, ask: 3, unapplied: true }]);
  });

  test("an_ask_while_nothing_is_drawn_is_answered_at_once", async () => {
    const p = page();
    p.tell(open(1, { id: "a" }));
    p.tell({ event: "ask", round: 1, ask: 9 });
    expect(p.sent).toEqual([
      { kind: "cannot_show", round: 1, ask: null },
      { kind: "cannot_show", round: 1, ask: 9 },
    ]);
  });

  test("a_flow_that_cannot_be_drawn_says_so", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    for (const flow of [{ id: "a" }, { ...A, id: "throws" }]) {
      const p = page();
      p.tell(open(1, flow));
      await settle();
      expect(p.sent).toEqual([{ kind: "cannot_show", round: 1, ask: null }]);
      expect(screen.getByText(CANNOT_SHOW)).toBeTruthy();
      cleanup();
    }
  });

  test("a_comparison_shows_both_and_keeps_the_designer", async () => {
    const p = page();
    p.tell(open(1));
    const saved: FlowDef = { ...A, nodes: [{ id: "start", kind: "trigger", config: { kind: "schedule", cron: "0 9 * * 1" } }] };
    p.tell({ event: "compare", round: 1, mine: A, saved });
    await settle();
    expect(screen.getByText("Your edits")).toBeTruthy();
    expect(screen.getByText("The saved version")).toBeTruthy();
    const texts = screen.getAllByRole("listitem").map((li) => li.textContent ?? "");
    expect(texts.some((t) => t.includes('"manual"') && t.includes('"0 9 * * 1"'))).toBe(true);
    expect(screen.getByTestId("designer")).toBeTruthy();
    expect(designer.mounts).toBe(1);
    expect(screen.getByTestId("designer").closest("[inert]")).not.toBeNull();
    p.tell({ event: "end_compare", round: 1 });
    expect(screen.queryByTestId("flow-compare")).toBeNull();
    expect(screen.getByTestId("designer").closest("[inert]")).toBeNull();
    expect(designer.mounts).toBe(1);
  });

  test("a_read_only_flow_is_a_preview", async () => {
    const p = page();
    p.tell(open(1, A, true));
    await settle();
    expect(screen.getByTestId("preview").textContent).toBe("review-and-ship");
    expect(screen.queryByTestId("designer")).toBeNull();
    p.tell({ event: "ask", round: 1, ask: 2 });
    await settle();
    expect(p.sent).toEqual([{ kind: "flow", round: 1, flow: A, ask: 2, unapplied: false }]);
  });

  test("text_being_typed_is_sent_and_taken_back_once_applied", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const p = page();
    p.tell(open(1));
    const field = screen.getByTestId("field");
    act(() => field.focus());
    // Typing is an input event, as a key press gives.
    fireEvent.input(field, { target: { value: "half" } });
    act(() => vi.advanceTimersByTime(250));
    expect(p.sent).toEqual([{ kind: "typing", round: 1, text: "half" }]);
    act(() => field.blur());
    act(() => vi.advanceTimersByTime(1));
    expect(p.sent.map((m) => m.kind)).toEqual(["typing", "flow", "typing"]);
    expect(p.sent[2]).toEqual({ kind: "typing", round: 1, text: null });
    vi.useRealTimers();
  });

  test("text_not_valid_is_kept_when_its_field_is_left", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const p = page();
    p.tell(open(1));
    const field = screen.getByTestId("field");
    field.classList.add("invalid");
    act(() => field.focus());
    fireEvent.change(field, { target: { value: "" } });
    fireEvent.input(field, { target: { value: "{ half" } });
    act(() => vi.advanceTimersByTime(250));
    act(() => field.blur());
    act(() => vi.advanceTimersByTime(1));
    expect(p.sent.filter((m) => m.kind === "typing" && m.text === null)).toEqual([]);
    vi.useRealTimers();
  });
});

/** What jsdom lacks and React Flow measures with. */
function stubLayout() {
  class Observer {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", Observer);
  class Matrix {
    m22 = 1;
    constructor(_: string) {}
  }
  vi.stubGlobal("DOMMatrixReadOnly", Matrix);
}

const REVIEW: FlowDef = {
  id: "review-and-ship",
  nodes: [
    { id: "start", kind: "trigger", config: { kind: "manual" } },
    { id: "builder", kind: "agent", config: { agent: { id: "builder", role: "Builder", adapter: "claude-code-cli" } } },
    { id: "reviewer", kind: "agent", config: { agent: { id: "reviewer", role: "Reviewer", adapter: "claude-code-cli" } } },
  ],
  edges: [
    { from: "start", to: "builder", type: "sequence" },
    { from: "builder", to: "reviewer", type: "sequence" },
  ],
};

/** Presses a palette button by its kind. */
function addStep(kind: string) {
  const button = screen.getAllByRole("button").find((b) => b.textContent === kind);
  if (!button) throw new Error(`no palette button ${kind}`);
  fireEvent.click(button);
}

/** The engine's Undo or Redo as `edit.js` sends it: whether the page cancelled it. */
function engineEdit(command: "undo" | "redo"): boolean {
  const event = new CustomEvent("helmsmith-edit", { cancelable: true, detail: command });
  let cancelled = false;
  act(() => {
    cancelled = !window.dispatchEvent(event);
  });
  return cancelled;
}

function lastSteps(sent: FlowPageMessage[]): string[] {
  return stepIds([...sent].reverse().find((m) => m.kind === "flow"));
}

describe("the flow page with the real designer", () => {
  beforeEach(() => {
    designer.real = true;
    stubLayout();
  });

  test("the_real_designer_opens_a_flow", async () => {
    const getItem = vi.spyOn(Storage.prototype, "getItem");
    const setItem = vi.spyOn(Storage.prototype, "setItem");
    const p = page();
    p.tell(open(1, REVIEW));
    await settle();
    for (const step of REVIEW.nodes) expect(screen.getAllByText(step.id).length).toBeGreaterThan(0);
    expect(p.sent).toEqual([]);
    expect(getItem).not.toHaveBeenCalled();
    expect(setItem).not.toHaveBeenCalled();
    expect(screen.queryByText("export flows.json")).toBeNull();
  });

  test("undo_and_redo_reach_the_canvas_s_own_history", async () => {
    const p = page();
    p.tell(open(1, REVIEW));
    await settle();
    // By a key press on the page.
    addStep("gate");
    await settle();
    expect(lastSteps(p.sent)).toContain("gate-1");
    fireEvent.keyDown(document.body, { key: "z", metaKey: true });
    await settle();
    expect(lastSteps(p.sent)).not.toContain("gate-1");
    fireEvent.keyDown(document.body, { key: "z", metaKey: true, shiftKey: true });
    await settle();
    expect(lastSteps(p.sent)).toContain("gate-1");
    // By the engine's event, one step for one press, cancelled.
    expect(engineEdit("undo")).toBe(true);
    await settle();
    expect(lastSteps(p.sent)).not.toContain("gate-1");
    expect(lastSteps(p.sent)).toEqual(["start", "builder", "reviewer"]);
    expect(engineEdit("redo")).toBe(true);
    await settle();
    expect(lastSteps(p.sent)).toContain("gate-1");
    // With a select of the property panel holding the keyboard.
    fireEvent.click(screen.getAllByText("gate-1")[0] as HTMLElement);
    await settle();
    const select = document.querySelector(".flow-designer select");
    if (!(select instanceof HTMLSelectElement)) throw new Error("the property panel has no select");
    act(() => select.focus());
    expect(document.activeElement).toBe(select);
    expect(engineEdit("undo")).toBe(true);
    await settle();
    expect(lastSteps(p.sent)).not.toContain("gate-1");
  });

  test("a_text_field_undoes_its_own_text", async () => {
    const p = page();
    p.tell(open(1, REVIEW));
    await settle();
    addStep("gate");
    await settle();
    const before = p.sent.length;
    const textField = document.querySelector(".flow-designer input[type='text'], .flow-designer input:not([type])");
    const jsonField = document.querySelector(".flow-designer textarea");
    for (const field of [textField, jsonField]) {
      if (!(field instanceof HTMLElement)) throw new Error("no field in the property panel");
      act(() => field.focus());
      const key = new KeyboardEvent("keydown", { key: "z", metaKey: true, bubbles: true, cancelable: true });
      act(() => {
        field.dispatchEvent(key);
      });
      expect(key.defaultPrevented).toBe(false);
      expect(engineEdit("undo")).toBe(false);
    }
    await settle();
    expect(p.sent.slice(before).filter((m) => m.kind === "flow")).toEqual([]);
  });
});

describe("the flow page's text fields, with the real designer", () => {
  beforeEach(() => {
    designer.real = true;
    stubLayout();
  });

  test("text_that_does_not_parse_stays_and_is_told_on_an_ask", async () => {
    const p = page();
    p.tell(open(1, REVIEW));
    await settle();
    fireEvent.click(screen.getAllByText("builder")[0] as HTMLElement);
    await settle();
    const json = [...document.querySelectorAll(".flow-designer textarea.json")].find(
      (field) => field.closest("footer") === null,
    );
    if (!(json instanceof HTMLTextAreaElement)) throw new Error("the step has no JSON field");
    act(() => json.focus());
    fireEvent.input(json, { target: { value: "{ half" } });
    await act(() => new Promise((resolve) => setTimeout(resolve, 300)));
    act(() => json.blur());
    await settle();
    expect(json.classList.contains("invalid")).toBe(true);
    const typing = p.sent.filter((m) => m.kind === "typing");
    expect(typing).toEqual([{ kind: "typing", round: 1, text: "{ half" }]);
    p.tell({ event: "ask", round: 1, ask: 4 });
    await settle();
    expect(p.sent.at(-1)).toMatchObject({ kind: "flow", ask: 4, unapplied: true });
  });

  test("a_playground_s_text_is_not_the_flow_s", async () => {
    const p = page();
    p.tell(open(1, REVIEW));
    await settle();
    fireEvent.click(screen.getByText("expression playground"));
    await settle();
    const field = document.querySelector(".flow-designer footer textarea");
    if (!(field instanceof HTMLTextAreaElement)) throw new Error("no playground field");
    fireEvent.input(field, { target: { value: "{}" } });
    await act(() => new Promise((resolve) => setTimeout(resolve, 300)));
    expect(p.sent.filter((m) => m.kind === "typing")).toEqual([]);
  });
});
