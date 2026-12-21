import { describe, expect, it } from 'vitest';
import type { DesignerNode } from './graph-model.ts';
import {
  appliedLayout,
  capturedLayout,
  hostLayouts,
  isLayoutFile,
  LAYOUT_KEY,
  type LayoutMap,
  layoutsForFlows,
  mergedLayouts,
  readLayouts,
  writeLayout,
  writeLayouts,
} from './layout-store.ts';

function node(id: string, x: number, y: number): DesignerNode {
  return {
    id,
    type: 'step',
    position: { x, y },
    data: { step: { id, kind: 'tool', config: { toolId: 'core:tools:jq' } } },
  };
}

/** Minimal Storage double — the real localStorage is injected in App. */
function fakeStorage(seed?: Record<string, string>) {
  const store = new Map<string, string>(Object.entries(seed ?? {}));
  return {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => void store.set(k, v),
  };
}

describe('layout store', () => {
  it('captures node positions keyed by step id', () => {
    const layout = capturedLayout([node('a', 10, 20), node('b', 300, 40)]);
    expect(layout).toEqual({ a: { x: 10, y: 20 }, b: { x: 300, y: 40 } });
  });

  it('overlays stored positions and leaves unknown steps at their computed positions', () => {
    const nodes = [node('a', 0, 0), node('b', 260, 0)];
    const out = appliedLayout(nodes, { a: { x: 500, y: 77 } });
    expect(out.find((n) => n.id === 'a')?.position).toEqual({ x: 500, y: 77 });
    expect(out.find((n) => n.id === 'b')?.position).toEqual({ x: 260, y: 0 });
  });

  it('applies nothing when there is no stored layout', () => {
    const nodes = [node('a', 5, 5)];
    expect(appliedLayout(nodes, undefined)).toEqual(nodes);
  });

  it('reads {} on a missing key and on corrupt JSON', () => {
    expect(readLayouts(fakeStorage())).toEqual({});
    expect(readLayouts(fakeStorage({ [LAYOUT_KEY]: '{nope' }))).toEqual({});
  });

  it('write round-trips through read and preserves other flows', () => {
    const storage = fakeStorage();
    writeLayout(storage, 'flow-1', { a: { x: 1, y: 2 } });
    writeLayout(storage, 'flow-2', { b: { x: 3, y: 4 } });
    writeLayout(storage, 'flow-1', { a: { x: 9, y: 9 } }); // overwrite wholesale
    expect(readLayouts(storage)).toEqual({
      'flow-1': { a: { x: 9, y: 9 } },
      'flow-2': { b: { x: 3, y: 4 } },
    });
  });

  it('merges incoming layouts per-flow: incoming replaces, unmentioned flows keep local', () => {
    const current = { 'flow-1': { a: { x: 1, y: 1 } }, 'flow-2': { b: { x: 2, y: 2 } } };
    const incoming = { 'flow-1': { c: { x: 9, y: 9 } } };
    expect(mergedLayouts(current, incoming)).toEqual({
      'flow-1': { c: { x: 9, y: 9 } }, // replaced wholesale (snapshot semantics)
      'flow-2': { b: { x: 2, y: 2 } }, // untouched
    });
  });

  it('detects a layout file by shape — and never confuses it with a catalog', () => {
    expect(isLayoutFile({ 'flow-1': { a: { x: 1, y: 2 } } })).toBe(true);
    expect(isLayoutFile({ flows: [] })).toBe(false); // a catalog
    expect(isLayoutFile([])).toBe(false);
    expect(isLayoutFile({ 'flow-1': { a: { x: 'nope', y: 2 } } })).toBe(false);
    expect(isLayoutFile({})).toBe(false); // empty is meaningless, reject
  });

  it('bulk write merges into storage; layoutsForFlows exports only the named subset', () => {
    const storage = fakeStorage();
    writeLayout(storage, 'mine', { a: { x: 1, y: 1 } });
    writeLayout(storage, 'other-catalog', { z: { x: 5, y: 5 } });
    writeLayouts(storage, { mine: { a: { x: 7, y: 7 } }, imported: { b: { x: 3, y: 3 } } });
    expect(readLayouts(storage).mine).toEqual({ a: { x: 7, y: 7 } });
    expect(readLayouts(storage).imported).toEqual({ b: { x: 3, y: 3 } });
    // Export never leaks other catalogs' layouts.
    expect(layoutsForFlows(storage, ['mine', 'imported'])).toEqual({
      mine: { a: { x: 7, y: 7 } },
      imported: { b: { x: 3, y: 3 } },
    });
  });

  it('write survives a storage that throws (private mode)', () => {
    const storage = {
      getItem: () => null,
      setItem: () => {
        throw new Error('QuotaExceededError');
      },
    };
    expect(() => writeLayout(storage, 'flow-1', { a: { x: 1, y: 2 } })).not.toThrow();
  });
});

describe('host layouts', () => {
  it('the first arrangement of a flow is not reported, a changed one is, the same one is not', () => {
    const seen: LayoutMap[] = [];
    const s = hostLayouts({}, (l) => seen.push(l));
    writeLayout(s, 'a', { x1: { x: 0, y: 0 } });
    expect(seen).toEqual([]);
    writeLayout(s, 'a', { x1: { x: 0, y: 0 } });
    expect(seen).toEqual([]);
    writeLayout(s, 'a', { x1: { x: 9, y: 0 } });
    expect(seen).toEqual([{ a: { x1: { x: 9, y: 0 } } }]);
  });

  it('starts from what the host gave, and keeps each flow apart', () => {
    const seen: LayoutMap[] = [];
    const s = hostLayouts({ a: { x1: { x: 5, y: 6 } } }, (l) => seen.push(l));
    expect(readLayouts(s)).toEqual({ a: { x1: { x: 5, y: 6 } } });
    writeLayout(s, 'b', { y1: { x: 1, y: 1 } }); // b's first arrangement
    writeLayout(s, 'a', { x1: { x: 5, y: 6 } }); // a's first, as it opened
    expect(seen).toEqual([]);
    writeLayout(s, 'b', { y1: { x: 2, y: 1 } });
    expect(seen).toEqual([{ a: { x1: { x: 5, y: 6 } }, b: { y1: { x: 2, y: 1 } } }]);
  });

  it('a bulk write is reported like one flow', () => {
    const seen: LayoutMap[] = [];
    const s = hostLayouts({}, (l) => seen.push(l));
    writeLayout(s, 'a', { x1: { x: 0, y: 0 } });
    writeLayouts(s, { a: { x1: { x: 3, y: 3 } } });
    expect(seen).toEqual([{ a: { x1: { x: 3, y: 3 } } }]);
  });

  it('the same positions in another key order are no change', () => {
    const seen: LayoutMap[] = [];
    const s = hostLayouts({}, (l) => seen.push(l));
    writeLayout(s, 'a', { p: { x: 1, y: 2 }, q: { x: 3, y: 4 } });
    writeLayout(s, 'a', { q: { y: 4, x: 3 }, p: { x: 1, y: 2 } });
    expect(seen).toEqual([]);
  });

  it("a report is the host's own copy", () => {
    const seen: LayoutMap[] = [];
    const s = hostLayouts({}, (l) => seen.push(l));
    writeLayout(s, 'a', { x1: { x: 0, y: 0 } });
    writeLayout(s, 'a', { x1: { x: 1, y: 0 } });
    (seen[0] as LayoutMap).a = {};
    expect(readLayouts(s).a).toEqual({ x1: { x: 1, y: 0 } });
  });
});
