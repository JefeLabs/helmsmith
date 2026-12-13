import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  linkSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  opendirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmdirSync,
  rmSync,
  symlinkSync,
  utimesSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, relative } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { type Effort, Git, Registry, readRegistry, validateManifest } from '../core/index.js';
import { commitFile, gitIn, makeRepo, minimal } from '../core/testing/index.js';
import { type RetireWorktreeOptions, retireWorktree } from './retire-worktree.js';

let repo: ReturnType<typeof makeRepo>;
let home: string;
/** The linked worktree on feat/x, as git lists it (a real path). */
let wt: string;

function addWorktree(at: string, branch: string): string {
  gitIn(repo.main, 'worktree', 'add', '-q', '-b', branch, at);
  return realpathSync(at);
}
const listed = () =>
  gitIn(repo.main, 'worktree', 'list', '--porcelain')
    .split('\n')
    .filter((l) => l.startsWith('worktree '))
    .map((l) => l.slice('worktree '.length));
const marksDir = () => join(repo.main, '.git', 'workbrokr', 'retiring');
const marks = () => (existsSync(marksDir()) ? readdirSync(marksDir()) : []);
/**
 * Writes a second mark at the path of the mark file `own`, with a token the registration does not
 * hold (stale), under a file name picked so that it is listed, and so judged, after `own`. Its
 * name, or undefined when none of the names tried is.
 */
function staleMarkAfter(own: string): string | undefined {
  const mark = JSON.parse(readFileSync(join(marksDir(), own), 'utf8'));
  for (let i = 0; i < 16; i++) {
    const name = `stale-${i}.json`;
    writeFileSync(join(marksDir(), name), JSON.stringify({ ...mark, token: `stale-${i}` }));
    if (marks().indexOf(name) > marks().indexOf(own)) return name;
    rmSync(join(marksDir(), name));
  }
  return undefined;
}
/**
 * The names in `dir` in the order the file system gives them, the order git reads
 * `.git/worktrees` in: hashed on APFS and ext4. `readdirSync` sorts them.
 */
function fsOrder(dir: string): string[] {
  const d = opendirSync(dir);
  const names: string[] = [];
  try {
    for (let e = d.readSync(); e; e = d.readSync()) names.push(e.name);
  } finally {
    d.closeSync();
  }
  return names;
}
/** The token of the one mark there is. */
const markToken = () =>
  (JSON.parse(readFileSync(join(marksDir(), marks()[0]), 'utf8')) as { token: string }).token;
/** What a retire writes at the root of the folder it is deleting. */
const MARKER = '.workbrokr-retiring';
/**
 * Waits until a file written now is dated after `folder`'s marker: a file clock can be coarse
 * (Linux stamps files by its tick), so work made at once after a cut-off could share the
 * marker's time.
 */
async function pastMarker(folder: string) {
  const at = lstatSync(join(folder, MARKER)).mtimeMs + 20;
  while (Date.now() < at) await new Promise((r) => setTimeout(r, 5));
}
const branchExists = (b: string) => gitIn(repo.main, 'branch', '--list', b).trim() !== '';
const tip = (b: string) => gitIn(repo.main, 'rev-parse', b).trim();
const push = () => gitIn(wt, 'push', '-q', 'origin', 'feat/x');
const attempt = (cwd: string, ...args: string[]) => {
  try {
    gitIn(cwd, ...args);
  } catch {
    // stops on its conflict, as meant
  }
};

/**
 * Makes the product's git calls that `when` picks return `failing`, for a failure no real git
 * reaches there; every other call runs. Restore it after.
 */
function failGit(
  when: (args: string[]) => boolean,
  failing: { code: number; out: string; err: string },
) {
  const tryRun = Git.prototype.tryRun;
  return vi.spyOn(Git.prototype, 'tryRun').mockImplementation(function (
    this: Git,
    args,
    env,
    input,
  ) {
    return when(args) ? failing : tryRun.call(this, args, env, input);
  });
}

const retire = (o: Partial<RetireWorktreeOptions> = {}) =>
  retireWorktree({ cwd: repo.main, path: wt, home, ...o });

/** A refusal changes nothing: the folder, its registration and its branch stay, and no mark is left. */
async function refused(p: Promise<unknown>, code: string, details?: Record<string, unknown>) {
  await expect(p).rejects.toMatchObject(details ? { code, details } : { code });
  expect(existsSync(wt)).toBe(true);
  expect(listed()).toContain(wt);
  expect(branchExists('feat/x')).toBe(true);
  expect(marks()).toEqual([]);
}

/**
 * Run a retire whose folder removal, at the first entry it would delete, does `partly` and then
 * dies, as a killed process would.
 */
async function cutOff(partly: (folder: string) => void, o: Partial<RetireWorktreeOptions> = {}) {
  await expect(
    retire({
      ...o,
      removeEntry: (entry) => {
        partly(dirname(entry));
        throw new Error('cut off');
      },
    }),
  ).rejects.toThrow('cut off');
  expect(marks()).toHaveLength(1);
}

const effortAt = (worktree: string, state: Effort['state']): Effort => ({
  id: `eff_${state}`,
  project: 'demo',
  area: 'shop/cart',
  type: 'feature',
  mode: 'backend',
  branch: 'feat/x',
  worktree,
  owner: { session: 's1', pid: 1 },
  state,
  scopes: [],
  commons: [],
  leases: [],
  notices: [],
  started: '2026-12-01T08:00:00.000Z',
  lastActivity: '2026-12-01T08:00:00.000Z',
});
const withArchive = () =>
  validateManifest({ ...minimal, archive: { paths: ['.logs'], keepDays: 30, keepPerArea: 5 } });

beforeEach(() => {
  repo = makeRepo();
  home = mkdtempSync(join(tmpdir(), 'wk-retire-home-'));
  wt = addWorktree(join(dirname(repo.main), 'wt-x'), 'feat/x');
});
afterEach(() => {
  repo.cleanup();
  rmSync(home, { recursive: true, force: true });
});

