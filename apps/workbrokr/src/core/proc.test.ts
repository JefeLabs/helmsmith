import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const src = fileURLToPath(new URL('..', import.meta.url));

/** The product's own sources: no test, and nothing under `testing/`. */
function sources(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((d) => {
    const p = join(dir, d.name);
    if (d.isDirectory()) return d.name === 'testing' ? [] : sources(p);
    return d.name.endsWith('.ts') && !d.name.endsWith('.test.ts') ? [p] : [];
  });
}

describe('starting a process', () => {
  it('every process the product waits for starts through runProcess: no other source imports a synchronous child_process call', () => {
    const offenders = sources(src).flatMap((file) => {
      const name = relative(src, file);
      if (name === join('core', 'proc.ts')) return [];
      const text = readFileSync(file, 'utf8');
      const imports = [...text.matchAll(/import\s+([^;]*?)\s+from\s+'(?:node:)?child_process'/g)];
      // `spawn` alone is the services' long-running start, whose output goes to a log file
      return imports.filter((m) => m[1].replace(/\s/g, '') !== '{spawn}').map(() => name);
    });
    expect(offenders).toEqual([]);
  });
});
