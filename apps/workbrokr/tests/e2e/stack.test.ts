import { once } from 'node:events';
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { type Lease, pidSignature, type RegistryFile, registryFile } from '../../src/core/index.js';
import { gitIn, unitCopies } from '../../src/core/testing/index.js';
import { APP_ROOT, makeHome, runCli, spawnCli } from './helpers.js';

const FIXTURE = join(APP_ROOT, 'tests', 'e2e', 'fixtures', 'stack');
const CONTRACT = join(APP_ROOT, 'tests', 'e2e', 'fixtures', 'contract');
const keysOf = (o: object) => Object.keys(o).sort();
/** A contract fixture: the JSON a caller reads, with made-up values. */
const readContract = (file: string) => JSON.parse(readFileSync(join(CONTRACT, file), 'utf8'));
// made up: no real secret is ever read by these tests
const SECRET = 'sk_test_e2e_0123456789abcdef';
const NAMES = ['unit-a-branch', 'unit-b-branch', 'unit-c-branch', 'unit-d-branch'];

/** Every file under `dir`, recursively. */
function walk(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((e) => {
    const p = join(dir, e.name);
    return e.isDirectory() ? walk(p) : [p];
  });
}

async function answers(url: string): Promise<boolean> {
  try {
    return (await fetch(url, { signal: AbortSignal.timeout(1500) })).ok;
  } catch {
    return false;
  }
}

function alive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

type Copies = ReturnType<typeof unitCopies>;

