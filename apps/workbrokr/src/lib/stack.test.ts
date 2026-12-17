import { existsSync, realpathSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { validateManifest, WorkkitError } from '../core/index.js';
import {
  addCopy,
  makeStackFixture as makeFixture,
  type StackFixture,
  stackManifest,
} from '../core/testing/index.js';
import { describeStack, parseReposArg, resolveStackFolders } from './stack.js';

const refusal = (fn: () => unknown): WorkkitError => {
  try {
    fn();
  } catch (err) {
    expect(err).toBeInstanceOf(WorkkitError);
    return err as WorkkitError;
  }
  throw new Error('expected a refusal');
};

const fixtures: StackFixture[] = [];
const makeStackFixture = (): StackFixture => {
  const f = makeFixture();
  fixtures.push(f);
  return f;
};
const savedHome = process.env.HELMSMITH_HOME;

afterEach(() => {
  if (savedHome === undefined) delete process.env.HELMSMITH_HOME;
  else process.env.HELMSMITH_HOME = savedHome;
  for (const f of fixtures.splice(0)) f.cleanup();
});

describe('describeStack', () => {
  it('reads the main checkout, lists repositories beside it, services in start order, secrets and the browser', async () => {
    const f = makeStackFixture();
    const d = await describeStack({ cwd: f.meta });
    expect(d.project).toBe('shop');
    expect(d.repositories).toEqual([
      { key: 'api', name: 'shop-api', folder: realpathSync(f.api), present: true },
      { key: 'web', name: 'shop-web', folder: realpathSync(f.web), present: true },
    ]);
    expect(d.services.map((s) => [s.name, s.repo, s.portBase])).toEqual([
      ['db', 'api', 47400],
      ['api', 'api', 47500],
      ['web', 'web', 47600],
    ]);
    expect(d).toMatchObject({
      secrets: [],
      browser: { open: 'web', allow: [] },
      snapshots: [],
      measures: [],
      slots: { count: 4, reserved: [0] },
    });
  });
  it('from an agent copy, the copy is the root but the main checkout is read', async () => {
    const f = makeStackFixture();
    const copy = addCopy(f.meta, 'intent/x', join(f.dir, 'unit', 'worktree', 'shop-meta'));
    writeFileSync(
      join(copy, 'helmsmith.config.json'),
      JSON.stringify({ ...stackManifest, project: 'other' }),
    );
    const d = await describeStack({ cwd: copy });
    expect(d.project).toBe('shop');
    expect(d.root).toBe(realpathSync(copy));
    expect(d.mainRoot).toBe(realpathSync(f.meta));
  });
  it('--repos wins per key, and a missing folder is listed as absent, not refused', async () => {
    const f = makeStackFixture();
    const d = await describeStack({ cwd: f.meta, repos: { api: join(f.dir, 'nowhere') } });
    expect(d.repositories[0]).toMatchObject({ key: 'api', present: false });
    expect(d.repositories[1]).toMatchObject({ key: 'web', present: true });
  });
  it('a plain file where a repository should be is listed as absent', async () => {
    const f = makeStackFixture();
    const file = join(f.dir, 'a-file');
    writeFileSync(file, 'not a folder');
    const d = await describeStack({ cwd: f.meta, repos: { api: file } });
    expect(d.repositories[0]).toMatchObject({ key: 'api', folder: file, present: false });
  });
  it('writes nothing: HELMSMITH_HOME is not even made', async () => {
    const f = makeStackFixture();
    const home = join(f.dir, 'no-home');
    process.env.HELMSMITH_HOME = home;
    await describeStack({ cwd: f.meta });
    expect(existsSync(home)).toBe(false);
  });
  it('parseReposArg refuses what is not an object of absolute folders', () => {
    for (const bad of ['[]', 'null', '"x"', '{"api":1}', '{"api":"rel/path"}', 'not json'])
      expect(refusal(() => parseReposArg(bad)).code).toBe('USAGE');
    expect(parseReposArg('{"api":"/path/to/shop-api"}')).toEqual({ api: '/path/to/shop-api' });
  });
  it('resolveStackFolders refuses a key the manifest does not declare', () => {
    const m = validateManifest(stackManifest);
    const err = refusal(() =>
      resolveStackFolders(m, '/path/to/shop-meta', '/path/to/shop-meta', {
        docs: '/path/to/shop-docs',
      }),
    );
    expect(err.code).toBe('USAGE');
    expect(err.message).toBe('--repos names "docs", which stack.repos does not declare');
  });
  it('resolveStackFolders refuses a relative folder', () => {
    const m = validateManifest(stackManifest);
    const err = refusal(() =>
      resolveStackFolders(m, '/path/to/shop-meta', '/path/to/shop-meta', { api: 'rel/path' }),
    );
    expect(err.code).toBe('USAGE');
  });
  it('a "__proto__" key is refused as undeclared, not dropped', () => {
    const m = validateManifest(stackManifest);
    const repos = parseReposArg('{"__proto__":"/path/to/x"}');
    expect(Object.keys(repos)).toEqual(['__proto__']);
    const err = refusal(() =>
      resolveStackFolders(m, '/path/to/shop-meta', '/path/to/shop-meta', repos),
    );
    expect(err.code).toBe('USAGE');
    expect(err.message).toBe('--repos names "__proto__", which stack.repos does not declare');
  });
});
