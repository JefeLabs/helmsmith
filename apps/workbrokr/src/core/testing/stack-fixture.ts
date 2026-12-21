import { mkdirSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { commitFile, gitIn } from './fixture-repo.js';
import { stackManifest } from './manifests.js';

export interface StackFixture {
  dir: string;
  meta: string;
  api: string;
  web: string;
  cleanup: () => void;
}

/** A repository on `main`, no origin, carrying its own identity as `makeRepo`'s clone does. */
function initRepo(path: string): void {
  mkdirSync(path, { recursive: true });
  gitIn(path, 'init', '-q', '-b', 'main');
  gitIn(path, 'config', 'user.name', 't');
  gitIn(path, 'config', 'user.email', 't@x');
  gitIn(path, 'config', 'commit.gpgsign', 'false');
}

/**
 * <tmp>/shop-meta (a git repository on main whose one commit holds helmsmith.config.json), and
 * <tmp>/shop-api, <tmp>/shop-web (git repositories with one commit of lock.json).
 */
export function makeStackFixture(manifest: object = stackManifest): StackFixture {
  const dir = mkdtempSync(join(tmpdir(), 'wk-stack-'));
  const meta = join(dir, 'shop-meta');
  const api = join(dir, 'shop-api');
  const web = join(dir, 'shop-web');
  initRepo(meta);
  commitFile(meta, 'helmsmith.config.json', JSON.stringify(manifest, null, 2), 'init');
  for (const repo of [api, web]) {
    initRepo(repo);
    commitFile(repo, 'lock.json', '{}\n', 'init');
  }
  return { dir, meta, api, web, cleanup: () => rmSync(dir, { recursive: true, force: true }) };
}

/** A linked worktree of `repo` on `branch` at `path`: an agent's copy. */
export function addCopy(repo: string, branch: string, path: string): string {
  mkdirSync(dirname(path), { recursive: true });
  gitIn(repo, 'worktree', 'add', '-q', '-b', branch, path);
  return path;
}

/** An agent's three copies under <f.dir>/<unit>/worktree/, and its state folder beside them. */
export function unitCopies(f: Pick<StackFixture, 'dir' | 'meta' | 'api' | 'web'>, unit: string) {
  const at = join(f.dir, unit);
  const meta = addCopy(f.meta, `intent/${unit}`, join(at, 'worktree', 'shop-meta'));
  const api = addCopy(f.api, `intent/${unit}`, join(at, 'worktree', 'shop-api'));
  const web = addCopy(f.web, `intent/${unit}`, join(at, 'worktree', 'shop-web'));
  return { meta, api, web, repos: { api, web }, stateDir: join(at, 'stack', 'branch') };
}
