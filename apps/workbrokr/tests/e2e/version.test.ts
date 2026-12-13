import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { afterAll, describe, expect, it } from 'vitest';
import { APP_ROOT, makeHome, runCli } from './helpers.js';

/**
 * How a caller that checks a command's version reads it (SmithAgents' `first_version`): the first
 * word of the first line that is a semantic version, with a leading `v` and the punctuation
 * `, ; ( )` around it ignored.
 */
function firstVersion(output: string): string | undefined {
  const firstLine = output.split('\n')[0] ?? '';
  const semver =
    /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$/;
  return firstLine
    .split(/[\s,;()]+/)
    .map((word) => (word.startsWith('v') ? word.slice(1) : word))
    .find((word) => semver.test(word));
}

describe('work --version', () => {
  const { home, cleanup } = makeHome();
  afterAll(cleanup);
  it('prints the package version and exits 0', async () => {
    const r = await runCli(['--version'], { home });
    expect(r.code).toBe(0);
    expect(r.stdout.trim()).toMatch(/^\d+\.\d+\.\d+$/);
  });

  it("answers, from `/`, in the form a caller's version check reads: its first version is the package's", async () => {
    const pkg = JSON.parse(readFileSync(join(APP_ROOT, 'package.json'), 'utf8')) as {
      version: string;
    };
    const r = await runCli(['--version'], { home, cwd: '/' });
    expect(r.code).toBe(0);
    expect(firstVersion(r.stdout)).toBe(pkg.version);
  });
});
