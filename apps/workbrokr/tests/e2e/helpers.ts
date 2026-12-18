import { type ChildProcessByStdio, spawn } from 'node:child_process';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import type { Readable } from 'node:stream';
import { fileURLToPath } from 'node:url';
import { afterAll } from 'vitest';

export const APP_ROOT = fileURLToPath(new URL('../../', import.meta.url));
export const BIN = join(APP_ROOT, 'bin', 'work.mjs');

export interface CliResult {
  code: number | null;
  stdout: string;
  stderr: string;
}

/**
 * The CLI's XDG_CONFIG_HOME, an empty folder: git reads no default global ignore or attributes
 * file (~/.config/git/ignore), whoever runs the tests. One per test file, removed after it.
 */
const EMPTY_CONFIG_HOME = mkdtempSync(join(tmpdir(), 'workbrokr-e2e-xdg-'));
afterAll(() => rmSync(EMPTY_CONFIG_HOME, { recursive: true, force: true }));

/** A fresh HELMSMITH_HOME per test file so registries never collide. */
export function makeHome(): { home: string; cleanup: () => void } {
  const home = mkdtempSync(join(tmpdir(), 'workbrokr-e2e-'));
  return { home, cleanup: () => rmSync(home, { recursive: true, force: true }) };
}

/** The bin, started as `runCli` starts it, for a test that must signal it part way. */
export function spawnCli(
  args: string[],
  opts: { home: string; cwd?: string; env?: NodeJS.ProcessEnv },
): ChildProcessByStdio<null, Readable, Readable> {
  return spawn(process.execPath, [BIN, ...args], {
    cwd: opts.cwd ?? APP_ROOT,
    // no global or system git config, whoever runs the tests
    env: {
      ...process.env,
      ...opts.env,
      HELMSMITH_HOME: opts.home,
      FORCE_COLOR: '0',
      GIT_CONFIG_GLOBAL: '/dev/null',
      GIT_CONFIG_NOSYSTEM: '1',
      XDG_CONFIG_HOME: EMPTY_CONFIG_HOME,
    },
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

export function runCli(
  args: string[],
  opts: { home: string; cwd?: string; env?: NodeJS.ProcessEnv; timeoutMs?: number },
): Promise<CliResult> {
  return new Promise((resolve, reject) => {
    const child = spawnCli(args, opts);
    let stdout = '';
    let stderr = '';
    child.stdout.on('data', (b) => {
      stdout += b.toString();
    });
    child.stderr.on('data', (b) => {
      stderr += b.toString();
    });
    const timer = setTimeout(() => {
      child.kill('SIGKILL');
      reject(new Error(`cli timed out: work ${args.join(' ')}\n${stderr}`));
    }, opts.timeoutMs ?? 60_000);
    child.on('close', (code) => {
      clearTimeout(timer);
      resolve({ code, stdout, stderr });
    });
  });
}
