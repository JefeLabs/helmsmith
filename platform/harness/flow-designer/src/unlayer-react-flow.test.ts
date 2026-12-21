import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { describe, expect, it } from 'vitest';
import { unlayer } from '../unlayer-react-flow.ts';

const shipped = readFileSync(
  createRequire(import.meta.url).resolve('@xyflow/react/dist/style.css'),
  'utf8',
);

describe('unlayer', () => {
  it('takes the installed React Flow stylesheet out of its layer and keeps the rules', () => {
    const css = unlayer(shipped);
    expect(css).not.toContain('@layer');
    expect(css).toContain('.react-flow__controls-button {');
    const layers = shipped.split('@layer xyflow {').length - 1;
    expect(css.split('{')).toHaveLength(shipped.split('{').length - layers);
    expect(css.split('}')).toHaveLength(shipped.split('}').length - layers);
  });

  it('fails the build when the stylesheet has another shape', () => {
    expect(() => unlayer('.react-flow { color: red; }')).toThrow(/no longer only/);
    expect(() =>
      unlayer('@layer xyflow {\n a { b: c; }\n}\n@layer other {\n d { e: f; }\n}'),
    ).toThrow(/no longer only/);
  });
});