describe('retireWorktree: a worktree whose work is held elsewhere', () => {
  it('removes the folder, its registration and its branch when origin holds every commit', async () => {
    commitFile(wt, 'a.txt', 'a', 'work');
    push();
    const r = await retire();
    expect(r).toEqual({
      removed: wt,
      branch: 'feat/x',
      branchDeleted: true,
      archived: [],
      message: `Removed the worktree ${wt} and deleted its branch feat/x: every commit on it is on another branch, tag or remote-tracking branch.`,
    });
    expect(existsSync(wt)).toBe(false);
    expect(listed()).not.toContain(wt);
    expect(branchExists('feat/x')).toBe(false);
    expect(marks()).toEqual([]);
  });

  it('deletes a branch with no commits of its own', async () => {
    const r = await retire();
    expect(r.branchDeleted).toBe(true);
    expect(branchExists('feat/x')).toBe(false);
  });

  it('counts a tag or another local branch as holding the commits; no network is asked', async () => {
    commitFile(wt, 'a.txt', 'a', 'tagged work');
    gitIn(repo.main, 'tag', 'kept', 'feat/x');
    gitIn(repo.main, 'remote', 'set-url', 'origin', '/path/to/nowhere.git');
    expect((await retire()).branchDeleted).toBe(true);
    const other = addWorktree(join(dirname(repo.main), 'wt-y'), 'feat/y');
    commitFile(other, 'y.txt', 'y', 'work a local branch holds');
    gitIn(repo.main, 'branch', 'copy-of-y', 'feat/y');
    expect((await retire({ path: other })).branchDeleted).toBe(true);
    expect(tip('kept')).toBeTruthy();
    expect(branchExists('copy-of-y')).toBe(true);
  });

  it('deletes ignored files with the folder', async () => {
    commitFile(wt, '.gitignore', 'build/\n', 'ignore build output');
    push();
    mkdirSync(join(wt, 'build'));
    writeFileSync(join(wt, 'build', 'out.bin'), 'x');
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it('takes a relative path, from inside the worktree it removes', async () => {
    mkdirSync(join(wt, 'sub'));
    const r = await retire({ cwd: join(wt, 'sub'), path: '..' });
    expect(r.removed).toBe(wt);
    expect(existsSync(wt)).toBe(false);
    expect(listed()).not.toContain(wt);
  });

  it('resolves a symlink to the worktree, then removes the listed entry, never the link', async () => {
    const link = join(dirname(repo.main), 'link-to-wt');
    symlinkSync(wt, link);
    const r = await retire({ path: link });
    expect(r.removed).toBe(wt);
    expect(existsSync(wt)).toBe(false);
    expect(lstatSync(link).isSymbolicLink()).toBe(true);
  });

  it('removes the registration and the branch of a worktree whose folder is already gone', async () => {
    push();
    rmSync(wt, { recursive: true, force: true });
    const r = await retire();
    expect(r.branchDeleted).toBe(true);
    expect(listed()).not.toContain(wt);
    expect(branchExists('feat/x')).toBe(false);
  });

  it('retires a worktree whose registration and `.git` name each other by relative paths (`worktree add --relative-paths`)', async (ctx) => {
    const at = join(dirname(repo.main), 'wt-rel');
    try {
      gitIn(repo.main, 'worktree', 'add', '-q', '--relative-paths', '-b', 'feat/rel', at);
    } catch {
      ctx.skip(); // a git before 2.48, which has no such option
    }
    const registration = join(repo.main, '.git', 'worktrees', 'wt-rel');
    expect(readFileSync(join(registration, 'gitdir'), 'utf8')).toMatch(/^\.\.\//);
    expect(readFileSync(join(at, '.git'), 'utf8')).toMatch(/^gitdir: \.\.\//);
    gitIn(at, 'push', '-q', 'origin', 'feat/rel');
    const real = realpathSync(at);
    const r = await retire({ path: at });
    expect(r).toMatchObject({ removed: real, branchDeleted: true });
    expect(existsSync(at)).toBe(false);
    expect(existsSync(registration)).toBe(false);
  });

  it('retires a worktree that git lists in another case, added through a parent path typed so (a case-insensitive file system)', async (ctx) => {
    const parent = dirname(wt);
    const upper = join(dirname(parent), basename(parent).toUpperCase());
    if (!existsSync(upper)) return ctx.skip();
    const at = join(upper, 'wt-case');
    gitIn(repo.main, 'worktree', 'add', '-q', '-b', 'feat/case', at);
    // git keeps the spelling it was given
    expect(listed()).toContain(at);
    gitIn(at, 'push', '-q', 'origin', 'feat/case');
    const r = await retire({ path: at });
    expect(r).toMatchObject({ removed: at, branchDeleted: true });
    expect(existsSync(at)).toBe(false);
    expect(existsSync(join(repo.main, '.git', 'worktrees', 'wt-case'))).toBe(false);
  });
});

describe('retireWorktree: --keep-branch', () => {
  it('removes the folder and keeps a branch holding commits nothing else holds', async () => {
    commitFile(wt, 'a.txt', 'a', 'unpushed work');
    const before = tip('feat/x');
    const r = await retire({ keepBranch: true });
    expect(r).toMatchObject({ removed: wt, branch: 'feat/x', branchDeleted: false });
    expect(r.message).toBe(`Removed the worktree ${wt} and kept its branch feat/x.`);
    expect(existsSync(wt)).toBe(false);
    expect(tip('feat/x')).toBe(before);
  });

  it('keeps the branch even when every commit on it is held elsewhere', async () => {
    commitFile(wt, 'a.txt', 'a', 'work');
    push();
    expect((await retire({ keepBranch: true })).branchDeleted).toBe(false);
    expect(branchExists('feat/x')).toBe(true);
  });
});

describe('retireWorktree: refusals change nothing', () => {
  it.each([
    [
      'a fresh clone made at the path after the folder was deleted by hand',
      () => {
        rmSync(wt, { recursive: true, force: true });
        gitIn(dirname(wt), 'clone', '-q', '-b', 'feat/x', repo.origin, wt);
        // its own work, which only its repository holds
        gitIn(wt, 'branch', 'mine');
        return join(wt, '.git');
      },
    ],
    [
      'a .git file naming another repository',
      () => {
        writeFileSync(join(wt, '.git'), `gitdir: ${repo.origin}\n`);
        return repo.origin;
      },
    ],
    [
      'a .git file that names no git folder',
      () => {
        writeFileSync(join(wt, '.git'), 'not a gitdir line\n');
        return join(wt, '.git');
      },
    ],
  ])('WORKTREE_INVALID: the root’s .git is not its registration’s: %s', async (_shape, make) => {
    push();
    const gitdir = make();
    expect(listed()).toContain(wt);
    await refused(retire(), 'WORKTREE_INVALID', { worktree: wt, gitdir });
    expect(existsSync(join(wt, '.git'))).toBe(true);
  });

  // git writes the registration's path as the file system spells it, so only a hand edit names it
  // in another case
  it.for([['a first retire'], ['a rerun after a cut-off']] as const)(
    'takes a root .git naming its own registration in another case (written by hand, on a case-insensitive file system) as its own: %s',
    async ([when], ctx) => {
      push();
      const own = realpathSync(join(repo.main, '.git', 'worktrees', basename(wt)));
      const top = basename(dirname(wt));
      const other = own.replace(`/${top}/`, `/${top.toUpperCase()}/`);
      if (!existsSync(other)) return ctx.skip();
      const dot = join(wt, '.git');
      if (when === 'a rerun after a cut-off') await cutOff(() => {});
      // its times kept, as the rerun refuses a file changed after the marker
      const was = lstatSync(dot);
      writeFileSync(dot, `gitdir: ${other}\n`);
      utimesSync(dot, was.atime, was.mtime);
      expect(await retire()).toMatchObject({ removed: wt, branchDeleted: true });
      expect(existsSync(wt)).toBe(false);
      expect(existsSync(own)).toBe(false);
      expect(marks()).toEqual([]);
    },
  );

  it.each([['--skip-worktree'], ['--assume-unchanged']])(
    'DIRTY_WORKTREE: an edit to a tracked file git was told not to look at (%s), which git status does not list',
    async (bit) => {
      push();
      gitIn(wt, 'update-index', bit, 'README.md');
      writeFileSync(join(wt, 'README.md'), 'a local edit');
      expect(gitIn(wt, 'status', '--porcelain')).toBe('');
      await refused(retire(), 'DIRTY_WORKTREE', { worktree: wt, files: 1, hidden: true });
      expect(readFileSync(join(wt, 'README.md'), 'utf8')).toBe('a local edit');
    },
  );

  it('DIRTY_WORKTREE: a hidden edit among more hidden files than fit in one argument list (core.ignoreStat marks each file git adds assume-unchanged)', async (ctx) => {
    // the system's limit on a command's arguments and environment
    const argMax = Number(spawnSync('getconf', ['ARG_MAX'], { encoding: 'utf8' }).stdout);
    if (!(argMax > 0 && argMax <= 4 * 1024 * 1024)) ctx.skip();
    // long paths keep the files few, each well under macOS's PATH_MAX of 1024 bytes
    const deep = join(wt, ...['a', 'b', 'c'].map((c) => c.repeat(200)));
    mkdirSync(deep, { recursive: true });
    const name = (i: number) => `${String(i).padStart(6, '0')}-${'f'.repeat(150)}`;
    const count = Math.ceil((argMax * 1.1) / (relative(wt, join(deep, name(0))).length + 1));
    for (let i = 0; i < count; i++) writeFileSync(join(deep, name(i)), '');
    gitIn(wt, 'config', 'core.ignoreStat', 'true');
    gitIn(wt, 'add', '.');
    gitIn(wt, 'commit', '-q', '-m', 'many files');
    push();
    const hidden = gitIn(wt, 'ls-files', '-v')
      .split('\n')
      .filter((l) => /^[a-z] /.test(l));
    expect(hidden.length).toBeGreaterThanOrEqual(count);
    writeFileSync(join(deep, name(7)), 'a local edit');
    expect(gitIn(wt, 'status', '--porcelain')).toBe('');
    await refused(retire(), 'DIRTY_WORKTREE', { worktree: wt, files: 1, hidden: true });
  });

  // no real failure of git's comes here once ls-files has read the index, so update-index is made
  // to fail
  it('DIRTY_WORKTREE: workbrokr cannot tell whether hidden files were edited when git cannot clear their bits', async () => {
    push();
    gitIn(wt, 'update-index', '--skip-worktree', 'README.md');
    const failing = { code: 128, out: '', err: 'fatal: unable to write new index file' };
    const spy = failGit((args) => args.includes('update-index'), failing);
    try {
      await refused(retire(), 'DIRTY_WORKTREE', { worktree: wt, error: failing.err });
    } finally {
      spy.mockRestore();
    }
  });

  // a name that is not valid UTF-8, which reads, as workbrokr reads git's paths, with U+FFFD
  const badName = Buffer.concat([Buffer.from('bad-'), Buffer.from([0xff]), Buffer.from('.txt')]);
  const nul = Buffer.from([0]);
  /** Runs git in the worktree with `input` as bytes on stdin, which an argument cannot carry. */
  const gitBytes = (args: string[], input: Buffer) => {
    const r = spawnSync('git', args, { cwd: wt, input });
    expect(r.status, r.stderr.toString()).toBe(0);
    return r.stdout.toString().trim();
  };

  it('a hidden entry whose name is not valid UTF-8 and that stands nowhere, as a sparse checkout leaves it, is judged by its bit: nothing on disk to lose, so the retire finishes', async () => {
    // committed, and only ever in the index, marked skip-worktree
    const blob = gitBytes(['hash-object', '-w', '--stdin'], Buffer.from('x'));
    gitBytes(
      ['update-index', '-z', '--index-info'],
      Buffer.concat([Buffer.from(`100644 ${blob}\t`), badName, nul]),
    );
    gitBytes(['update-index', '--skip-worktree', '-z', '--stdin'], Buffer.concat([badName, nul]));
    gitIn(wt, 'commit', '-q', '-m', 'a name that is not valid UTF-8, left out');
    push();
    expect(gitIn(wt, 'ls-files', '-v')).toMatch(/^S "bad-\\377\.txt"$/m);
    expect(gitIn(wt, 'status', '--porcelain')).toBe('');
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  // as root every folder can be read
  it.skipIf(process.getuid?.() === 0)(
    'FOLDER_UNREADABLE: a folder it cannot read on the way to a hidden entry whose name is not valid UTF-8 is refused for that, naming the folder; made readable, the retire finishes',
    async () => {
      const blob = gitBytes(['hash-object', '-w', '--stdin'], Buffer.from('x'));
      const name = Buffer.concat([Buffer.from('sub/'), badName]);
      gitBytes(
        ['update-index', '-z', '--index-info'],
        Buffer.concat([Buffer.from(`100644 ${blob}\t`), name, nul]),
      );
      gitBytes(['update-index', '--skip-worktree', '-z', '--stdin'], Buffer.concat([name, nul]));
      gitIn(wt, 'commit', '-q', '-m', 'a name that is not valid UTF-8, left out');
      push();
      const sub = join(wt, 'sub');
      mkdirSync(sub);
      chmodSync(sub, 0o000);
      let err: unknown;
      try {
        err = await retire().catch((e: unknown) => e);
      } finally {
        chmodSync(sub, 0o755);
      }
      expect(err).toMatchObject({ code: 'FOLDER_UNREADABLE', details: { path: sub } });
      expect((err as Error).message).toMatch(/cannot be read \(EACCES\).+make it readable/);
      expect((err as Error).message).not.toMatch(/UTF-8|[Rr]ename/);
      expect(marks()).toEqual([]);
      // the way forward: readable, the entry is judged by its bit, as any absent one
      await retire();
      expect(existsSync(wt)).toBe(false);
    },
  );

  // never run here, as APFS refuses the name; the walk has no seam that could give it one
  it('DIRTY_WORKTREE: a hidden file on disk whose name is not valid UTF-8 cannot be told from another: the refusal says to rename it and commit the rename, and the retire after finishes (on a file system that takes such a name)', async (ctx) => {
    try {
      writeFileSync(Buffer.concat([Buffer.from(`${wt}/`), badName]), 'x');
    } catch {
      return ctx.skip(); // the file system refuses the name, as APFS does
    }
    gitIn(wt, 'add', '.');
    gitIn(wt, 'commit', '-q', '-m', 'a name that is not valid UTF-8');
    push();
    gitBytes(['update-index', '--skip-worktree', '-z', '--stdin'], Buffer.concat([badName, nul]));
    const err = retire().catch((e: unknown) => e);
    await refused(
      err.then((e) => Promise.reject(e)),
      'DIRTY_WORKTREE',
      { worktree: wt, path: join(wt, Buffer.from(badName).toString()) },
    );
    const { message } = (await err) as Error;
    expect(message).toMatch(
      /Rename it to a valid name and commit the rename, then retire again; or remove the worktree by hand/,
    );
    expect(message).not.toMatch(/skip-worktree -z|sparse-checkout disable|clear its bit/);
    expect(marks()).toEqual([]);
    // renamed, the old entry absent and still hidden, judged by its bit; the new one committed
    renameSync(Buffer.concat([Buffer.from(`${wt}/`), badName]), join(wt, 'renamed.txt'));
    gitIn(wt, 'add', 'renamed.txt');
    gitIn(wt, 'commit', '-q', '-m', 'renamed to a valid name');
    push();
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  // never run here, as APFS refuses the name; the walk has no seam that could give it one
  it('NAME_NOT_UTF8: a worktree holding a name that is not valid UTF-8 is refused before anything is deleted, naming its folder; once it is renamed and the rename committed, the retire after finishes (on a file system that takes such a name)', async (ctx) => {
    const bad = Buffer.concat([Buffer.from(`${wt}/sub/`), badName]);
    mkdirSync(join(wt, 'sub'));
    try {
      writeFileSync(bad, 'x');
    } catch {
      return ctx.skip(); // the file system refuses the name, as APFS does
    }
    gitIn(wt, 'add', '-A');
    gitIn(wt, 'commit', '-q', '-m', 'a name that is not valid UTF-8');
    push();
    const err = await retire().catch((e: unknown) => e);
    expect(err).toMatchObject({
      code: 'NAME_NOT_UTF8',
      details: { worktree: wt, path: join(wt, 'sub'), name: badName.toString() },
    });
    expect((err as Error).message).toMatch(
      /a retire cut off part way could not be run again past it, as the rerun looks at every file by its name\. Rename it to a valid name \(and commit the rename, if git tracks it\), then retire again; or remove the worktree by hand/,
    );
    // refused before anything is marked or deleted
    expect(marks()).toEqual([]);
    expect(existsSync(join(wt, 'README.md'))).toBe(true);
    expect(existsSync(bad)).toBe(true);
    renameSync(bad, join(wt, 'sub', 'renamed.txt'));
    gitIn(wt, 'add', '-A');
    gitIn(wt, 'commit', '-q', '-m', 'renamed to a valid name');
    push();
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it.for([['`git worktree prune`'], ['a rename and `git worktree repair`']] as const)(
    'NAME_NOT_UTF8: a worktree whose path, as git lists its bytes, is not valid UTF-8 is refused before anything, never taken for one whose folder is gone; the way forward through %s runs to its end',
    async ([way]) => {
      push();
      const registration = join(repo.main, '.git', 'worktrees', basename(wt));
      // the folder above the worktree named with the byte 0xff, in the `gitdir` file git lists it
      // from: APFS takes those bytes in a file's content, never in a name, so no such folder stands
      const above = Buffer.concat([Buffer.from(`${dirname(wt)}/bad-`), Buffer.from([0xff])]);
      writeFileSync(
        join(registration, 'gitdir'),
        Buffer.concat([above, Buffer.from(`/${basename(wt)}/.git\n`)]),
      );
      const lossy = join(dirname(wt), 'bad-�', basename(wt));
      expect(listed()).toContain(lossy);
      const err = await retire({ path: lossy }).catch((e: unknown) => e);
      expect(err).toMatchObject({
        code: 'NAME_NOT_UTF8',
        details: {
          worktree: lossy,
          path: join(dirname(wt), 'bad-�'),
          registration: realpathSync(registration),
        },
      });
      const { message } = err as Error;
      expect(message).toMatch(
        /Rename that folder to a valid name, run `git worktree repair <the worktree's new path>`, then retire again; if the worktree's folder no longer exists, `git worktree prune` removes the registration .+; the branch feat\/x stays, for you to keep or delete; or remove the worktree with git yourself/,
      );
      expect(message).not.toMatch(/commit the rename/);
      // nothing was done: no mark (a first retire has none), the registration and the branch kept
      expect(marks()).toEqual([]);
      expect(existsSync(registration)).toBe(true);
      expect(branchExists('feat/x')).toBe(true);
      expect(existsSync(wt)).toBe(true);
      if (way === '`git worktree prune`') {
        // no folder stands at the path git lists, so the prune removes the registration; the branch
        // stays, and the path is no worktree any more
        gitIn(repo.main, 'worktree', 'prune');
        expect(existsSync(registration)).toBe(false);
        expect(branchExists('feat/x')).toBe(true);
        await expect(retire({ path: lossy })).rejects.toMatchObject({ code: 'WORKTREE_INVALID' });
        return;
      }
      // the folder renamed to a valid name: the worktree stands at `wt`, which git is then told
      gitIn(repo.main, 'worktree', 'repair', wt);
      expect(listed()).toContain(wt);
      expect(await retire()).toMatchObject({ removed: wt, branchDeleted: true });
      expect(existsSync(registration)).toBe(false);
    },
  );

  /** A bare repository kept where git keeps a submodule's, under the registration, holding HEAD's commits. */
  const moduleRepo = (name: string) => {
    const at = join(repo.main, '.git', 'worktrees', basename(wt), 'modules', name);
    gitIn(wt, 'init', '-q', '--bare', at);
    gitIn(wt, 'push', '-q', at, 'HEAD:refs/heads/main');
    return at;
  };

  // never run here, as APFS refuses the name; `moduleRepos` has no seam that could give it one
  it('NAME_NOT_UTF8: a submodule repository under the registration whose name is not valid UTF-8 is refused, never deleted unjudged; checked by hand and removed with git, the worktree goes (on a file system that takes such a name)', async (ctx) => {
    push();
    const at = moduleRepo('sub-tmp');
    const modules = realpathSync(dirname(at));
    const bad = Buffer.concat([Buffer.from(`${modules}/`), badName]);
    try {
      renameSync(at, bad);
    } catch {
      return ctx.skip(); // the file system refuses the name, as APFS does
    }
    const err = await retire().catch((e: unknown) => e);
    expect(err).toMatchObject({
      code: 'NAME_NOT_UTF8',
      details: { worktree: wt, path: join(modules, badName.toString()), name: badName.toString() },
    });
    expect((err as Error).message).toMatch(
      /Check its commits by hand \(`git -C <that folder> --work-tree=\. log --branches --not --remotes` shows those not pushed;/,
    );
    expect((err as Error).message).toMatch(
      /then remove the worktree with git yourself: `git worktree remove --force <path>`, as git removes no worktree holding submodules without it; `--force` also skips git's check for uncommitted files/,
    );
    expect((err as Error).message).not.toMatch(/[Rr]ename|commit the/);
    expect(marks()).toEqual([]);
    expect(existsSync(bad)).toBe(true);
    // the way forward: its commits listed by hand (the folder reached by a glob), then git removes it
    const r = spawnSync(
      'sh',
      ['-c', `git -C '${modules}'/bad-* --work-tree=. log --branches --not --remotes`],
      { encoding: 'utf8' },
    );
    expect(r.status, r.stderr).toBe(0);
    expect(r.stdout).not.toBe('');
    gitIn(repo.main, 'worktree', 'remove', '--force', wt);
    expect(existsSync(wt)).toBe(false);
    expect(existsSync(bad)).toBe(false);
  });

  it('…the commands that refusal gives work on such a repository with a valid name: the log lists its commits, a plain `git worktree remove` is refused, and `--force` takes the worktree and the repository', () => {
    push();
    const at = moduleRepo('sub-ok');
    const log = gitIn(at, '--work-tree=.', 'log', '--oneline', '--branches', '--not', '--remotes');
    expect(log).not.toBe('');
    expect(() => gitIn(repo.main, 'worktree', 'remove', wt)).toThrow(/containing submodules/);
    expect(existsSync(wt)).toBe(true);
    gitIn(repo.main, 'worktree', 'remove', '--force', wt);
    expect(existsSync(wt)).toBe(false);
    expect(existsSync(at)).toBe(false);
  });

  it('…but a submodule repository whose name really holds U+FFFD is judged: its commits held nowhere else refuse the retire', async () => {
    push();
    moduleRepo('real-�');
    await expect(retire()).rejects.toMatchObject({
      code: 'SUBMODULE_UNPUSHED',
      details: { worktree: wt, submodule: 'real-�' },
    });
    expect(marks()).toEqual([]);
  });

  it('…but a worktree under a folder really named with U+FFFD, its folder deleted by hand, is retired as any gone one', async () => {
    const at = addWorktree(join(dirname(wt), 'real-�', 'wt-y'), 'feat/y');
    gitIn(at, 'push', '-q', 'origin', 'feat/y');
    rmSync(at, { recursive: true });
    expect(listed()).toContain(at);
    expect(await retire({ path: at })).toMatchObject({ removed: at, branchDeleted: true });
    expect(listed()).not.toContain(at);
  });

  it('…but a name that really holds U+FFFD, which is valid UTF-8, is retired as any other', async () => {
    commitFile(wt, 'real-�.txt', 'x', 'a name holding U+FFFD');
    push();
    expect(readdirSync(wt)).toContain('real-�.txt');
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it('DIRTY_WORKTREE: counts the hidden edits only, beside an ordinary one', async () => {
    commitFile(wt, 'other.txt', 'o', 'another file');
    push();
    gitIn(wt, 'update-index', '--skip-worktree', 'README.md');
    writeFileSync(join(wt, 'README.md'), 'a local edit');
    writeFileSync(join(wt, 'other.txt'), 'an ordinary edit');
    await refused(retire(), 'DIRTY_WORKTREE', { worktree: wt, files: 1, hidden: true });
  });

  it('…and retires one whose hidden files hold what the index does, or are absent, as a sparse checkout leaves them', async () => {
    commitFile(wt, 'gone.txt', 'g', 'a file the sparse checkout leaves out');
    push();
    gitIn(wt, 'update-index', '--skip-worktree', 'README.md', 'gone.txt');
    writeFileSync(join(wt, 'README.md'), 'hello'); // rewritten, same content
    rmSync(join(wt, 'gone.txt'));
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it('UNPUSHED: commits no other branch, tag or remote-tracking branch holds', async () => {
    commitFile(wt, 'a.txt', 'a', 'unpushed work');
    commitFile(wt, 'b.txt', 'b', 'more');
    await refused(retire(), 'UNPUSHED', { worktree: wt, branch: 'feat/x', commits: 2 });
  });

  it('MAIN_CHECKOUT: the main checkout, by any spelling', async () => {
    await refused(retire({ path: repo.main }), 'MAIN_CHECKOUT');
    await refused(retire({ cwd: wt, path: repo.main }), 'MAIN_CHECKOUT');
    await refused(retire({ cwd: repo.main, path: '.' }), 'MAIN_CHECKOUT');
  });

  it.each([
    ['a folder of no repository', () => mkdtempSync(join(tmpdir(), 'wk-plain-'))],
    [
      'a subfolder of the worktree',
      () => {
        mkdirSync(join(wt, 'src'));
        return join(wt, 'src');
      },
    ],
    ['a subfolder of the main checkout', () => join(repo.main, '.git')],
    ['a path that does not exist', () => join(dirname(repo.main), 'nothing-here')],
  ])('WORKTREE_INVALID: %s', async (_name, make) => {
    const path = make();
    await refused(retire({ path }), 'WORKTREE_INVALID');
  });

  it('WORKTREE_INVALID: a worktree that holds another worktree', async () => {
    const inner = addWorktree(join(wt, 'inner'), 'feat/inner');
    await refused(retire(), 'WORKTREE_INVALID', { worktree: wt, holds: inner });
    expect(existsSync(inner)).toBe(true);
  });

  it('WORKTREE_LOCKED: a locked worktree', async () => {
    gitIn(repo.main, 'worktree', 'lock', '--reason', 'on a removable disk', wt);
    await refused(retire(), 'WORKTREE_LOCKED', { worktree: wt, reason: 'on a removable disk' });
  });

  it('DETACHED_HEAD: commits on no branch would go with the worktree, --keep-branch or not', async () => {
    commitFile(wt, 'a.txt', 'a', 'work');
    gitIn(wt, 'checkout', '-q', '--detach');
    commitFile(wt, 'b.txt', 'b', 'on no branch');
    await refused(retire(), 'DETACHED_HEAD', { worktree: wt });
    await refused(retire({ keepBranch: true }), 'DETACHED_HEAD');
  });

  describe('OPERATION_IN_PROGRESS', () => {
    /** feat/x and side both add c.txt, differently. */
    const conflicting = () => {
      commitFile(wt, 'c.txt', 'mine', 'mine');
      const side = addWorktree(join(dirname(repo.main), 'wt-side'), 'side');
      commitFile(side, 'c.txt', 'theirs', 'theirs');
    };

    it.each([
      ['merge', ['merge', 'side']],
      ['rebase', ['rebase', 'side']],
      ['cherry-pick', ['cherry-pick', 'side']],
    ])(
      'a stopped %s (a rebase leaves HEAD detached: this code still wins)',
      async (operation, args) => {
        conflicting();
        attempt(wt, ...args);
        await refused(retire({ keepBranch: true }), 'OPERATION_IN_PROGRESS', {
          worktree: wt,
          operation,
        });
      },
    );

    it('a bisect', async () => {
      gitIn(wt, 'bisect', 'start');
      await refused(retire({ keepBranch: true }), 'OPERATION_IN_PROGRESS', {
        operation: 'bisect',
      });
    });

    const admin = () => join(repo.main, '.git', 'worktrees', basename(wt));

    it('a stopped revert', async () => {
      commitFile(wt, 'c.txt', 'mine', 'add c');
      commitFile(wt, 'c.txt', 'mine, changed', 'change c');
      attempt(wt, 'revert', '--no-edit', 'HEAD~1');
      expect(existsSync(join(admin(), 'REVERT_HEAD'))).toBe(true);
      await refused(retire({ keepBranch: true }), 'OPERATION_IN_PROGRESS', {
        worktree: wt,
        operation: 'revert',
      });
    });

    it('a stopped am', async () => {
      conflicting();
      const patches = join(dirname(repo.main), 'patches');
      gitIn(repo.main, 'format-patch', '-q', '-1', 'side', '-o', patches);
      attempt(wt, 'am', join(patches, readdirSync(patches)[0]));
      expect(existsSync(join(admin(), 'rebase-apply', 'applying'))).toBe(true);
      await refused(retire({ keepBranch: true }), 'OPERATION_IN_PROGRESS', {
        worktree: wt,
        operation: 'am',
      });
    });

    it('a cherry-pick of several commits stopped between two, which leaves only its sequencer', async () => {
      conflicting();
      const side = join(dirname(repo.main), 'wt-side');
      commitFile(side, 'd.txt', 'd', 'second');
      attempt(wt, 'cherry-pick', 'side~1', 'side');
      writeFileSync(join(wt, 'c.txt'), 'both');
      gitIn(wt, 'add', 'c.txt');
      gitIn(wt, 'commit', '-q', '--no-edit');
      expect(existsSync(join(admin(), 'CHERRY_PICK_HEAD'))).toBe(false);
      expect(existsSync(join(admin(), 'sequencer'))).toBe(true);
      await refused(retire({ keepBranch: true }), 'OPERATION_IN_PROGRESS', {
        worktree: wt,
        operation: 'cherry-pick',
      });
    });
  });

  it.each([
    ['an untracked file', () => writeFileSync(join(wt, 'new.txt'), 'x')],
    ['a changed tracked file', () => writeFileSync(join(wt, 'README.md'), 'changed')],
    [
      'a staged file',
      () => {
        writeFileSync(join(wt, 'staged.txt'), 's');
        gitIn(wt, 'add', 'staged.txt');
      },
    ],
  ])('DIRTY_WORKTREE: %s', async (_name, dirty) => {
    dirty();
    await refused(retire({ keepBranch: true }), 'DIRTY_WORKTREE', { worktree: wt, files: 1 });
  });

  describe('NESTED_REPOSITORY', () => {
    const ignoreVendor = () => commitFile(wt, '.gitignore', 'vendor/\n', 'ignore vendor');
    /** A repository of its own at vendor/tool, with a commit only it holds. */
    const nestedRepo = () => {
      const at = join(wt, 'vendor', 'tool');
      mkdirSync(at, { recursive: true });
      gitIn(at, 'init', '-q');
      commitFile(at, 't.txt', 't', 'held only here');
      return at;
    };

    it('an ignored one, which git status does not list, whose HEAD holds a commit no remote-tracking branch or tag holds', async () => {
      ignoreVendor();
      const at = nestedRepo();
      expect(gitIn(wt, 'status', '--porcelain')).toBe('');
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: at, commits: 1 });
      expect(existsSync(join(at, 't.txt'))).toBe(true);
    });

    it('an untracked one, refused for what it is before the status sees an untracked folder', async () => {
      const at = nestedRepo();
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: at });
    });

    it('a `.git` file in an ignored folder naming no git folder: it cannot be read', async () => {
      ignoreVendor();
      const at = join(wt, 'vendor', 'linked');
      mkdirSync(at, { recursive: true });
      writeFileSync(join(at, '.git'), `gitdir: ${join(dirname(repo.main), 'elsewhere.git')}\n`);
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', {
        path: at,
        error: expect.stringContaining('elsewhere.git'),
      });
    });
  });

  it('EFFORT_OPEN: an open effort works in it, when there is a manifest', async () => {
    Registry.open(home).addEffort(effortAt(wt, 'active'));
    await refused(retire({ manifest: withArchive() }), 'EFFORT_OPEN', { owner: 's1' });
  });
});

// as root every folder can be read
describe.skipIf(process.getuid?.() === 0)('retireWorktree: a folder it cannot read', () => {
  /** build/cache, ignored, holding one file; build is ignored so git status never opens it. */
  const cache = () => {
    commitFile(wt, '.gitignore', 'build/\n', 'ignore build');
    push();
    const dir = join(wt, 'build', 'cache');
    mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, 'x'), 'x');
    return dir;
  };

  it('FOLDER_UNREADABLE: refuses a folder it cannot list, before anything is deleted', async () => {
    const dir = cache();
    chmodSync(dir, 0o000);
    try {
      await refused(retire(), 'FOLDER_UNREADABLE', { path: dir });
    } finally {
      chmodSync(dir, 0o755);
    }
    expect(existsSync(join(dir, 'x'))).toBe(true);
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it.each([
    ['FOLDER_UNREADABLE', 'it cannot list', 0o000],
    // as on a first retire: what it can list but not enter is a folder it cannot delete from
    ['FOLDER_UNWRITABLE', 'it can list but not enter', 0o444],
  ])(
    '%s: a rerun refuses a folder %s, keeps its mark, and finishes once it can',
    async (code, _how, mode) => {
      const dir = cache();
      await cutOff((folder) => rmSync(join(folder, 'README.md')));
      chmodSync(dir, mode);
      try {
        await expect(retire()).rejects.toMatchObject({ code, details: { path: dir } });
        expect(marks()).toHaveLength(1);
      } finally {
        chmodSync(dir, 0o755);
      }
      expect((await retire()).message).toMatch(/finished a removal that was cut off/);
      expect(existsSync(wt)).toBe(false);
    },
  );

  it.for([
    ['FOLDER_UNREADABLE', 0o000],
    ['FOLDER_UNWRITABLE', 0o444],
  ] as const)(
    '%s: a mark refused on a rerun is one refusal among the marks at its path: a stale mark judged after it is still dropped',
    async ([code, mode], ctx) => {
      const dir = cache();
      await cutOff((folder) => rmSync(join(folder, 'README.md')));
      const [own] = marks();
      if (!staleMarkAfter(own)) return ctx.skip();
      chmodSync(dir, mode);
      try {
        await expect(retire()).rejects.toMatchObject({ code, details: { path: dir } });
        expect(marks()).toEqual([own]);
      } finally {
        chmodSync(dir, 0o755);
      }
    },
  );
});

// as root every folder can be written
describe.skipIf(process.getuid?.() === 0)('retireWorktree: a folder it cannot delete from', () => {
  /** target/debug, ignored, holding a file and a folder, as a build in a container leaves it. */
  const build = () => {
    commitFile(wt, '.gitignore', 'target/\n', 'ignore build output');
    push();
    const dir = join(wt, 'target', 'debug');
    mkdirSync(join(dir, 'deps'), { recursive: true });
    writeFileSync(join(dir, 'app'), 'app');
    writeFileSync(join(dir, 'deps', 'app.d'), 'd');
    return dir;
  };

  it.each([
    ['it can enter but not write, as a root-owned build folder is to its user', 0o555],
    ['it can list but neither enter nor write', 0o444],
  ])('FOLDER_UNWRITABLE: refuses a folder %s, before its mark', async (_how, mode) => {
    const dir = build();
    chmodSync(dir, mode);
    try {
      await refused(retire(), 'FOLDER_UNWRITABLE', { path: dir });
    } finally {
      chmodSync(dir, 0o755);
    }
    expect(existsSync(join(dir, 'app'))).toBe(true);
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it('FOLDER_UNWRITABLE: a rerun refuses one before deleting more, keeps its mark, and finishes once it can', async () => {
    const dir = build();
    // beside it, what a removal that has started would delete
    const sibling = join(wt, 'target', 'release', 'x');
    mkdirSync(dirname(sibling));
    writeFileSync(sibling, 'x');
    await cutOff((folder) => rmSync(join(folder, 'README.md')));
    chmodSync(dir, 0o555);
    try {
      const err = await retire().catch((e: unknown) => e);
      expect(existsSync(sibling)).toBe(true);
      expect(err).toMatchObject({ code: 'FOLDER_UNWRITABLE', details: { path: dir } });
      expect(marks()).toHaveLength(1);
      expect(existsSync(join(dir, 'app'))).toBe(true);
      expect(existsSync(join(wt, '.gitignore'))).toBe(true);
    } finally {
      chmodSync(dir, 0o755);
    }
    expect((await retire()).message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(wt)).toBe(false);
  });

  it('FOLDER_UNWRITABLE: an empty folder it cannot write is no refusal, as its parent deletes it', async () => {
    const dir = build();
    const empty = join(dir, 'empty');
    mkdirSync(empty);
    chmodSync(empty, 0o555);
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it('FOLDER_UNWRITABLE: the folder the worktree sits in, which deleting it writes, on a first retire and on a rerun', async () => {
    push();
    const parent = dirname(wt);
    const mode = lstatSync(parent).mode & 0o777;
    chmodSync(parent, 0o555);
    try {
      await refused(retire(), 'FOLDER_UNWRITABLE', { path: parent });
    } finally {
      chmodSync(parent, mode);
    }
    await cutOff((folder) => rmSync(join(folder, 'README.md')));
    chmodSync(parent, 0o555);
    try {
      await expect(retire()).rejects.toMatchObject({
        code: 'FOLDER_UNWRITABLE',
        details: { path: parent },
      });
      expect(marks()).toHaveLength(1);
    } finally {
      chmodSync(parent, mode);
    }
    expect((await retire()).removed).toBe(wt);
  });
});

describe('retireWorktree: a dependency checkout in an ignored folder is judged like a submodule', () => {
  /**
   * Beside the fixture's repository: main with a commit tagged 1.0.0 and one more after it, as a
   * real upstream has, and 2.0.0-rc on no branch.
   */
  let upstream: string;
  beforeEach(() => {
    const dir = dirname(repo.main);
    upstream = join(dir, 'dep.git');
    gitIn(dir, 'init', '-q', '--bare', '-b', 'main', upstream);
    const seed = join(dir, 'dep-seed');
    gitIn(dir, 'clone', '-q', upstream, seed);
    commitFile(seed, 'Package.swift', '// 1', 'dep 1');
    gitIn(seed, 'tag', '1.0.0');
    gitIn(seed, 'push', '-q', 'origin', 'HEAD:main', '1.0.0');
    gitIn(seed, 'checkout', '-q', '--detach');
    commitFile(seed, 'Package.swift', '// 2', 'dep 2, on no branch');
    gitIn(seed, 'tag', '2.0.0-rc');
    gitIn(seed, 'push', '-q', 'origin', '2.0.0-rc');
    gitIn(seed, 'checkout', '-q', 'main');
    commitFile(seed, 'Package.swift', '// 1.1', 'dep 1.1, not tagged yet');
    gitIn(seed, 'push', '-q', 'origin', 'HEAD:main');
  });

  // three shapes of dependency checkout, each made with git alone
  /** A bare mirror (`git clone --mirror`), and a checkout cloned from it, at a tag. */
  const mirrored = () => {
    const mirror = join(wt, '.build', 'repositories', 'dep-1a2b3c4d');
    gitIn(wt, 'clone', '-q', '--mirror', upstream, mirror);
    const at = join(wt, '.build', 'checkouts', 'dep');
    gitIn(wt, 'clone', '-q', '--no-checkout', mirror, at);
    gitIn(at, 'checkout', '-q', '--detach', '1.0.0');
    return at;
  };
  /** A shallow clone of one tag, with a file beside it. */
  const shallow = () => {
    const at = join(wt, '.terraform', 'modules', 'vpc');
    gitIn(wt, 'clone', '-q', '--depth', '1', '--branch', '1.0.0', `file://${upstream}`, at);
    writeFileSync(join(wt, '.terraform', 'modules', 'modules.json'), '{"Modules":[]}\n');
    return at;
  };
  /** A repository made in the folder, fetched from its origin, at a commit. */
  const fetched = () => {
    const at = join(wt, 'deps', 'jason');
    mkdirSync(at, { recursive: true });
    gitIn(at, 'init', '-q');
    gitIn(at, 'remote', 'add', 'origin', upstream);
    gitIn(at, 'fetch', '-q', 'origin');
    gitIn(at, 'checkout', '-q', '--detach', 'origin/main');
    return at;
  };
  const ignoring = (patterns: string) => {
    commitFile(wt, '.gitignore', patterns, 'ignore dependencies');
    push();
  };

  it.each([
    ['mirrored', '.build/\n', mirrored],
    ['shallow', '**/.terraform/*\n', shallow],
    ['fetched', '/deps/\n', fetched],
  ])(
    'retires a worktree holding a clean %s checkout, which goes with it',
    async (_shape, patterns, checkout) => {
      ignoring(patterns);
      const at = checkout();
      expect(existsSync(join(at, '.git', 'HEAD'))).toBe(true);
      expect(gitIn(wt, 'status', '--porcelain')).toBe('');
      await retire();
      expect(existsSync(wt)).toBe(false);
    },
  );

  it('counts a tag as holding its HEAD: a checkout detached at a tag goes with the worktree', async () => {
    ignoring('.build/\n');
    const at = mirrored();
    gitIn(at, 'checkout', '-q', '--detach', '2.0.0-rc');
    expect(gitIn(at, 'branch', '-a', '--contains', 'HEAD')).toMatch(/HEAD detached/);
    expect(
      gitIn(at, 'branch', '-a', '--contains', 'HEAD').split('\n').filter(Boolean),
    ).toHaveLength(1);
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it('does not count untracked files inside it, as the folder is ignored', async () => {
    ignoring('.build/\n');
    const at = mirrored();
    writeFileSync(join(at, 'Package.resolved'), '{}\n');
    expect(gitIn(at, 'status', '--porcelain')).toBe('?? Package.resolved\n');
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it.each([
    [
      'a commit on its HEAD',
      (at: string) => commitFile(at, 'Fix.swift', 'x', 'local fix'),
      { commits: 1 },
    ],
    [
      'a commit on a local branch',
      (at: string) => {
        gitIn(at, 'checkout', '-q', '-b', 'patch');
        commitFile(at, 'Fix.swift', 'x', 'local fix');
        gitIn(at, 'checkout', '-q', '--detach', '1.0.0');
      },
      { commits: 1 },
    ],
    [
      'a change to a tracked file',
      (at: string) => writeFileSync(join(at, 'Package.swift'), '// patched'),
      { files: 1 },
    ],
    [
      'a stash',
      (at: string) => {
        writeFileSync(join(at, 'Package.swift'), '// patched');
        gitIn(at, 'stash', '-q');
      },
      { stash: true },
    ],
  ])('NESTED_REPOSITORY: %s, which would go with it', async (_name, change, details) => {
    ignoring('.build/\n');
    const at = mirrored();
    change(at);
    await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', {
      worktree: wt,
      path: at,
      ...details,
    });
  });

  it('NESTED_REPOSITORY: walks on into a clean checkout, and judges a repository inside it too', async () => {
    ignoring('.build/\n');
    const at = mirrored();
    const inner = join(at, 'Vendor', 'inner');
    gitIn(wt, 'clone', '-q', upstream, inner);
    commitFile(inner, 'x.txt', 'x', 'held only here');
    await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: inner, commits: 1 });
  });

  it('NESTED_REPOSITORY: the same clean checkout outside any ignored folder is refused outright', async () => {
    push();
    const at = mirrored();
    const err = (await retire({ keepBranch: true }).catch((e: unknown) => e)) as {
      code: string;
      details: unknown;
    };
    expect(err.code).toBe('NESTED_REPOSITORY');
    expect(err.details).toEqual({ worktree: wt, path: at });
    expect(existsSync(join(at, 'Package.swift'))).toBe(true);
    expect(marks()).toEqual([]);
  });

  describe('a bare repository: a folder holding HEAD, objects and refs', () => {
    const mirrorOf = () => join(wt, '.build', 'repositories', 'dep-1a2b3c4d');

    it('a mirror (`git clone --mirror`) counts its branches as its remote’s', async () => {
      ignoring('.build/\n');
      mirrored();
      const mirror = mirrorOf();
      expect(gitIn(mirror, 'config', 'remote.origin.mirror').trim()).toBe('true');
      // its main holds a commit no tag holds, and it has no remote-tracking branch
      expect(gitIn(mirror, 'rev-list', '--count', 'main', '--not', '--tags').trim()).toBe('1');
      expect(gitIn(mirror, 'for-each-ref', 'refs/remotes')).toBe('');
      await retire();
      expect(existsSync(wt)).toBe(false);
    });

    it.each([
      ['git clone --bare', ['--bare'], '1'],
      ['git clone --bare --no-tags', ['--bare', '--no-tags'], '2'],
    ])(
      'a cache: one in an ignored folder whose remote is a local repository holding its tips counts its branches as held: %s',
      async (_shape, how, unheld) => {
        ignoring('.build/\n');
        const bare = join(wt, '.build', 'repositories', 'copy');
        gitIn(wt, 'clone', '-q', ...how, upstream, bare);
        // a remote with no fetch refspec: its main holds a commit no ref a fetch writes or tag holds
        const remote = gitIn(bare, 'config', '--get-regexp', '^remote\\.').trim().split('\n');
        expect(remote.some((l) => l.startsWith('remote.origin.url '))).toBe(true);
        expect(remote.filter((l) => l.startsWith('remote.origin.fetch '))).toEqual([]);
        expect(
          gitIn(bare, 'rev-list', '--count', 'main', '--not', '--remotes', '--tags').trim(),
        ).toBe(unheld);
        await retire();
        expect(existsSync(wt)).toBe(false);
      },
    );

    /** A bare clone in `.build/repositories`, as `git clone --bare` leaves it, its URL set to `url`. */
    const bareCopy = (name: string, url?: string, from = upstream) => {
      const bare = join(wt, '.build', 'repositories', name);
      gitIn(wt, 'clone', '-q', '--bare', from, bare);
      if (url !== undefined) gitIn(bare, 'config', 'remote.origin.url', url);
      return bare;
    };
    /**
     * What a strict judgement counts: commits on a branch that no remote-tracking ref holds, and on
     * HEAD that neither they, a branch nor a tag holds.
     */
    const strictly = (bare: string) => {
      const count = (...revs: string[]) =>
        Number(gitIn(wt, '--git-dir', bare, 'rev-list', '--count', ...revs).trim());
      return (
        count('--branches', '--not', '--remotes') +
        count('HEAD', '--not', '--remotes', '--tags', '--branches')
      );
    };
    const network = 'https://example.invalid/dep.git';

    it.each([
      ['an https URL', network],
      ['an ssh URL', 'ssh://git@example.invalid/dep.git'],
      ['a host:path, as scp writes it', 'git@example.invalid:dep.git'],
    ])('a cache whose remote is %s counts its branches as held', async (_kind, url) => {
      ignoring('.build/\n');
      const bare = bareCopy('copy', url);
      expect(strictly(bare)).toBeGreaterThan(0);
      await retire();
      expect(existsSync(wt)).toBe(false);
    });

    it('a cache whose remote is a file:// URL to a repository holding its tips counts its branches as held', async () => {
      ignoring('.build/\n');
      const bare = bareCopy('copy', `file://${upstream}`);
      expect(strictly(bare)).toBeGreaterThan(0);
      await retire();
      expect(existsSync(wt)).toBe(false);
    });

    it('a cache whose remote is a path relative to it, naming a repository outside the worktree that holds its tips, counts its branches as held', async () => {
      ignoring('.build/\n');
      const bare = bareCopy('copy');
      gitIn(bare, 'config', 'remote.origin.url', relative(bare, realpathSync(upstream)));
      expect(gitIn(bare, 'config', 'remote.origin.url')).toMatch(/^\.\.\//);
      expect(strictly(bare)).toBeGreaterThan(0);
      await retire();
      expect(existsSync(wt)).toBe(false);
    });

    it('a cache whose remote says `mirror = false` is still one', async () => {
      ignoring('.build/\n');
      const bare = bareCopy('copy', network);
      gitIn(bare, 'config', 'remote.origin.mirror', 'false');
      expect(strictly(bare)).toBeGreaterThan(0);
      await retire();
      expect(existsSync(wt)).toBe(false);
    });

    // made unreadable after the walk, at the first git call naming it, so `isCache` reads it so
    it.skipIf(process.getuid?.() === 0)(
      'NESTED_REPOSITORY: one whose `worktrees` folder cannot be read when `isCache` reads it, as workbrokr cannot tell whether it has linked worktrees',
      async () => {
        ignoring('.build/\n');
        const bare = bareCopy('copy', network);
        const worktrees = join(bare, 'worktrees');
        mkdirSync(worktrees);
        const tryRun = Git.prototype.tryRun;
        const spy = vi.spyOn(Git.prototype, 'tryRun').mockImplementation(function (
          this: Git,
          args,
          env,
          input,
        ) {
          if (args.includes(bare)) chmodSync(worktrees, 0o000);
          return tryRun.call(this, args, env, input);
        });
        try {
          await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', {
            path: bare,
            error: expect.stringContaining('EACCES'),
          });
        } finally {
          spy.mockRestore();
          chmodSync(worktrees, 0o755);
        }
      },
    );

    // the walk, which enters a bare repository to check its devices, refuses it first
    it.skipIf(process.getuid?.() === 0)(
      'FOLDER_UNREADABLE: one whose `worktrees` folder cannot be read, as workbrokr cannot tell whether it has linked worktrees',
      async () => {
        ignoring('.build/\n');
        const bare = bareCopy('copy', network);
        const worktrees = join(bare, 'worktrees');
        mkdirSync(worktrees);
        chmodSync(worktrees, 0o000);
        try {
          await refused(retire({ keepBranch: true }), 'FOLDER_UNREADABLE', { path: worktrees });
        } finally {
          chmodSync(worktrees, 0o755);
        }
      },
    );

    // no git command fails here once the earlier ones on the same repository have read its config,
    // so this one call is made to fail
    it('NESTED_REPOSITORY: one whose remote config git cannot read, as workbrokr cannot tell whether it is a cache', async () => {
      ignoring('.build/\n');
      const bare = bareCopy('copy', network);
      const failing = { code: 128, out: '', err: 'fatal: bad config line 1 in file config' };
      const spy = failGit((args) => args.some((a) => a.startsWith('^(core\\.worktree')), failing);
      try {
        await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', {
          path: bare,
          error: failing.err,
        });
      } finally {
        spy.mockRestore();
      }
    });

    // each shape differs from a cache in one way only, and holds what exists nowhere else
    it.each<[string, () => string]>([
      [
        'a fetch refspec: a clone’s .git made bare by hand (core.bare true), its unpushed commit with it',
        () => {
          const clone = join(wt, '.build', 'work');
          gitIn(wt, 'clone', '-q', upstream, clone);
          commitFile(clone, 'Local.swift', '// mine', 'not pushed');
          const bare = join(wt, '.build', 'repositories', 'converted.git');
          mkdirSync(dirname(bare), { recursive: true });
          renameSync(join(clone, '.git'), bare);
          rmSync(clone, { recursive: true, force: true });
          gitIn(bare, 'config', 'core.bare', 'true');
          gitIn(bare, 'config', 'remote.origin.url', network);
          return bare;
        },
      ],
      [
        'linked worktrees: a bare clone with its worktrees elsewhere, a branch only there',
        () => {
          const bare = bareCopy('.bare', network);
          const linked = join(dirname(repo.main), 'feature');
          gitIn(bare, 'worktree', 'add', '-q', '-b', 'feature', linked);
          commitFile(linked, 'Feature.swift', '// new', 'only on feature');
          return bare;
        },
      ],
      [
        'core.worktree: a bare folder serving a work tree elsewhere',
        () => {
          const bare = bareCopy('config', network);
          gitIn(bare, 'config', 'core.worktree', dirname(repo.main));
          return bare;
        },
      ],
      [
        'a push mirror (remote add --mirror=push): its branches are pushed out, never fetched in',
        () => {
          const bare = bareCopy('backup');
          gitIn(bare, 'remote', 'remove', 'origin');
          gitIn(bare, 'remote', 'add', '--mirror=push', 'origin', network);
          return bare;
        },
      ],
      [
        'a local URL whose repository is gone (git clone --bare of a clone, the clone deleted)',
        () => {
          const original = join(dirname(repo.main), 'original');
          gitIn(dirname(repo.main), 'clone', '-q', upstream, original);
          commitFile(original, 'Local.swift', '// mine', 'not pushed');
          const bare = bareCopy('original.git', undefined, original);
          rmSync(original, { recursive: true, force: true });
          return bare;
        },
      ],
      [
        'a local URL whose repository lacks its tips (a push target between clones)',
        () => {
          const bare = bareCopy('hub');
          const clone = join(dirname(repo.main), 'pusher');
          gitIn(dirname(repo.main), 'clone', '-q', bare, clone);
          commitFile(clone, 'Shared.swift', '// shared', 'pushed to the hub only');
          gitIn(clone, 'push', '-q', 'origin', 'HEAD:main');
          return bare;
        },
      ],
      [
        'a local URL inside the worktree, which goes with it',
        () => {
          const source = bareCopy('a', network);
          return bareCopy('b', undefined, source);
        },
      ],
      [
        'a second remote whose local URL is gone',
        () => {
          const bare = bareCopy('two', network);
          // a URL alone, as `git clone --bare` sets one: `remote add` would set a fetch refspec too
          gitIn(bare, 'config', 'remote.old.url', join(dirname(repo.main), 'gone.git'));
          return bare;
        },
      ],
      [
        "a URL workbrokr cannot place (a remote helper's x::)",
        () => bareCopy('helper', 'ext::git %S dep'),
      ],
      [
        'a file:// URL naming a host, which is no local path',
        () => bareCopy('host', 'file://example.invalid/dep.git'),
      ],
      [
        'a URL of a scheme workbrokr does not know',
        () => bareCopy('svn', 'svn://example.invalid/dep'),
      ],
      ['a URL beginning with a colon', () => bareCopy('colon', ':dep.git')],
    ])('NESTED_REPOSITORY: no cache, so judged strictly: %s', async (_habit, make) => {
      ignoring('.build/\n');
      const bare = make();
      expect(gitIn(wt, '--git-dir', bare, 'rev-parse', '--is-bare-repository').trim()).toBe('true');
      const n = strictly(bare);
      expect(n).toBeGreaterThan(0);
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: bare, commits: n });
    });

    it('NESTED_REPOSITORY: a local URL inside the worktree spelled in another case (a case-insensitive file system) is no cache', async (ctx) => {
      ignoring('.build/\n');
      const source = bareCopy('a', network);
      const other = source.replace(`/${basename(wt)}/`, `/${basename(wt).toUpperCase()}/`);
      if (!existsSync(other)) ctx.skip();
      const bare = bareCopy('b', other, source);
      const n = strictly(bare);
      expect(n).toBeGreaterThan(0);
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: bare, commits: n });
    });

    it('NESTED_REPOSITORY: in a worktree git lists in another case, a local URL inside it spelled as the file system does is no cache (a case-insensitive file system)', async (ctx) => {
      const parent = dirname(wt);
      const upper = join(dirname(parent), basename(parent).toUpperCase());
      if (!existsSync(upper)) return ctx.skip();
      // the worktree added again through its parent typed in another case, as git then lists it
      gitIn(repo.main, 'worktree', 'remove', wt);
      wt = join(upper, basename(wt));
      gitIn(repo.main, 'worktree', 'add', '-q', wt, 'feat/x');
      expect(listed()).toContain(wt);
      ignoring('.build/\n');
      const source = bareCopy('a', network);
      const disk = realpathSync.native(source);
      expect(disk).not.toBe(source);
      const bare = bareCopy('b', disk, source);
      const n = strictly(bare);
      expect(n).toBeGreaterThan(0);
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: bare, commits: n });
    });

    // its own config may name a command: git status runs core.fsmonitor's to refresh the index
    // (git-config(1)), and `-c` overrides every config file (git(1)). Pinned by the arguments
    // workbrokr gives git; no such command is run
    it('gives every git call on a nested repository `-c core.fsmonitor=false`', async () => {
      ignoring('/deps/\n.build/\n');
      const at = fetched();
      gitIn(at, 'update-index', '--skip-worktree', 'Package.swift');
      const bare = bareCopy('copy', network);
      const nested = [join(at, '.git'), bare];
      const spy = vi.spyOn(Git.prototype, 'tryRun');
      let made: string[][] = [];
      try {
        await retire();
      } finally {
        // restoring clears what the spy recorded
        made = spy.mock.calls.map(([args]) => args);
        spy.mockRestore();
      }
      expect(existsSync(wt)).toBe(false);
      // the calls run on them (the worktree's own check-ignore names them as paths)
      const calls = made.filter((args) => nested.includes(args[args.indexOf('--git-dir') + 1]));
      // status, stash, tips, refspecs, the hidden files' index, and the cache's config
      expect(calls.some((args) => args.includes('status'))).toBe(true);
      expect(calls.some((args) => args.includes('update-index'))).toBe(true);
      expect(calls.some((args) => args.includes('config') && args.includes(bare))).toBe(true);
      for (const args of calls) {
        const i = args.indexOf('core.fsmonitor=false');
        expect({ args, off: i > 0 && args[i - 1] === '-c' }).toMatchObject({ off: true });
      }
    });

    it('NESTED_REPOSITORY: a git folder of the same shape that git says is not bare (a clone’s .git kept under another name) is no cache', async () => {
      ignoring('.build/\n');
      const clone = join(wt, '.build', 'work');
      gitIn(wt, 'clone', '-q', upstream, clone);
      commitFile(clone, 'Local.swift', '// mine', 'not pushed');
      const saved = join(wt, '.build', 'saved.git');
      renameSync(join(clone, '.git'), saved);
      rmSync(clone, { recursive: true, force: true });
      expect(gitIn(wt, '--git-dir', saved, 'rev-parse', '--is-bare-repository').trim()).toBe(
        'false',
      );
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: saved, commits: 1 });
    });

    it('NESTED_REPOSITORY: one in an ignored folder with no remote, judged strictly, holding a commit no tag holds', async () => {
      ignoring('.build/\n');
      const bare = join(wt, '.build', 'repositories', 'local');
      gitIn(wt, 'clone', '-q', '--bare', upstream, bare);
      gitIn(bare, 'remote', 'remove', 'origin');
      expect(gitIn(wt, 'status', '--porcelain')).toBe('');
      // every commit on main, as a tag holds a local branch's commits no more (it goes with them)
      const commits = Number(gitIn(bare, 'rev-list', '--count', 'main').trim());
      expect(commits).toBe(2);
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: bare, commits });
    });

    it('NESTED_REPOSITORY: a local branch whose commits only a tag holds, as the tag goes with the repository (HEAD elsewhere)', async () => {
      ignoring('/deps/\n');
      const at = fetched();
      gitIn(at, 'checkout', '-q', '-b', 'patch', '1.0.0');
      commitFile(at, 'Fix.swift', 'x', 'local fix');
      gitIn(at, 'tag', 'local-fix');
      gitIn(at, 'checkout', '-q', '--detach', 'origin/main');
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: at, commits: 1 });
    });

    it('NESTED_REPOSITORY: one in an ignored folder that git cannot read', async () => {
      ignoring('.build/\n');
      const broken = join(wt, '.build', 'repositories', 'broken');
      mkdirSync(join(broken, 'objects'), { recursive: true });
      mkdirSync(join(broken, 'refs'));
      writeFileSync(join(broken, 'HEAD'), 'not a ref\n');
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', {
        path: broken,
        error: expect.any(String),
      });
    });

    it('NESTED_REPOSITORY: one outside any ignored folder, refused outright, a cache with a remote too', async () => {
      push();
      const bare = join(wt, 'fixtures', 'repo.git');
      gitIn(wt, 'clone', '-q', '--bare', upstream, bare);
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', { path: bare });
    });
  });

  it('NESTED_REPOSITORY: an edit in a checkout to a file git was told not to look at (skip-worktree)', async () => {
    ignoring('/deps/\n');
    const at = fetched();
    gitIn(at, 'update-index', '--skip-worktree', 'Package.swift');
    writeFileSync(join(at, 'Package.swift'), '// a local edit');
    expect(gitIn(at, 'status', '--porcelain')).toBe('');
    await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', {
      path: at,
      files: 1,
      hidden: true,
    });
  });

  // as for the worktree's: update-index is made to fail
  it('NESTED_REPOSITORY: workbrokr cannot tell whether a checkout’s hidden files were edited when git cannot clear their bits', async () => {
    ignoring('/deps/\n');
    const at = fetched();
    gitIn(at, 'update-index', '--skip-worktree', 'Package.swift');
    const failing = { code: 128, out: '', err: 'fatal: unable to write new index file' };
    const spy = failGit((args) => args.includes('update-index'), failing);
    try {
      await refused(retire({ keepBranch: true }), 'NESTED_REPOSITORY', {
        path: at,
        error: failing.err,
      });
    } finally {
      spy.mockRestore();
    }
  });

  it('a checkout whose fetch refspec writes outside refs/remotes counts those refs as remote-tracking', async () => {
    ignoring('/deps/\n');
    const at = join(wt, 'deps', 'custom');
    mkdirSync(at, { recursive: true });
    gitIn(at, 'init', '-q');
    gitIn(at, 'remote', 'add', 'origin', upstream);
    gitIn(at, 'config', 'remote.origin.fetch', '+refs/heads/*:refs/cache/origin/*');
    gitIn(at, 'fetch', '-q', 'origin');
    gitIn(at, 'checkout', '-q', '--detach', 'refs/cache/origin/main');
    expect(gitIn(at, 'rev-list', '--count', 'HEAD', '--not', '--remotes', '--tags').trim()).toBe(
      '1',
    );
    await retire();
    expect(existsSync(wt)).toBe(false);
  });
});

