/**
 * Pure edits of the whole graph: removing steps and connections, and
 * renaming a step with everything that names it. Kept free of React so
 * the rules are unit-testable; the canvas and the panel both go through
 * these, so a delete is the same delete from either.
 */
import type { AgentConfig, Expression, Edge as SpecEdge, TaskStep } from '@helmsmith/flow-spec';
import type { DesignerEdge, DesignerNode } from './graph-model.ts';

export interface Graph {
  nodes: DesignerNode[];
  edges: DesignerEdge[];
}

/** The graph without these steps and connections, and without any
 *  connection that touched one of the steps. */
export function withoutElements(
  graph: Graph,
  nodeIds: ReadonlySet<string>,
  edgeIds: ReadonlySet<string>,
): Graph {
  return {
    nodes: graph.nodes.filter((n) => !nodeIds.has(n.id)),
    edges: graph.edges.filter(
      (e) => !edgeIds.has(e.id) && !nodeIds.has(e.source) && !nodeIds.has(e.target),
    ),
  };
}

/** `$.nodes.<from>…` → `$.nodes.<to>…`. Whole path segments only, so
 *  `work` never touches `$.nodes.workshop`. */
function renamedPath(path: string, from: string, to: string): string {
  const parts = path.split('.');
  if (parts[0] !== '$' || parts[1] !== 'nodes' || parts[2] !== from) return path;
  return ['$', 'nodes', to, ...parts.slice(3)].join('.');
}

/** The expression reading the step under its new id. `js` text is left
 *  as written: the runtime never evaluates it. */
export function renamedInExpression(expr: Expression, from: string, to: string): Expression {
  const walk = (e: Expression) => renamedInExpression(e, from, to);
  switch (expr.kind) {
    case 'jsonpath':
      return { ...expr, path: renamedPath(expr.path, from, to) };
    case 'compare':
      return { ...expr, lhs: walk(expr.lhs), rhs: walk(expr.rhs) };
    case 'all':
    case 'any':
      return { ...expr, exprs: expr.exprs.map(walk) };
    case 'not':
    case 'exists':
      return { ...expr, expr: walk(expr.expr) };
    case 'object':
      return { ...expr, fields: mapValues(expr.fields, walk) };
    case 'array':
      return { ...expr, items: expr.items.map(walk) };
    default:
      return expr;
  }
}

function mapValues<T>(record: Readonly<Record<string, T>>, f: (value: T) => T): Record<string, T> {
  return Object.fromEntries(Object.entries(record).map(([k, v]) => [k, f(v)]));
}

/** A JSON-edited config may hold anything, so what is not an expression
 *  the walk understands stays exactly as it is. */
function renamedInValue<T>(value: T, from: string, to: string): T {
  if (typeof (value as { kind?: unknown } | null | undefined)?.kind !== 'string') return value;
  try {
    return renamedInExpression(value as unknown as Expression, from, to) as unknown as T;
  } catch {
    return value;
  }
}

/** Every place of a step that holds an expression over the run's state.
 *  A trigger's and a suspend's `matcher` read an event, not the run, so
 *  they are left alone. */
function renamedInStep(step: TaskStep, from: string, to: string): TaskStep {
  const expr = <T>(value: T) => renamedInValue(value, from, to);
  const record = (value: unknown) =>
    typeof value === 'object' && value !== null && !Array.isArray(value)
      ? mapValues(value as Record<string, unknown>, expr)
      : value;
  const next: TaskStep = { ...step };

  if (step.input !== undefined) {
    next.input = (
      typeof (step.input as { kind?: unknown }).kind === 'string'
        ? expr(step.input)
        : record(step.input)
    ) as TaskStep['input'];
  }
  if (step.tags?.loop) {
    next.tags = { ...step.tags, loop: { ...step.tags.loop, path: expr(step.tags.loop.path) } };
  }

  const config = step.config as unknown as Record<string, unknown>;
  const set = (patch: Record<string, unknown>) => {
    next.config = { ...config, ...patch } as unknown as TaskStep['config'];
  };
  if (step.kind === 'transform') set({ expression: expr(config.expression) });
  else if (step.kind === 'gate' && Array.isArray(config.assertions)) {
    set({
      assertions: config.assertions.map((a) =>
        typeof a === 'object' && a !== null ? { ...a, expression: expr(a.expression) } : a,
      ),
    });
  } else if (step.kind === 'tool' && config.args !== undefined) set({ args: record(config.args) });
  else if (step.kind === 'subflow' && config.input !== undefined) {
    set({ input: record(config.input) });
  }
  return next;
}

function renamedInEdge(edge: SpecEdge, from: string, to: string): SpecEdge {
  if (edge.type === 'conditional') {
    return { ...edge, condition: renamedInValue(edge.condition, from, to) };
  }
  if (
    edge.type === 'reject' &&
    edge.onMaxAttempts?.kind === 'escalate' &&
    edge.onMaxAttempts.to === from
  ) {
    return { ...edge, onMaxAttempts: { ...edge.onMaxAttempts, to } };
  }
  return edge;
}

const agentIdOf = (step: TaskStep): unknown =>
  step.kind === 'agent' ? (step.config as Partial<AgentConfig>).agent?.id : undefined;

/** Why a step cannot take this id; null when it can. */
export function renameProblem(graph: Graph, from: string, to: string): string | null {
  if (graph.nodes.some((n) => n.id === to && n.id !== from)) {
    return `A step named ${to} is already here.`;
  }
  // A path splits on dots, so no expression could read this id.
  if (to.includes('.')) {
    const read = JSON.stringify(renamedReferences(graph, from, 'x'));
    if (read !== JSON.stringify(renamedReferences(graph, from, from))) {
      return 'Other steps read this one, so its id cannot hold a dot.';
    }
  }
  return null;
}

/** The parts of the graph that may read a step, with `from` renamed. */
function renamedReferences(graph: Graph, from: string, to: string) {
  return {
    steps: graph.nodes.map((n) => renamedInStep(n.data.step, from, to)),
    edges: graph.edges.map((e) =>
      e.data.edge.type === 'conditional' ? renamedInEdge(e.data.edge, from, to) : null,
    ),
  };
}

/** The graph with the step renamed, and everything that named it: its
 *  connections, the expressions that read its output, an escalation to
 *  it, and its agent's own id when that was the step's. */
export function renamedStep(graph: Graph, from: string, to: string): Graph {
  const agentIdTaken = graph.nodes.some((n) => n.id !== from && agentIdOf(n.data.step) === to);
  return {
    nodes: graph.nodes.map((n) => {
      let step = renamedInStep(n.data.step, from, to);
      if (n.id !== from) return { ...n, data: { ...n.data, step } };
      step = { ...step, id: to };
      if (agentIdOf(step) === from && !agentIdTaken) {
        const { agent } = step.config as AgentConfig;
        step = { ...step, config: { ...step.config, agent: { ...agent, id: to } } as AgentConfig };
      }
      return { ...n, id: to, data: { ...n.data, step } };
    }),
    edges: graph.edges.map((e) => ({
      ...e,
      source: e.source === from ? to : e.source,
      target: e.target === from ? to : e.target,
      data: {
        ...e.data,
        edge: {
          ...renamedInEdge(e.data.edge, from, to),
          from: e.source === from ? to : e.source,
          to: e.target === from ? to : e.target,
        },
      },
    })),
  };
}
