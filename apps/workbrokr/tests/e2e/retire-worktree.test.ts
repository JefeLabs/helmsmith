// `work retire --worktree` and the `--json` failure document, through the built bin, in temporary
// repositories with a temporary HELMSMITH_HOME.
import { chmodSync, existsSync, mkdirSync, realpathSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import { commitFile, gitIn, makeRepo, minimal } from '../../src/core/testing/index.js';
import { makeHome, runCli } from './helpers.js';

let repo: ReturnType<typeof makeRepo>;
let home: string;
let cleanHome: () => void;
let wt: string;

beforeEach(() => {
  repo = makeRepo();
  ({ home, cleanup: cleanHome } = makeHome());
  const at = join(dirname(repo.main), 'wt-x');
  gitIn(repo.main, 'worktree', 'add', '-q', '-b', 'feat/x', at);
  wt = realpathSync(at);
});
afterEach(() => {
  repo.cleanup();
  cleanHome();
});

/** The whole of stdout parses as one document, so a stray print fails the test. */
const doc = (stdout: string) => JSON.parse(stdout);
const lastErrLine = (stderr: string) => JSON.parse(stderr.trim().split('\n').at(-1) ?? '');

describe('work retire --worktree, through the bin', () => {
  it('retires the worktree it runs from, with no manifest, and prints one JSON document', async () => {
    const r = await runCli(['retire', '--worktree', '.', '--json'], { home, cwd: wt });
    expect(r.code, r.stderr).toBe(0);
    expect(r.stderr).toBe('');
    expect(doc(r.stdout)).toEqual({
      removed: wt,
      branch: 'feat/x',
      branchDeleted: true,
      archived: [],
      message: expect.stringMatching(/^Removed the worktree /),
    });
    expect(existsSync(wt)).toBe(false);
  });

  it('prints its message as the plain line without --json', async () => {
    const r = await runCli(['retire', '--worktree', wt], { home, cwd: repo.main });
    expect(r.code, r.stderr).toBe(0);
    expect(r.stdout).toBe(
      `Removed the worktree ${wt} and deleted its branch feat/x: every commit on it is on another branch, tag or remote-tracking branch.\n`,
    );
  });

  it("a refusal with --json prints its body on stdout too, the same as stderr's line", async () => {
    writeFileSync(join(wt, 'new.txt'), 'x');
    const r = await runCli(['retire', '--worktree', wt, '--json'], { home, cwd: repo.main });
    expect(r.code).toBe(2);
    const body = doc(r.stdout);
    expect(body).toEqual({
      code: 'DIRTY_WORKTREE',
      message: expect.any(String),
      details: { worktree: wt, files: 1 },
    });
    expect(lastErrLine(r.stderr)).toEqual(body);
    expect(existsSync(join(wt, 'new.txt'))).toBe(true);
  });

  // as root every folder can be read
  it.skipIf(process.getuid?.() === 0)(
    'a folder it cannot read is a refusal, exit 2, with its --json body',
    async () => {
      const locked = join(wt, 'locked');
      mkdirSync(locked);
      writeFileSync(join(locked, 'x'), 'x');
      chmodSync(locked, 0o000);
      let r: Awaited<ReturnType<typeof runCli>>;
      try {
        r = await runCli(['retire', '--worktree', wt, '--json'], { home, cwd: repo.main });
      } finally {
        chmodSync(locked, 0o755);
      }
      expect(r.code, r.stderr).toBe(2);
      const body = doc(r.stdout);
      expect(body).toEqual({
        code: 'FOLDER_UNREADABLE',
        message: expect.stringContaining(locked),
        details: { path: locked },
      });
      expect(lastErrLine(r.stderr)).toEqual(body);
      expect(existsSync(join(locked, 'x'))).toBe(true);
    },
  );

  // as root every folder can be written
  it.skipIf(process.getuid?.() === 0)(
    'a folder it cannot delete from is a refusal, exit 2, with its --json body',
    async () => {
      const owned = join(wt, 'owned');
      mkdirSync(owned);
      writeFileSync(join(owned, 'x'), 'x');
      chmodSync(owned, 0o555);
      let r: Awaited<ReturnType<typeof runCli>>;
      try {
        r = await runCli(['retire', '--worktree', wt, '--json'], { home, cwd: repo.main });
      } finally {
        chmodSync(owned, 0o755);
      }
      expect(r.code, r.stderr).toBe(2);
      const body = doc(r.stdout);
      expect(body).toEqual({
        code: 'FOLDER_UNWRITABLE',
        message: expect.stringContaining(owned),
        details: { path: owned },
      });
      expect(lastErrLine(r.stderr)).toEqual(body);
      expect(existsSync(join(owned, 'x'))).toBe(true);
    },
  );

  it('without --json a refusal keeps stdout empty, as before', async () => {
    writeFileSync(join(wt, 'new.txt'), 'x');
    const r = await runCli(['retire', '--worktree', wt], { home, cwd: repo.main });
    expect(r.code).toBe(2);
    expect(r.stdout).toBe('');
    expect(r.stderr).toContain('DIRTY_WORKTREE');
  });

  it("reads the manifest when the repository has one, and archives the manifest's paths", async () => {
    writeFileSync(
      join(repo.main, 'helmsmith.config.json'),
      JSON.stringify({ ...minimal, archive: { paths: ['.logs'], keepDays: 30, keepPerArea: 5 } }),
    );
    commitFile(wt, '.gitignore', '.logs/\n', 'ignore logs');
    gitIn(wt, 'push', '-q', 'origin', 'feat/x');
    mkdirSync(join(wt, '.logs'));
    writeFileSync(join(wt, '.logs', 'run.log'), 'evidence');
    const r = await runCli(['retire', '--worktree', wt, '--json'], { home, cwd: repo.main });
    expect(r.code, r.stderr).toBe(0);
    const out = doc(r.stdout);
    expect(out.archived).toHaveLength(1);
    expect(existsSync(join(out.archived[0], 'run.log'))).toBe(true);
    expect(existsSync(wt)).toBe(false);
  });
});

describe('usage errors under --json', () => {
  it.each([
    [['retire', '--json'], /--area <area> or --worktree <path>/],
    [['retire', '--area', 'shop/cart', '--worktree', '.', '--json'], /not both/],
    [['retire', '--area', 'shop/cart', '--keep-branch', '--json'], /--keep-branch/],
    [['start', '--json'], /required option/],
    [['retire', '--worktree', '.', '--bogus', '--json'], /unknown option/],
  ])('work %j prints a USAGE body on stdout and exits 1', async (args, why) => {
    const r = await runCli(args, { home, cwd: repo.main });
    expect(r.code).toBe(1);
    const body = doc(r.stdout);
    expect(body.code).toBe('USAGE');
    expect(body.message).toMatch(why);
    expect(lastErrLine(r.stderr)).toEqual(body);
    expect(existsSync(wt)).toBe(true);
  });

  it('--help still prints help and exits 0', async () => {
    const r = await runCli(['retire', '--help', '--json'], { home, cwd: repo.main });
    expect(r.code).toBe(0);
    expect(r.stdout).toContain('--worktree');
  });

  it('without --json a usage error is printed as before', async () => {
    const r = await runCli(['start'], { home, cwd: repo.main });
    expect(r.code).toBe(1);
    expect(r.stdout).toBe('');
    expect(r.stderr).toMatch(/required option/);
  });
});