describe('retireWorktree: with a manifest', () => {
  beforeEach(() => {
    commitFile(wt, '.gitignore', '.logs/\n', 'ignore logs');
    push();
    mkdirSync(join(wt, '.logs'));
    writeFileSync(join(wt, '.logs', 'run.log'), 'evidence');
  });

  it("archives the manifest's paths under the effort's label and drops the effort's record", async () => {
    Registry.open(home).addEffort(effortAt(wt, 'finished'));
    const r = await retire({ manifest: withArchive() });
    expect(r.archived).toHaveLength(1);
    expect(
      r.archived[0].startsWith(join(realpathSync(repo.main), '.slot-archive', 'shop', 'cart')),
    ).toBe(true);
    expect(existsSync(join(r.archived[0], 'run.log'))).toBe(true);
    expect(readRegistry(home).efforts).toEqual([]);
  });

  it('archives under _worktree/<its name> when no effort is recorded there, and writes no registry', async () => {
    const r = await retire({ manifest: withArchive() });
    expect(
      r.archived[0].startsWith(join(realpathSync(repo.main), '.slot-archive', '_worktree', 'wt-x')),
    ).toBe(true);
    expect(readdirSync(home)).toEqual([]);
  });
});

describe('retireWorktree: a removal that was cut off', () => {
  it('finishes on a rerun that finds the mark, though part of the folder is gone', async () => {
    commitFile(wt, 'a.txt', 'a', 'work');
    push();
    await cutOff((folder) => rmSync(join(folder, 'README.md')));
    expect(gitIn(wt, 'status', '--porcelain')).toContain(' D README.md');
    const r = await retire();
    expect(r).toMatchObject({ removed: wt, branch: 'feat/x', branchDeleted: true });
    expect(r.message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(wt)).toBe(false);
    expect(listed()).not.toContain(wt);
    expect(branchExists('feat/x')).toBe(false);
    expect(marks()).toEqual([]);
  });

  it('keeps to what the first run decided: a --keep-branch removal keeps the branch on a rerun without it', async () => {
    commitFile(wt, 'a.txt', 'a', 'unpushed work');
    await cutOff((folder) => rmSync(join(folder, 'a.txt')), { keepBranch: true });
    const r = await retire();
    expect(r.branchDeleted).toBe(false);
    expect(branchExists('feat/x')).toBe(true);
    expect(existsSync(wt)).toBe(false);
  });

  it('finishes after `git worktree prune` dropped the registration of the half-deleted folder', async () => {
    push();
    await cutOff((folder) => {
      rmSync(join(folder, '.git'));
      rmSync(join(folder, 'README.md'));
    });
    gitIn(repo.main, 'worktree', 'prune');
    expect(listed()).not.toContain(wt);
    expect(existsSync(wt)).toBe(true);
    const r = await retire();
    expect(r).toMatchObject({ removed: wt, branchDeleted: true });
    expect(existsSync(wt)).toBe(false);
    expect(branchExists('feat/x')).toBe(false);
    expect(marks()).toEqual([]);
  });

  it.each([
    [
      'a file changed',
      (at: string) => writeFileSync(join(at, 'a.txt'), 'changed after the cut-off'),
    ],
    [
      'a new file in a new folder',
      (at: string) => {
        mkdirSync(join(at, 'notes'));
        writeFileSync(join(at, 'notes', 'n.txt'), 'written after the cut-off');
      },
    ],
  ])(
    'FOLDER_CHANGED: after a prune, refuses a marked folder holding %s after the mark, and finishes once it is moved',
    async (_name, change) => {
      commitFile(wt, 'a.txt', 'a', 'work');
      push();
      await cutOff((folder) => {
        rmSync(join(folder, '.git'));
        rmSync(join(folder, 'README.md'));
      });
      gitIn(repo.main, 'worktree', 'prune');
      await pastMarker(wt);
      change(wt);
      await expect(retire()).rejects.toMatchObject({
        code: 'FOLDER_CHANGED',
        message: expect.stringContaining(wt),
        details: { folder: wt },
      });
      expect(existsSync(join(wt, MARKER))).toBe(true);
      expect(marks()).toHaveLength(1);
      renameSync(wt, `${wt}-kept`);
      const r = await retire();
      expect(r).toMatchObject({ removed: wt, branchDeleted: true });
      expect(existsSync(`${wt}-kept`)).toBe(true);
    },
  );

  it('FOLDER_CHANGED: before a prune too, an ignored file written after the mark, which git status does not list', async () => {
    commitFile(wt, '.gitignore', 'build/\n', 'ignore build');
    push();
    await cutOff((folder) => rmSync(join(folder, 'README.md')));
    await pastMarker(wt);
    mkdirSync(join(wt, 'build'));
    writeFileSync(join(wt, 'build', 'out.txt'), 'written after the cut-off');
    expect(listed()).toContain(wt);
    await expect(retire()).rejects.toMatchObject({
      code: 'FOLDER_CHANGED',
      details: { folder: wt, file: join(wt, 'build', 'out.txt') },
    });
    expect(existsSync(join(wt, 'build', 'out.txt'))).toBe(true);
    expect(marks()).toHaveLength(1);
  });

  // two hard-link shapes, each made with link(2) alone
  it.each([
    [
      'a package file hard-linked from a store, whose link in another worktree is deleted',
      'node_modules/\n',
      () => {
        const store = join(dirname(repo.main), 'store', 'license');
        mkdirSync(dirname(store));
        writeFileSync(store, 'MIT');
        mkdirSync(join(wt, 'node_modules', 'a'), { recursive: true });
        linkSync(store, join(wt, 'node_modules', 'a', 'LICENSE'));
        const elsewhere = join(dirname(repo.main), 'other-worktree-LICENSE');
        linkSync(store, elsewhere);
        return { survivor: join(wt, 'node_modules', 'a', 'LICENSE'), deleted: elsewhere };
      },
    ],
    [
      'a build output hard-linked between two folders, whose other link the removal deleted',
      'target/\n',
      () => {
        const incremental = join(wt, 'target', 'debug', 'incremental', 's', 'x.o');
        mkdirSync(dirname(incremental), { recursive: true });
        writeFileSync(incremental, 'object');
        mkdirSync(join(wt, 'target', 'debug', 'deps'));
        linkSync(incremental, join(wt, 'target', 'debug', 'deps', 'x.rcgu.o'));
        return { survivor: join(wt, 'target', 'debug', 'deps', 'x.rcgu.o'), deleted: incremental };
      },
    ],
  ])(
    '…and compares no file’s change time, which deleting another hard link to it changes: %s',
    async (_shape, patterns, links) => {
      commitFile(wt, '.gitignore', patterns, 'ignore build output');
      push();
      const { survivor, deleted } = links();
      await cutOff((folder) => rmSync(join(folder, 'README.md')));
      await pastMarker(wt);
      rmSync(deleted);
      const marker = lstatSync(join(wt, MARKER), { bigint: true });
      const st = lstatSync(survivor, { bigint: true });
      expect(st.ctimeNs).toBeGreaterThan(marker.ctimeNs);
      expect(st.mtimeNs).toBeLessThan(marker.mtimeNs);
      await retire();
      expect(existsSync(wt)).toBe(false);
    },
  );

  it('…but compares no folder’s time, which its own deletions change', async () => {
    commitFile(wt, 'sub/x.txt', 'x', 'x');
    commitFile(wt, 'sub/y.txt', 'y', 'y');
    push();
    await cutOff((folder) => {
      rmSync(join(folder, '.git'));
      rmSync(join(folder, 'sub', 'x.txt'));
    });
    gitIn(repo.main, 'worktree', 'prune');
    const r = await retire();
    expect(r.message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(wt)).toBe(false);
  });

  it('WORKTREE_INVALID: a rerun drops the mark of a folder whose root `.git` is now another repository’s, moved in with its older times, and the full checks refuse it', async () => {
    const other = join(dirname(repo.main), 'other');
    gitIn(dirname(repo.main), 'init', '-q', other);
    commitFile(other, 'o.txt', 'o', 'held only in its .git');
    push();
    await cutOff(() => {});
    rmSync(join(wt, '.git'));
    // a move keeps every file's time, all older than the marker
    renameSync(join(other, '.git'), join(wt, '.git'));
    await refused(retire(), 'WORKTREE_INVALID', { worktree: wt, gitdir: join(wt, '.git') });
    expect(existsSync(join(wt, '.git', 'HEAD'))).toBe(true);
  });

  it('checks in full a new dirty worktree made at the same path, with the same name and HEAD', async () => {
    push();
    await cutOff((folder) => {
      rmSync(join(folder, '.git'));
      rmSync(join(folder, 'README.md'));
    });
    gitIn(repo.main, 'worktree', 'prune');
    rmSync(wt, { recursive: true, force: true });
    gitIn(repo.main, 'worktree', 'add', '-q', wt, 'feat/x');
    expect(readdirSync(join(repo.main, '.git', 'worktrees'))).toContain('wt-x');
    writeFileSync(join(wt, 'notes.txt'), 'mine');
    await refused(retire(), 'DIRTY_WORKTREE');
    expect(existsSync(join(wt, 'notes.txt'))).toBe(true);
  });

  it('…even a new worktree in the very same folder, whose only change looks like a cut-off: it holds no marker', async () => {
    push();
    await cutOff((at) => {
      for (const f of readdirSync(at))
        if (f !== MARKER) rmSync(join(at, f), { recursive: true, force: true });
    });
    gitIn(repo.main, 'worktree', 'prune');
    rmSync(join(wt, MARKER)); // emptied by hand, to be used again
    gitIn(repo.main, 'worktree', 'add', '-q', wt, 'feat/x');
    // new work that is only a deletion: same path, same name, same HEAD, status " D"
    rmSync(join(wt, 'README.md'));
    await refused(retire(), 'DIRTY_WORKTREE');
    expect(gitIn(wt, 'status', '--porcelain')).toBe(' D README.md\n');
  });

  it('writes a marker holding the mark’s token at the root before deleting anything, and deletes it last', async () => {
    push();
    const handed: string[] = [];
    let held: string | undefined;
    await expect(
      retire({
        removeEntry: (entry) => {
          held ??= readFileSync(join(wt, MARKER), 'utf8').trim();
          handed.push(basename(entry));
          if (handed.length === 2) throw new Error('cut off');
          rmSync(entry, { recursive: true, force: true });
        },
      }),
    ).rejects.toThrow('cut off');
    expect(held).toBe(markToken());
    expect(handed).not.toContain(MARKER);
    expect(readFileSync(join(wt, MARKER), 'utf8').trim()).toBe(markToken());
    const r = await retire();
    expect(r.message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(wt)).toBe(false);
  });

  it('FOLDER_NOT_MARKED: never deletes a new plain folder made at the path after a prune, says where it is, and finishes once it is moved', async () => {
    push();
    await cutOff((folder) => {
      rmSync(join(folder, '.git'));
      rmSync(join(folder, 'README.md'));
    });
    gitIn(repo.main, 'worktree', 'prune');
    rmSync(wt, { recursive: true, force: true });
    mkdirSync(wt);
    writeFileSync(join(wt, 'mine.txt'), 'not the worktree');
    for (let run = 0; run < 2; run++) {
      await expect(retire()).rejects.toMatchObject({
        code: 'FOLDER_NOT_MARKED',
        message: expect.stringContaining(wt),
        details: { folder: wt },
      });
      expect(readFileSync(join(wt, 'mine.txt'), 'utf8')).toBe('not the worktree');
      expect(marks()).toHaveLength(1);
    }
    renameSync(wt, `${wt}-moved`);
    const r = await retire();
    expect(r).toMatchObject({ removed: wt, branchDeleted: true });
    expect(existsSync(join(`${wt}-moved`, 'mine.txt'))).toBe(true);
    expect(branchExists('feat/x')).toBe(false);
    expect(marks()).toEqual([]);
  });

  it('FOLDER_NOT_MARKED: …nor the very folder, when its marker holds another token', async () => {
    push();
    await cutOff((folder) => {
      rmSync(join(folder, '.git'));
      rmSync(join(folder, 'README.md'));
    });
    gitIn(repo.main, 'worktree', 'prune');
    writeFileSync(join(wt, MARKER), 'another-removal\n');
    await expect(retire()).rejects.toMatchObject({
      code: 'FOLDER_NOT_MARKED',
      details: { folder: wt },
    });
    expect(readFileSync(join(wt, MARKER), 'utf8')).toBe('another-removal\n');
    expect(marks()).toHaveLength(1);
  });

  it('removes the empty folder a cut-off between the marker and the folder left', async () => {
    push();
    await cutOff((folder) => {
      for (const f of readdirSync(folder))
        rmSync(join(folder, f), { recursive: true, force: true });
    });
    expect(readdirSync(wt)).toEqual([]);
    const r = await retire();
    expect(r).toMatchObject({ removed: wt, branchDeleted: true });
    expect(r.message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(wt)).toBe(false);
    expect(listed()).not.toContain(wt);
    expect(marks()).toEqual([]);
  });

  it('…after a prune too', async () => {
    push();
    await cutOff((folder) => {
      for (const f of readdirSync(folder))
        rmSync(join(folder, f), { recursive: true, force: true });
    });
    gitIn(repo.main, 'worktree', 'prune');
    expect(listed()).not.toContain(wt);
    const r = await retire();
    expect(r).toMatchObject({ removed: wt, branchDeleted: true });
    expect(existsSync(wt)).toBe(false);
    expect(marks()).toEqual([]);
  });

  it('checks in full a folder whose marker was never written: nothing was deleted yet', async () => {
    push();
    await cutOff(() => {});
    rmSync(join(wt, MARKER));
    const r = await retire();
    expect(r).toMatchObject({ removed: wt, branchDeleted: true });
    expect(r.message).not.toMatch(/cut off/);
    expect(existsSync(wt)).toBe(false);
    expect(marks()).toEqual([]);
  });

  it('a marker left without its mark never blocks a retire', async () => {
    push();
    await cutOff(() => {});
    rmSync(marksDir(), { recursive: true });
    expect(existsSync(join(wt, MARKER))).toBe(true);
    const r = await retire();
    expect(r).toMatchObject({ removed: wt, branchDeleted: true });
    expect(existsSync(wt)).toBe(false);
  });

  it('checks in full when files were added after a cut-off that deleted nothing', async () => {
    push();
    await cutOff(() => {});
    writeFileSync(join(wt, 'new.txt'), 'made after the cut-off');
    await refused(retire(), 'DIRTY_WORKTREE');
    expect(existsSync(join(wt, 'new.txt'))).toBe(true);
  });

  it('checks in full when HEAD moved after the cut-off', async () => {
    push();
    await cutOff(() => {});
    commitFile(wt, 'b.txt', 'b', 'made after the cut-off');
    await refused(retire(), 'UNPUSHED');
  });

  it('a lock still refuses with a mark, which stays for the rerun after the unlock', async () => {
    push();
    await cutOff((folder) => rmSync(join(folder, 'README.md')));
    gitIn(repo.main, 'worktree', 'lock', wt);
    await expect(retire()).rejects.toMatchObject({ code: 'WORKTREE_LOCKED' });
    expect(marks()).toHaveLength(1);
    gitIn(repo.main, 'worktree', 'unlock', wt);
    expect((await retire()).removed).toBe(wt);
    expect(existsSync(wt)).toBe(false);
  });
});

