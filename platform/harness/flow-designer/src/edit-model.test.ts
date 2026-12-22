import type { FlowDef } from '@helmsmith/flow-spec';
import { validateUnifiedCatalog } from '@helmsmith/flow-spec';
import { describe, expect, it } from 'vitest';
import { renamedStep, renameProblem, withoutElements } from './edit-model.ts';
import { flowToGraph, graphToFlow } from './graph-model.ts';

const at = (path: string) => ({ kind: 'jsonpath', path }) as const;

const flow: FlowDef = {
  id: 'f',
  nodes: [
    { id: 'start', kind: 'trigger', config: { kind: 'manual' } },
    {
      id: 'work',
      kind: 'agent',
      config: { agent: { id: 'work', role: 'W', adapter: 'claude-code-cli' } },
    },
    {
      id: 'workshop',
      kind: 'transform',
      input: { a: at('$.nodes.work.ok'), b: at('$.nodes.workshop') },
      config: {
        expression: {
          kind: 'object',
          fields: {
            list: { kind: 'array', items: [at('$.nodes.work')] },
            text: { kind: 'literal', value: '$.nodes.work' },
          },
        },
      },
      tags: { loop: { source: 'collection', path: at('$.nodes.work.items'), mode: 'sequential' } },
    },
    {
      id: 'lint',
      kind: 'tool',
      input: at('$.nodes.work'),
      config: { toolId: 't', args: { path: at('$.nodes.work.file'), n: 3, out: at('$.output') } },
    },
    {
      id: 'check',
      kind: 'gate',
      config: {
        assertions: [
          {
            message: 'ok',
            expression: {
              kind: 'all',
              exprs: [
                { kind: 'not', expr: { kind: 'exists', expr: at('$.nodes.work.error') } },
                { kind: 'compare', op: '==', lhs: at('$.nodes.work.ok'), rhs: at('$.input.work') },
              ],
            },
          },
        ],
      },
    },
  ],
  edges: [
    { from: 'start', to: 'work', type: 'sequence' },
    { from: 'work', to: 'workshop', type: 'conditional', condition: at('$.nodes.work.ok') },
    { from: 'work', to: 'lint', type: 'fallback' },
    { from: 'workshop', to: 'check', type: 'sequence' },
    {
      from: 'check',
      to: 'workshop',
      type: 'reject',
      maxAttempts: 2,
      onMaxAttempts: { kind: 'escalate', to: 'work' },
    },
  ],
};
const graph = () => flowToGraph(flow);

describe('renaming a step', () => {
  it('moves every reference, and only those', () => {
    const next = renamedStep(graph(), 'work', 'build');
    const renamed = graphToFlow(flow, next.nodes, next.edges);
    // Every `work` that names the step, spelled by hand from the flow above.
    const expected = JSON.parse(
      JSON.stringify(flow)
        .replaceAll('"path":"$.nodes.work"', '"path":"$.nodes.build"')
        .replaceAll('$.nodes.work.', '$.nodes.build.')
        .replaceAll('"id":"work"', '"id":"build"')
        .replaceAll('"from":"work"', '"from":"build"')
        .replaceAll('"to":"work"', '"to":"build"'),
    );
    expect(renamed).toEqual(expected);
    expect(JSON.stringify(renamed)).toContain('"value":"$.nodes.work"');
    expect(JSON.stringify(renamed)).toContain('$.nodes.workshop');
    expect(() => validateUnifiedCatalog({ flows: [renamed] }, 'test')).not.toThrow();
  });

  it('comes back exactly when renamed back', () => {
    const there = renamedStep(graph(), 'work', 'build');
    const back = renamedStep(there, 'build', 'work');
    expect(graphToFlow(flow, back.nodes, back.edges)).toEqual(flow);
  });

  it('leaves an agent id of its own alone', () => {
    const g = graph();
    const work = g.nodes[1]?.data.step.config as { agent: { id: string } };
    const own = {
      ...g,
      nodes: g.nodes.map((n) =>
        n.id === 'work'
          ? {
              ...n,
              data: { step: { ...n.data.step, config: { agent: { ...work.agent, id: 'x' } } } },
            }
          : n,
      ) as typeof g.nodes,
    };
    const next = renamedStep(own, 'work', 'build');
    expect(next.nodes[1]?.data.step.config).toMatchObject({ agent: { id: 'x' } });
  });

  it('keeps a config it cannot read as it is', () => {
    const g = graph();
    const odd = { expression: { kind: 'compare' } };
    const nodes = g.nodes.map((n) =>
      n.id === 'workshop' ? { ...n, data: { step: { ...n.data.step, config: odd } } } : n,
    ) as unknown as typeof g.nodes;
    const next = renamedStep({ ...g, nodes }, 'work', 'build');
    expect(next.nodes[2]?.data.step.config).toEqual(odd);
  });

  it('refuses an id in use, and a dot where the step is read', () => {
    expect(renameProblem(graph(), 'work', 'check')).toBe('A step named check is already here.');
    expect(renameProblem(graph(), 'work', 'a.b')).toContain('cannot hold a dot');
    expect(renameProblem(graph(), 'check', 'a.b')).toBeNull();
    expect(renameProblem(graph(), 'work', 'build')).toBeNull();
  });
});

describe('removing', () => {
  it('takes the connections of a removed step with it', () => {
    const next = withoutElements(graph(), new Set(['work']), new Set());
    expect(next.nodes.map((n) => n.id)).not.toContain('work');
    expect(next.edges.map((e) => `${e.source}>${e.target}`)).toEqual([
      'workshop>check',
      'check>workshop',
    ]);
  });
  it('takes a connection alone', () => {
    const g = graph();
    const next = withoutElements(g, new Set(), new Set([g.edges[0]?.id as string]));
    expect(next.nodes).toEqual(g.nodes);
    expect(next.edges).toEqual(g.edges.slice(1));
  });
});
