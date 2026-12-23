import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  currentOwner,
  exitCodeFor,
  type InstanceInfo,
  type Lease,
  type Manifest,
  pidSignature,
  portsForSlot,
  Registry,
  registryFile,
  serviceModes,
  slotVars,
  toErrorBody,
  validateManifest,
  WorkkitError,
} from '../core/index.js';
import {
  addCopy,
  gitIn,
  makeStackFixture as makeFixture,
  type StackFixture,
  stackManifest,
  unitCopies,
} from '../core/testing/index.js';
import { buildCtx } from './context.js';
import type { Ctx, PortProbe, PrittyClient, ServiceRunner, StorybrokrClient } from './effort.js';
import { instanceEnv, ownerGone, purgeSlot, stopInstance, thisProcess } from './instances.js';
import {
  describeStack,
  missingSecrets,
  parseReposArg,
  resolveStackFolders,
  type StackUpOptions,
  stackDown,
  stackReap,
  stackRestart,
  stackStatus,
  stackTouch,
  stackUp,
} from './stack.js';

const refusal = (fn: () => unknown): WorkkitError => {
  try {
    fn();
  } catch (err) {
    expect(err).toBeInstanceOf(WorkkitError);
    return err as WorkkitError;
  }
  throw new Error('expected a refusal');
};

/** The refusal a promise settles with; a promise that resolves fails the test. */
const rejection = async (p: Promise<unknown>): Promise<WorkkitError> => {
  try {
    await p;
  } catch (err) {
    expect(err).toBeInstanceOf(WorkkitError);
    return err as WorkkitError;
  }
  throw new Error('expected a refusal');
};

const fixtures: StackFixture[] = [];
const homes: string[] = [];
const makeStackFixture = (manifest?: object): StackFixture => {
  const f = makeFixture(manifest);
  fixtures.push(f);
  return f;
};
const savedHome = process.env.HELMSMITH_HOME;

afterEach(() => {
  if (savedHome === undefined) delete process.env.HELMSMITH_HOME;
  else process.env.HELMSMITH_HOME = savedHome;
  for (const f of fixtures.splice(0)) f.cleanup();
  for (const h of homes.splice(0)) rmSync(h, { recursive: true, force: true });
});

interface FakeStackRunner extends ServiceRunner {
  /** each started service's folder, as `cwdFor` gave it */
  cwds: Record<string, string>;
  /** the last start's environment */
  env: NodeJS.ProcessEnv;
  logDirs: string[];
  /** the `onlyServices` of the last start */
  onlyServices?: string[];
  /** the pids of each stop, as they were when it was called */
  stopped: Record<string, number>[];
  /** each stopped service's folder, as the stop's `cwdFor` gave it */
  stopCwds: Record<string, string>;
  /** each stop's `skipStopCommands`: true when it only signals its pids */
  signalOnly: boolean[];
  /** when set, a stop runs each service's stop command (sh, in its folder, with the stop's env) as the real runner does */
  runStopCommands?: boolean;
  /** thrown by every stop when set, after it is recorded */
  stopFails?: Error;
  /** services spawned so far, over every start */
  spawned: number;
  /** thrown after spawning `failAt`, or before the first spawn when `failAt` is unset */
  failWith?: Error;
  failAt?: string;
  /** called after each service's `onService` and `onSpawn` */
  onStart?: () => void | Promise<void>;
  /** called between a service's `onService` and its spawn */
  beforeSpawn?: (service: string) => void | Promise<void>;
  /** called after each stop is recorded */
  afterStop?: () => void | Promise<void>;
}

/** A runner that spawns nothing: each service "runs" as this process, signature 'sig'. */
const fakeStackRunner = (): FakeStackRunner => {
  const r: FakeStackRunner = {
    cwds: {},
    env: {},
    logDirs: [],
    stopped: [],
    stopCwds: {},
    signalOnly: [],
    spawned: 0,
    start: async (a) => {
      r.env = a.env;
      r.logDirs.push(a.logDir);
      r.onlyServices = a.onlyServices;
      const names = Object.entries(a.m.services)
        .filter(([name, spec]) =>
          a.onlyServices
            ? a.onlyServices.includes(name)
            : serviceModes(name, spec).includes(a.mode ?? 'fullstack'),
        )
        .map(([name]) => name);
      if (r.failWith && r.failAt === undefined) throw r.failWith;
      const pids: Record<string, number> = {};
      const signatures: Record<string, string> = {};
      for (const name of names) {
        r.cwds[name] = a.cwdFor?.(name) ?? a.cwd;
        a.onService?.(name);
        await r.beforeSpawn?.(name);
        r.spawned++;
        pids[name] = process.pid;
        signatures[name] = 'sig';
        a.onSpawn?.(name, process.pid, 'sig');
        await r.onStart?.();
        if (r.failWith && r.failAt === name) throw r.failWith;
      }
      return { pids, signatures };
    },
    stop: async (o) => {
      r.stopped.push({ ...o.pids });
      r.signalOnly.push(o.skipStopCommands === true);
      for (const name of Object.keys(o.pids)) r.stopCwds[name] = o.cwdFor?.(name) ?? o.cwd;
      if (r.runStopCommands && !o.skipStopCommands)
        for (const name of Object.keys(o.pids))
          spawnSync('sh', ['-c', o.m.services[name].stop], {
            cwd: o.cwdFor?.(name) ?? o.cwd,
            env: o.env,
          });
      await r.afterStop?.();
      if (r.stopFails) throw r.stopFails;
    },
  };
  return r;
};

interface FakePorts extends PortProbe {
  /** the ports something holds: busy, and answering */
  held: Set<number>;
}

/**
 * Ports as the test says they are, never the machine's: a slot's ports (47401 and on) are
 * real ones that another run, another program, or on Linux an outgoing connection's ephemeral
 * port (32768-60999) may hold, which handed out slot 3 where slot 2 was meant. `effort.test.ts`
 * proves the machine's own probe.
 */
const fakePorts = (): FakePorts => {
  const held = new Set<number>();
  return {
    held,
    busy: async (ports) =>
      Object.entries(ports)
        .filter(([, port]) => held.has(port))
        .map(([service, port]) => `${service}=${port}`),
    answers: async (ports) => Object.values(ports ?? {}).some((port) => held.has(port)),
  };
};

/** `effort.test.ts`'s context shape over a stack fixture: its own home, the main checkout's manifest. */
const stackCtx = (
  f: StackFixture,
  runner: FakeStackRunner = fakeStackRunner(),
): Ctx & { runner: FakeStackRunner; ports: FakePorts } => {
  const home = mkdtempSync(join(tmpdir(), 'wk-stack-home-'));
  homes.push(home);
  const repoRoot = realpathSync(f.meta);
  const manifest = validateManifest(
    JSON.parse(readFileSync(join(f.meta, 'helmsmith.config.json'), 'utf8')),
  );
  const registry = Registry.open(home);
  registry.upsertProject(manifest.project, { root: repoRoot, ranges: {} });
  return {
    home,
    repoRoot,
    manifest,
    registry,
    owner: currentOwner({ WORK_SESSION: 's1' }),
    runner,
    ports: fakePorts(),
    storybrokr: {} as StorybrokrClient,
    pritty: {} as PrittyClient,
    log: () => {},
  };
};

/** Stops an instance and releases its lease. */
const stopAndRelease = async (c: Ctx, name: string): Promise<void> => {
  const lease = c.registry.instanceLease(c.manifest.project, name);
  if (!lease) return;
  await stopInstance(c, lease, instanceEnv(c.manifest, lease, process.env));
  c.registry.release(lease.id);
};

const mapValues = <T, U>(o: Record<string, T>, fn: (v: T) => U): Record<string, U> =>
  Object.fromEntries(Object.entries(o).map(([k, v]) => [k, fn(v)]));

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

describe('ownerGone: the one rule for a command that is gone', () => {
  const past = '2000-01-01T00:00:00.000Z';
  const future = '2999-01-01T00:00:00.000Z';
  const live = () => ({ pid: process.pid, started: pidSignature(process.pid) });

  it('a dead pid is gone at once, whatever the expiry', () => {
    expect(ownerGone({ pid: 2_147_483_646, started: 'x' }, future)).toBe(true);
  });

  it('a live pid with its own start time is never gone, even past the expiry', () => {
    expect(ownerGone(live(), past)).toBe(false);
  });

  it('a live pid whose start time reads differently is gone only past the expiry', () => {
    const stepped = { pid: process.pid, started: 'read before a clock step' };
    expect(ownerGone(stepped, future)).toBe(false);
    expect(ownerGone(stepped, past)).toBe(true);
    // `at` decides the expiry
    expect(ownerGone(stepped, '2026-12-01T10:00:00.000Z', new Date('2026-12-01T11:00:00Z'))).toBe(
      true,
    );
  });

  it('a start time recorded empty is no proof it is gone', () => {
    expect(ownerGone({ pid: process.pid, started: '' }, past)).toBe(false);
  });
});

