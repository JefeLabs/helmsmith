import { renderToStaticMarkup } from 'react-dom/server';
import { afterEach, describe, expect, test, vi } from 'vitest';
// The package's own entry, so a missing export fails the typecheck.
import { type Catalog, FlowDesigner, type FlowLayout, FlowPreview, type LayoutMap } from './lib.ts';
import { SAMPLE_CATALOG } from './sample-catalog.ts';

const one: Catalog = {
  flows: [
    { id: 'a', nodes: [{ id: 'start', kind: 'trigger', config: { kind: 'manual' } }], edges: [] },
  ],
};
/** The sample's first flow alone: valid, so the validation's good line shows. */
const sampleFlow = SAMPLE_CATALOG.flows[0] as Catalog['flows'][0];
const single: Catalog = { flows: [sampleFlow] };

/** A localStorage that works, and counts each property read. */
function countingStorage() {
  const store = new Map<string, string>();
  const counted = { reads: 0 };
  const storage = {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  };
  vi.stubGlobal(
    'localStorage',
    new Proxy(storage, {
      get(target, key) {
        counted.reads += 1;
        return target[key as keyof typeof target];
      },
    }),
  );
  return counted;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('embedding', () => {
  test('a single flow has no list and no file buttons', () => {
    countingStorage();
    const html = renderToStaticMarkup(
      <FlowDesigner
        singleFlow
        initialLayouts={{}}
        serverBase={null}
        brand={null}
        initialCatalog={single}
      />,
    );
    for (const gone of [
      'export flows.json',
      '>import<',
      'flow-tab',
      'type="file"',
      'executed by the runtime',
    ]) {
      expect(html).not.toContain(gone);
    }
    expect(html).toContain('add step');
    expect(html).toContain('✓ flow is valid');
  });

  test('a single flow given a server shows no server buttons, which load other flows', () => {
    countingStorage();
    const html = renderToStaticMarkup(
      <FlowDesigner singleFlow initialLayouts={{}} serverBase="/x" initialCatalog={one} />,
    );
    expect(html).not.toContain('load from server');
  });

  test('without the new props the designer is as it was', () => {
    const counted = countingStorage();
    const html = renderToStaticMarkup(<FlowDesigner />);
    for (const there of [
      'export flows.json',
      '>import<',
      'flow-tab',
      'type="file"',
      'executed by the runtime',
      'add step',
      'load from server',
    ]) {
      expect(html).toContain(there);
    }
    expect(counted.reads).toBeGreaterThan(0);
  });

  test('with host layouts, a first render never reads localStorage', () => {
    const counted = countingStorage();
    const layouts: LayoutMap = { a: { start: { x: 5, y: 6 } } };
    renderToStaticMarkup(<FlowDesigner singleFlow initialLayouts={layouts} initialCatalog={one} />);
    expect(counted.reads).toBe(0);
  });

  test('a preview draws every step and offers no edit', () => {
    const counted = countingStorage();
    const flow = sampleFlow;
    const start: FlowLayout = { start: { x: 0, y: 0 } };
    const html = renderToStaticMarkup(<FlowPreview flow={flow} layouts={{ [flow.id]: start }} />);
    for (const step of flow.nodes) expect(html).toContain(`>${step.id}<`);
    expect(html).not.toContain('add step');
    expect(html).not.toContain('<textarea');
    expect(html).toContain('flow-designer');
    expect(counted.reads).toBe(0);
  });

  test('a preview is drawn in the theme it is given', () => {
    const html = renderToStaticMarkup(
      <FlowPreview flow={one.flows[0] as Catalog['flows'][0]} theme={{ '--flow-accent': 'red' }} />,
    );
    expect(html).toContain('--flow-accent:red');
  });
});