describe('retireWorktree: a rerun never touches a worktree that moved away', () => {
  const registration = () => join(repo.main, '.git', 'worktrees', basename(wt));
  /** Deletes for real; on its first call, does `then` (another process acting meanwhile). */
  const meanwhile = (then: () => void) => {
    let first = true;
    return (entry: string) => {
      if (first) then();
      first = false;
      rmSync(entry, { recursive: true, force: true });
    };
  };

  it('WORKTREE_INVALID: a rerun at the old path of a worktree moved after a cut-off drops its mark and touches nothing', async () => {
    push();
    await cutOff(() => {});
    const moved = join(dirname(wt), 'wt-moved');
    gitIn(repo.main, 'worktree', 'move', wt, moved);
    const at = realpathSync(moved);
    await expect(retire()).rejects.toMatchObject({ code: 'WORKTREE_INVALID' });
    expect(listed()).toContain(at);
    expect(existsSync(registration())).toBe(true);
    expect(gitIn(at, 'status', '--porcelain')).toBe(`?? ${MARKER}\n`);
    expect(branchExists('feat/x')).toBe(true);
    expect(marks()).toEqual([]);
  });

  it('a retire of the moved worktree drops the mark left at its old path, which a later retire there would read as a cut-off', async () => {
    push();
    await cutOff(() => {});
    const moved = join(dirname(wt), 'wt-moved');
    gitIn(repo.main, 'worktree', 'move', wt, moved);
    const r = await retire({ path: moved, keepBranch: true });
    expect(r.branchDeleted).toBe(false);
    expect(marks()).toEqual([]);
    // a stale registry row, say, passes the old path again: the branch kept stays kept
    await expect(retire()).rejects.toMatchObject({ code: 'WORKTREE_INVALID' });
    expect(branchExists('feat/x')).toBe(true);
  });

  it('…and keeps the mark of a pruned registration whose name a new worktree took: it holds another token, and finishes its own half-deleted folder', async () => {
    push();
    await cutOff((folder) => {
      rmSync(join(folder, '.git'));
      rmSync(join(folder, 'README.md'));
    });
    gitIn(repo.main, 'worktree', 'prune');
    const other = addWorktree(join(dirname(repo.main), 'again', 'wt-x'), 'feat/again');
    expect(existsSync(registration())).toBe(true);
    gitIn(other, 'push', '-q', 'origin', 'feat/again');
    await retireWorktree({ cwd: repo.main, path: other, home });
    expect(marks()).toHaveLength(1);
    const r = await retire();
    expect(r.message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(wt)).toBe(false);
  });

  // as root every folder can be searched
  it.skipIf(process.getuid?.() === 0)(
    'FOLDER_UNREADABLE: a registration made unsearchable while the folder was being deleted is not removed: the mark and the branch are kept, and the retire after finishes once it is searchable',
    async () => {
      push();
      const path = realpathSync(registration());
      try {
        await expect(
          retire({
            removeFolder: (p) => {
              rmdirSync(p);
              chmodSync(registration(), 0o000);
            },
          }),
        ).rejects.toMatchObject({ code: 'FOLDER_UNREADABLE', details: { path } });
      } finally {
        chmodSync(registration(), 0o755);
      }
      expect(existsSync(wt)).toBe(false);
      expect(existsSync(registration())).toBe(true);
      expect(marks()).toHaveLength(1);
      expect(branchExists('feat/x')).toBe(true);
      expect(await retire()).toMatchObject({ removed: wt, branchDeleted: true });
      expect(existsSync(registration())).toBe(false);
    },
  );

  it.skipIf(process.getuid?.() === 0)(
    'FOLDER_UNREADABLE: a token file it cannot read, in folders it can search, is said to be that: the rerun refuses, naming the file, keeps the mark and the branch, and finishes once it can read it',
    async () => {
      push();
      await expect(
        retire({
          removeFolder: (p) => {
            rmdirSync(p);
            throw new Error('cut off');
          },
        }),
      ).rejects.toThrow('cut off');
      const file = join(registration(), 'workbrokr-retiring');
      const path = realpathSync(file);
      chmodSync(file, 0o000);
      let err: unknown;
      try {
        err = await retire().catch((e: unknown) => e);
      } finally {
        chmodSync(file, 0o644);
      }
      expect(err).toMatchObject({ code: 'FOLDER_UNREADABLE', details: { path } });
      expect((err as Error).message).toMatch(
        /cannot be read, so workbrokr cannot tell whether the registration .+ still holds the mark of this removal; make it readable, then retire again/,
      );
      expect((err as Error).message).not.toMatch(/searched|searchable/);
      expect(marks()).toHaveLength(1);
      expect(branchExists('feat/x')).toBe(true);
      expect((await retire()).message).toMatch(/finished a removal that was cut off/);
    },
  );

  it.skipIf(process.getuid?.() === 0).each([
    ['the registration', () => registration()],
    ['the folder of registrations', () => dirname(registration())],
  ])(
    'FOLDER_UNREADABLE: %s it cannot search is no proof of a prune: the rerun refuses, naming it, keeps the mark and the branch, and finishes once it can',
    async (_what, folder) => {
      push();
      await expect(
        retire({
          removeFolder: (p) => {
            rmdirSync(p);
            throw new Error('cut off');
          },
        }),
      ).rejects.toThrow('cut off');
      // git lists a registration it cannot read nowhere, as after a prune
      const path = realpathSync(folder());
      chmodSync(folder(), 0o000);
      try {
        expect(listed()).not.toContain(wt);
        await expect(retire()).rejects.toMatchObject({
          code: 'FOLDER_UNREADABLE',
          details: { path },
          message: expect.stringMatching(
            /cannot be searched, so workbrokr cannot tell whether .+ still holds the mark of this removal; make it searchable, then retire again/,
          ),
        });
      } finally {
        chmodSync(folder(), 0o755);
      }
      expect(marks()).toHaveLength(1);
      expect(branchExists('feat/x')).toBe(true);
      expect((await retire()).message).toMatch(/finished a removal that was cut off/);
    },
  );

  it('WORKTREE_INVALID: a registration that lost its gitdir after a cut-off no longer proves it names this path: the branch is kept, and `git worktree prune` removes the registration', async () => {
    push();
    await expect(
      retire({
        removeFolder: (p) => {
          rmdirSync(p);
          throw new Error('cut off');
        },
      }),
    ).rejects.toThrow('cut off');
    expect(existsSync(wt)).toBe(false);
    expect(marks()).toHaveLength(1);
    // a hand edit, or a removal that stopped part way; git 2.54 and 2.56.1 were seen to list it
    // nowhere, as the next line checks
    rmSync(join(registration(), 'gitdir'));
    expect(listed()).not.toContain(wt);
    // the mark goes stale, as for a moved worktree: dropped, and the refusal says what happened
    // and what to do
    const err = await retire().catch((e: unknown) => e);
    expect(err).toMatchObject({
      code: 'WORKTREE_INVALID',
      details: { path: wt, registration: realpathSync(registration()), branch: 'feat/x' },
    });
    const { message } = err as Error;
    expect(message).toMatch(/has lost its `gitdir` file/);
    expect(message).toMatch(/`git worktree prune`/);
    expect(message).toMatch(/the branch feat\/x is now yours to delete/);
    expect(marks()).toEqual([]);
    expect(existsSync(registration())).toBe(true);
    expect(branchExists('feat/x')).toBe(true);
    // said once: with the mark dropped, a retire again finds only a path git does not list
    await expect(retire()).rejects.toMatchObject({
      code: 'WORKTREE_INVALID',
      details: { path: wt },
      message: expect.stringMatching(/is not a worktree of this repository/),
    });
    gitIn(repo.main, 'worktree', 'prune');
    expect(existsSync(registration())).toBe(false);
    expect(branchExists('feat/x')).toBe(true);
  });

  it('WORKTREE_INVALID: a lost gitdir after a cut-off part way: the refusal says what is left of the folder is no longer marked and is yours, and that a branch the mark would keep is kept', async () => {
    push();
    await cutOff(() => {}, { keepBranch: true });
    rmSync(join(registration(), 'gitdir'));
    const err = await retire().catch((e: unknown) => e);
    expect(err).toMatchObject({ code: 'WORKTREE_INVALID', details: { path: wt } });
    const { message } = err as Error;
    expect(message).toMatch(
      /what is left of the folder at .+ is no longer marked: move it or delete it yourself/,
    );
    expect(message).toMatch(/the branch feat\/x is kept/);
    expect(message).not.toMatch(/git branch -d/);
    expect(existsSync(wt)).toBe(true);
    expect(existsSync(join(wt, '.workbrokr-retiring'))).toBe(false);
    expect(branchExists('feat/x')).toBe(true);
    // the way forward: the prune removes the registration; the folder and the branch stay
    gitIn(repo.main, 'worktree', 'prune');
    expect(existsSync(registration())).toBe(false);
    expect(existsSync(wt)).toBe(true);
    expect(branchExists('feat/x')).toBe(true);
  });

  it('…and with no retire before the prune, the mark stays: the rerun after `git worktree prune` finishes, the branch as decided', async () => {
    push();
    await expect(
      retire({
        removeFolder: (p) => {
          rmdirSync(p);
          throw new Error('cut off');
        },
      }),
    ).rejects.toThrow('cut off');
    rmSync(join(registration(), 'gitdir'));
    gitIn(repo.main, 'worktree', 'prune');
    expect(existsSync(registration())).toBe(false);
    expect(marks()).toHaveLength(1);
    const r = await retire();
    expect(r.message).toMatch(/finished a removal that was cut off/);
    expect(r.branchDeleted).toBe(true);
    expect(marks()).toEqual([]);
  });

  it.for([
    ['`git worktree prune` first', true],
    ['no prune first', false],
  ] as const)(
    'WORKTREE_INVALID: a registration that lost its gitdir while its folder was being deleted is kept, with its branch; the retire after, with %s, does what the refusal says',
    async ([, prune]) => {
      push();
      await expect(
        retire({ removeEntry: meanwhile(() => rmSync(join(registration(), 'gitdir'))) }),
      ).rejects.toMatchObject({
        code: 'WORKTREE_INVALID',
        details: { worktree: wt },
        message: expect.stringMatching(
          /lost its `gitdir` file .+ run `git worktree prune` to remove it, then retire again to finish \(a retire before the prune drops the mark, and leaves the branch to you\)/,
        ),
      });
      expect(existsSync(wt)).toBe(false);
      expect(existsSync(registration())).toBe(true);
      expect(branchExists('feat/x')).toBe(true);
      expect(marks()).toHaveLength(1);
      if (prune) {
        // the way forward: the retire after finishes, as after any prune, the branch as decided
        gitIn(repo.main, 'worktree', 'prune');
        expect(existsSync(registration())).toBe(false);
        expect((await retire()).message).toMatch(/finished a removal that was cut off/);
        expect(marks()).toEqual([]);
        expect(branchExists('feat/x')).toBe(false);
        return;
      }
      // a retire before the prune drops the mark, and says what happened (point 43)
      await expect(retire()).rejects.toMatchObject({
        code: 'WORKTREE_INVALID',
        details: { path: wt, registration: realpathSync(registration()) },
      });
      expect(marks()).toEqual([]);
      expect(branchExists('feat/x')).toBe(true);
    },
  );

  it('WORKTREE_LOCKED: a registration locked while its folder was being deleted is kept, with the mark, and a rerun finishes once unlocked', async () => {
    push();
    await expect(
      retire({ removeEntry: meanwhile(() => gitIn(repo.main, 'worktree', 'lock', wt)) }),
    ).rejects.toMatchObject({ code: 'WORKTREE_LOCKED', details: { worktree: wt } });
    expect(existsSync(wt)).toBe(false);
    expect(existsSync(registration())).toBe(true);
    expect(branchExists('feat/x')).toBe(true);
    expect(marks()).toHaveLength(1);
    gitIn(repo.main, 'worktree', 'unlock', wt);
    expect((await retire()).message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(registration())).toBe(false);
  });

  it('WORKTREE_INVALID: a registration repointed at another folder while this one was being deleted is kept', async () => {
    push();
    const other = join(dirname(wt), 'wt-repaired');
    await expect(
      retire({
        removeEntry: meanwhile(() => {
          // what `mv` and `git worktree repair` do to a worktree moved by hand
          mkdirSync(other);
          writeFileSync(join(other, '.git'), `gitdir: ${registration()}\n`);
          gitIn(repo.main, 'worktree', 'repair', other);
        }),
      }),
    ).rejects.toMatchObject({
      code: 'WORKTREE_INVALID',
      details: { worktree: wt, moved: realpathSync(other) },
      message: expect.stringMatching(
        /the worktree now lives at .+wt-repaired.+ the branch feat\/x are kept; a retire again at .+ drops the mark of this removal/,
      ),
    });
    expect(existsSync(registration())).toBe(true);
    expect(listed()).toContain(realpathSync(other));
    expect(branchExists('feat/x')).toBe(true);
    expect(marks()).toHaveLength(1);
    // a retire after it drops the mark: the path is no longer listed
    await expect(retire()).rejects.toMatchObject({
      code: 'WORKTREE_INVALID',
      details: { path: wt },
    });
    expect(marks()).toEqual([]);
    expect(listed()).toContain(realpathSync(other));
    expect(branchExists('feat/x')).toBe(true);
  });

  it('WORKTREE_INVALID: a folder made again at the path while the old one was being deleted, its .git naming the registration, is kept: git is never asked to remove it', async () => {
    push();
    const work = join(wt, 'new.txt');
    const reg = realpathSync(registration());
    await expect(
      retire({
        removeFolder: (p) => {
          rmdirSync(p);
          // what a restore by hand leaves: a worktree git would remove, with --force, whole
          mkdirSync(p);
          writeFileSync(join(p, '.git'), `gitdir: ${registration()}\n`);
          writeFileSync(work, 'new work');
        },
      }),
    ).rejects.toMatchObject({
      code: 'WORKTREE_INVALID',
      details: { worktree: wt, registration: reg },
      message: expect.stringMatching(/move it away, then retire again to finish/),
    });
    expect(readFileSync(work, 'utf8')).toBe('new work');
    expect(existsSync(registration())).toBe(true);
    expect(branchExists('feat/x')).toBe(true);
    expect(marks()).toHaveLength(1);
    // moved away, as the refusal asks: a retire after it finishes, and leaves the moved folder
    const away = join(dirname(wt), 'wt-new');
    renameSync(wt, away);
    expect(await retire()).toMatchObject({ removed: wt, branchDeleted: true });
    expect(readFileSync(join(away, 'new.txt'), 'utf8')).toBe('new work');
    expect(existsSync(registration())).toBe(false);
    expect(marks()).toEqual([]);
  });

  /** Has `then` run as git's `worktree remove` starts (another process acting meanwhile). */
  const asGitRemoves = (then: () => void) => {
    const tryRun = Git.prototype.tryRun;
    let first = true;
    return vi.spyOn(Git.prototype, 'tryRun').mockImplementation(function (
      this: Git,
      args,
      env,
      input,
    ) {
      if (first && args.includes('worktree') && args.includes('remove')) {
        first = false;
        then();
      }
      return tryRun.call(this, args, env, input);
    });
  };

  it('WORKTREE_INVALID: a folder made at the path just after git removed the registration is kept, and the refusal says the registration is gone; once it is moved away, the retire after finishes', async () => {
    push();
    const tryRun = Git.prototype.tryRun;
    const spy = vi.spyOn(Git.prototype, 'tryRun').mockImplementation(function (
      this: Git,
      args,
      env,
      input,
    ) {
      const r = tryRun.call(this, args, env, input);
      if (args.includes('worktree') && args.includes('remove')) {
        mkdirSync(wt);
        writeFileSync(join(wt, 'new.txt'), 'new work');
      }
      return r;
    });
    let err: unknown;
    try {
      err = await retire().catch((e: unknown) => e);
    } finally {
      spy.mockRestore();
    }
    expect(err).toMatchObject({ code: 'WORKTREE_INVALID', details: { worktree: wt } });
    expect((err as Error).message).toMatch(
      /git removed the registration .+ move it away, then retire again to finish/,
    );
    expect((err as Error).message).not.toMatch(/is kept/);
    expect(existsSync(registration())).toBe(false);
    expect(readFileSync(join(wt, 'new.txt'), 'utf8')).toBe('new work');
    expect(marks()).toHaveLength(1);
    expect(branchExists('feat/x')).toBe(true);
    renameSync(wt, join(dirname(wt), 'wt-new'));
    expect(await retire()).toMatchObject({ removed: wt, branchDeleted: true });
    expect(marks()).toEqual([]);
  });

  it.for([
    ['repaired to a copy elsewhere', 'WORKTREE_INVALID'],
    ['locked', 'WORKTREE_LOCKED'],
  ] as const)(
    '%s as git starts, so git refuses it, the registration is kept, with the mark and the branch',
    async ([how, code]) => {
      push();
      const copy = join(dirname(wt), 'wt-copy');
      const spy = asGitRemoves(() => {
        if (how === 'locked') gitIn(repo.main, 'worktree', 'lock', wt);
        else {
          // what `mv` and `git worktree repair` do to a worktree copied by hand
          mkdirSync(copy);
          writeFileSync(join(copy, '.git'), `gitdir: ${registration()}\n`);
          gitIn(repo.main, 'worktree', 'repair', copy);
        }
      });
      try {
        await expect(retire()).rejects.toMatchObject({ code, details: { worktree: wt } });
      } finally {
        spy.mockRestore();
      }
      expect(existsSync(wt)).toBe(false);
      expect(existsSync(registration())).toBe(true);
      if (how !== 'locked') expect(listed()).toContain(realpathSync(copy));
      expect(marks()).toHaveLength(1);
      expect(branchExists('feat/x')).toBe(true);
    },
  );

  it('WORKTREE_INVALID: a registration that holds another token when git refuses it is kept, with the mark and the branch, and the refusal says to retire again, which finishes', async () => {
    push();
    // git refuses a locked registration; the token is another's, so nothing is guarded or removed
    const spy = asGitRemoves(() => {
      gitIn(repo.main, 'worktree', 'lock', wt);
      writeFileSync(join(registration(), 'workbrokr-retiring'), 'another-token\n');
    });
    let err: unknown;
    try {
      err = await retire().catch((e: unknown) => e);
    } finally {
      spy.mockRestore();
    }
    expect(err).toMatchObject({
      code: 'WORKTREE_INVALID',
      details: { worktree: wt, registration: realpathSync(registration()) },
    });
    expect((err as Error).message).toMatch(
      /no longer holds the mark of this removal .+ so it is kept, with the branch; the folder at .+ is gone; retire again to finish/,
    );
    expect(existsSync(wt)).toBe(false);
    expect(existsSync(registration())).toBe(true);
    expect(marks()).toHaveLength(1);
    expect(branchExists('feat/x')).toBe(true);
    // the way forward, once the lock that made git refuse is gone
    gitIn(repo.main, 'worktree', 'unlock', wt);
    expect(await retire()).toMatchObject({ removed: wt, branchDeleted: true });
    expect(existsSync(registration())).toBe(false);
    expect(marks()).toEqual([]);
    expect(branchExists('feat/x')).toBe(false);
  });

  /**
   * Adds another worktree, under a folder name picked so that the file system lists its
   * registration before this one's (`first`) or after it: of two registrations naming one path,
   * git removes the one it reads first, in that order (not `git worktree list`'s, which sorts by
   * path). Its folder, registration and branch, or undefined when none of the names tried is.
   */
  function otherListed(first: boolean) {
    const worktrees = join(repo.main, '.git', 'worktrees');
    for (let i = 0; i < 16; i++) {
      const name = `other-${i}`;
      const branch = `feat/${name}`;
      const at = addWorktree(join(dirname(wt), name), branch);
      const order = fsOrder(worktrees);
      if (order.indexOf(name) < order.indexOf(basename(wt)) === first)
        return { at, registration: join(worktrees, name), branch };
      gitIn(repo.main, 'worktree', 'remove', at);
      gitIn(repo.main, 'branch', '-D', branch);
    }
    return undefined;
  }
  /** Deletes the folder, then makes the other registration name its path too (a hand edit). */
  const namedByBoth = (otherRegistration: string) => (p: string) => {
    rmdirSync(p);
    writeFileSync(join(otherRegistration, 'gitdir'), `${join(wt, '.git')}\n`);
  };

  it('WORKTREE_INVALID: when git removes another registration that came to name the path, the one holding the mark is kept, with its branch', async (ctx) => {
    push();
    // git reads the other registration first, so removes it
    const other = otherListed(true);
    if (!other) return ctx.skip();
    const reg = realpathSync(registration());
    await expect(retire({ removeFolder: namedByBoth(other.registration) })).rejects.toMatchObject({
      code: 'WORKTREE_INVALID',
      details: { worktree: wt, registration: reg },
      message: expect.stringMatching(/retire again to finish/),
    });
    // git took the other one: the check after it can only find that out
    expect(existsSync(other.registration)).toBe(false);
    expect(existsSync(registration())).toBe(true);
    expect(branchExists('feat/x')).toBe(true);
    expect(branchExists(other.branch)).toBe(true);
    expect(marks()).toHaveLength(1);
    // a retire after it finishes
    expect(await retire()).toMatchObject({ removed: wt, branchDeleted: true });
    expect(existsSync(registration())).toBe(false);
    expect(marks()).toEqual([]);
  });

  it('…and when git removes the one holding the mark, which it reads first, the retire finishes and keeps the other registration, with its branch', async (ctx) => {
    push();
    const other = otherListed(false);
    if (!other) return ctx.skip();
    // git took this one, as asked: the branch goes as the rules allow (it is pushed)
    expect(await retire({ removeFolder: namedByBoth(other.registration) })).toMatchObject({
      removed: wt,
      branchDeleted: true,
    });
    expect(existsSync(registration())).toBe(false);
    expect(marks()).toEqual([]);
    // the other registration, still naming the path, its folder and its branch are kept
    expect(readFileSync(join(other.registration, 'gitdir'), 'utf8')).toBe(`${join(wt, '.git')}\n`);
    expect(existsSync(join(other.at, 'README.md'))).toBe(true);
    expect(branchExists(other.branch)).toBe(true);
  });
});