describe('work stack through the bin', () => {
  const { home, cleanup: cleanHome } = makeHome();
  const base = mkdtempSync(join(tmpdir(), 'workbrokr-e2e-stack-'));
  const main = {
    dir: base,
    meta: join(base, 'shop-meta'),
    api: join(base, 'shop-api'),
    web: join(base, 'shop-web'),
  };
  const PROOF_DIR = join(base, 'proof');
  const env = { PROOF_DIR, PAYMENTS_TEST_KEY: SECRET };
  // every stdout and stderr of every call
  const allOutput: string[] = [];
  let copyA: Copies;
  let copyB: Copies;

  const cli = async (
    args: string[],
    o: { cwd: string; env?: NodeJS.ProcessEnv; timeoutMs?: number },
  ) => {
    const r = await runCli(args, {
      home,
      cwd: o.cwd,
      env: o.env ?? env,
      timeoutMs: o.timeoutMs ?? 90_000,
    });
    allOutput.push(r.stdout, r.stderr);
    return r;
  };
  const upArgs = (name: string, copy: Copies, stateDir: string) => [
    'stack',
    'up',
    '--instance',
    name,
    '--repos',
    JSON.stringify(copy.repos),
    '--state-dir',
    stateDir,
    '--idle-hours',
    '2',
    '--json',
  ];
  const up = (
    name: string,
    copy: Copies,
    o: { stateDir?: string; env?: NodeJS.ProcessEnv; timeoutMs?: number } = {},
  ) =>
    cli(upArgs(name, copy, o.stateDir ?? copy.stateDir), {
      cwd: copy.meta,
      env: o.env,
      timeoutMs: o.timeoutMs,
    });
  /** The instance's lease as the registry file holds it now. */
  const leaseOf = (name: string): Lease | undefined =>
    existsSync(registryFile(home))
      ? (JSON.parse(readFileSync(registryFile(home), 'utf8')) as RegistryFile).leases.find(
          (l) => l.instance?.name === name,
        )
      : undefined;
  const stateC = join(base, 'unit-c', 'stack', 'branch');
  const stateD = join(base, 'unit-d', 'stack', 'branch');

  beforeAll(() => {
    for (const repo of [main.meta, main.api, main.web]) {
      cpSync(join(FIXTURE, repo.slice(base.length + 1)), repo, { recursive: true });
      gitIn(repo, 'init', '-q', '-b', 'main');
      gitIn(repo, 'add', '-A');
      gitIn(repo, 'commit', '-q', '-m', 'fixture');
    }
    copyA = unitCopies(main, 'unit-a');
    copyB = unitCopies(main, 'unit-b');
    mkdirSync(PROOF_DIR);
  });
  afterAll(async () => {
    for (const name of NAMES)
      await cli(['stack', 'down', '--instance', name, '--purge', '--json'], {
        cwd: main.meta,
      }).catch(() => undefined);
    // what a failed down left running is stopped here, so no later run finds its ports taken;
    // only a process still the one recorded, never a reused pid
    for (const name of NAMES) {
      const lease = leaseOf(name);
      for (const [service, pid] of Object.entries(lease?.pids ?? {})) {
        if (!alive(pid) || pidSignature(pid) !== lease?.signatures?.[service]) continue;
        try {
          process.kill(-pid, 'SIGKILL');
        } catch {
          // gone already
        }
      }
    }
    cleanHome();
    rmSync(base, { recursive: true, force: true });
  });

  it('describe prints what the stack needs, as text and as JSON, and refuses a bad --repos', async () => {
    const text = await cli(['stack', 'describe'], { cwd: copyA.meta });
    expect(text.code, text.stderr).toBe(0);
    expect(text.stdout.trim().split('\n')).toEqual([
      `shop-e2e: 3 services over 3 repositories, read from ${realpathSync(main.meta)}.`,
      `api  shop-api  ${realpathSync(main.api)}  present`,
      `web  shop-web  ${realpathSync(main.web)}  present`,
    ]);
    const nowhere = join(base, 'nowhere');
    const json = await cli(
      ['stack', 'describe', '--repos', JSON.stringify({ web: nowhere }), '--json'],
      { cwd: copyA.meta },
    );
    expect(json.code, json.stderr).toBe(0);
    const d = JSON.parse(json.stdout);
    // the JSON a caller reads: the contract fixture's keys, no more and no fewer
    const contract = readContract('stack-describe.json');
    expect(keysOf(d)).toEqual(keysOf(contract));
    expect(keysOf(d.repositories[0])).toEqual(keysOf(contract.repositories[0]));
    expect(keysOf(d.services[0])).toEqual(keysOf(contract.services[0]));
    expect(keysOf(d.browser)).toEqual(keysOf(contract.browser));
    expect(keysOf(d.slots)).toEqual(keysOf(contract.slots));
    expect(d).toMatchObject({
      project: 'shop-e2e',
      root: realpathSync(copyA.meta),
      mainRoot: realpathSync(main.meta),
      secrets: ['PAYMENTS_TEST_KEY'],
      browser: { open: 'web', allow: [] },
      slots: { count: 4, reserved: [0] },
    });
    expect(d.repositories).toEqual([
      { key: 'api', name: 'shop-api', folder: realpathSync(main.api), present: true },
      { key: 'web', name: 'shop-web', folder: nowhere, present: false },
    ]);
    expect(d.services.map((s: { name: string; portBase: number }) => [s.name, s.portBase])).toEqual(
      [
        ['db', 47700],
        ['api', 47800],
        ['web', 47900],
      ],
    );
    const bad = await cli(
      ['stack', 'describe', '--repos', '{"docs":"/path/to/shop-docs"}', '--json'],
      { cwd: copyA.meta },
    );
    expect(bad.code).toBe(1);
    expect(JSON.parse(bad.stdout)).toMatchObject({
      code: 'USAGE',
      message: '--repos names "docs", which stack.repos does not declare',
    });
  });

  it('up starts the whole stack from the copies; its web answers on its port', async () => {
    const r = await up('unit-a-branch', copyA);
    expect(r.code, r.stderr).toBe(0);
    const v = JSON.parse(r.stdout);
    expect(v).toMatchObject({ state: 'running', slot: 1 });
    expect((await fetch(`http://127.0.0.1:${47901}/`)).ok).toBe(true);
  });

  it('a second instance runs beside it on its own slot and Compose project', async () => {
    expect((await up('unit-b-branch', copyB)).code).toBe(0);
    const a = JSON.parse(readFileSync(join(PROOF_DIR, 'shop-e2e-s1.json'), 'utf8'));
    const b = JSON.parse(readFileSync(join(PROOF_DIR, 'shop-e2e-s2.json'), 'utf8'));
    expect([
      a.SLOT,
      b.SLOT,
      a.REPO_API === realpathSync(copyA.api),
      b.REPO_WEB === realpathSync(copyB.web),
    ]).toEqual(['1', '2', true, true]);
    expect(a.PAYMENTS_TEST_KEY === SECRET).toBe(true); // positive control: the stack got the secret
  });

  it('the secret is in no file workbrokr wrote and in none of its output', async () => {
    const files = [
      registryFile(home),
      ...walk(copyA.stateDir).filter((p) => !/\/logs\/(db|api|web)\.log$/.test(p)),
    ];
    expect(files.some((p) => p.endsWith('refresh.log'))).toBe(true);
    expect(files.some((p) => readFileSync(p, 'utf8').includes(SECRET))).toBe(false);
    expect(allOutput.some((t) => t.includes(SECRET))).toBe(false); // every stdout and stderr so far
  });

  it('status probes, restart restarts one service, touch moves the idle time', async () => {
    const all = await cli(['stack', 'status', '--json'], { cwd: copyB.meta });
    expect(all.code, all.stderr).toBe(0);
    expect(JSON.parse(all.stdout).message).toBe('2 instance(s) of shop-e2e.');
    const s = await cli(['stack', 'status', '--instance', 'unit-a-branch', '--json'], {
      cwd: copyA.meta,
    });
    expect(s.code, s.stderr).toBe(0);
    const status = JSON.parse(s.stdout);
    expect(
      status.instances[0].services.map((x: { name: string; healthy: boolean }) => [
        x.name,
        x.healthy,
      ]),
    ).toEqual([
      ['db', true],
      ['api', true],
      ['web', true],
    ]);
    // the JSON a caller reads: the contract fixture's keys, no more and no fewer
    const contract = readContract('instance-status.json');
    expect(keysOf(status)).toEqual(keysOf(contract));
    expect(keysOf(status.instances[0])).toEqual(keysOf(contract.instances[0]));
    expect(keysOf(status.instances[0].services[0])).toEqual(
      keysOf(contract.instances[0].services[0]),
    );
    expect(status.instances[0].stale).toBe(false);
    // `work status` shows the instance's lease by its name, in the VALUE column after KIND `slot`
    const person = await cli(['status'], { cwd: main.meta });
    expect(person.code, person.stderr).toBe(0);
    expect(person.stdout).toMatch(/^slot {7}1 unit-a-branch /m);

    const before = leaseOf('unit-a-branch')?.pids ?? {};
    const r = await cli(
      ['stack', 'restart', '--instance', 'unit-a-branch', '--service', 'api', '--json'],
      { cwd: copyA.meta },
    );
    expect(r.code, r.stderr).toBe(0);
    const v = JSON.parse(r.stdout);
    expect(v).toMatchObject({
      state: 'running',
      message: 'unit-a-branch restarted api on slot 1.',
    });
    expect(await answers('http://127.0.0.1:47801/health')).toBe(true);
    const after = leaseOf('unit-a-branch')?.pids ?? {};
    expect([after.db === before.db, after.web === before.web, after.api !== before.api]).toEqual([
      true,
      true,
      true,
    ]);
    expect(alive(before.api)).toBe(false);

    const t = await cli(['stack', 'touch', '--instance', 'unit-a-branch', '--json'], {
      cwd: copyA.meta,
    });
    expect(t.code, t.stderr).toBe(0);
    expect(Date.parse(JSON.parse(t.stdout).expiresAt)).toBeGreaterThan(Date.parse(v.expiresAt));
  });

  it('a missing secret is refused, exit 2', async () => {
    const r = await up('unit-c-branch', copyA, {
      stateDir: stateC,
      env: { ...env, PAYMENTS_TEST_KEY: '' },
    });
    expect(r.code).toBe(2);
    expect(JSON.parse(r.stdout).code).toBe('SECRET_MISSING');
    expect(leaseOf('unit-c-branch')).toBeUndefined();
  });

  it('a health time-out prints no secret', async () => {
    const r = await up('unit-c-branch', copyA, {
      stateDir: stateC,
      env: { ...env, FAIL_HEALTH: '1' },
      timeoutMs: 60_000,
    });
    expect(r.code).toBe(1);
    expect(JSON.parse(r.stdout).code).toBe('HEALTH_TIMEOUT');
    expect([r.stdout, r.stderr].map((t) => t.includes('[secret]'))).toEqual([true, true]);
    expect([r.stdout, r.stderr].some((t) => t.includes(SECRET))).toBe(false);
    expect(leaseOf('unit-c-branch')).toBeUndefined();
  });

  it('down --purge stops it, clears its slot, and a later status does not know it', async () => {
    const d = await cli(['stack', 'down', '--instance', 'unit-a-branch', '--purge', '--json'], {
      cwd: copyA.meta,
    });
    expect(d.code, d.stderr).toBe(0);
    const down = JSON.parse(d.stdout);
    expect(keysOf(down)).toEqual(keysOf(readContract('stack-down-purge.json')));
    expect(down).toMatchObject({
      stopped: true,
      slot: 1,
      purged: 1,
      purgeSkipped: null,
    });
    expect(readFileSync(join(PROOF_DIR, 'purged'), 'utf8')).toBe('shop-e2e-s1\n');
    expect(await answers('http://127.0.0.1:47901/')).toBe(false);
    const s = await cli(['stack', 'status', '--instance', 'unit-a-branch', '--json'], {
      cwd: copyA.meta,
    });
    expect(s.code).toBe(2);
    expect(JSON.parse(s.stdout).code).toBe('INSTANCE_NOT_FOUND');
    // a down of an instance that is not running is no error: the lease-less shape
    const again = await cli(['stack', 'down', '--instance', 'unit-a-branch', '--purge', '--json'], {
      cwd: copyA.meta,
    });
    expect(again.code, again.stderr).toBe(0);
    const notRunning = JSON.parse(again.stdout);
    expect(keysOf(notRunning)).toEqual(keysOf(readContract('stack-down-not-running.json')));
    expect(notRunning).toEqual({
      instance: 'unit-a-branch',
      stopped: false,
      slot: null,
      purged: null,
      purgeSkipped: 'unit-a-branch left no data on any slot',
      message: 'unit-a-branch was not running.',
    });
  });

  it('an up killed part way leaves a start that the next up of its name clears', async () => {
    // its health check fails, so the start waits on db: killed there, as a caller's time-out would
    const child = spawnCli(upArgs('unit-d-branch', copyA, stateD), {
      home,
      cwd: copyA.meta,
      env: { ...env, FAIL_HEALTH: '1' },
    });
    const output: string[] = [];
    child.stdout.on('data', (b) => output.push(b.toString()));
    child.stderr.on('data', (b) => output.push(b.toString()));
    const closed = once(child, 'close');
    let dbPid = 0;
    try {
      await vi.waitFor(
        () => {
          const lease = leaseOf('unit-d-branch');
          expect([lease?.value, lease?.instance?.step]).toEqual([1, 'Starting db']);
          dbPid = lease?.pids?.db ?? 0;
          expect(dbPid).toBeGreaterThan(0);
        },
        { timeout: 20_000, interval: 100 },
      );
      // its db, on slot 1's port, runs; the start waits on its health
      await vi.waitFor(
        async () => expect(await answers('http://127.0.0.1:47701/health')).toBe(true),
        { timeout: 10_000, interval: 100 },
      );
    } finally {
      child.kill('SIGKILL');
      await closed;
      allOutput.push(...output);
    }
    expect(leaseOf('unit-d-branch')?.instance?.state).toBe('starting');
    expect(alive(dbPid)).toBe(true);
    // a reap would stop it now: the start's command is gone
    const dry = await cli(['stack', 'reap', '--dry-run', '--json'], { cwd: copyA.meta });
    expect(dry.code, dry.stderr).toBe(0);
    const reap = JSON.parse(dry.stdout);
    const contract = readContract('stack-reap.json');
    expect(keysOf(reap)).toEqual(keysOf(contract));
    expect(reap.reaped.map((x: { instance: string }) => x.instance)).toEqual(['unit-d-branch']);
    expect(keysOf(reap.reaped[0])).toEqual(keysOf(contract.reaped[0]));
    expect(reap.reaped[0]).toMatchObject({ slot: 1, reason: 'start-died' });

    const r = await up('unit-d-branch', copyA, { stateDir: stateD });
    expect(r.code, r.stderr).toBe(0);
    expect(JSON.parse(r.stdout)).toMatchObject({ state: 'running', slot: 1 });
    expect(alive(dbPid)).toBe(false);
    expect(leaseOf('unit-d-branch')?.pids?.db).not.toBe(dbPid);
  });

  it('a restart that fails is RESTART_FAILED, prints no secret, and status shows the service down', async () => {
    // api's health check prints the secret and fails
    const r = await cli(
      ['stack', 'restart', '--instance', 'unit-b-branch', '--service', 'api', '--json'],
      { cwd: copyB.meta, env: { ...env, FAIL_HEALTH: '1' }, timeoutMs: 60_000 },
    );
    expect(r.code).toBe(1);
    expect(JSON.parse(r.stdout)).toMatchObject({
      code: 'RESTART_FAILED',
      details: { instance: 'unit-b-branch', service: 'api', cause: 'HEALTH_TIMEOUT' },
    });
    expect([r.stdout, r.stderr].map((t) => t.includes('[secret]'))).toEqual([true, true]);
    expect([r.stdout, r.stderr].some((t) => t.includes(SECRET))).toBe(false);
    const s = await cli(['stack', 'status', '--instance', 'unit-b-branch', '--json'], {
      cwd: copyB.meta,
    });
    expect(s.code, s.stderr).toBe(0);
    const v = JSON.parse(s.stdout).instances[0];
    expect(v.services.map((x: { name: string; healthy: boolean }) => [x.name, x.healthy])).toEqual([
      ['db', true],
      ['api', false],
      ['web', true],
    ]);
    expect(v.message).toBe(
      'unit-b-branch runs on slot 2: db 47702, api 47802, web 47902. Not healthy: api.',
    );
  });

  it('reap stops nothing that is not idle, and keeps the slot records', async () => {
    const dry = await cli(['stack', 'reap', '--dry-run', '--json'], { cwd: copyB.meta });
    expect(dry.code, dry.stderr).toBe(0);
    expect(JSON.parse(dry.stdout)).toEqual({
      reaped: [],
      dryRun: true,
      message: 'No instance was idle.',
    });
    const r = await cli(['stack', 'reap', '--json'], { cwd: copyB.meta });
    expect(r.code, r.stderr).toBe(0);
    expect(JSON.parse(r.stdout)).toEqual({
      reaped: [],
      dryRun: false,
      message: 'No instance was idle.',
    });
    expect(leaseOf('unit-b-branch')?.instance?.state).toBe('running');
    const reg = JSON.parse(readFileSync(registryFile(home), 'utf8')) as RegistryFile;
    expect(reg.slotsUsed?.find((u) => u.slot === 2)?.by).toBe('instance:unit-b-branch');
  });

  it('down without --purge stops it and leaves its data: purged is null', async () => {
    const d = await cli(['stack', 'down', '--instance', 'unit-b-branch', '--json'], {
      cwd: copyB.meta,
    });
    expect(d.code, d.stderr).toBe(0);
    expect(keysOf(JSON.parse(d.stdout))).toEqual(keysOf(readContract('stack-down.json')));
    expect(JSON.parse(d.stdout)).toEqual({
      instance: 'unit-b-branch',
      stopped: true,
      slot: 2,
      purged: null,
      purgeSkipped: null,
      message: 'unit-b-branch stopped; slot 2 is free.',
    });
    expect(readFileSync(join(PROOF_DIR, 'purged'), 'utf8')).toBe('shop-e2e-s1\n');
    expect(await answers('http://127.0.0.1:47902/')).toBe(false);
  });

  it('no call printed the secret', () => {
    expect(allOutput.length).toBeGreaterThan(0);
    expect(allOutput.some((t) => t.includes(SECRET))).toBe(false);
  });
});
