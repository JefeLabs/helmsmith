import type { FlowDef } from "@helmsmith/flow-spec";
import { describe, expect, test } from "vitest";
import { differences } from "./differences";

const base: FlowDef = {
  id: "review-and-ship",
  description: "Build, then review.",
  nodes: [
    { id: "start", kind: "trigger", config: { kind: "manual" } },
    { id: "build", kind: "agent", config: { agent: { id: "build", role: "Builder", adapter: "claude-code-cli" } } },
  ],
  edges: [{ from: "start", to: "build", type: "sequence" }],
};

describe("differences", () => {
  test("a changed step shows both versions", () => {
    const mine: FlowDef = structuredClone(base);
    (mine.nodes[1] as { config: { agent: { role: string } } }).config.agent.role = "Maker";
    const found = differences(mine, base);
    expect(found.map((d) => [d.what, d.name])).toEqual([["step", "build"]]);
    expect(found[0]?.mine).toContain('"role": "Maker"');
    expect(found[0]?.saved).toContain('"role": "Builder"');
  });

  test("a step on one side has nothing on the other", () => {
    const mine: FlowDef = { ...base, nodes: [base.nodes[0]!], edges: [] };
    const found = differences(mine, base);
    expect(found.map((d) => [d.what, d.name, d.mine === null, d.saved === null])).toEqual([
      ["step", "build", true, false],
      ["connection", "start → build (sequence)", true, false],
    ]);
  });

  test("a reordered key is no difference", () => {
    const mine = JSON.parse(JSON.stringify({ edges: base.edges, nodes: base.nodes, description: base.description, id: base.id }));
    expect(differences(mine, base)).toEqual([]);
  });

  test("a changed description is what: flow", () => {
    const found = differences({ ...base, description: "Other." }, base);
    expect(found).toEqual([
      { what: "flow", name: "description", mine: '"Other."', saved: '"Build, then review."' },
    ]);
  });

  test("equal connections are told apart by their order", () => {
    const twice: FlowDef = { ...base, edges: [...base.edges, ...base.edges] };
    const found = differences(twice, base);
    expect(found.map((d) => d.name)).toEqual(["start → build (sequence) #2"]);
  });
});