describe('retireWorktree: a cut-off never leaves ignored files without their ignore rules', () => {
  beforeEach(() => {
    // on develop, so every worktree made below has them
    commitFile(repo.main, '.gitignore', 'node_modules/\ntarget/\n', 'ignore build output');
    commitFile(repo.main, 'app/.gitignore', 'dist/\n', 'ignore app build output');
    commitFile(repo.main, 'app/src.txt', 's', 'app');
  });

  /**
   * A worktree holding build output, all ignored: node_modules and target (by the root's rules),
   * app/dist (by app's), and a cache ignored only by its own `.gitignore` of `*`.
   */
  function built(name: string): string {
    const at = addWorktree(join(dirname(repo.main), `wt-${name}`), `feat/${name}`);
    const files = [
      'node_modules/a/index.js',
      'node_modules/a/package.json',
      'node_modules/b/index.js',
      'target/debug/app',
      'target/debug/deps/app.d',
      'target/release/app',
      'app/dist/bundle.js',
      '.pytest_cache/v/lastfailed',
    ];
    for (const f of files) {
      mkdirSync(dirname(join(at, f)), { recursive: true });
      writeFileSync(join(at, f), f);
    }
    writeFileSync(join(at, '.pytest_cache', '.gitignore'), '*\n');
    expect(gitIn(at, 'status', '--porcelain')).toBe('');
    return at;
  }
  const retireAt = (path: string, o: Partial<RetireWorktreeOptions> = {}) =>
    retireWorktree({ cwd: repo.main, path, home, keepBranch: true, ...o });

  it('a cut-off in the first pass, node_modules and target half deleted: the rerun finishes', async () => {
    const at = built('half');
    const halves = [join(at, 'node_modules'), join(at, 'target')];
    const done = new Set<string>();
    await expect(
      retireAt(at, {
        removeEntry: (entry) => {
          if (!halves.includes(entry)) return rmSync(entry, { recursive: true, force: true });
          // half of it, as a removal killed inside it leaves
          rmSync(join(entry, readdirSync(entry).sort()[0]), { recursive: true, force: true });
          done.add(entry);
          if (done.size === halves.length) throw new Error('cut off');
        },
      }),
    ).rejects.toThrow('cut off');
    expect(existsSync(join(at, 'node_modules', 'b', 'index.js'))).toBe(true);
    expect(existsSync(join(at, 'target', 'release', 'app'))).toBe(true);
    expect(existsSync(join(at, '.gitignore'))).toBe(true);
    const r = await retireAt(at);
    expect(r.message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(at)).toBe(false);
  });

  /** Deletes for real, one file or emptied folder a step, and dies before step `n`. */
  const dyingAt = (n: number) => {
    let steps = 0;
    const remove = (p: string): void => {
      const folder = lstatSync(p).isDirectory();
      if (folder) for (const c of readdirSync(p).sort()) remove(join(p, c));
      if (steps++ === n) throw new Error('cut off');
      if (folder) rmdirSync(p);
      else rmSync(p);
    };
    return remove;
  };
  /** Whether a retire dying at step `n` was cut off (false: it ran to its end). */
  const cutAt = (at: string, n: number) =>
    retireAt(at, { removeEntry: dyingAt(n) }).then(
      () => false,
      (err: Error) => {
        if (err.message !== 'cut off') throw err;
        return true;
      },
    );

  it('a cut-off at any step of the removal, in either pass: every rerun finishes', async () => {
    const stranded: string[] = [];
    let n = 0;
    for (; n < 100; n++) {
      const at = built(`step-${n}`);
      if (!(await cutAt(at, n))) break; // past the last step: the removal ran to its end
      await retireAt(at).then(
        (r) => expect(r.message).toMatch(/finished a removal that was cut off/),
        (err: { code?: string }) => stranded.push(`step ${n}: ${err.code}`),
      );
    }
    expect(n).toBeGreaterThan(15);
    expect(stranded).toEqual([]);
  });

  it('a rerun cut off too, at any step: it kept the passes, read back from the mark, and the next run finishes', async () => {
    const stranded: string[] = [];
    let n = 0;
    for (; n < 100; n++) {
      const at = built(`twice-${n}`);
      expect(await cutAt(at, 1)).toBe(true); // early in the first pass
      if (!(await cutAt(at, n))) break; // the rerun ran to its end
      await retireAt(at).then(
        (r) => expect(r.message).toMatch(/finished a removal that was cut off/),
        (err: { code?: string }) => stranded.push(`rerun cut at step ${n}: ${err.code}`),
      );
    }
    expect(n).toBeGreaterThan(15);
    expect(stranded).toEqual([]);
  });
});

