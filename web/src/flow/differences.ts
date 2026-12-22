// What differs between the person's flow and the saved one, as the comparison lists it: each step by its id,
// each connection by its ends and type, and the flow's other fields by name. Values are compared as JSON with
// their keys sorted, and shown with two-space indents.
import type { FlowDef } from "@helmsmith/flow-spec";
import { canonical } from "./contract";

export type Difference = {
  what: "step" | "connection" | "flow";
  name: string;
  /** The person's version; `null` when it is not in theirs. */
  mine: string | null;
  /** The saved version; `null` when it is not in it. */
  saved: string | null;
};

const shown = (value: unknown): string => canonical(value, 2);

/** Items by a name, in their order; equal names are numbered by their order among themselves. */
function named<T>(items: readonly T[], name: (item: T) => string): Map<string, T> {
  const out = new Map<string, T>();
  const seen = new Map<string, number>();
  for (const item of items) {
    const base = name(item);
    const n = (seen.get(base) ?? 0) + 1;
    seen.set(base, n);
    out.set(n === 1 ? base : `${base} #${n}`, item);
  }
  return out;
}

function compared<T>(what: Difference["what"], mine: Map<string, T>, saved: Map<string, T>): Difference[] {
  const names = [...mine.keys(), ...[...saved.keys()].filter((k) => !mine.has(k))];
  const out: Difference[] = [];
  for (const name of names) {
    const a = mine.has(name) ? shown(mine.get(name)) : null;
    const b = saved.has(name) ? shown(saved.get(name)) : null;
    if (a !== b) out.push({ what, name, mine: a, saved: b });
  }
  return out;
}

/** Every difference between `mine` and `saved`: the flow's fields, then the steps, then the connections. */
export function differences(mine: FlowDef, saved: FlowDef): Difference[] {
  const fields = (flow: FlowDef) =>
    new Map(Object.entries(flow).filter(([key]) => key !== "nodes" && key !== "edges"));
  const steps = (flow: FlowDef) => named(flow.nodes ?? [], (step) => step.id);
  const connections = (flow: FlowDef) =>
    named(flow.edges ?? [], (edge) => `${edge.from} → ${edge.to} (${edge.type})`);
  return [
    ...compared("flow", fields(mine), fields(saved)),
    ...compared("step", steps(mine), steps(saved)),
    ...compared("connection", connections(mine), connections(saved)),
  ];
}