describe('stackUp', () => {
  let f: StackFixture;
  let runner: FakeStackRunner;
  let ctx: Ctx & { runner: FakeStackRunner; ports: FakePorts };
  let m: Manifest;
  let copies: ReturnType<typeof unitCopies>;
  let repos: Record<string, string>;
  let upA: StackUpOptions & { stateDir: string };
  let upB: StackUpOptions & { stateDir: string };
  let infoA: InstanceInfo;

  const setUp = (manifest?: object) => {
    f = makeStackFixture(manifest);
    runner = fakeStackRunner();
    ctx = stackCtx(f, runner);
    m = ctx.manifest;
    copies = unitCopies(f, 'unit-a');
    repos = copies.repos;
    const b = unitCopies(f, 'unit-b');
    upA = {
      cwd: copies.meta,
      instance: 'unit-a-branch',
      repos,
      stateDir: copies.stateDir,
      idleHours: 2,
    };
    upB = {
      cwd: b.meta,
      instance: 'unit-b-branch',
      repos: b.repos,
      stateDir: b.stateDir,
      idleHours: 2,
    };
    infoA = {
      name: 'unit-a-branch',
      root: realpathSync(copies.meta),
      repos: { api: realpathSync(copies.api), web: realpathSync(copies.web) },
      stateDir: copies.stateDir,
      state: 'running',
      step: null,
      idleHours: 2,
    };
  };
  beforeEach(() => setUp());

  /** The instance's lease; a missing one fails the test. */
  const leaseOf = (name: string): Lease => {
    const l = ctx.registry.instanceLease('shop', name);
    if (!l) throw new Error(`no lease for ${name}`);
    return l;
  };

  it('up leases a slot, writes its state outside every copy, runs each service in its repository', async () => {
    const v = await stackUp(ctx, { ...upA });
    expect(v).toMatchObject({
      state: 'running',
      step: null,
      slot: 1,
      idleHours: 2,
      message: 'unit-a-branch runs on slot 1: db 47401, api 47501, web 47601.',
    });
    expect(v.services.map((s) => s.healthy)).toEqual([true, true, true]);
    expect(runner.cwds).toEqual({
      db: realpathSync(copies.api),
      api: realpathSync(copies.api),
      web: realpathSync(copies.web),
    });
    expect(readFileSync(join(upA.stateDir, '.slot'), 'utf8')).toBe('1\n');
    expect(v.envFile).toBe(join(upA.stateDir, '.env.slot'));
    const envLines = readFileSync(v.envFile, 'utf8').split('\n');
    expect(envLines).toEqual(
      expect.arrayContaining([
        'SLOT=1',
        `LOG_DIR=${join(upA.stateDir, 'logs')}`,
        'PORT_DB=47401',
        'PORT_API=47501',
        'PORT_WEB=47601',
      ]),
    );
    expect(runner.logDirs).toEqual([join(upA.stateDir, 'logs')]);
    expect(runner.env.REPO_API).toBe(realpathSync(copies.api));
    expect(runner.env.REPO_WEB).toBe(realpathSync(copies.web));
    expect(runner.env.WORKTREE).toBe(realpathSync(copies.meta));
    expect(leaseOf('unit-a-branch').pids).toEqual({
      db: process.pid,
      api: process.pid,
      web: process.pid,
    });
    for (const c of [copies.meta, copies.api, copies.web])
      expect(gitIn(c, 'status', '--porcelain')).toBe('');
  });

  it("the manifest of the main checkout is read, never the copy's", async () => {
    // the copy's manifest: another project and other bases, uncommitted
    writeFileSync(
      join(copies.meta, 'helmsmith.config.json'),
      JSON.stringify({
        ...stackManifest,
        project: 'evil',
        ports: { services: { db: { base: 1100 }, api: { base: 1200 }, web: { base: 1300 } } },
      }),
    );
    // the real context builder, from the copy (its home is the scratch HELMSMITH_HOME), with the
    // fake runner and ports
    const built = {
      ...(await buildCtx({ cwd: copies.meta, quiet: true })),
      runner,
      ports: fakePorts(),
    };
    const v = await stackUp(built, { cwd: copies.meta, instance: 'unit-a-branch', repos });
    expect(v.project).toBe('shop');
    expect(v.services.find((s) => s.name === 'web')?.port).toBe(47601);
    await stopAndRelease(built, 'unit-a-branch');
  });

  it('two instances take two slots; a second up of a starting instance returns it and leases nothing', async () => {
    const a = await stackUp(ctx, { ...upA });
    const b = await stackUp(ctx, { ...upB });
    expect([a.slot, b.slot]).toEqual([1, 2]);
    // a start in progress: a lease left `starting` by a live process (this one)
    ctx.registry.patchInstance(leaseOf('unit-b-branch').id, {
      state: 'starting',
      step: 'Starting api',
    });
    const again = await stackUp(ctx, { ...upB });
    expect(again).toMatchObject({
      state: 'starting',
      step: 'Starting api',
      slot: 2,
      message: 'unit-b-branch is starting on slot 2: Starting api.',
    });
    expect(ctx.registry.instanceLeases('shop')).toHaveLength(2);
  });

  it('up skips a slot whose ports something else holds, and says which', async () => {
    const lines: string[] = [];
    ctx.log = (line) => lines.push(line);
    ctx.ports.held.add(47501);
    const a = await stackUp(ctx, { ...upA });
    expect(a.slot).toBe(2);
    expect(lines).toContain('slot 1: api=47501 already in use');
    // the skipped slot was released: once its port is free, the next up takes it
    ctx.ports.held.clear();
    const b = await stackUp(ctx, { ...upB });
    expect(b.slot).toBe(1);
  });

  it('a second up of a running instance returns it, touched, from the folders it was started with', async () => {
    await stackUp(ctx, { ...upA });
    const before = leaseOf('unit-a-branch');
    const again = await stackUp(ctx, { ...upA, repos: upB.repos });
    expect(again).toMatchObject({
      state: 'running',
      slot: 1,
      repos: infoA.repos,
      message: 'unit-a-branch is already running on slot 1, from the folders it was started with.',
    });
    expect(Date.parse(again.touchedAt)).toBeGreaterThanOrEqual(Date.parse(before.touched));
    expect(runner.logDirs).toHaveLength(1);
  });

  it('a start whose process died is cleared by the next up', async () => {
    const dead = 2_147_483_646;
    const { lease } = ctx.registry.allocateInstance(
      'shop',
      m,
      { session: 's', pid: dead },
      { ...infoA, state: 'starting', step: 'Starting api' },
    );
    // what the killed start had spawned before it died
    ctx.registry.patchLease(lease.id, { pids: { db: 4242 }, signatures: { db: 'dead-sig' } });
    const v = await stackUp(ctx, { ...upA });
    expect(v.state).toBe('running');
    expect(runner.stopped[0]).toEqual({ db: 4242 });
    expect(runner.stopCwds.db).toBe(infoA.repos.api);
    expect(ctx.registry.instanceLeases('shop')).toHaveLength(1);
  });

  it("stopInstance runs a stop in the root when the instance has no folder for the service's repository", async () => {
    // a lease from before the main manifest moved `web` into a repository the instance never had
    const { lease } = ctx.registry.allocateInstance('shop', m, ctx.owner, {
      ...infoA,
      repos: { api: infoA.repos.api },
    });
    ctx.registry.patchLease(lease.id, { pids: { web: 4242 }, signatures: { web: 'sig' } });
    await stopAndRelease(ctx, 'unit-a-branch');
    expect(runner.stopped).toEqual([{ web: 4242 }]);
    expect(runner.stopCwds.web).toBe(infoA.root);
  });

  it('refresh entries run in their own repository, stamped apart even with the same `when`', async () => {
    setUp({
      ...stackManifest,
      refresh: [
        {
          repo: 'api',
          when: 'lock.json',
          run: 'echo api >> "$LOG_DIR/refreshed"; pwd > "$LOG_DIR/api-at"',
        },
        { repo: 'api', when: 'lock.json', run: 'echo api2 >> "$LOG_DIR/refreshed"' },
        {
          repo: 'web',
          when: 'lock.json',
          run: 'echo web >> "$LOG_DIR/refreshed"; pwd > "$LOG_DIR/web-at"',
        },
      ],
    });
    await stackUp(ctx, { ...upA });
    const logs = join(upA.stateDir, 'logs');
    expect(readFileSync(join(logs, 'refreshed'), 'utf8')).toBe('api\napi2\nweb\n');
    expect(realpathSync(readFileSync(join(logs, 'api-at'), 'utf8').trim())).toBe(
      realpathSync(copies.api),
    );
    expect(realpathSync(readFileSync(join(logs, 'web-at'), 'utf8').trim())).toBe(
      realpathSync(copies.web),
    );
    expect(existsSync(join(upA.stateDir, 'refresh-stamps', 'api.json'))).toBe(true);
    expect(existsSync(join(upA.stateDir, 'refresh-stamps', 'web.json'))).toBe(true);
    await stopAndRelease(ctx, 'unit-a-branch');
    await stackUp(ctx, { ...upA }); // unchanged lock files: nothing runs again
    expect(readFileSync(join(logs, 'refreshed'), 'utf8')).toBe('api\napi2\nweb\n');
  });

  it('a one-repository stack (no stack section) runs every service in the root', async () => {
    const one = makeStackFixture({
      ...stackManifest,
      stack: undefined,
      services: mapValues(stackManifest.services, ({ repo: _repo, ...s }) => s),
    });
    const c = stackCtx(one);
    const v = await stackUp(c, { cwd: one.meta, instance: 'solo' });
    expect(Object.values(c.runner.cwds)).toEqual([
      realpathSync(one.meta),
      realpathSync(one.meta),
      realpathSync(one.meta),
    ]);
    expect(v.stateDir).toBe(join(c.home, 'instances', 'shop', 'solo')); // the default state folder
    expect(v.idleHours).toBe(c.manifest.expiry.slotHours);
  });

  it('NO_FREE_SLOT once every unreserved slot is held (count 4, reserved 0)', async () => {
    for (const name of ['i1', 'i2', 'i3'])
      await stackUp(ctx, { ...upA, instance: name, stateDir: join(f.dir, name) });
    const err = await rejection(
      stackUp(ctx, { ...upA, instance: 'i4', stateDir: join(f.dir, 'i4') }),
    );
    expect([err.code, exitCodeFor(err.code)]).toEqual(['NO_FREE_SLOT', 2]);
    expect(err.message).toContain('`work status` lists the efforts and instances holding them');
  });

  it('idle hours take a decimal: half an hour', async () => {
    const v = await stackUp(ctx, { ...upA, idleHours: 0.5 });
    expect(Date.parse(v.expiresAt) - Date.parse(v.touchedAt)).toBe(30 * 60_000);
  });

  it('a lease released part way through a start (a down meanwhile) stops what had spawned', async () => {
    runner.onStart = () => {
      if (runner.spawned === 1) ctx.registry.release(leaseOf('unit-a-branch').id);
    };
    const err = await rejection(stackUp(ctx, { ...upA }));
    expect([err.code, exitCodeFor(err.code)]).toEqual(['INSTANCE_STOPPING', 2]);
    // the one spawned before the release; nothing spawned after it
    expect(runner.stopped.flatMap((p) => Object.keys(p)).sort()).toEqual(['db']);
    expect(runner.spawned).toBe(1);
    expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
  });

  it('a pid whose lease record refuses is still stopped', async () => {
    const patchInstanceIf = ctx.registry.patchInstanceIf.bind(ctx.registry);
    ctx.registry.patchInstanceIf = (id, holds, patch) => {
      if (patch.pids?.api !== undefined) throw new WorkkitError('INTERNAL', 'the write broke');
      return patchInstanceIf(id, holds, patch);
    };
    await rejection(stackUp(ctx, { ...upA }));
    expect(runner.stopped.flatMap((p) => Object.keys(p)).sort()).toEqual(['api', 'db']);
    expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
  });

  it('refusals: an absent repository, a bad name, a state folder inside a copy, idle hours out of range', async () => {
    const gone = join(f.dir, 'gone');
    const missing = await rejection(stackUp(ctx, { ...upA, repos: { ...repos, web: gone } }));
    expect([missing.code, exitCodeFor(missing.code)]).toEqual(['REPO_MISSING', 2]);
    expect(missing.message).toBe(
      `the stack needs repository "web" (shop-web) at ${gone}, and there is no folder there`,
    );
    expect(missing.details).toEqual({ key: 'web', name: 'shop-web', folder: gone });
    const badName = await rejection(stackUp(ctx, { ...upA, instance: '../x' }));
    expect(badName.code).toBe('USAGE');
    expect(badName.message).toBe(
      '"../x" is not an instance name: letters, digits, ".", "_", "-", at most 64',
    );
    const inside = await rejection(stackUp(ctx, { ...upA, stateDir: join(copies.api, 'state') }));
    expect(inside.code).toBe('USAGE');
    expect(inside.message).toBe(
      `--state-dir ${join(copies.api, 'state')} is inside ${realpathSync(copies.api)}; an instance writes nothing into a repository's folder`,
    );
    expect((await rejection(stackUp(ctx, { ...upA, stateDir: 'rel/state' }))).code).toBe('USAGE');
    expect((await rejection(stackUp(ctx, { ...upA, stateDir: copies.meta }))).code).toBe('USAGE');
    expect((await rejection(stackUp(ctx, { ...upA, idleHours: 0 }))).code).toBe('USAGE');
    expect((await rejection(stackUp(ctx, { ...upA, idleHours: 168.5 }))).code).toBe('USAGE');
    expect(existsSync(join(copies.api, 'state'))).toBe(false);
    expect(existsSync(upA.stateDir)).toBe(false);
    expect(ctx.registry.instanceLeases('shop')).toEqual([]);
  });

  it('a failed start releases its slot and keeps no instance', async () => {
    runner.failWith = new WorkkitError(
      'HEALTH_TIMEOUT',
      'service "api" was not healthy within 1 s (last probe: no output)',
    );
    expect((await rejection(stackUp(ctx, { ...upA }))).code).toBe('HEALTH_TIMEOUT');
    expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
  });

  it('a failed start after a spawn stops what it spawned', async () => {
    runner.failWith = new WorkkitError('HEALTH_TIMEOUT', 'service "api" was not healthy');
    runner.failAt = 'api';
    await rejection(stackUp(ctx, { ...upA }));
    expect(runner.stopped.flatMap((p) => Object.keys(p)).sort()).toEqual(['api', 'db']);
    expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
  });

  it('a signal mid-start spawns nothing more, stops what had spawned and exits 130', async () => {
    const exit = vi.spyOn(process, 'exit').mockImplementation((() => undefined) as never);
    try {
      runner.onStart = () => {
        if (runner.spawned !== 1) return;
        // a caller's time-out lands while db's health wait sleeps; the runner then moves on to api
        const onSignal = process.listeners('SIGTERM').at(-1) as () => void;
        onSignal();
      };
      const err = await rejection(stackUp(ctx, { ...upA }));
      expect(err.code).toBe('SERVICE_FAILED');
      expect(err.message).toBe(
        'service "api" was not started: the start of unit-a-branch was interrupted',
      );
      expect(runner.spawned).toBe(1);
      expect(runner.stopped).toEqual([{ db: process.pid }]);
      await vi.waitFor(() => expect(exit).toHaveBeenCalledWith(130));
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    } finally {
      exit.mockRestore();
    }
  });

  it('a stop that fails keeps the lease and its pids, and says so', async () => {
    const logs: string[] = [];
    ctx.log = (line) => logs.push(line);
    runner.failWith = new WorkkitError('HEALTH_TIMEOUT', 'service "api" was not healthy');
    runner.failAt = 'api';
    runner.stopFails = new Error('the stop broke');
    expect((await rejection(stackUp(ctx, { ...upA }))).code).toBe('HEALTH_TIMEOUT');
    const kept = leaseOf('unit-a-branch');
    expect(kept.pids).toEqual({ db: process.pid, api: process.pid });
    expect(kept.instance?.state).toBe('starting');
    expect(logs).toContain(
      'could not stop what unit-a-branch had started (the stop broke); its lease is kept, so the next up or a reap can stop it',
    );
  });

  it('a state folder given with ".." is used resolved', async () => {
    const given = `${f.dir}/unit-a/stack/x/../branch`;
    const v = await stackUp(ctx, { ...upA, stateDir: given });
    expect(v.stateDir).toBe(upA.stateDir);
    expect(readFileSync(join(upA.stateDir, '.slot'), 'utf8')).toBe('1\n');
    expect(existsSync(join(f.dir, 'unit-a', 'stack', 'x'))).toBe(false);
  });

  it('a failing refresh command releases the slot and starts nothing', async () => {
    setUp({ ...stackManifest, refresh: [{ repo: 'api', always: true, run: 'exit 3' }] });
    expect((await rejection(stackUp(ctx, { ...upA }))).code).toBe('INTERNAL');
    expect(runner.logDirs).toEqual([]);
    expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
  });

  it('the steps are persisted while it starts', async () => {
    const steps: (string | null)[] = [];
    runner.onStart = () => steps.push(leaseOf('unit-a-branch').instance?.step ?? null);
    await stackUp(ctx, { ...upA });
    expect(steps).toEqual(['Starting db', 'Starting api', 'Starting web']);
  });

  /** The stack fixture with a `purge` on the services given. */
  const withPurge = (purges: Record<string, string>) => ({
    ...stackManifest,
    services: Object.fromEntries(
      Object.entries(stackManifest.services).map(([name, s]) => [
        name,
        purges[name] === undefined ? s : { ...s, purge: purges[name] },
      ]),
    ),
  });

  it('up purges a slot whose last holder was someone else, and only then', async () => {
    setUp(withPurge({ db: 'echo "$COMPOSE_PROJECT_NAME $SLOT" >> "$PURGE_LOG"' }));
    const purgeLog = join(f.dir, 'purge.log');
    const steps: (string | null)[] = [];
    const patchInstanceIf = ctx.registry.patchInstanceIf.bind(ctx.registry);
    ctx.registry.patchInstanceIf = (id, holds, patch) => {
      if (patch.instance?.step) steps.push(patch.instance.step);
      return patchInstanceIf(id, holds, patch);
    };
    ctx.registry.recordSlotUse({ project: 'shop', slot: 1, by: 'eff_old', at: 'T' });
    const v = await stackUp(ctx, { ...upA, env: { ...process.env, PURGE_LOG: purgeLog } });
    expect(readFileSync(purgeLog, 'utf8')).toBe('shop-s1 1\n');
    expect(steps[0]).toBe('Clearing slot 1');
    expect(runner.env.COMPOSE_PROJECT_NAME).toBe('shop-s1');
    expect(ctx.registry.slotUse('shop', 1)).toMatchObject({
      by: 'instance:unit-a-branch',
      root: v.root,
      repos: v.repos,
    });
    await stopAndRelease(ctx, 'unit-a-branch');
    // itself last: no purge
    await stackUp(ctx, { ...upA, env: { ...process.env, PURGE_LOG: purgeLog } });
    expect(readFileSync(purgeLog, 'utf8')).toBe('shop-s1 1\n');
  });

  it('two live instances are two Compose projects', async () => {
    await stackUp(ctx, { ...upA });
    expect(runner.env.COMPOSE_PROJECT_NAME).toBe('shop-s1');
    await stackUp(ctx, { ...upB });
    expect(runner.env.COMPOSE_PROJECT_NAME).toBe('shop-s2');
    // both still run: each one's lease, slot and variables are its own
    const leases = ctx.registry.instanceLeases('shop');
    expect(leases.map((l) => instanceEnv(m, l, {}).COMPOSE_PROJECT_NAME).sort()).toEqual([
      'shop-s1',
      'shop-s2',
    ]);
  });

  it('a slot never used before is not purged', async () => {
    setUp(withPurge({ db: 'echo "$COMPOSE_PROJECT_NAME $SLOT" >> "$PURGE_LOG"' }));
    const purgeLog = join(f.dir, 'purge.log');
    await stackUp(ctx, { ...upA, env: { ...process.env, PURGE_LOG: purgeLog } });
    expect(existsSync(purgeLog)).toBe(false);
    expect(ctx.registry.slotUse('shop', 1)).toMatchObject({ by: 'instance:unit-a-branch' });
  });

  it('a failing purge fails the up: the slot is released, its record kept, nothing started', async () => {
    setUp(withPurge({ db: 'exit 4' }));
    ctx.registry.recordSlotUse({ project: 'shop', slot: 1, by: 'eff_old', at: 'T' });
    expect((await rejection(stackUp(ctx, { ...upA }))).code).toBe('INTERNAL');
    expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    expect(ctx.registry.slotUse('shop', 1)).toEqual({
      project: 'shop',
      slot: 1,
      by: 'eff_old',
      at: 'T',
    });
    expect(runner.logDirs).toEqual([]);
  });

  it("a down between two of an up's purges: no purge after it, the slot's next holder keeps its record", async () => {
    setUp(withPurge({ db: 'echo db >> "$PURGE_LOG"', web: 'echo web >> "$PURGE_LOG"' }));
    const purgeLog = join(f.dir, 'purge.log');
    ctx.registry.recordSlotUse({ project: 'shop', slot: 1, by: 'eff_old', at: 'T' });
    const released: string[] = [];
    const release = ctx.registry.release.bind(ctx.registry);
    ctx.registry.release = (id) => {
      released.push(id);
      release(id);
    };
    const releaseIf = ctx.registry.releaseInstanceIf.bind(ctx.registry);
    ctx.registry.releaseInstanceIf = (id, holds, ...rest) => {
      const done = releaseIf(id, holds, ...rest);
      if (done) released.push(id);
      return done;
    };
    let id = '';
    // a down in another process lands once web is purged: it takes the instance and frees the
    // slot, and an effort takes the slot and records its use
    ctx.log = (line) => {
      if (id !== '' || line !== 'slot 1: purging web') return;
      id = leaseOf('unit-a-branch').id;
      ctx.registry.patchInstance(id, {
        state: 'stopping',
        step: 'Stopping',
        stepBy: { pid: process.pid, started: 'another down' },
      });
      ctx.registry.release(id);
      const next = ctx.registry.allocateSlot('shop', m, ctx.owner, 'eff_new');
      ctx.registry.recordSlotUse({
        project: 'shop',
        slot: next.value as number,
        by: 'eff_new',
        at: 'U',
      });
    };
    const err = await rejection(
      stackUp(ctx, { ...upA, env: { ...process.env, PURGE_LOG: purgeLog } }),
    );
    expect(err.code).toBe('INSTANCE_STOPPING');
    expect(readFileSync(purgeLog, 'utf8')).toBe('web\n');
    expect(ctx.registry.slotUse('shop', 1)).toEqual({
      project: 'shop',
      slot: 1,
      by: 'eff_new',
      at: 'U',
    });
    expect(ctx.registry.leases({ project: 'shop' }).map((l) => [l.effort, l.value])).toEqual([
      ['eff_new', 1],
    ]);
    expect(released.filter((x) => x === id)).toHaveLength(1);
    expect(runner.logDirs).toEqual([]);
  });

  it("a down during an up's last purge: the up records nothing, and the next holder keeps its record", async () => {
    setUp(withPurge({ db: 'echo db >> "$PURGE_LOG"', web: 'echo web >> "$PURGE_LOG"' }));
    const purgeLog = join(f.dir, 'purge.log');
    ctx.registry.recordSlotUse({ project: 'shop', slot: 1, by: 'eff_old', at: 'T' });
    const released: string[] = [];
    const releaseIf = ctx.registry.releaseInstanceIf.bind(ctx.registry);
    ctx.registry.releaseInstanceIf = (id, holds, ...rest) => {
      const done = releaseIf(id, holds, ...rest);
      if (done) released.push(id);
      return done;
    };
    let id = '';
    // a down in another process lands as db, the last purge, runs: it frees the slot, and an
    // effort takes it and records its use
    ctx.log = (line) => {
      if (id !== '' || line !== 'slot 1: purging db') return;
      id = leaseOf('unit-a-branch').id;
      ctx.registry.patchInstance(id, {
        state: 'stopping',
        step: 'Stopping',
        stepBy: { pid: process.pid, started: 'another down' },
      });
      ctx.registry.release(id);
      released.push(id);
      const next = ctx.registry.allocateSlot('shop', m, ctx.owner, 'eff_new');
      ctx.registry.recordSlotUse({
        project: 'shop',
        slot: next.value as number,
        by: 'eff_new',
        at: 'U',
      });
    };
    const err = await rejection(
      stackUp(ctx, { ...upA, env: { ...process.env, PURGE_LOG: purgeLog } }),
    );
    expect(err.code).toBe('INSTANCE_STOPPING');
    expect(readFileSync(purgeLog, 'utf8')).toBe('web\ndb\n');
    expect(ctx.registry.slotUse('shop', 1)).toEqual({
      project: 'shop',
      slot: 1,
      by: 'eff_new',
      at: 'U',
    });
    expect(released.filter((x) => x === id)).toHaveLength(1);
    expect(runner.logDirs).toEqual([]);
  });

  it("a down while up finds the slot's ports busy: the up leaves the lease to the down and fails INSTANCE_STOPPING", async () => {
    const allocate = ctx.registry.allocateInstance.bind(ctx.registry);
    // a down in another process takes the fresh lease while the up checks its ports
    ctx.registry.allocateInstance = (...args) => {
      const r = allocate(...args);
      if (r.created && r.lease.value === 1)
        ctx.registry.patchInstance(r.lease.id, {
          state: 'stopping',
          step: 'Stopping',
          stepBy: { pid: process.pid, started: 'another down' },
        });
      return r;
    };
    ctx.ports.held.add(47401);
    const err = await rejection(stackUp(ctx, { ...upA }));
    expect([err.code, exitCodeFor(err.code)]).toEqual(['INSTANCE_STOPPING', 2]);
    ctx.ports.held.clear();
    // the lease is the down's: not released, and the up took no other slot
    const leases = ctx.registry.leases({ project: 'shop' });
    expect(leases.map((l) => [l.value, l.instance?.state, l.instance?.stepBy?.started])).toEqual([
      [1, 'stopping', 'another down'],
    ]);
    expect(runner.logDirs).toEqual([]);
  });

  it("purgeSlot runs each service's purge in reverse start order, each in its own folder", () => {
    setUp(
      withPurge({
        db: 'echo "db $COMPOSE_PROJECT_NAME $(pwd)" >> "$PURGE_LOG"',
        web: 'echo "web $COMPOSE_PROJECT_NAME $(pwd)" >> "$PURGE_LOG"',
      }),
    );
    const purgeLog = join(f.dir, 'purge.log');
    const lines: string[] = [];
    const at = { root: infoA.root, repos: infoA.repos };
    const vars = slotVars(m, {
      slot: 2,
      ports: portsForSlot(m, 2),
      worktree: at.root,
      repos: at.repos,
    });
    const purged = purgeSlot(ctx, {
      slot: 2,
      at,
      env: { ...process.env, ...vars, PURGE_LOG: purgeLog },
      log: (line) => lines.push(line),
    });
    expect(purged).toEqual(['web', 'db']);
    const ran = readFileSync(purgeLog, 'utf8')
      .trim()
      .split('\n')
      .map((l) => l.split(' '));
    expect(ran.map(([service, project]) => [service, project])).toEqual([
      ['web', 'shop-s2'],
      ['db', 'shop-s2'],
    ]);
    expect(realpathSync(ran[0][2])).toBe(infoA.repos.web);
    expect(realpathSync(ran[1][2])).toBe(infoA.repos.api);
    expect(lines).toContain('$ echo "web $COMPOSE_PROJECT_NAME $(pwd)" >> "$PURGE_LOG"');
  });

  describe('declared secrets', () => {
    // made up: no real secret is ever read by these tests
    const SECRET = 'sk_test_0000mask0000';
    const secretStack = {
      ...stackManifest,
      stack: { ...stackManifest.stack, secrets: ['PAYMENTS_TEST_KEY'] },
      refresh: [{ repo: 'api', always: true, run: 'echo "key is $PAYMENTS_TEST_KEY"' }],
    };
    beforeEach(() => setUp(secretStack));

    it('refuses an up whose declared secret is missing or empty, before any lease, naming it', async () => {
      for (const env of [{}, { PAYMENTS_TEST_KEY: '' }]) {
        const err = await rejection(stackUp(ctx, { ...upA, env }));
        expect(err.code).toBe('SECRET_MISSING');
        expect(err.message).toBe(
          'the stack needs PAYMENTS_TEST_KEY in the environment of `work stack up`; it is missing or empty',
        );
      }
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it("passes the secret to the stack's commands and writes it to no file workbrokr writes", async () => {
      const logged: string[] = [];
      const v = await stackUp(
        { ...ctx, log: (l) => logged.push(l) },
        { ...upA, env: { ...process.env, PAYMENTS_TEST_KEY: SECRET } },
      );
      expect(runner.env.PAYMENTS_TEST_KEY === SECRET).toBe(true); // positive control: it was passed
      const written = [
        v.envFile,
        join(v.stateDir, '.slot'),
        join(v.logDir, 'refresh.log'),
        registryFile(ctx.home),
      ].map((p) => readFileSync(p, 'utf8'));
      expect(written.some((t) => t.includes(SECRET))).toBe(false);
      // `includes`, so a failure never prints the log, which could hold the value
      expect(readFileSync(join(v.logDir, 'refresh.log'), 'utf8').includes('key is [secret]')).toBe(
        true,
      );
      expect([...logged, JSON.stringify(v)].some((t) => t.includes(SECRET))).toBe(false);
    });

    it('masks a failure whose probe printed the secret', async () => {
      runner.failWith = new WorkkitError(
        'HEALTH_TIMEOUT',
        `service "api" was not healthy within 1 s (last probe: ${SECRET})`,
        { service: 'api', last: SECRET },
      );
      const err = await rejection(
        stackUp(ctx, { ...upA, env: { ...process.env, PAYMENTS_TEST_KEY: SECRET } }),
      );
      expect(JSON.stringify(toErrorBody(err)).includes(SECRET)).toBe(false);
      expect(err.message.includes('(last probe: [secret])')).toBe(true);
    });

    it('a value with surrounding whitespace or a CR, printed trimmed, is masked in refresh.log, the log and a HEALTH_TIMEOUT', async () => {
      // each made up; the part every one shares is what a trim leaves of it
      const core = 'abcdefgh-key';
      for (const value of [`${core} `, `${core}\r`, ` ${core}`, `${core}\t\n`]) {
        setUp({
          ...secretStack,
          refresh: [
            {
              repo: 'api',
              always: true,
              run: `printf 'out %s' "$PAYMENTS_TEST_KEY"; printf 'err %s' "$PAYMENTS_TEST_KEY" >&2`,
            },
          ],
        });
        // what the probe keeps of its output: trimmed both ends
        runner.failWith = new WorkkitError(
          'HEALTH_TIMEOUT',
          `service "api" was not healthy within 1 s (last probe: ${value.trim()})`,
          { service: 'api', last: value.trim() },
        );
        const logged: string[] = [];
        const err = await rejection(
          stackUp(
            { ...ctx, log: (l) => logged.push(l) },
            { ...upA, env: { ...process.env, PAYMENTS_TEST_KEY: value } },
          ),
        );
        expect(err.code).toBe('HEALTH_TIMEOUT');
        expect(runner.env.PAYMENTS_TEST_KEY === value).toBe(true); // positive control: it was passed
        const refreshLog = readFileSync(join(upA.stateDir, 'logs', 'refresh.log'), 'utf8');
        expect(['out [secret]', 'err [secret]'].map((t) => refreshLog.includes(t))).toEqual([
          true,
          true,
        ]);
        // a value with a leading space takes the space before it too: "(last probe:[secret])"
        expect(err.message.includes('[secret])')).toBe(true);
        const seen = [refreshLog, ...logged, JSON.stringify(toErrorBody(err))];
        expect(seen.some((t) => t.includes(core))).toBe(false);
      }
    });

    it('a purge command that prints the secret leaves only [secret] in refresh.log', async () => {
      setUp({
        ...withPurge({ db: 'echo "purged with $PAYMENTS_TEST_KEY"' }),
        stack: secretStack.stack,
      });
      ctx.registry.recordSlotUse({ project: 'shop', slot: 1, by: 'eff_old', at: 'T' });
      const v = await stackUp(ctx, {
        ...upA,
        env: { ...process.env, PAYMENTS_TEST_KEY: SECRET },
      });
      const refreshLog = readFileSync(join(v.logDir, 'refresh.log'), 'utf8');
      expect(refreshLog.includes('purged with [secret]')).toBe(true);
      expect(refreshLog.includes(SECRET)).toBe(false);
    });

    it('a refresh that fails after printing the secret leaves it out of refresh.log, the log and the error', async () => {
      setUp({
        ...secretStack,
        refresh: [
          {
            repo: 'api',
            always: true,
            run: 'echo "out $PAYMENTS_TEST_KEY"; echo "err $PAYMENTS_TEST_KEY" >&2; exit 3',
          },
        ],
      });
      const logged: string[] = [];
      const err = await rejection(
        stackUp(
          { ...ctx, log: (l) => logged.push(l) },
          { ...upA, env: { ...process.env, PAYMENTS_TEST_KEY: SECRET } },
        ),
      );
      expect(err.code).toBe('INTERNAL');
      const refreshLog = readFileSync(join(upA.stateDir, 'logs', 'refresh.log'), 'utf8');
      // `includes`, so a failure never prints the log, which could hold the value
      expect(['out [secret]', 'err [secret]'].map((t) => refreshLog.includes(t))).toEqual([
        true,
        true,
      ]);
      const seen = [refreshLog, ...logged, JSON.stringify(toErrorBody(err))];
      expect(seen.some((t) => t.includes(SECRET))).toBe(false);
    });

    it('names every missing secret, in manifest order, after the checks of the call itself', async () => {
      setUp({
        ...secretStack,
        stack: { ...secretStack.stack, secrets: ['B_KEY', 'A_KEY', 'C_KEY'] },
      });
      expect(missingSecrets(m, { A_KEY: 'x', C_KEY: '' })).toEqual(['B_KEY', 'C_KEY']);
      expect(missingSecrets(m, { A_KEY: 'x', B_KEY: 'y', C_KEY: 'z' })).toEqual([]);
      // a wrong command line is refused for that first, before the environment is looked at
      const env = { A_KEY: 'x' };
      const usage = [
        { ...upA, instance: '../x', env },
        { ...upA, idleHours: 0, env },
        { ...upA, stateDir: 'rel/state', env },
        { ...upA, stateDir: join(copies.api, 'state'), env },
        { ...upA, repos: { ...repos, docs: join(f.dir, 'shop-docs') }, env },
      ];
      for (const o of usage) expect((await rejection(stackUp(ctx, o))).code).toBe('USAGE');
      const err = await rejection(stackUp(ctx, { ...upA, env }));
      expect([err.code, exitCodeFor(err.code)]).toEqual(['SECRET_MISSING', 2]);
      expect(err.message).toBe(
        'the stack needs B_KEY, C_KEY in the environment of `work stack up`; they are missing or empty',
      );
      expect(err.details).toEqual({ missing: ['B_KEY', 'C_KEY'] });
      expect(existsSync(upA.stateDir)).toBe(false);
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it('a secret shorter than 8 bytes is passed but not masked', async () => {
      const v = await stackUp(ctx, { ...upA, env: { ...process.env, PAYMENTS_TEST_KEY: 'short' } });
      expect(runner.env.PAYMENTS_TEST_KEY === 'short').toBe(true);
      expect(readFileSync(join(v.logDir, 'refresh.log'), 'utf8').includes('key is short')).toBe(
        true,
      );
    });
  });

  /** Distinct pids, so a stop of one service is told from the others'. */
  const distinctPids = (name: string) =>
    ctx.registry.patchLease(leaseOf(name).id, { pids: { db: 1001, api: 1002, web: 1003 } });

  describe('status, touch, restart and down', () => {
    /** Each step and state an instance is patched with, in order. */
    const recordSteps = (): string[] => {
      const seen: string[] = [];
      const note = (patch: Partial<InstanceInfo>) => {
        const words = [patch.state, patch.step].filter((x) => x !== undefined && x !== null);
        if (words.length > 0) seen.push(words.join(' '));
      };
      const patchInstance = ctx.registry.patchInstance.bind(ctx.registry);
      ctx.registry.patchInstance = (id, patch) => {
        note(patch);
        return patchInstance(id, patch);
      };
      const patchInstanceIf = ctx.registry.patchInstanceIf.bind(ctx.registry);
      ctx.registry.patchInstanceIf = (id, holds, patch) => {
        const l = patchInstanceIf(id, holds, patch);
        if (l) note(patch.instance ?? {});
        return l;
      };
      return seen;
    };
    const notFound = 'no instance "nobody" in shop: `work stack status` lists them';

    it('status probes every instance in its folders with its env: a health that fails is not healthy', async () => {
      // healthy only in a repository's copy (lock.json) with the slot's own Compose project
      const inCopy = 'test -f lock.json && test "$COMPOSE_PROJECT_NAME" = "shop-s$SLOT"';
      setUp({
        ...stackManifest,
        services: {
          db: { ...stackManifest.services.db, health: inCopy },
          api: { ...stackManifest.services.api, health: inCopy },
          web: { ...stackManifest.services.web, health: 'false' },
        },
      });
      await stackUp(ctx, { ...upA });
      await stackUp(ctx, { ...upB });
      const s = await stackStatus(ctx, { probe: true });
      expect(s.project).toBe('shop');
      expect(s.message).toBe('2 instance(s) of shop.');
      expect(s.instances.map((v) => [v.instance, v.services.map((x) => x.healthy)])).toEqual([
        ['unit-a-branch', [true, true, false]],
        ['unit-b-branch', [true, true, false]],
      ]);
      expect(s.instances[1].message).toBe(
        'unit-b-branch runs on slot 2: db 47402, api 47502, web 47602. Not healthy: web.',
      );
      const unprobed = await stackStatus(ctx, { instance: 'unit-a-branch', probe: false });
      expect(unprobed.instances.map((v) => v.services.map((x) => x.healthy))).toEqual([
        [null, null, null],
      ]);
      expect(unprobed.instances[0].message).toBe(
        'unit-a-branch runs on slot 1: db 47401, api 47501, web 47601.',
      );
    });

    it('status of a starting instance gives its step and probes nothing', async () => {
      setUp({
        ...stackManifest,
        services: mapValues(stackManifest.services, (s) => ({ ...s, health: 'false' })),
      });
      await stackUp(ctx, { ...upA });
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        state: 'starting',
        step: 'Starting api',
      });
      const s = await stackStatus(ctx, { instance: 'unit-a-branch' });
      expect(s.message).toBe('1 instance(s) of shop.');
      expect(s.instances[0]).toMatchObject({
        state: 'starting',
        step: 'Starting api',
        message: 'unit-a-branch is starting on slot 1: Starting api.',
      });
      expect(s.instances[0].services.map((x) => x.healthy)).toEqual([null, null, null]);
    });

    it('status does not move the idle time; touch moves it to now plus the idle hours', async () => {
      await stackUp(ctx, { ...upA });
      const before = leaseOf('unit-a-branch');
      await stackStatus(ctx, {});
      await stackStatus(ctx, { instance: 'unit-a-branch' });
      expect([leaseOf('unit-a-branch').touched, leaseOf('unit-a-branch').expires]).toEqual([
        before.touched,
        before.expires,
      ]);
      const from = Date.now();
      const v = await stackTouch(ctx, { instance: 'unit-a-branch' });
      const to = Date.now();
      expect(Date.parse(v.expiresAt)).toBeGreaterThanOrEqual(from + 2 * 3_600_000);
      expect(Date.parse(v.expiresAt)).toBeLessThanOrEqual(to + 2 * 3_600_000);
      expect(leaseOf('unit-a-branch').expires).toBe(v.expiresAt);
      expect(v.message).toBe(`unit-a-branch stops after 2 h unused, at ${v.expiresAt}.`);
    });

    it('an unknown name is INSTANCE_NOT_FOUND, a bad one USAGE; down of either is no error', async () => {
      const calls = [
        () => stackStatus(ctx, { instance: 'nobody' }),
        () => stackTouch(ctx, { instance: 'nobody' }),
        () => stackRestart(ctx, { instance: 'nobody' }),
      ];
      for (const call of calls) {
        const err = await rejection(call());
        expect([err.code, exitCodeFor(err.code), err.message]).toEqual([
          'INSTANCE_NOT_FOUND',
          2,
          notFound,
        ]);
      }
      const bad = [
        () => stackStatus(ctx, { instance: '../x' }),
        () => stackTouch(ctx, { instance: '../x' }),
        () => stackRestart(ctx, { instance: '../x' }),
        () => stackDown(ctx, { instance: '../x' }),
      ];
      for (const call of bad) expect((await rejection(call())).code).toBe('USAGE');
      expect(await stackDown(ctx, { instance: 'nobody' })).toEqual({
        instance: 'nobody',
        stopped: false,
        slot: null,
        purged: null,
        purgeSkipped: null,
        message: 'nobody was not running.',
      });
      expect(await stackDown(ctx, { instance: 'nobody', purge: true })).toEqual({
        instance: 'nobody',
        stopped: false,
        slot: null,
        purged: null,
        purgeSkipped: 'nobody left no data on any slot',
        message: 'nobody was not running.',
      });
    });

    it('restart --service api stops only api, refreshes only its repository, starts only api', async () => {
      setUp({
        ...stackManifest,
        refresh: [
          { repo: 'api', always: true, run: 'echo api >> "$LOG_DIR/refreshed"' },
          { repo: 'web', always: true, run: 'echo web >> "$LOG_DIR/refreshed"' },
        ],
      });
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      const steps = recordSteps();
      const v = await stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' });
      expect(runner.stopped.at(-1)).toEqual({ api: 1002 });
      expect(runner.onlyServices).toEqual(['api']);
      expect(runner.cwds.api).toBe(realpathSync(copies.api));
      expect(runner.env.COMPOSE_PROJECT_NAME).toBe('shop-s1');
      expect(readFileSync(join(upA.stateDir, 'logs', 'refreshed'), 'utf8')).toBe('api\nweb\napi\n');
      expect(leaseOf('unit-a-branch').pids).toEqual({ db: 1001, api: process.pid, web: 1003 });
      expect(steps).toEqual(['Restarting api', 'running']);
      expect(v).toMatchObject({
        state: 'running',
        step: null,
        slot: 1,
        message: 'unit-a-branch restarted api on slot 1.',
      });
      expect(v.services.map((s) => s.healthy)).toEqual([null, true, null]);
    });

    it('restart with no service restarts the whole stack and touches it', async () => {
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      const before = leaseOf('unit-a-branch');
      const steps = recordSteps();
      const v = await stackRestart(ctx, { instance: 'unit-a-branch' });
      expect(runner.stopped.at(-1)).toEqual({ db: 1001, api: 1002, web: 1003 });
      expect(runner.onlyServices).toEqual(['db', 'api', 'web']);
      expect(steps[0]).toBe('Restarting the stack');
      expect(v.message).toBe('unit-a-branch restarted db, api, web on slot 1.');
      expect(Date.parse(v.touchedAt)).toBeGreaterThanOrEqual(Date.parse(before.touched));
    });

    it('restart of an instance that is not running returns it as it is', async () => {
      await stackUp(ctx, { ...upA });
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        state: 'starting',
        step: 'Starting web',
      });
      const stops = runner.stopped.length;
      const v = await stackRestart(ctx, { instance: 'unit-a-branch' });
      expect(v).toMatchObject({
        state: 'starting',
        message: 'unit-a-branch is starting; restart it once it runs.',
      });
      expect(runner.stopped).toHaveLength(stops);
    });

    it('restart refuses an unknown service, then an unknown instance, then a missing secret', async () => {
      const SECRET = 'sk_test_0000restart0000';
      setUp({
        ...stackManifest,
        stack: { ...stackManifest.stack, secrets: ['PAYMENTS_TEST_KEY'] },
        refresh: [{ repo: 'api', always: true, run: 'echo "key is $PAYMENTS_TEST_KEY"' }],
      });
      const withKey = { ...process.env, PAYMENTS_TEST_KEY: SECRET };
      await stackUp(ctx, { ...upA, env: withKey });
      const service = await rejection(
        stackRestart(ctx, { instance: 'nobody', service: 'cache', env: {} }),
      );
      expect([service.code, service.message]).toEqual(['USAGE', 'no service "cache" in the stack']);
      // a name that does not exist is said so before the environment is looked at
      const unknown = await rejection(stackRestart(ctx, { instance: 'nobody', env: {} }));
      expect([unknown.code, unknown.message]).toEqual(['INSTANCE_NOT_FOUND', notFound]);
      const secret = await rejection(stackRestart(ctx, { instance: 'unit-a-branch', env: {} }));
      expect([secret.code, secret.message]).toEqual([
        'SECRET_MISSING',
        'the stack needs PAYMENTS_TEST_KEY in the environment of `work stack restart`; it is missing or empty',
      ]);
      expect(runner.stopped).toEqual([]);
      // with the secret: passed to the stack's commands, masked in all it says and writes
      const logged: string[] = [];
      const v = await stackRestart(
        { ...ctx, log: (l) => logged.push(l) },
        { instance: 'unit-a-branch', service: 'api', env: withKey },
      );
      expect(runner.env.PAYMENTS_TEST_KEY === SECRET).toBe(true); // positive control: it was passed
      const refreshLog = readFileSync(join(v.logDir, 'refresh.log'), 'utf8');
      expect(refreshLog.split('key is [secret]').length - 1).toBe(2);
      expect([refreshLog, ...logged, JSON.stringify(v)].some((t) => t.includes(SECRET))).toBe(
        false,
      );
    });

    it('a failed restart keeps the other services and the instance; the failed pid is dropped', async () => {
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      runner.failWith = new WorkkitError('HEALTH_TIMEOUT', 'service "api" was not healthy');
      runner.failAt = 'api';
      const err = await rejection(stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' }));
      expect([err.code, exitCodeFor(err.code), err.message]).toEqual([
        'RESTART_FAILED',
        1,
        'api of unit-a-branch did not restart: service "api" was not healthy',
      ]);
      expect(err.details).toEqual({
        instance: 'unit-a-branch',
        service: 'api',
        cause: 'HEALTH_TIMEOUT',
      });
      // the restart's own stop, then the api it spawned
      expect(runner.stopped).toEqual([{ api: 1002 }, { api: process.pid }]);
      const kept = leaseOf('unit-a-branch');
      expect(kept.pids).toEqual({ db: 1001, web: 1003 });
      expect(kept.instance).toMatchObject({ state: 'running', step: null });
      // afterwards status shows that service as not healthy, the others as they answer
      const s = await stackStatus(ctx, { instance: 'unit-a-branch' });
      expect(s.instances[0].services.map((x) => [x.name, x.healthy])).toEqual([
        ['db', true],
        ['api', false],
        ['web', true],
      ]);
      expect(s.instances[0].message).toBe(
        'unit-a-branch runs on slot 1: db 47401, api 47501, web 47601. Not healthy: api.',
      );
    });

    it('a restart whose refresh fails names the services it was restarting; they are left down', async () => {
      setUp({
        ...stackManifest,
        refresh: [{ repo: 'web', always: true, run: 'test ! -f "$LOG_DIR/fail" || exit 3' }],
      });
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      // the next refresh of web fails
      writeFileSync(join(upA.stateDir, 'logs', 'fail'), '');
      const err = await rejection(stackRestart(ctx, { instance: 'unit-a-branch' }));
      expect(err.code).toBe('RESTART_FAILED');
      expect(err.message.startsWith('db, api, web of unit-a-branch did not restart: ')).toBe(true);
      expect(err.details).toMatchObject({ service: null, cause: 'INTERNAL' });
      expect(leaseOf('unit-a-branch').pids).toEqual({});
      const s = await stackStatus(ctx, { instance: 'unit-a-branch' });
      expect(s.instances[0].services.map((x) => x.healthy)).toEqual([false, false, false]);
    });

    it('restart refuses a service whose repository the instance has no folder for, before any stop', async () => {
      const { lease } = ctx.registry.allocateInstance('shop', m, ctx.owner, {
        ...infoA,
        repos: { api: infoA.repos.api },
      });
      ctx.registry.patchLease(lease.id, { pids: { web: 4242 } });
      const err = await rejection(stackRestart(ctx, { instance: 'unit-a-branch', service: 'web' }));
      expect(err.code).toBe('INTERNAL');
      expect(runner.stopped).toEqual([]);
    });

    it('an instance from before the manifest moved a service: status, a second up and down still answer', async () => {
      // `web` now runs in a repository this instance has no folder for: its folder is the root
      const { lease } = ctx.registry.allocateInstance('shop', m, ctx.owner, {
        ...infoA,
        repos: { api: infoA.repos.api },
      });
      ctx.registry.patchLease(lease.id, { pids: { web: 4242 } });
      const s = await stackStatus(ctx, { probe: false });
      expect(s.instances[0].services.find((x) => x.name === 'web')?.folder).toBe(infoA.root);
      const again = await stackUp(ctx, { ...upA });
      expect(again.message).toBe(
        'unit-a-branch is already running on slot 1, from the folders it was started with.',
      );
      expect(await stackDown(ctx, { instance: 'unit-a-branch' })).toMatchObject({
        stopped: true,
        slot: 1,
      });
      expect(runner.stopped).toEqual([{ web: 4242 }]);
    });

    it('down --purge purges while it still holds the slot, then clears its record and releases', async () => {
      // the purge counts the instance leases the registry holds while it runs
      const count =
        'node -e \'const fs=require("node:fs");const r=JSON.parse(fs.readFileSync(process.env.REG,"utf8"));fs.appendFileSync(process.env.PURGE_LOG,r.leases.filter((l)=>l.instance).length+"\\n")\'';
      setUp(withPurge({ db: count }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, REG: registryFile(ctx.home), PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      const steps = recordSteps();
      const d = await stackDown(ctx, { instance: 'unit-a-branch', purge: true, env });
      expect(d).toEqual({
        instance: 'unit-a-branch',
        stopped: true,
        slot: 1,
        purged: 1,
        purgeSkipped: null,
        message: 'unit-a-branch stopped; slot 1 is free. Its data on slot 1 was removed.',
      });
      expect(steps[0]).toBe('stopping Stopping');
      expect(runner.stopped.at(-1)).toEqual({
        db: process.pid,
        api: process.pid,
        web: process.pid,
      });
      expect(readFileSync(purgeLog, 'utf8')).toBe('1\n');
      expect(ctx.registry.slotUse('shop', 1)).toBeUndefined();
      expect(ctx.registry.instanceLeases('shop')).toEqual([]);
    });

    it('down without --purge keeps the slot record, so the next holder purges', async () => {
      await stackUp(ctx, { ...upA });
      await stackUp(ctx, { ...upB });
      expect(await stackDown(ctx, { instance: 'unit-b-branch' })).toEqual({
        instance: 'unit-b-branch',
        stopped: true,
        slot: 2,
        purged: null,
        purgeSkipped: null,
        message: 'unit-b-branch stopped; slot 2 is free.',
      });
      expect(ctx.registry.slotUse('shop', 2)).toMatchObject({ by: 'instance:unit-b-branch' });
      expect(ctx.registry.instanceLeases('shop').map((l) => l.instance?.name)).toEqual([
        'unit-a-branch',
      ]);
    });

    it('purged names the slot: down --purge of the instance on slot 2', async () => {
      setUp(withPurge({ db: 'echo "$COMPOSE_PROJECT_NAME" >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      await stackUp(ctx, { ...upB, env });
      const d = await stackDown(ctx, { instance: 'unit-b-branch', purge: true, env });
      expect([d.slot, d.purged]).toEqual([2, 2]);
      expect(readFileSync(purgeLog, 'utf8')).toBe('shop-s2\n');
    });

    it('down --purge of an instance reaped earlier holds the slot it last used and purges it, in its folders', async () => {
      // the purge prints its project and folder, then how many leases hold slot 1 while it runs
      const holders =
        'node -e \'const fs=require("node:fs");const r=JSON.parse(fs.readFileSync(process.env.REG,"utf8"));fs.appendFileSync(process.env.PURGE_LOG,r.leases.filter((l)=>l.value===1&&l.instance&&l.instance.name==="unit-a-branch").length+"\\n")\'';
      setUp(withPurge({ db: `echo "$COMPOSE_PROJECT_NAME $(pwd)" >> "$PURGE_LOG"; ${holders}` }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, REG: registryFile(ctx.home), PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      await stopAndRelease(ctx, 'unit-a-branch');
      const d = await stackDown(ctx, { instance: 'unit-a-branch', purge: true, env });
      expect(d).toEqual({
        instance: 'unit-a-branch',
        stopped: false,
        slot: 1,
        purged: 1,
        purgeSkipped: null,
        message: 'unit-a-branch was not running. Its data on slot 1 was removed.',
      });
      const [first, held] = readFileSync(purgeLog, 'utf8').trim().split('\n');
      const [project, at] = first.split(' ');
      expect([project, realpathSync(at), held]).toEqual(['shop-s1', infoA.repos.api, '1']);
      expect(ctx.registry.slotUse('shop', 1)).toBeUndefined();
      // the slot it held for the purge is free again
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it('down --purge of a reaped instance skips a slot used since it read the record', async () => {
      setUp(withPurge({ db: 'echo purged >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      await stopAndRelease(ctx, 'unit-a-branch');
      // between the read of the record and the hold, an effort takes slot 1, uses it and leaves
      const hold = ctx.registry.holdSlotForInstance.bind(ctx.registry);
      ctx.registry.holdSlotForInstance = (...args) => {
        ctx.registry.recordSlotUse({ project: 'shop', slot: 1, by: 'eff_since', at: 'U' });
        return hold(...args);
      };
      const d = await stackDown(ctx, { instance: 'unit-a-branch', purge: true, env });
      expect([d.stopped, d.slot, d.purged, d.purgeSkipped]).toEqual([
        false,
        1,
        null,
        'slot 1 was used since',
      ]);
      expect(existsSync(purgeLog)).toBe(false);
      expect(ctx.registry.slotUse('shop', 1)).toMatchObject({ by: 'eff_since' });
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it("down --purge once the instance's folders are gone purges from the main checkout, and says so", async () => {
      setUp(withPurge({ db: 'echo "$(pwd) $WORKTREE $REPO_API" >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, PURGE_LOG: purgeLog };
      const lines: string[] = [];
      ctx.log = (line) => lines.push(line);
      await stackUp(ctx, { ...upA, env });
      // a caller removes the agent's copies, then brings the instance down
      for (const copy of [copies.meta, copies.api, copies.web])
        rmSync(copy, { recursive: true, force: true });
      const d = await stackDown(ctx, { instance: 'unit-a-branch', purge: true, env });
      expect([d.stopped, d.purged, d.purgeSkipped]).toEqual([true, 1, null]);
      const mainApi = realpathSync(f.api);
      const [cwd, worktree, repoApi] = readFileSync(purgeLog, 'utf8').trim().split(' ');
      expect([realpathSync(cwd), worktree, repoApi]).toEqual([mainApi, ctx.repoRoot, mainApi]);
      expect(lines).toContain(
        `slot 1: purging from the main checkout's shop-api ${mainApi}, because instance unit-a-branch's folder ${infoA.repos.api} is gone`,
      );
      expect(ctx.registry.slotUse('shop', 1)).toBeUndefined();
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it('down --purge of a reaped instance skips a slot held now, or whose ports answer', async () => {
      setUp(withPurge({ db: 'echo purged >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      await stopAndRelease(ctx, 'unit-a-branch');
      // an effort's lease on slot 1, its use not recorded yet
      const held = ctx.registry.allocateSlot('shop', m, ctx.owner, 'eff_other');
      expect(held.value).toBe(1);
      expect(await stackDown(ctx, { instance: 'unit-a-branch', purge: true, env })).toEqual({
        instance: 'unit-a-branch',
        stopped: false,
        slot: 1,
        purged: null,
        purgeSkipped: 'slot 1 is held now',
        message: 'unit-a-branch was not running.',
      });
      ctx.registry.release(held.id);
      ctx.ports.held.add(47401);
      const d = await stackDown(ctx, { instance: 'unit-a-branch', purge: true, env });
      expect([d.purged, d.purgeSkipped]).toEqual([null, "slot 1's ports answer"]);
      ctx.ports.held.clear();
      expect(existsSync(purgeLog)).toBe(false);
      expect(ctx.registry.slotUse('shop', 1)).toMatchObject({ by: 'instance:unit-a-branch' });
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it('a failing purge on down still releases the lease, keeps the slot record, and is thrown', async () => {
      setUp(withPurge({ db: 'exit 4' }));
      await stackUp(ctx, { ...upA });
      expect(
        (await rejection(stackDown(ctx, { instance: 'unit-a-branch', purge: true }))).code,
      ).toBe('INTERNAL');
      expect(ctx.registry.instanceLeases('shop')).toEqual([]);
      expect(ctx.registry.slotUse('shop', 1)).toMatchObject({ by: 'instance:unit-a-branch' });
    });

    it('down --purge of an instance from before the manifest moved a service purges it from the root', async () => {
      setUp(withPurge({ web: 'pwd >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      ctx.registry.allocateInstance('shop', m, ctx.owner, {
        ...infoA,
        repos: { api: infoA.repos.api },
      });
      const d = await stackDown(ctx, {
        instance: 'unit-a-branch',
        purge: true,
        env: { ...process.env, PURGE_LOG: purgeLog },
      });
      expect([d.stopped, d.purged]).toEqual([true, 1]);
      expect(realpathSync(readFileSync(purgeLog, 'utf8').trim())).toBe(infoA.root);
    });

    it('touch of an instance released meanwhile is INSTANCE_NOT_FOUND', async () => {
      await stackUp(ctx, { ...upA });
      // released between the touch's lookup and its write
      const patchInstanceIf = ctx.registry.patchInstanceIf.bind(ctx.registry);
      ctx.registry.patchInstanceIf = (id, holds, patch) => {
        ctx.registry.release(id);
        return patchInstanceIf(id, holds, patch);
      };
      const err = await rejection(stackTouch(ctx, { instance: 'unit-a-branch' }));
      expect([err.code, err.message]).toEqual([
        'INSTANCE_NOT_FOUND',
        'no instance "unit-a-branch" in shop: `work stack status` lists them',
      ]);
    });

    it('touch of an instance being stopped (a reap or a down took it) is INSTANCE_STOPPING and moves nothing', async () => {
      await stackUp(ctx, { ...upA });
      const id = leaseOf('unit-a-branch').id;
      ctx.registry.patchInstance(id, {
        state: 'stopping',
        step: 'Stopping',
        stepBy: thisProcess(),
      });
      const before = leaseOf('unit-a-branch').expires;
      const err = await rejection(stackTouch(ctx, { instance: 'unit-a-branch' }));
      expect([err.code, err.message, exitCodeFor(err.code)]).toEqual([
        'INSTANCE_STOPPING',
        'unit-a-branch is being stopped; it was not touched',
        2,
      ]);
      expect(leaseOf('unit-a-branch').expires).toBe(before);
    });
  });

  describe('overlapping and interrupted commands', () => {
    const dead = 2_147_483_646;
    const self = () => ({ pid: process.pid, started: pidSignature(process.pid) });
    const stopping =
      'unit-a-branch was stopped during its start (a `work stack down` ran meanwhile); what the start had started is stopped again';

    it('a down that starts during an up: the up stops what it spawned, records nothing, fails INSTANCE_STOPPING', async () => {
      // a down's first step lands between the up's onService for api and api's spawn
      runner.beforeSpawn = (service) => {
        if (service === 'api')
          ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
            state: 'stopping',
            step: 'Stopping',
            stepBy: self(),
          });
      };
      const err = await rejection(stackUp(ctx, { ...upA }));
      expect([err.code, exitCodeFor(err.code), err.message]).toEqual([
        'INSTANCE_STOPPING',
        2,
        stopping,
      ]);
      expect(runner.spawned).toBe(2);
      expect(runner.stopped.at(-1)).toEqual({ db: process.pid, api: process.pid });
      // the down owns the lease now: the up left it as it was, api not recorded
      const kept = leaseOf('unit-a-branch');
      expect([kept.instance?.state, kept.pids]).toEqual(['stopping', { db: process.pid }]);
    });

    it('a whole down during an up: the up starts nothing more and fails INSTANCE_STOPPING', async () => {
      let downed: Awaited<ReturnType<typeof stackDown>> | undefined;
      runner.onStart = async () => {
        if (runner.spawned === 1) downed = await stackDown(ctx, { instance: 'unit-a-branch' });
      };
      expect((await rejection(stackUp(ctx, { ...upA }))).code).toBe('INSTANCE_STOPPING');
      expect(downed).toMatchObject({ stopped: true, slot: 1 });
      expect(runner.spawned).toBe(1);
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it('a down during a restart: the restart stops the service it spawned and fails INSTANCE_STOPPING', async () => {
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      let downed: Awaited<ReturnType<typeof stackDown>> | undefined;
      runner.beforeSpawn = async (service) => {
        if (service === 'api') downed = await stackDown(ctx, { instance: 'unit-a-branch' });
      };
      const err = await rejection(stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' }));
      expect([err.code, err.message]).toEqual([
        'INSTANCE_STOPPING',
        'unit-a-branch was stopped during its restart (a `work stack down` ran meanwhile); what the restart had started is stopped again',
      ]);
      expect(downed).toMatchObject({ stopped: true });
      // the restart's stop of api, the down's of the rest, then the api the restart spawned
      expect(runner.stopped).toEqual([
        { api: 1002 },
        { db: 1001, web: 1003 },
        { api: process.pid },
      ]);
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it("a down that stops the service an up waits on: INSTANCE_STOPPING, and the lease stays the down's", async () => {
      // the down records its stop, then kills db: the up's wait on db fails on its own
      runner.onStart = () => {
        ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
          state: 'stopping',
          step: 'Stopping',
          stepBy: self(),
        });
      };
      runner.failAt = 'db';
      runner.failWith = new WorkkitError('HEALTH_TIMEOUT', 'db did not answer');
      const err = await rejection(stackUp(ctx, { ...upA }));
      expect([err.code, err.message]).toEqual(['INSTANCE_STOPPING', stopping]);
      expect(runner.stopped.at(-1)).toEqual({ db: process.pid });
      expect(leaseOf('unit-a-branch').instance?.state).toBe('stopping');
    });

    it('a down that stops the service a restart waits on: INSTANCE_STOPPING, nothing recorded', async () => {
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      runner.onStart = () => {
        ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
          state: 'stopping',
          step: 'Stopping',
          stepBy: self(),
        });
      };
      runner.failAt = 'api';
      runner.failWith = new WorkkitError('HEALTH_TIMEOUT', 'api did not answer');
      const err = await rejection(stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' }));
      expect(err.code).toBe('INSTANCE_STOPPING');
      expect(runner.stopped.at(-1)).toEqual({ api: process.pid });
      // the lease is the down's, as the down found it (api recorded before it began, so it stops
      // api too); the restart's failure wrote nothing after
      const kept = leaseOf('unit-a-branch');
      expect([kept.instance?.state, kept.instance?.step, kept.pids]).toEqual([
        'stopping',
        'Stopping',
        { db: 1001, api: process.pid, web: 1003 },
      ]);
    });

    it('a down takes over a stop whose command is gone', async () => {
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        state: 'stopping',
        step: 'Stopping',
        stepBy: { pid: dead, started: 'gone' },
      });
      const d = await stackDown(ctx, { instance: 'unit-a-branch' });
      expect([d.stopped, d.slot]).toEqual([true, 1]);
      expect(runner.stopped.at(-1)).toEqual({ db: 1001, api: 1002, web: 1003 });
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it('a second down while a live down purges is INSTANCE_BUSY and changes nothing', async () => {
      setUp(withPurge({ db: 'echo db >> "$PURGE_LOG"', web: 'echo web >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      let second: Promise<unknown> | undefined;
      let stepThen: string | null | undefined;
      // a caller's retry lands while the first down purges web: the first is alive
      ctx.log = (line) => {
        if (second || line !== 'slot 1: purging web') return;
        second = stackDown(ctx, { instance: 'unit-a-branch', env });
        second.catch(() => {});
        stepThen = leaseOf('unit-a-branch').instance?.step;
      };
      const d = await stackDown(ctx, { instance: 'unit-a-branch', purge: true, env });
      const err = await rejection(second as Promise<unknown>);
      expect([err.code, exitCodeFor(err.code), err.details]).toEqual([
        'INSTANCE_BUSY',
        2,
        { instance: 'unit-a-branch', step: 'Clearing slot 1' },
      ]);
      // the retry took nothing: the first down kept its step, purged both and freed the slot
      expect(stepThen).toBe('Clearing slot 1');
      expect(readFileSync(purgeLog, 'utf8')).toBe('web\ndb\n');
      expect([d.stopped, d.purged, d.purgeSkipped]).toEqual([true, 1, null]);
      expect(runner.stopped).toHaveLength(1);
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
      expect(ctx.registry.slotUse('shop', 1)).toBeUndefined();
    });

    it('a down whose stop another command takes over meanwhile purges no more, frees nothing and fails INSTANCE_STOPPING', async () => {
      setUp(withPurge({ db: 'echo db >> "$PURGE_LOG"', web: 'echo web >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      // a command in another process, taking this down for gone, takes the stop over once web is purged
      ctx.log = (line) => {
        if (line === 'slot 1: purging web')
          ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
            step: 'Stopping',
            stepBy: { pid: process.pid, started: 'another down' },
          });
      };
      const err = await rejection(stackDown(ctx, { instance: 'unit-a-branch', purge: true, env }));
      expect([err.code, exitCodeFor(err.code)]).toEqual(['INSTANCE_STOPPING', 2]);
      expect(readFileSync(purgeLog, 'utf8')).toBe('web\n');
      // the lease and the slot's record are the other command's to finish
      expect(leaseOf('unit-a-branch').instance?.stepBy?.started).toBe('another down');
      expect(ctx.registry.slotUse('shop', 1)).toMatchObject({ by: 'instance:unit-a-branch' });
    });

    it('a down whose stop is taken over during its last purge does not free the slot or clear the record', async () => {
      setUp(withPurge({ db: 'echo db >> "$PURGE_LOG"', web: 'echo web >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      // a command in another process, taking this down for gone, takes the stop over as db runs
      ctx.log = (line) => {
        if (line === 'slot 1: purging db')
          ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
            step: 'Stopping',
            stepBy: { pid: process.pid, started: 'another down' },
          });
      };
      const err = await rejection(stackDown(ctx, { instance: 'unit-a-branch', purge: true, env }));
      expect([err.code, exitCodeFor(err.code)]).toEqual(['INSTANCE_STOPPING', 2]);
      expect(readFileSync(purgeLog, 'utf8')).toBe('web\ndb\n');
      expect(leaseOf('unit-a-branch').instance?.stepBy?.started).toBe('another down');
      expect(ctx.registry.slotUse('shop', 1)).toMatchObject({ by: 'instance:unit-a-branch' });
    });

    it('a down killed part way: the next down takes it over, purges and frees the slot', async () => {
      setUp(withPurge({ db: 'echo db >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      distinctPids('unit-a-branch');
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        state: 'stopping',
        step: 'Clearing slot 1',
        stepBy: { pid: dead, started: 'gone' },
      });
      const d = await stackDown(ctx, { instance: 'unit-a-branch', purge: true, env });
      expect([d.stopped, d.slot, d.purged, d.purgeSkipped]).toEqual([true, 1, 1, null]);
      expect(runner.stopped.at(-1)).toEqual({ db: 1001, api: 1002, web: 1003 });
      expect(readFileSync(purgeLog, 'utf8')).toBe('db\n');
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
      expect(ctx.registry.slotUse('shop', 1)).toBeUndefined();
    });

    it('a live pid whose start time reads differently is gone only once the lease expires: status, up, restart and down agree', async () => {
      await stackUp(ctx, { ...upA });
      const id = leaseOf('unit-a-branch').id;
      const clockStepped = { pid: process.pid, started: 'read before a clock step' };
      ctx.registry.patchInstance(id, { step: 'Restarting web', stepBy: clockStepped });
      expect((await stackStatus(ctx, { probe: false })).instances[0].stale).toBe(false);
      expect((await rejection(stackRestart(ctx, { instance: 'unit-a-branch' }))).code).toBe(
        'INSTANCE_BUSY',
      );
      // a second up leaves the restart's step as it is
      expect((await stackUp(ctx, { ...upA })).step).toBe('Restarting web');
      // a start: a second up answers with it as it is, and stops nothing
      ctx.registry.patchInstance(id, {
        state: 'starting',
        step: 'Starting api',
        stepBy: clockStepped,
      });
      const again = await stackUp(ctx, { ...upA });
      expect([again.state, again.stale]).toEqual(['starting', false]);
      // a stop: a down is refused
      ctx.registry.patchInstance(id, { state: 'stopping', step: 'Stopping', stepBy: clockStepped });
      expect((await rejection(stackDown(ctx, { instance: 'unit-a-branch' }))).code).toBe(
        'INSTANCE_BUSY',
      );
      expect(runner.stopped).toEqual([]);
      // once the lease has expired, the command is gone: stale, and the down takes it over
      ctx.registry.patchLease(id, { expires: '2000-01-01T00:00:00.000Z' });
      expect((await stackStatus(ctx, { probe: false })).instances[0].stale).toBe(true);
      expect((await stackDown(ctx, { instance: 'unit-a-branch' })).stopped).toBe(true);
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it('two restarts at once: the second is INSTANCE_BUSY and changes nothing', async () => {
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      const [first, second] = await Promise.allSettled([
        stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' }),
        stackRestart(ctx, { instance: 'unit-a-branch', service: 'web' }),
      ]);
      expect(first.status).toBe('fulfilled');
      const busy = (second as PromiseRejectedResult).reason as WorkkitError;
      expect([busy.code, exitCodeFor(busy.code), busy.message]).toEqual([
        'INSTANCE_BUSY',
        2,
        'unit-a-branch is busy: Restarting api; try again once that is done',
      ]);
      expect(runner.stopped).toEqual([{ api: 1002 }]);
      expect(leaseOf('unit-a-branch').pids).toEqual({ db: 1001, api: process.pid, web: 1003 });
    });

    it('two restarts that both read the instance idle: the one whose take comes second is INSTANCE_BUSY', async () => {
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      // the web restart is started between the api restart's read and its take, so both have
      // passed the read; the web restart takes the step first
      const take = ctx.registry.patchInstanceIf.bind(ctx.registry);
      let web: Promise<unknown> | undefined;
      let started = false;
      let takes = 0;
      ctx.registry.patchInstanceIf = (id, holds, patch) => {
        if (patch.instance?.step?.startsWith('Restarting')) {
          takes++;
          if (!started) {
            started = true;
            web = stackRestart(ctx, { instance: 'unit-a-branch', service: 'web' });
          }
        }
        return take(id, holds, patch);
      };
      const api = await rejection(stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' }));
      await web;
      expect(takes).toBe(2);
      expect([api.code, exitCodeFor(api.code), api.message]).toEqual([
        'INSTANCE_BUSY',
        2,
        'unit-a-branch is busy: Restarting web; try again once that is done',
      ]);
      expect(runner.stopped).toEqual([{ web: 1003 }]);
      const after = leaseOf('unit-a-branch');
      expect([after.instance?.step, after.pids]).toEqual([
        null,
        { db: 1001, api: 1002, web: process.pid },
      ]);
    });

    it("an up's final record refused by a down: INSTANCE_STOPPING, and it only signals what it spawned", async () => {
      // the down's first step lands after web, the last service, is up
      runner.onStart = () => {
        if (runner.spawned === 3)
          ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
            state: 'stopping',
            step: 'Stopping',
            stepBy: self(),
          });
      };
      const err = await rejection(stackUp(ctx, { ...upA }));
      expect([err.code, err.message]).toEqual(['INSTANCE_STOPPING', stopping]);
      expect(runner.stopped).toEqual([{ db: process.pid, api: process.pid, web: process.pid }]);
      expect(runner.signalOnly).toEqual([true]);
      const kept = leaseOf('unit-a-branch');
      expect([kept.instance?.state, kept.instance?.step]).toEqual(['stopping', 'Stopping']);
    });

    /** db as a detaching service: only its stop command (logged to STOP_LOG) stops it */
    const withDetachingDb = () => ({
      ...stackManifest,
      services: {
        ...stackManifest.services,
        db: { ...stackManifest.services.db, stop: 'echo "$COMPOSE_PROJECT_NAME" >> "$STOP_LOG"' },
      },
    });

    it('an up that fails with no down meanwhile runs its stop commands while it holds its slot', async () => {
      setUp(withDetachingDb());
      runner.runStopCommands = true;
      const stopLog = join(f.dir, 'stop.log');
      runner.failAt = 'api';
      runner.failWith = new WorkkitError('HEALTH_TIMEOUT', 'api did not answer');
      const err = await rejection(
        stackUp(ctx, { ...upA, env: { ...process.env, STOP_LOG: stopLog } }),
      );
      expect(err.code).toBe('HEALTH_TIMEOUT');
      expect(runner.stopped).toEqual([{ db: process.pid, api: process.pid }]);
      expect(runner.signalOnly).toEqual([false]);
      expect(readFileSync(stopLog, 'utf8')).toBe('shop-s1\n');
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it('an up backing out after a down, with the slot taken by another instance: that one keeps running', async () => {
      setUp(withDetachingDb());
      runner.runStopCommands = true;
      const stopLog = join(f.dir, 'stop.log');
      const env = { ...process.env, STOP_LOG: stopLog };
      let once = false;
      runner.onStart = async () => {
        if (once) return;
        once = true;
        // a whole down of unit-a, then unit-b takes the slot it freed; then unit-a's wait fails
        await stackDown(ctx, { instance: 'unit-a-branch', env });
        await stackUp(ctx, { ...upB, env });
        runner.failAt = 'db';
        runner.failWith = new WorkkitError('HEALTH_TIMEOUT', 'db did not answer');
      };
      const err = await rejection(stackUp(ctx, { ...upA, env }));
      expect(err.code).toBe('INSTANCE_STOPPING');
      // the down ran its stop commands; unit-a's back-out only signalled its own db, by pid and
      // signature, and ran no stop command under the slot's project, now unit-b's
      expect(runner.signalOnly.at(-1)).toBe(true);
      expect(runner.stopped.at(-1)).toEqual({ db: process.pid });
      expect(readFileSync(stopLog, 'utf8')).toBe('shop-s1\n');
      const b = leaseOf('unit-b-branch');
      expect([b.value, b.instance?.state, Object.keys(b.pids ?? {})]).toEqual([
        1,
        'running',
        ['db', 'api', 'web'],
      ]);
    });

    it('a restart backing out only signals what it spawned', async () => {
      await stackUp(ctx, { ...upA });
      runner.failAt = 'api';
      runner.failWith = new WorkkitError('HEALTH_TIMEOUT', 'api did not answer');
      await rejection(stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' }));
      expect(runner.signalOnly.at(-1)).toBe(true);
    });

    it('down --purge whose lease was released under it purges nothing and fails INSTANCE_STOPPING', async () => {
      setUp(withPurge({ db: 'echo purged >> "$PURGE_LOG"' }));
      const purgeLog = join(f.dir, 'purge.log');
      const env = { ...process.env, PURGE_LOG: purgeLog };
      await stackUp(ctx, { ...upA, env });
      let once = false;
      // a command that took this down for gone releases unit-a while it stops, and unit-b takes the slot
      runner.afterStop = async () => {
        if (once) return;
        once = true;
        ctx.registry.release(leaseOf('unit-a-branch').id);
        await stackUp(ctx, { ...upB, env });
      };
      const err = await rejection(stackDown(ctx, { instance: 'unit-a-branch', purge: true, env }));
      expect(err.code).toBe('INSTANCE_STOPPING');
      // the one purge is unit-b's own, of the data unit-a left, before it started
      expect(readFileSync(purgeLog, 'utf8')).toBe('purged\n');
      expect(leaseOf('unit-b-branch')).toMatchObject({ value: 1, instance: { state: 'running' } });
      expect(ctx.registry.slotUse('shop', 1)).toMatchObject({ by: 'instance:unit-b-branch' });
    });

    it('a second up of an instance a down takes meanwhile answers with it as it is now', async () => {
      await stackUp(ctx, { ...upA });
      const touch = ctx.registry.patchInstanceIf.bind(ctx.registry);
      ctx.registry.patchInstanceIf = (id, holds, patch) => {
        if (patch.touchHours !== undefined && patch.instance === undefined)
          ctx.registry.patchInstance(id, { state: 'stopping', step: 'Stopping', stepBy: self() });
        return touch(id, holds, patch);
      };
      const v = await stackUp(ctx, { ...upA });
      expect([v.state, v.message]).toEqual([
        'stopping',
        'unit-a-branch is stopping; start it again once it has stopped.',
      ]);
    });

    it("a restart's final record refused by a down is INSTANCE_STOPPING, and what it spawned is stopped", async () => {
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      // the down's first step lands after api is up, before the restart records `running`
      runner.onStart = () => {
        ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
          state: 'stopping',
          step: 'Stopping',
          stepBy: self(),
        });
      };
      const err = await rejection(stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' }));
      expect(err.code).toBe('INSTANCE_STOPPING');
      expect(runner.stopped.at(-1)).toEqual({ api: process.pid });
      expect(leaseOf('unit-a-branch').instance?.state).toBe('stopping');
    });

    it('status says when the command a state belongs to is gone: stale', async () => {
      await stackUp(ctx, { ...upA });
      await stackUp(ctx, { ...upB });
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        state: 'starting',
        step: 'Starting api',
        stepBy: { pid: dead, started: 'gone' },
      });
      ctx.registry.patchInstance(leaseOf('unit-b-branch').id, {
        state: 'stopping',
        step: 'Stopping',
        stepBy: self(),
      });
      const s = await stackStatus(ctx, {});
      expect(s.instances.map((v) => [v.instance, v.state, v.stale])).toEqual([
        ['unit-a-branch', 'starting', true],
        ['unit-b-branch', 'stopping', false],
      ]);
      expect(s.instances[0].message).toBe(
        'unit-a-branch is starting on slot 1: Starting api, but the command doing it is gone; `work stack up` or `work stack down` recovers it.',
      );
      expect(s.instances[1].message).toBe('unit-b-branch is stopping on slot 2: Stopping.');
      // a running instance with no step is never stale
      ctx.registry.patchInstance(leaseOf('unit-b-branch').id, {
        state: 'running',
        step: null,
        stepBy: null,
      });
      expect((await stackStatus(ctx, { instance: 'unit-b-branch' })).instances[0].stale).toBe(
        false,
      );
    });

    it('the next up recovers a stop whose command is gone, and a restart takes over one', async () => {
      await stackUp(ctx, { ...upA });
      distinctPids('unit-a-branch');
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        state: 'stopping',
        step: 'Stopping',
        stepBy: { pid: dead, started: 'gone' },
      });
      const v = await stackUp(ctx, { ...upA });
      expect([v.state, v.slot, v.stale]).toEqual(['running', 1, false]);
      expect(runner.stopped.at(-1)).toEqual({ db: 1001, api: 1002, web: 1003 });
      // a restart whose command is gone: the next restart goes ahead
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        step: 'Restarting web',
        stepBy: { pid: dead, started: 'gone' },
      });
      const r = await stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' });
      expect([r.state, r.step, r.stale]).toEqual(['running', null, false]);
      // and one whose command is alive is busy
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        step: 'Restarting web',
        stepBy: self(),
      });
      expect(
        (await rejection(stackRestart(ctx, { instance: 'unit-a-branch', service: 'api' }))).code,
      ).toBe('INSTANCE_BUSY');
    });

    it('a second up clears the step a dead restart left on a running instance', async () => {
      await stackUp(ctx, { ...upA });
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        step: 'Restarting web',
        stepBy: { pid: dead, started: 'gone' },
      });
      const v = await stackUp(ctx, { ...upA });
      expect([v.state, v.step, v.stale]).toEqual(['running', null, false]);
    });
  });

  describe('stack reap', () => {
    const dead = 2_147_483_646;
    const twoHoursOn = () => new Date(Date.now() + 2 * 3_600_000);
    const pid = process.pid;
    /** unit-a idle for an hour; unit-b touched for two days; a person's effort lease, expired. */
    const setUpIdle = async () => {
      const a = await stackUp(ctx, { ...upA, idleHours: 1 });
      await stackUp(ctx, { ...upB, idleHours: 1 });
      ctx.registry.touch(leaseOf('unit-b-branch').id, 48);
      const effortLease = ctx.registry.allocateSlot('shop', m, ctx.owner, 'eff_person');
      ctx.registry.patchLease(effortLease.id, { expires: '2000-01-01T00:00:00.000Z' });
      return a;
    };

    it('stack reap stops expired instances and dead starts, and never an effort', async () => {
      const a = await setUpIdle();
      const expires = leaseOf('unit-a-branch').expires;
      const r = await stackReap(ctx, { now: twoHoursOn() });
      expect(r.reaped.map((x) => [x.instance, x.reason])).toEqual([['unit-a-branch', 'idle']]);
      expect(r).toEqual({
        reaped: [{ instance: 'unit-a-branch', slot: 1, reason: 'idle', expiredAt: expires }],
        dryRun: false,
        message: 'Stopped 1 idle instance(s): unit-a-branch.',
      });
      expect(ctx.registry.instanceLease('shop', 'unit-a-branch')).toBeUndefined();
      // kept for the next purge
      expect(ctx.registry.slotUse('shop', a.slot)).toMatchObject({ by: 'instance:unit-a-branch' });
      expect(ctx.registry.leases({ effort: 'eff_person' })).toHaveLength(1);
      expect(leaseOf('unit-b-branch').instance?.state).toBe('running');
      // its stop commands ran, as a down's do; nothing was purged
      expect(runner.stopped).toEqual([{ db: pid, api: pid, web: pid }]);
      expect(runner.signalOnly).toEqual([false]);
    });

    it('dry run changes nothing', async () => {
      await setUpIdle();
      ctx.registry.recordSlotUse({ project: 'shop', slot: 9, by: 'instance:old', at: 'T' });
      const before = ctx.registry.read();
      const r = await stackReap(ctx, { now: twoHoursOn(), dryRun: true });
      expect(r.reaped.map((x) => [x.instance, x.reason])).toEqual([['unit-a-branch', 'idle']]);
      expect([r.dryRun, r.message]).toEqual([
        true,
        'Would stop 1 idle instance(s): unit-a-branch.',
      ]);
      expect(ctx.registry.read()).toEqual(before);
      expect(runner.stopped).toEqual([]);
    });

    it('a dead start is reaped at once', async () => {
      const { lease } = ctx.registry.allocateInstance(
        'shop',
        m,
        { session: 's', pid: dead },
        { ...infoA, state: 'starting', step: 'Starting api' },
      );
      // what the killed start had spawned before it died
      ctx.registry.patchLease(lease.id, { pids: { db: 4242 }, signatures: { db: 'dead-sig' } });
      const at = new Date();
      const r = await stackReap(ctx, { now: at });
      expect(r.reaped).toEqual([
        { instance: 'unit-a-branch', slot: 1, reason: 'start-died', expiredAt: at.toISOString() },
      ]);
      expect(runner.stopped).toEqual([{ db: 4242 }]);
      expect(ctx.registry.instanceLeases('shop')).toEqual([]);
    });

    it('a live pid whose start signature changed (a clock step) is no dead start until it expires', async () => {
      const { lease } = ctx.registry.allocateInstance(
        'shop',
        m,
        { session: 's', pid: process.pid },
        {
          ...infoA,
          state: 'starting',
          step: 'Starting api',
          stepBy: { pid: process.pid, started: 'read before a clock step' },
          idleHours: 1,
        },
      );
      expect((await stackReap(ctx, {})).reaped).toEqual([]);
      expect(ctx.registry.instanceLease('shop', 'unit-a-branch')?.id).toBe(lease.id);
      const r = await stackReap(ctx, { now: twoHoursOn() });
      expect(r.reaped.map((x) => [x.instance, x.reason])).toEqual([
        ['unit-a-branch', 'start-died'],
      ]);
    });

    it('an instance a down takes over during the reap is left to the down, and not listed', async () => {
      await stackUp(ctx, { ...upA, idleHours: 1 });
      const id = leaseOf('unit-a-branch').id;
      runner.afterStop = () => {
        ctx.registry.patchInstance(id, {
          state: 'stopping',
          step: 'Stopping',
          stepBy: { pid: process.pid, started: 'a down' },
        });
      };
      const r = await stackReap(ctx, { now: twoHoursOn() });
      expect(r.reaped).toEqual([]);
      expect(runner.stopped).toHaveLength(1);
      expect(leaseOf('unit-a-branch').instance?.stepBy?.started).toBe('a down');
    });

    it('a down killed part way is reaped once its lease expires', async () => {
      await stackUp(ctx, { ...upA, idleHours: 1 });
      ctx.registry.patchInstance(leaseOf('unit-a-branch').id, {
        state: 'stopping',
        step: 'Stopping',
        stepBy: { pid: dead, started: 'gone' },
      });
      expect((await stackReap(ctx, {})).reaped).toEqual([]);
      const r = await stackReap(ctx, { now: twoHoursOn() });
      expect(r.reaped.map((x) => [x.instance, x.reason])).toEqual([['unit-a-branch', 'idle']]);
      expect(ctx.registry.leases({ project: 'shop' })).toEqual([]);
    });

    it('nothing idle: the message says so', async () => {
      await stackUp(ctx, { ...upA });
      expect(await stackReap(ctx, {})).toEqual({
        reaped: [],
        dryRun: false,
        message: 'No instance was idle.',
      });
      expect(runner.stopped).toEqual([]);
    });

    it('an instance a live command is at work on is not reaped, even past its idle time', async () => {
      await stackUp(ctx, { ...upA, idleHours: 1 });
      const id = leaseOf('unit-a-branch').id;
      // a start in progress, then a restart in progress, each by this (live) process
      ctx.registry.patchInstance(id, {
        state: 'starting',
        step: 'Starting api',
        stepBy: thisProcess(),
      });
      expect((await stackReap(ctx, { now: twoHoursOn() })).reaped).toEqual([]);
      ctx.registry.patchInstance(id, {
        state: 'running',
        step: 'Restarting api',
        stepBy: thisProcess(),
      });
      expect((await stackReap(ctx, { now: twoHoursOn() })).reaped).toEqual([]);
      expect(runner.stopped).toEqual([]);
      // once the command is gone, the expired instance is reaped
      ctx.registry.patchInstance(id, { stepBy: { pid: dead, started: 'gone' } });
      const r = await stackReap(ctx, { now: twoHoursOn() });
      expect(r.reaped.map((x) => x.reason)).toEqual(['idle']);
      expect(runner.stopped).toHaveLength(1);
    });

    it('an instance touched after the reap read it is not stopped', async () => {
      await stackUp(ctx, { ...upA, idleHours: 1 });
      const read = ctx.registry.instanceLeases.bind(ctx.registry);
      ctx.registry.instanceLeases = (project) => {
        const leases = read(project);
        for (const l of leases) ctx.registry.touch(l.id, 48);
        return leases;
      };
      const r = await stackReap(ctx, { now: twoHoursOn() });
      expect(r.reaped).toEqual([]);
      expect(runner.stopped).toEqual([]);
      expect(leaseOf('unit-a-branch').instance).toMatchObject({ state: 'running', step: null });
    });

    it('a stop that fails keeps that instance as it was, says so, and the next is still reaped', async () => {
      await stackUp(ctx, { ...upA, idleHours: 1 });
      await stackUp(ctx, { ...upB, idleHours: 1 });
      const lines: string[] = [];
      ctx.log = (line) => lines.push(line);
      let stops = 0;
      runner.stopFails = new Error('stop failed');
      runner.afterStop = () => {
        stops++;
        if (stops === 2) runner.stopFails = undefined;
      };
      const r = await stackReap(ctx, { now: twoHoursOn() });
      expect(r.reaped.map((x) => x.instance)).toEqual(['unit-b-branch']);
      expect(leaseOf('unit-a-branch').instance).toMatchObject({
        state: 'running',
        step: null,
        stepBy: null,
      });
      expect(lines).toContain(
        'could not stop unit-a-branch (stop failed); its lease is kept, so the next reap, up or down can stop it',
      );
      expect(ctx.registry.instanceLease('shop', 'unit-b-branch')).toBeUndefined();
    });

    it('prunes the slot records of slots out of range and of projects the registry does not have', async () => {
      await stackUp(ctx, { ...upA });
      // slot 7 is out of range but still leased (the slot count was lowered under it): kept
      ctx.registry.addLease('slot', 'shop', 7, ctx.owner, 'instance:wide', 2);
      for (const use of [
        { project: 'shop', slot: 9 },
        { project: 'gone', slot: 1 },
        { project: 'shop', slot: 2 },
        { project: 'shop', slot: 7 },
      ])
        ctx.registry.recordSlotUse({ ...use, by: 'instance:old', at: 'T' });
      await stackReap(ctx, {});
      expect(ctx.registry.read().slotsUsed?.map((u) => [u.project, u.slot, u.by])).toEqual([
        ['shop', 1, 'instance:unit-a-branch'],
        ['shop', 2, 'instance:old'],
        ['shop', 7, 'instance:old'],
      ]);
    });
  });
});