describe('retireWorktree: a base branch is never deleted', () => {
  /** A worktree on a new `branch` from develop, pushed: held elsewhere, so deletable but for its name. */
  const onPushed = (branch: string) => {
    const at = addWorktree(join(dirname(repo.main), `wt-${branch}`), branch);
    gitIn(at, 'push', '-q', 'origin', branch);
    return at;
  };
  async function kept(
    path: string,
    branch: string,
    why: string,
    o: Partial<RetireWorktreeOptions> = {},
  ) {
    const r = await retire({ path, ...o });
    expect(r).toMatchObject({ removed: path, branch, branchDeleted: false, keptBecause: why });
    expect(r.message).toBe(`Removed the worktree ${path} and kept its branch ${branch}, ${why}.`);
    expect(existsSync(path)).toBe(false);
    expect(branchExists(branch)).toBe(true);
  }

  it('(the fixture has no origin/HEAD, so each test below is one rule)', () => {
    expect(() => gitIn(repo.main, 'symbolic-ref', '-q', 'refs/remotes/origin/HEAD')).toThrow();
  });

  it.each(['main', 'master', 'trunk'])('keeps %s, a base branch by its name', async (b) => {
    await kept(onPushed(b), b, 'which is a base branch');
  });

  it('keeps develop, once the main checkout is on another branch', async () => {
    gitIn(repo.main, 'checkout', '-q', '-b', 'elsewhere');
    const at = join(dirname(repo.main), 'wt-develop');
    gitIn(repo.main, 'worktree', 'add', '-q', at, 'develop');
    await kept(realpathSync(at), 'develop', 'which is a base branch');
  });

  it('keeps a base branch holding commits nothing else holds: never deleted, it is not UNPUSHED', async () => {
    const at = addWorktree(join(dirname(repo.main), 'wt-trunk'), 'trunk');
    commitFile(at, 't.txt', 't', 'unpushed on trunk');
    const head = tip('trunk');
    await kept(at, 'trunk', 'which is a base branch');
    expect(tip('trunk')).toBe(head);
  });

  it("keeps origin's default branch", async () => {
    const at = onPushed('release');
    gitIn(repo.main, 'remote', 'set-head', 'origin', 'release');
    await kept(at, 'release', "which is origin's default branch");
  });

  it("…judged again where it would be deleted: one made origin's default after a cut-off is kept", async () => {
    const at = onPushed('release');
    await cutOff(() => {}, { path: at });
    gitIn(repo.main, 'remote', 'set-head', 'origin', 'release');
    const r = await retire({ path: at });
    expect(r.branchDeleted).toBe(false);
    expect(r.message).toBe(
      `Removed the worktree ${at} and kept its branch release, which is origin's default branch; this finished a removal that was cut off.`,
    );
    expect(branchExists('release')).toBe(true);
  });

  it("keeps the manifest's base branch and the branches it protects, with a manifest only", async () => {
    expect((await retire({ path: onPushed('staging') })).branchDeleted).toBe(true);
    await kept(onPushed('staging'), 'staging', "which is the manifest's base branch", {
      manifest: validateManifest({ ...minimal, baseBranch: 'staging' }),
    });
    await kept(onPushed('qa'), 'qa', 'which the manifest protects', {
      manifest: validateManifest({ ...minimal, protectedBranches: ['develop', 'qa'] }),
    });
  });

  it('keeps a branch checked out in another worktree too, and refuses nothing for its commits', async () => {
    commitFile(wt, 'a.txt', 'a', 'unpushed work');
    const other = join(dirname(repo.main), 'wt-other');
    gitIn(repo.main, 'worktree', 'add', '-q', '--force', other, 'feat/x');
    await kept(wt, 'feat/x', `which is checked out in ${realpathSync(other)}`);
    expect(existsSync(join(other, 'a.txt'))).toBe(true);
  });

  it('…also on a rerun, when the branch was checked out elsewhere after the cut-off', async () => {
    push();
    await cutOff((folder) => {
      rmSync(join(folder, '.git'));
      rmSync(join(folder, 'README.md'));
    });
    gitIn(repo.main, 'worktree', 'prune');
    const other = join(dirname(repo.main), 'wt-other');
    gitIn(repo.main, 'worktree', 'add', '-q', other, 'feat/x');
    const r = await retire();
    expect(r.branchDeleted).toBe(false);
    expect(r.message).toBe(
      `Removed the worktree ${wt} and kept its branch feat/x, which is checked out in ${realpathSync(other)}; this finished a removal that was cut off.`,
    );
    expect(existsSync(other)).toBe(true);
  });
});

