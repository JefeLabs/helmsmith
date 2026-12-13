import { chmodSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { prittyCli } from './pritty.js';

describe('pritty', () => {
  // a stand-in `pritty`, alone on a PATH of system folders: the installed one is never run
  it('reads all of what pritty prints, past spawnSync’s 1 MiB, and does not take it for a missing pritty', async () => {
    const dir = mkdtempSync(join(tmpdir(), 'wk-pritty-'));
    const path = process.env.PATH;
    try {
      const bin = join(dir, 'pritty');
      writeFileSync(
        bin,
        `#!/bin/sh\nhead -c ${2 * 1024 * 1024} /dev/zero | tr '\\0' a\necho\necho '{"open":null,"last":null}'\n`,
      );
      chmodSync(bin, 0o755);
      process.env.PATH = `${dir}:/usr/bin:/bin`;
      await expect(prittyCli.check({ cwd: dir, base: 'main' })).resolves.toEqual({
        open: null,
        last: null,
      });
    } finally {
      process.env.PATH = path;
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