describe('retireWorktree: submodules', () => {
  const fileUrls = ['-c', 'protocol.file.allow=always'];
  /** wt's submodule, initialized: its repository lives under wt's registration, `modules/lib`. */
  let lib: string;
  const registration = () => join(repo.main, '.git', 'worktrees', 'wt-x');

  /** A bare repository beside the fixture's, on main with one commit. */
  function bareRepo(name: string): string {
    const dir = dirname(repo.main);
    const bare = join(dir, `${name}.git`);
    gitIn(dir, 'init', '-q', '--bare', '-b', 'main', bare);
    const seed = join(dir, `${name}-seed`);
    gitIn(dir, 'clone', '-q', bare, seed);
    commitFile(seed, 'f.txt', name, name);
    gitIn(seed, 'push', '-q', 'origin', 'HEAD:main');
    return bare;
  }
  /** Record the submodule's HEAD in feat/x and push it: the superproject is clean and pushed. */
  const recordLib = () => {
    gitIn(wt, 'add', 'lib');
    gitIn(wt, 'commit', '-q', '-m', 'bump lib');
    push();
    expect(gitIn(wt, 'status', '--porcelain', '--ignore-submodules=none')).toBe('');
  };

  beforeEach(() => {
    // wt again, from a develop that has the submodule lib
    gitIn(repo.main, 'worktree', 'remove', wt);
    gitIn(repo.main, 'branch', '-q', '-D', 'feat/x');
    gitIn(repo.main, ...fileUrls, 'submodule', 'add', '-q', bareRepo('lib'), 'lib');
    gitIn(repo.main, 'commit', '-q', '-m', 'add lib');
    gitIn(repo.main, 'push', '-q', 'origin', 'develop');
    wt = addWorktree(join(dirname(repo.main), 'wt-x'), 'feat/x');
    gitIn(wt, ...fileUrls, 'submodule', 'update', '-q', '--init');
    lib = join(wt, 'lib');
    expect(existsSync(join(registration(), 'modules', 'lib', 'HEAD'))).toBe(true);
  });

  it('retires a worktree whose submodule holds nothing of its own, with its registration and the submodule’s repository', async () => {
    push();
    const r = await retire();
    expect(r).toMatchObject({ removed: wt, branchDeleted: true });
    expect(existsSync(wt)).toBe(false);
    expect(existsSync(registration())).toBe(false);
  });

  it('NESTED_REPOSITORY: a submodule folder a checkout left behind is no moved worktree, though its git folder is under the registration', async () => {
    gitIn(wt, 'rm', '-q', 'lib');
    gitIn(wt, 'commit', '-q', '-m', 'drop lib');
    push();
    // on a branch that has it, then back: git leaves the filled folder in place
    gitIn(wt, 'checkout', '-q', '-b', 'with-lib', 'develop');
    gitIn(wt, ...fileUrls, 'submodule', 'update', '-q', '--init');
    gitIn(wt, 'checkout', '-q', 'feat/x');
    // its .git names its repository under the registration, as git keeps a worktree's submodules
    expect(readFileSync(join(lib, '.git'), 'utf8').trim()).toMatch(
      /^gitdir: .*\/\.git\/worktrees\/wt-x\/modules\/lib$/,
    );
    expect(gitIn(wt, 'status', '--porcelain')).toBe('?? lib/\n');
    await refused(retire(), 'NESTED_REPOSITORY', { worktree: wt, path: lib });
  });

  it('judges a clean checkout in a folder the submodule ignores by the submodule’s own rules, and retires', async () => {
    push();
    const exclude = join(registration(), 'modules', 'lib', 'info', 'exclude');
    mkdirSync(dirname(exclude), { recursive: true });
    writeFileSync(exclude, '.build/\n');
    const dep = join(lib, '.build', 'checkouts', 'dep');
    gitIn(wt, 'clone', '-q', bareRepo('dep'), dep);
    expect(gitIn(lib, 'status', '--porcelain')).toBe('');
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it('DIRTY_WORKTREE: an edit in the submodule to a file git was told not to look at (skip-worktree)', async () => {
    push();
    gitIn(lib, 'update-index', '--skip-worktree', 'f.txt');
    writeFileSync(join(lib, 'f.txt'), 'a local edit');
    expect(gitIn(wt, 'status', '--porcelain', '--ignore-submodules=none')).toBe('');
    await refused(retire(), 'DIRTY_WORKTREE', {
      worktree: wt,
      submodule: 'lib',
      files: 1,
      hidden: true,
    });
  });

  it('SUBMODULE_UNPUSHED: a submodule commit none of its remote-tracking branches hold, though the superproject is clean and pushed, --keep-branch or not', async () => {
    commitFile(lib, 'c.txt', 'c', 'lib work');
    recordLib();
    await refused(retire(), 'SUBMODULE_UNPUSHED', { worktree: wt, submodule: 'lib', commits: 1 });
    await refused(retire({ keepBranch: true }), 'SUBMODULE_UNPUSHED');
  });

  it('SUBMODULE_UNPUSHED: …on a local branch of the submodule too, as its branches go with the worktree', async () => {
    gitIn(lib, 'checkout', '-q', 'main');
    commitFile(lib, 'c.txt', 'c', 'lib work on its main');
    recordLib();
    await refused(retire(), 'SUBMODULE_UNPUSHED', { submodule: 'lib', commits: 1 });
  });

  it('SUBMODULE_UNPUSHED: …in a submodule that was deinitialized, whose repository stays under the registration', async () => {
    commitFile(lib, 'c.txt', 'c', 'lib work');
    recordLib();
    gitIn(wt, 'submodule', 'deinit', '-q', '-f', 'lib');
    expect(readdirSync(lib)).toEqual([]);
    await refused(retire(), 'SUBMODULE_UNPUSHED', { submodule: 'lib', commits: 1 });
  });

  it('SUBMODULE_UNPUSHED: …in a submodule of a submodule', async () => {
    gitIn(lib, ...fileUrls, 'submodule', 'add', '-q', bareRepo('inner'), 'inner');
    gitIn(lib, 'commit', '-q', '-m', 'add inner');
    commitFile(join(lib, 'inner'), 'i.txt', 'i', 'inner work');
    gitIn(lib, 'add', 'inner');
    gitIn(lib, 'commit', '-q', '-m', 'bump inner');
    gitIn(lib, 'push', '-q', 'origin', 'HEAD:main');
    recordLib();
    await refused(retire(), 'SUBMODULE_UNPUSHED', { submodule: 'lib/inner', commits: 1 });
  });

  it('SUBMODULE_UNPUSHED: a submodule whose repository cannot be read, as workbrokr cannot tell', async () => {
    writeFileSync(join(lib, '.git'), `gitdir: ${join(dirname(repo.main), 'nowhere')}\n`);
    await expect(retire({ keepBranch: true })).rejects.toMatchObject({
      code: 'SUBMODULE_UNPUSHED',
      details: { worktree: wt, submodule: 'lib', error: expect.any(String) },
    });
    expect(existsSync(lib)).toBe(true);
    expect(marks()).toEqual([]);
  });

  it('DIRTY_WORKTREE: files in a submodule folder that is not initialized, which git status does not list', async () => {
    push();
    gitIn(wt, 'submodule', 'deinit', '-q', '-f', 'lib');
    writeFileSync(join(lib, 'notes.txt'), 'mine');
    expect(gitIn(wt, 'status', '--porcelain', '--ignore-submodules=none')).toBe('');
    await refused(retire({ keepBranch: true }), 'DIRTY_WORKTREE', {
      worktree: wt,
      submodule: 'lib',
      files: 1,
    });
  });

  it('retires a worktree that `work start` made, whose submodule was cloned from the main checkout’s and is pinned past its local branch', async () => {
    // upstream moves on; the main checkout's lib follows it detached, its local main left behind
    const seed = join(dirname(repo.main), 'lib-seed');
    commitFile(seed, 'g.txt', 'g', 'upstream work');
    gitIn(seed, 'push', '-q', 'origin', 'HEAD:main');
    const mainLib = join(repo.main, 'lib');
    gitIn(mainLib, 'fetch', '-q', 'origin');
    gitIn(mainLib, 'checkout', '-q', '--detach', 'origin/main');
    gitIn(repo.main, 'commit', '-q', '-am', 'pin lib upstream');
    gitIn(repo.main, 'push', '-q', 'origin', 'develop');
    const at = join(dirname(repo.main), 'wt-started');
    gitIn(repo.main, 'worktree', 'add', '-q', '-b', 'feat/started', at);
    new Git(at).repairSubmodules(repo.main);
    expect(gitIn(join(at, 'lib'), 'rev-parse', 'HEAD')).toBe(gitIn(mainLib, 'rev-parse', 'HEAD'));
    gitIn(at, 'push', '-q', 'origin', 'feat/started');
    const r = await retire({ path: realpathSync(at) });
    expect(r).toMatchObject({ branchDeleted: true });
    expect(existsSync(at)).toBe(false);
  });

  it('SUBMODULE_UNPUSHED: …though the main checkout’s copy holds nothing of a commit made only in the worktree’s', async () => {
    const at = join(dirname(repo.main), 'wt-started');
    gitIn(repo.main, 'worktree', 'add', '-q', '-b', 'feat/started', at);
    new Git(at).repairSubmodules(repo.main);
    commitFile(join(at, 'lib'), 'c.txt', 'c', 'lib work');
    gitIn(at, 'add', 'lib');
    gitIn(at, 'commit', '-q', '-m', 'bump lib');
    gitIn(at, 'push', '-q', 'origin', 'feat/started');
    await expect(retire({ path: realpathSync(at) })).rejects.toMatchObject({
      code: 'SUBMODULE_UNPUSHED',
      details: { submodule: 'lib', commits: 1 },
    });
    expect(existsSync(at)).toBe(true);
  });

  it('SUBMODULE_UNPUSHED: a stash in a submodule, which goes with its repository', async () => {
    push();
    writeFileSync(join(lib, 'f.txt'), 'changed, then stashed');
    gitIn(lib, 'stash', '-q');
    expect(gitIn(wt, 'status', '--porcelain', '--ignore-submodules=none')).toBe('');
    await refused(retire(), 'SUBMODULE_UNPUSHED', { submodule: 'lib' });
  });

  it('DIRTY_WORKTREE: uncommitted changes in a submodule, which git status lists', async () => {
    writeFileSync(join(lib, 'new.txt'), 'x');
    await refused(retire({ keepBranch: true }), 'DIRTY_WORKTREE', { worktree: wt, files: 1 });
  });

  it('finishes a removal cut off inside a submodule', async () => {
    push();
    await cutOff((folder) => {
      rmSync(join(folder, 'lib', 'f.txt'));
      rmSync(join(folder, 'README.md'));
    });
    const r = await retire();
    expect(r.message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(wt)).toBe(false);
    expect(existsSync(registration())).toBe(false);
  });

  it('FOLDER_CHANGED: new work in a submodule folder whose `.git` the cut-off took, which git status cannot see', async () => {
    push();
    await cutOff((folder) => {
      rmSync(join(folder, 'lib', '.git'));
      rmSync(join(folder, 'README.md'));
    });
    await pastMarker(wt);
    writeFileSync(join(lib, 'new.txt'), 'made after the cut-off');
    // lib is not listed at all
    expect(gitIn(wt, 'status', '--porcelain', '--ignore-submodules=none')).toBe(
      ` D README.md\n?? ${MARKER}\n`,
    );
    await expect(retire()).rejects.toMatchObject({
      code: 'FOLDER_CHANGED',
      details: { folder: wt },
    });
    expect(existsSync(join(lib, 'new.txt'))).toBe(true);
    expect(marks()).toHaveLength(1);
  });

  it('checks in full a submodule given new work after the cut-off', async () => {
    push();
    await cutOff((folder) => rmSync(join(folder, 'README.md')));
    writeFileSync(join(lib, 'new.txt'), 'made after the cut-off');
    await refused(retire(), 'DIRTY_WORKTREE');
    expect(existsSync(join(lib, 'new.txt'))).toBe(true);
  });
});

describe('retireWorktree: the end of a removal', () => {
  /** Writes a file into the emptied folder before its rmdir, as a watcher or a dev server would. */
  const lateFile = (folder: string) => {
    writeFileSync(join(folder, 'late.txt'), 'arrived at the end');
    rmdirSync(folder);
  };

  it('FOLDER_CHANGED: a file arriving after the last pass puts the marker back with its time and keeps the mark; once it is moved, a rerun finishes', async () => {
    push();
    let markerMs = 0;
    const removeEntry = (entry: string) => {
      markerMs ||= lstatSync(join(wt, MARKER)).mtimeMs;
      rmSync(entry, { recursive: true, force: true });
    };
    await expect(retire({ removeEntry, removeFolder: lateFile })).rejects.toMatchObject({
      code: 'FOLDER_CHANGED',
      details: { folder: wt, file: join(wt, 'late.txt') },
    });
    expect(readFileSync(join(wt, MARKER), 'utf8').trim()).toBe(markToken());
    // its time, never later (a millisecond earlier at most, as a stat's Date rounds)
    const back = lstatSync(join(wt, MARKER)).mtimeMs;
    expect(back).toBeLessThanOrEqual(markerMs);
    expect(back).toBeGreaterThan(markerMs - 2);
    expect(marks()).toHaveLength(1);
    renameSync(join(wt, 'late.txt'), join(dirname(wt), 'late.txt'));
    const r = await retire();
    expect(r.message).toMatch(/finished a removal that was cut off/);
    expect(existsSync(wt)).toBe(false);
    expect(listed()).not.toContain(wt);
  });

  it('FOLDER_CHANGED, then a rerun with the file still there reads it as new work: the mark goes stale and the full checks refuse', async () => {
    push();
    await expect(retire({ removeFolder: lateFile })).rejects.toMatchObject({
      code: 'FOLDER_CHANGED',
    });
    await expect(retire()).rejects.toMatchObject({ code: 'DIRTY_WORKTREE' });
    expect(marks()).toEqual([]);
    expect(readFileSync(join(wt, 'late.txt'), 'utf8')).toBe('arrived at the end');
  });

  it('FOLDER_NOT_MARKED: a file arriving in a rerun’s empty folder before its rmdir is kept', async () => {
    push();
    await expect(
      retire({
        removeFolder: () => {
          throw new Error('cut off');
        },
      }),
    ).rejects.toThrow('cut off');
    expect(readdirSync(wt)).toEqual([]);
    expect(marks()).toHaveLength(1);
    await expect(retire({ removeFolder: lateFile })).rejects.toMatchObject({
      code: 'FOLDER_NOT_MARKED',
      details: { folder: wt },
    });
    expect(readFileSync(join(wt, 'late.txt'), 'utf8')).toBe('arrived at the end');
    expect(marks()).toHaveLength(1);
  });

  it('REMOVAL_FAILED: an error deleting an entry names the worktree, the path and the errno, and keeps the mark for the rerun', async () => {
    push();
    const entry = join(wt, 'README.md');
    const removeEntry = (p: string) => {
      const err = new Error(`EBUSY: resource busy or locked, rm '${p}'`) as NodeJS.ErrnoException;
      err.code = 'EBUSY';
      err.path = p;
      throw err;
    };
    await expect(retire({ removeEntry })).rejects.toMatchObject({
      code: 'REMOVAL_FAILED',
      details: { worktree: wt, path: expect.stringMatching(/README\.md$|\.git$/), errno: 'EBUSY' },
    });
    expect(existsSync(entry)).toBe(true);
    expect(marks()).toHaveLength(1);
    expect((await retire()).message).toMatch(/finished a removal that was cut off/);
  });

  it('keeps a branch that moved while the folder was being deleted, and says so in the result', async () => {
    commitFile(wt, 'a.txt', 'a', 'work');
    push();
    const before = tip('feat/x');
    let first = true;
    const r = await retire({
      removeEntry: (entry) => {
        if (first) gitIn(repo.main, 'update-ref', 'refs/heads/feat/x', 'develop');
        first = false;
        rmSync(entry, { recursive: true, force: true });
      },
    });
    expect(r).toMatchObject({ branchDeleted: false, keptBecause: 'which moved after the checks' });
    expect(tip('feat/x')).not.toBe(before);
  });

  it('gives git’s line in the result when git will not delete the branch', async () => {
    push();
    writeFileSync(join(repo.main, '.git', 'refs', 'heads', 'feat', 'x.lock'), '');
    const r = await retire();
    expect(r.branchDeleted).toBe(false);
    expect(r.gitError).toMatch(/lock/);
    expect(r.keptBecause).toBe(`which git would not delete: ${r.gitError}`);
    expect(r.message).toContain(r.gitError);
  });

  it('a rerun whose marker holds the token but whose registration does not checks in full', async () => {
    push();
    await cutOff(() => {});
    const registration = join(repo.main, '.git', 'worktrees', basename(wt));
    writeFileSync(join(registration, 'workbrokr-retiring'), 'another token\n');
    expect(readFileSync(join(wt, MARKER), 'utf8').trim()).toBe(markToken());
    const r = await retire();
    expect(r.message).not.toMatch(/cut off/);
    expect(existsSync(wt)).toBe(false);
  });
});

describe('retireWorktree: what a worktree holds beyond its branch', () => {
  it('WORKTREE_INVALID: a listed path that is a symbolic link (a worktree moved away and linked back) is refused before its mark; `git worktree repair` lets it go', async () => {
    push();
    const away = join(dirname(wt), 'wt-away');
    renameSync(wt, away);
    symlinkSync(away, wt);
    const real = realpathSync(away);
    await refused(retire(), 'WORKTREE_INVALID', { worktree: wt, realPath: real });
    expect(existsSync(join(away, MARKER))).toBe(false);
    gitIn(repo.main, 'worktree', 'repair', away);
    expect((await retire({ path: away })).removed).toBe(real);
  });

  it.each([
    ['', false],
    [' (with --keep-branch)', true],
  ])(
    'UNPUSHED: commits only refs/worktree/ holds go with the registration%s',
    async (_with, keepBranch) => {
      commitFile(wt, 'kept.txt', 'k', 'held by a per-worktree ref only');
      gitIn(wt, 'update-ref', 'refs/worktree/keep', 'HEAD');
      gitIn(wt, 'reset', '-q', '--hard', 'HEAD~1');
      push();
      await refused(retire({ keepBranch }), 'UNPUSHED', {
        worktree: wt,
        refs: ['refs/worktree/keep'],
        commits: 1,
      });
    },
  );

  it('retires a worktree on an unborn branch (`worktree add --orphan`): it holds no commit', async () => {
    const at = join(dirname(repo.main), 'wt-orphan');
    gitIn(repo.main, 'worktree', 'add', '-q', '--orphan', '-b', 'fresh', at);
    const real = realpathSync(at);
    const r = await retire({ path: at });
    expect(r.removed).toBe(real);
    expect(existsSync(at)).toBe(false);
    expect(listed()).not.toContain(real);
    // its branch has no ref: nothing was deleted, and the result says why
    expect(r.branchDeleted).toBe(false);
    expect(r.keptBecause).toBeUndefined();
    expect(r.message).toBe(
      `Removed the worktree ${real}; its branch fresh had no commit, so there was no branch to delete.`,
    );
  });

  it('…and keeps one given a commit while the folder was being deleted, which moved after the checks', async () => {
    const at = join(dirname(repo.main), 'wt-orphan');
    gitIn(repo.main, 'worktree', 'add', '-q', '--orphan', '-b', 'fresh', at);
    let first = true;
    const r = await retire({
      path: at,
      removeEntry: (entry) => {
        if (first) gitIn(repo.main, 'update-ref', 'refs/heads/fresh', 'develop');
        first = false;
        rmSync(entry, { recursive: true, force: true });
      },
    });
    expect(r).toMatchObject({ branchDeleted: false, keptBecause: 'which moved after the checks' });
    expect(branchExists('fresh')).toBe(true);
  });

  it('keeps the branch a bare main repository’s HEAD names, which git lists for no worktree', async () => {
    const bare = join(dirname(repo.main), 'bare.git');
    gitIn(dirname(repo.main), 'clone', '-q', '--bare', repo.origin, bare);
    gitIn(bare, 'branch', 'stable', 'develop');
    gitIn(bare, 'symbolic-ref', 'HEAD', 'refs/heads/stable');
    const at = join(dirname(repo.main), 'wt-stable');
    gitIn(bare, 'worktree', 'add', '-q', at, 'stable');
    const r = await retireWorktree({ cwd: bare, path: at, home });
    expect(r).toMatchObject({
      branchDeleted: false,
      keptBecause: "which is the main repository's HEAD branch",
    });
    expect(gitIn(bare, 'rev-parse', '--verify', '-q', 'refs/heads/stable').trim()).not.toBe('');
  });

  it('MOUNT_POINT: a folder on another file system (a mount in an ignored folder) is refused, as the removal would cross into it', async () => {
    commitFile(wt, '.gitignore', 'mnt/\n', 'ignore mounts');
    push();
    const mount = join(wt, 'mnt', 'share');
    mkdirSync(mount, { recursive: true });
    writeFileSync(join(mount, 'f.txt'), 'on the other file system');
    await refused(retire({ deviceOf: (p) => (p === mount ? 2n : 1n) }), 'MOUNT_POINT', {
      worktree: wt,
      path: mount,
    });
    expect(existsSync(join(mount, 'f.txt'))).toBe(true);
  });

  // the walk judges neither by what it holds, as git judges them, but still checks their devices
  it.for([
    ['a nested clone’s .git folder', '.git/objects/pack', []],
    ['a nested clone’s .git folder, as the mount itself,', '.git', []],
    ['a bare repository', 'objects/pack', ['--bare']],
  ] as const)(
    'MOUNT_POINT: a mount inside %s is refused on a first retire, as on a rerun',
    async ([, below, how]) => {
      commitFile(wt, '.gitignore', 'deps/\n', 'ignore dependencies');
      push();
      const at = join(wt, 'deps', 'dep');
      gitIn(wt, 'init', '-q', ...how, at);
      const mount = join(at, below);
      expect(existsSync(mount)).toBe(true);
      await refused(retire({ deviceOf: (p) => (p === mount ? 2n : 1n) }), 'MOUNT_POINT', {
        worktree: wt,
        path: mount,
      });
    },
  );

  it('MOUNT_POINT: a rerun refuses a mount made in the marked folder since the cut-off, whose files keep their older times, and keeps the mark', async () => {
    commitFile(wt, '.gitignore', 'mnt/\n', 'ignore mounts');
    push();
    await cutOff(() => {});
    const mount = join(wt, 'mnt', 'share');
    mkdirSync(mount, { recursive: true });
    const file = join(mount, 'f.txt');
    writeFileSync(file, 'on the other file system');
    // a mounted file system's files keep their own times, older than the marker
    const old = new Date(Date.now() - 3_600_000);
    utimesSync(file, old, old);
    await expect(retire({ deviceOf: (p) => (p === mount ? 2n : 1n) })).rejects.toMatchObject({
      code: 'MOUNT_POINT',
      details: { worktree: wt, path: mount },
    });
    expect(existsSync(file)).toBe(true);
    expect(marks()).toHaveLength(1);
  });

  it('MOUNT_POINT: a mark refused for a mount is one refusal among the marks at its path: a stale mark judged after it is still dropped', async (ctx) => {
    commitFile(wt, '.gitignore', 'mnt/\n', 'ignore mounts');
    push();
    await cutOff(() => {});
    const [own] = marks();
    if (!staleMarkAfter(own)) return ctx.skip();
    const mount = join(wt, 'mnt', 'share');
    mkdirSync(mount, { recursive: true });
    const file = join(mount, 'f.txt');
    writeFileSync(file, 'on the other file system');
    const old = new Date(Date.now() - 3_600_000);
    utimesSync(file, old, old);
    await expect(retire({ deviceOf: (p) => (p === mount ? 2n : 1n) })).rejects.toMatchObject({
      code: 'MOUNT_POINT',
      details: { worktree: wt, path: mount },
    });
    expect(existsSync(file)).toBe(true);
    expect(marks()).toEqual([own]);
  });

  /** A bare repository's shape (HEAD, objects, refs) committed as test data: tracked content. */
  const fixtureRepo = (folder = 'fixtures') => {
    const at = join(wt, 'test', folder, 'repo.git');
    for (const [file, text] of [
      ['HEAD', 'ref: refs/heads/main\n'],
      ['objects/.keep', ''],
      ['refs/heads/.keep', ''],
    ]) {
      mkdirSync(dirname(join(at, file)), { recursive: true });
      writeFileSync(join(at, file), text);
    }
    gitIn(wt, 'add', 'test');
    gitIn(wt, 'commit', '-q', '-m', 'a repository fixture');
    push();
    return at;
  };

  it('a bare-shaped folder whose HEAD the worktree tracks is tracked content, and goes with it', async () => {
    fixtureRepo();
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it('NESTED_REPOSITORY: that tracked fixture holding a file the person ignores (a .DS_Store) is refused, naming it: no file is exempted, and the commands it gives, run in a shell, clear it', async () => {
    // a folder whose name a shell would split, or end a quote in
    const at = fixtureRepo("it's a fixture");
    // a personal ignore rule, as a global excludes file gives
    writeFileSync(join(repo.main, '.git', 'info', 'exclude'), '.DS_Store\n');
    writeFileSync(join(at, '.DS_Store'), '');
    expect(gitIn(wt, 'status', '--porcelain')).toBe('');
    const err = retire().catch((e: unknown) => e);
    await refused(
      err.then((e) => Promise.reject(e)),
      'NESTED_REPOSITORY',
      { worktree: wt, path: at, ignored: join(at, '.DS_Store'), more: 0 },
    );
    const { message } = (await err) as Error;
    expect(message).toMatch(/moving the repository out does not/);
    // the warning comes before the command that deletes
    expect(message.indexOf('push it elsewhere first')).toBeGreaterThan(-1);
    expect(message.indexOf('push it elsewhere first')).toBeLessThan(message.indexOf('-fdX'));
    const list = /`(git -C .+? clean -ndX -- .+?)`/.exec(message)?.[1] ?? '';
    expect(list).toBe(`git -C '${wt}' clean -ndX -- 'test/it'\\''s a fixture/repo.git'`);
    expect(existsSync(join(at, '.DS_Store'))).toBe(true);
    // run as given, in a shell: it lists the entry, then deletes it, and the retire after finishes
    const sh = (cmd: string) => {
      const r = spawnSync('sh', ['-c', cmd], { encoding: 'utf8' });
      expect(r.status, r.stderr).toBe(0);
      return r.stdout;
    };
    expect(sh(list)).toContain("it's a fixture/repo.git/.DS_Store");
    expect(existsSync(join(at, '.DS_Store'))).toBe(true);
    sh(list.replace('-ndX', '-fdX'));
    expect(existsSync(join(at, '.DS_Store'))).toBe(false);
    await retire();
    expect(existsSync(wt)).toBe(false);
  });

  it('NESTED_REPOSITORY: a bare repository whose HEAD is tracked but whose refs and objects are ignored, given a commit git status cannot see', async () => {
    const at = join(wt, 'test', 'fixtures', 'repo.git');
    gitIn(wt, 'init', '-q', '--bare', at);
    // its HEAD committed, the rest ignored: what a push writes, git status never lists
    writeFileSync(join(wt, 'test', 'fixtures', '.gitignore'), 'repo.git/*\n!repo.git/HEAD\n');
    gitIn(wt, 'add', 'test');
    gitIn(wt, 'commit', '-q', '-m', 'a repository fixture, its HEAD only');
    push();
    expect(gitIn(wt, 'ls-files', 'test')).toBe(
      'test/fixtures/.gitignore\ntest/fixtures/repo.git/HEAD\n',
    );
    commitFile(wt, 'only.txt', 'o', 'held only in the fixture, once pushed there');
    gitIn(wt, 'push', '-q', at, 'HEAD:refs/heads/main');
    gitIn(wt, 'reset', '-q', '--hard', 'HEAD~1');
    expect(gitIn(wt, 'status', '--porcelain')).toBe('');
    // its refs and objects, a folder each, named first and counted
    const err = retire().catch((e: unknown) => e);
    await refused(
      err.then((e) => Promise.reject(e)),
      'NESTED_REPOSITORY',
      { worktree: wt, path: at, ignored: expect.stringMatching(/^.+\/repo\.git\/.+/) },
    );
    expect(((await err) as { details: { more: number } }).details.more).toBeGreaterThan(0);
    expect(((await err) as Error).message).toMatch(
      /only copy of a commit: push it elsewhere first/,
    );
    expect(gitIn(wt, '--git-dir', at, 'log', '-1', '--format=%s', 'main').trim()).toBe(
      'held only in the fixture, once pushed there',
    );
    // pushed elsewhere, which alone does not clear it, then deleted: the retire after finishes
    gitIn(wt, '--git-dir', at, 'push', '-q', repo.origin, 'main:refs/heads/from-fixture');
    await expect(retire()).rejects.toMatchObject({ code: 'NESTED_REPOSITORY' });
    gitIn(wt, 'clean', '-q', '-fdX', '--', 'test/fixtures/repo.git');
    await retire();
    expect(existsSync(wt)).toBe(false);
    expect(
      gitIn(repo.main, '--git-dir', repo.origin, 'log', '-1', '--format=%s', 'from-fixture').trim(),
    ).toBe('held only in the fixture, once pushed there');
  });

  it('DIRTY_WORKTREE: a change in that tracked fixture is judged by git status', async () => {
    const at = fixtureRepo();
    writeFileSync(join(at, 'objects', 'new'), 'x');
    await refused(retire(), 'DIRTY_WORKTREE', { worktree: wt, files: 1 });
  });

  it('WORKTREE_INVALID: a worktree folder moved into an ignored folder without `git worktree repair` is another worktree, never a dependency checkout', async () => {
    commitFile(wt, '.gitignore', '.worktrees/\n', 'ignore worktrees');
    push();
    const other = addWorktree(join(dirname(repo.main), 'wt-other'), 'feat/other');
    gitIn(other, 'push', '-q', 'origin', 'feat/other');
    const moved = join(wt, '.worktrees', 'other');
    mkdirSync(dirname(moved));
    renameSync(other, moved);
    writeFileSync(join(moved, 'notes.txt'), 'untracked work, which its own status lists');
    await refused(retire(), 'WORKTREE_INVALID', { worktree: wt, holds: moved });
    expect(existsSync(join(moved, 'notes.txt'))).toBe(true);
  });

  it('WORKTREE_INVALID: holds another worktree that git lists in another case (a case-insensitive file system)', async (ctx) => {
    const upper = join(dirname(wt), basename(wt).toUpperCase());
    if (!existsSync(upper)) ctx.skip();
    const inner = join(upper, 'vendor', 'x');
    gitIn(repo.main, 'worktree', 'add', '-q', '-b', 'feat/inner', inner);
    // git keeps the spelling it was given
    expect(listed()).toContain(inner);
    await refused(retire(), 'WORKTREE_INVALID', { worktree: wt, holds: inner });
  });
});
