import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  utimesSync,
  writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { afterEach, beforeEach, describe, expect, it } from 'vitest';
import {
  currentOwner,
  ensureExcluded,
  exitCodeFor,
  Git,
  Registry,
  type RegistryFile,
  registryFile,
  validateManifest,
  WorkkitError,
} from '../core/index.js';
import { commitFile, makeRepo } from '../core/testing/index.js';
import {
  ARCHIVE_DIR,
  archivePaths,
  auditProject,
  type Ctx,
  effortEnv,
  finishEffort,
  machinePorts,
  type PortProbe,
  type PrittyClient,
  prEffort,
  promoteEffort,
  reapLeases,
  resetEffort,
  retireArea,
  type ServiceRunner,
  type StorybrokrClient,
  slotEnv,
  startEffort,
  statusFor,
} from './effort.js';
import { thisProcess } from './instances.js';

const manifest = validateManifest({
  project: 'demo',
  baseBranch: 'develop',
  worktreeRoot: '.claude/worktrees',
  ports: { services: { frontend: { base: 43000 }, backend: { base: 43100 } } },
  services: {
    backend: { start: 'true', stop: 'true', health: 'true' },
    frontend: { start: 'true', stop: 'true', health: 'true' },
  },
  scopes: { frontend: ['app-ui/app/{group}/{section}/**'], backend: ['svc/{module}/**'] },
  areas: {
    'shop/cart': { module: 'cart' },
    'shop/team': { module: 'team' },
    'platform/auth': { commons: ['auth'] },
  },
  commons: { auth: ['api/auth/**'] },
  refresh: [{ when: 'lock.json', run: 'touch refreshed.marker' }],
});

interface FakeRunner extends ServiceRunner {
  calls: string[];
  stopped: Record<string, number>[];
  /** the `onlyServices` of the last start */
  onlyServices?: string[];
  /** the last start's environment */
  lastEnv: NodeJS.ProcessEnv;
  /** each stop's environment */
  stopEnvs: NodeJS.ProcessEnv[];
}
const fakeRunner = (): FakeRunner => {
  const r: FakeRunner = {
    calls: [],
    stopped: [],
    lastEnv: {},
    stopEnvs: [],
    start: async (a) => {
      r.calls.push('start');
      r.onlyServices = a.onlyServices;
      r.lastEnv = a.env;
      return { pids: { backend: process.pid } };
    },
    stop: async (o) => {
      r.calls.push('stop');
      r.stopped.push(o.pids);
      r.stopEnvs.push(o.env);
    },
  };
  return r;
};
const fakeSb = (): StorybrokrClient & {
  ups: Array<{ story: string; hostRoot: string; ttlMinutes?: number }>;
  downs: string[];
  downHosts: string[];
  touches: string[];
} => {
  const s = {
    ups: [] as Array<{ story: string; hostRoot: string; ttlMinutes?: number }>,
    downs: [] as string[],
    downHosts: [] as string[],
    touches: [] as string[],
    up: async (story: string, hostRoot: string, opts?: { ttlMinutes?: number }) => {
      s.ups.push({ story, hostRoot, ttlMinutes: opts?.ttlMinutes });
      return { id: 'sb_1', port: 6101, url: 'http://x' };
    },
    down: async (id: string) => {
      s.downs.push(id);
    },
    downHost: async (hostRoot: string) => {
      s.downHosts.push(hostRoot);
    },
    touch: async (id: string) => {
      s.touches.push(id);
    },
  };
  return s;
};

type FakePritty = PrittyClient & {
  calls: Array<{ kind: 'check' | 'pr'; o: Record<string, unknown> }>;
  open: { number: number; url: string; draft: boolean } | null;
  last: { number: number; url: string; state: 'MERGED' | 'CLOSED' } | null;
  versionString: string;
};
const fakePritty = (version = '0.1.2'): FakePritty => {
  let n = 100;
  const p: FakePritty = {
    calls: [],
    open: null,
    last: null,
    versionString: version,
    version: () => p.versionString,
    check: async (o) => {
      p.calls.push({ kind: 'check', o: o as unknown as Record<string, unknown> });
      return { open: p.open, last: p.last };
    },
    pr: async (o) => {
      p.calls.push({ kind: 'pr', o: o as unknown as Record<string, unknown> });
      if (p.open) return { ...p.open, created: false };
      n++;
      p.open = { number: n, url: `https://github.com/acme/app/pull/${n}`, draft: Boolean(o.draft) };
      return { ...p.open, created: true };
    },
  };
  return p;
};

interface FakePorts extends PortProbe {
  /** the ports something holds: busy, and answering */
  held: Set<number>;
}

/**
 * Ports as the test says they are, never the machine's: the manifest's slot ports (43001 and on)
 * are real ones another run, another program, or on Linux an outgoing connection's ephemeral port
 * (32768-60999) may hold. The machine's own probe is proved on ports the system hands out (W5).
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

/** A port the system hands out, held by a listener on `host` until it is closed. */
const listening = async (host: string): Promise<{ port: number; close: () => Promise<void> }> => {
  const server = createServer();
  await new Promise<void>((res, rej) => {
    server.once('error', rej);
    server.listen(0, host, () => res());
  });
  const addr = server.address();
  if (addr === null || typeof addr === 'string') throw new Error('no TCP port');
  return {
    port: addr.port,
    close: () => new Promise<void>((res) => server.close(() => res())),
  };
};

function ctxFor(
  f: { main: string },
  runner: FakeRunner = fakeRunner(),
  storybrokr = fakeSb(),
  pritty: FakePritty = fakePritty(),
): Ctx & { runner: FakeRunner; pritty: FakePritty; ports: FakePorts } {
  const home = mkdtempSync(join(tmpdir(), 'wk-eff-'));
  const registry = Registry.open(home);
  registry.upsertProject('demo', { root: f.main, ranges: {} });
  return {
    home,
    repoRoot: f.main,
    manifest,
    registry,
    owner: currentOwner({ WORK_SESSION: 's1' }),
    runner,
    ports: fakePorts(),
    storybrokr,
    pritty,
    log: () => {},
  };
}

describe('startEffort', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('creates the area worktree on <type>/<area>, syncs, leases a slot, emits config, starts services, records the effort', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(r.effort.branch).toBe('feature/shop/cart');
    expect(new Git(r.effort.worktree).currentBranch()).toBe('feature/shop/cart');
    expect(r.leases.map((l) => l.kind)).toEqual(['slot']);
    expect(r.leases[0].value).toBe(1);
    expect(r.leases[0].pids).toEqual({ backend: process.pid });
    expect(ctx.registry.activeEffortFor('demo', 'shop/cart')?.id).toBe(r.effort.id);
    expect(ctx.runner.calls).toEqual(['start']);
    expect(r.sync).toBe('up-to-date');
  });

  it('refuses a second effort on the same area and names the owner; --join adopts it', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    const other = { ...ctx, owner: { session: 's2', pid: 2 } };
    await expect(
      startEffort(other, { area: 'shop/cart', type: 'fix', mode: 'frontend' }),
    ).rejects.toMatchObject({
      code: 'EFFORT_OPEN',
      details: { owner: 's1' },
    });
    const j = await startEffort(other, {
      area: 'shop/cart',
      type: 'feature',
      mode: 'frontend',
      join: true,
    });
    expect(j.effort.area).toBe('shop/cart');
    expect(j.joined).toBe(true);
  });

  it('runs two frontend efforts on different sections side by side, refuses overlapping scopes', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    await expect(
      startEffort(ctx, { area: 'shop/team', type: 'feature', mode: 'frontend' }),
    ).resolves.toBeTruthy();
    const wide = {
      ...ctx,
      manifest: validateManifest({
        ...structuredClone(manifestRaw()),
        areas: {
          ...manifestRaw().areas,
          'shop/all': { module: 'all', extraScopes: ['app-ui/app/shop/**'] },
        },
      }),
    };
    await expect(
      startEffort(wide, { area: 'shop/all', type: 'feature', mode: 'frontend' }),
    ).rejects.toMatchObject({ code: 'SCOPE_CONFLICT' });
  });

  it('conflict stops before any lease', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const first = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    commitFile(first.effort.worktree, 'README.md', 'mine', 'mine');
    commitFile(f.main, 'README.md', 'theirs', 'theirs');
    new Git(f.main).push('develop');
    ctx.registry.updateEffort(first.effort.id, { state: 'finished' });
    await expect(
      startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' }),
    ).rejects.toMatchObject({
      code: 'SYNC_CONFLICT',
      details: { conflicted: ['README.md'] },
    });
    expect(ctx.registry.leases({ kind: 'slot' })).toEqual([]);
    expect(ctx.runner.calls).toEqual([]);
  });

  it('runs refresh entries for paths the sync changed', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const first = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    ctx.registry.updateEffort(first.effort.id, { state: 'finished' });
    commitFile(f.main, 'lock.json', '{}', 'deps');
    new Git(f.main).push('develop');
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    expect(r.sync).toBe('ff');
    expect(r.refreshed).toEqual(['touch refreshed.marker']);
  });

  it('refuses to switch type while the other branch holds unshipped commits', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const first = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    commitFile(first.effort.worktree, 'work.txt', '1', 'unshipped');
    ctx.registry.updateEffort(first.effort.id, { state: 'finished' });
    await expect(
      startEffort(ctx, { area: 'shop/cart', type: 'fix', mode: 'frontend' }),
    ).rejects.toMatchObject({ code: 'EFFORT_OPEN' });
  });

  it('a cross-cutting area takes commons write locks', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'platform/auth', type: 'fix', mode: 'frontend' });
    expect(r.leases.map((l) => `${l.kind}:${l.value}`)).toEqual(['commons:auth']);
  });

  it('frontend with a story records the storybrokr instance as a lease', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, {
      area: 'shop/cart',
      type: 'feature',
      mode: 'frontend',
      story: 'components/cart/Cart.stories.tsx',
    });
    expect(r.leases.map((l) => `${l.kind}:${l.value}`)).toEqual(['storybook:sb_1']);
  });

  it('an effort skips services and refresh entries of another repository, and says so', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const stacked = validateManifest({
      ...manifest,
      stack: { repos: { api: 'shop-api' } },
      ports: { services: { ...manifest.ports.services, queue: { base: 47400 } } },
      services: {
        ...manifest.services,
        queue: { repo: 'api', start: 'true', stop: 'true', health: 'true' },
      },
      refresh: [
        ...manifest.refresh,
        { repo: 'api', always: true, run: 'touch api.marker' },
        { always: true, run: 'touch local.marker' },
      ],
    });
    const ctx = { ...ctxFor(f), manifest: stacked };
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(ctx.runner.onlyServices).toEqual(['backend', 'frontend']);
    // the start's own always-entry runs, so the other repository's is skipped, not unreached
    expect(existsSync(join(r.effort.worktree, 'local.marker'))).toBe(true);
    expect(r.refreshed).toEqual(['touch local.marker']);
    expect(existsSync(join(r.effort.worktree, 'api.marker'))).toBe(false);
    expect(r.warnings).toContain(
      'service "queue" runs in repository "api" (shop-api): `work stack up` starts it, an effort does not',
    );

    // the plain manifest: no service names a repository, so the runner picks by mode as before
    const g = makeRepo();
    const plain = ctxFor(g);
    try {
      const p = await startEffort(plain, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
      expect(plain.runner.calls).toEqual(['start']);
      expect(plain.runner.onlyServices).toBeUndefined();
      expect(p.warnings.some((w) => w.includes('work stack up'))).toBe(false);
    } finally {
      g.cleanup();
    }
  });

  it('promote skips a service of another repository, and says so', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const stacked = validateManifest({
      ...manifest,
      stack: { repos: { api: 'shop-api' } },
      ports: { services: { ...manifest.ports.services, queue: { base: 47400 } } },
      services: {
        ...manifest.services,
        queue: { repo: 'api', start: 'true', stop: 'true', health: 'true' },
      },
    });
    const ctx = { ...ctxFor(f), manifest: stacked };
    // frontend starts no service, so the runner's only start below is promote's
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    expect(ctx.runner.calls).toEqual([]);

    const r = await promoteEffort(ctx, { area: 'shop/cart', mode: 'fullstack' });
    expect(ctx.runner.calls).toEqual(['start']);
    expect(ctx.runner.onlyServices).toEqual(['backend', 'frontend']);
    expect(r.startedServices).toEqual(['backend', 'frontend']);
    expect(r.warnings).toContain(
      'service "queue" runs in repository "api" (shop-api): `work stack up` starts it, an effort does not',
    );
  });
});

describe('statusFor / effortEnv', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('reports every area, the open effort with its leases, how far behind the base it is, and the env', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    const s = statusFor(ctx);
    expect(s.project).toBe('demo');
    expect(s.areas.map((a) => a.area)).toEqual(['platform/auth', 'shop/cart', 'shop/team']);
    const cart = s.areas.find((a) => a.area === 'shop/cart');
    expect(cart?.effort?.mode).toBe('fullstack');
    expect(cart?.leases.map((l) => l.kind)).toEqual(['slot']);
    expect(cart?.behindBase).toBe(0);
    expect(s.areas.find((a) => a.area === 'shop/team')?.effort).toBeUndefined();
    commitFile(f.main, 'z.txt', '1', 'z');
    new Git(f.main).push('develop');
    expect(statusFor(ctx, 'shop/cart').areas[0].behindBase).toBe(1);
    const env = effortEnv(ctx, 'shop/cart');
    expect(env.PORT_BACKEND).toBe('43101');
    expect(env.SLOT).toBe('1');
    expect(env.MODE).toBe('fullstack');
    expect(env.WORKTREE).toBe(cart?.effort?.worktree);
    expect(slotEnv(ctx.manifest, 3).PORT_FRONTEND).toBe('43003');
    expect(() => effortEnv(ctx, 'shop/team')).toThrow(/no open effort/);
  });
});

describe('finishEffort / reapLeases', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('finish refuses a dirty worktree, parks with --park, stops the recorded pids, releases leases, pushes', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    writeFileSync(join(r.effort.worktree, 'dirty.txt'), 'x');
    await expect(finishEffort(ctx, { area: 'shop/cart' })).rejects.toMatchObject({
      code: 'DIRTY_WORKTREE',
    });
    const done = await finishEffort(ctx, { area: 'shop/cart', park: true });
    expect(done.pushed).toBe(true);
    expect(done.parked).toBe(true);
    expect(done.message).toBe(
      'Finished shop/cart: committed its changes as wip(shop/cart), pushed feature/shop/cart; its worktree stays until `work retire --area shop/cart`.',
    );
    expect(new Git(f.main).remoteBranchExists('feature/shop/cart')).toBe(true);
    expect(ctx.registry.leases()).toEqual([]);
    expect(ctx.runner.calls).toEqual(['start', 'stop']);
    expect(ctx.runner.stopped).toEqual([{ backend: process.pid }]);
    expect(ctx.registry.activeEffortFor('demo', 'shop/cart')).toBeUndefined();
    expect(ctx.registry.efforts({ area: 'shop/cart' })[0].state).toBe('finished');
  });

  it('finish brings a storybrokr instance down and leaves notices on other areas when commons changed', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const sb = fakeSb();
    const ctx = ctxFor(f, fakeRunner(), sb);
    const r = await startEffort(ctx, {
      area: 'platform/auth',
      type: 'fix',
      mode: 'frontend',
      story: 'x.stories.tsx',
    });
    commitFile(r.effort.worktree, 'api/auth/x.ts', '1', 'auth change');
    const done = await finishEffort(ctx, { area: 'platform/auth' });
    expect(sb.downs).toEqual(['sb_1']);
    expect(done.notices).toBe(2);
    expect(done.message).toBe(
      'Finished platform/auth: pushed fix/platform/auth, left 2 notices on other areas; its worktree stays until `work retire --area platform/auth`.',
    );
    const s = statusFor(ctx, 'shop/cart');
    expect(s.areas[0].notices[0].text).toMatch(/commons auth changed on fix\/platform\/auth/);
  });

  it('reap stops only the recorded pids of an expired lease and parks the effort', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    const lease = r.leases[0];
    expect((await reapLeases(ctx, { now: new Date() })).reaped).toEqual([]);
    const late = new Date(Date.parse(lease.expires) + 60_000);
    const dry = await reapLeases(ctx, { now: late, dryRun: true });
    expect(dry.reaped.map((l) => l.id)).toEqual([lease.id]);
    expect(ctx.registry.leases()).toHaveLength(1);
    const out = await reapLeases(ctx, { now: late });
    expect(out.reaped.map((l) => l.id)).toEqual([lease.id]);
    expect(ctx.registry.leases()).toEqual([]);
    expect(ctx.registry.efforts({ area: 'shop/cart' })[0].state).toBe('parked');
    expect(ctx.registry.efforts({ area: 'shop/cart' })[0].parkedReason).toMatch(/idle/);
    expect(ctx.runner.stopped).toEqual([{ backend: process.pid }]);
  });

  it("reap and a start's pre-flight reap leave a live instance lease alone, even with no worktree and quiet ports", async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const { lease: instance } = ctx.registry.allocateInstance('demo', manifest, ctx.owner, {
      name: 'x',
      root: '/path/to/meta',
      repos: {},
      stateDir: '/path/to/state',
      state: 'running',
      step: null,
      idleHours: 2,
    });
    // positive control: an effort-less lease that is no instance, its ports quiet, is garbage
    const garbage = ctx.registry.addLease('slot', 'demo', 3, ctx.owner, 'eff_gone', 2, {
      ports: { frontend: 47403, backend: 47503 },
    });
    const out = await reapLeases(ctx, { now: new Date() });
    expect(out.reaped.map((l) => l.id)).toEqual([garbage.id]);
    expect(ctx.registry.instanceLease('demo', 'x')?.id).toBe(instance.id);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(ctx.registry.instanceLease('demo', 'x')?.id).toBe(instance.id);
    expect(r.leases[0].value).toBe(2); // the instance's slot stays taken
  });

  it('work reap also stops expired instances, and parks no effort for them', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    const { lease } = ctx.registry.allocateInstance('demo', manifest, ctx.owner, {
      name: 'x',
      root: '/path/to/meta',
      repos: {},
      stateDir: '/path/to/state',
      state: 'running',
      step: null,
      idleHours: 1,
    });
    ctx.registry.patchLease(lease.id, { pids: { backend: 4242 }, signatures: { backend: 's' } });
    // past the instance's hour, well before the effort's slot hours
    const later = new Date(Date.now() + 2 * 3_600_000);
    const dry = await reapLeases(ctx, { now: later, dryRun: true });
    expect(dry.reaped.map((l) => l.instance?.name)).toEqual(['x']);
    expect(ctx.registry.instanceLease('demo', 'x')?.id).toBe(lease.id);
    const r = await reapLeases(ctx, { now: later });
    expect(r.reaped.map((l) => l.instance?.name)).toEqual(['x']);
    expect(ctx.registry.instanceLease('demo', 'x')).toBeUndefined();
    expect(ctx.runner.stopped).toEqual([{ backend: 4242 }]);
    expect(ctx.registry.efforts({ state: 'parked' })).toEqual([]);
    expect(ctx.registry.efforts({ state: 'active' })).toHaveLength(1);
  });

  it("a failed start's stop and an orphaned lease's stop run with their slot's variables", async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const runner = fakeRunner();
    runner.start = async (a) => {
      a.onSpawn?.('backend', process.pid, 'sig');
      throw new WorkkitError('HEALTH_TIMEOUT', 'service "backend" was not healthy');
    };
    const ctx = ctxFor(f, runner);
    await expect(
      startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' }),
    ).rejects.toMatchObject({ code: 'HEALTH_TIMEOUT' });
    expect(runner.stopEnvs.map((e) => [e.COMPOSE_PROJECT_NAME, e.SLOT])).toEqual([
      ['demo-s1', '1'],
    ]);
    // a slot lease whose effort is gone, with a pid that no longer runs
    ctx.registry.addLease('slot', 'demo', 3, ctx.owner, 'eff_gone', 2, {
      ports: { frontend: 47403, backend: 47503 },
      pids: { backend: 2_147_483_646 },
    });
    await reapLeases(ctx, { now: new Date() });
    expect(runner.stopEnvs.map((e) => [e.COMPOSE_PROJECT_NAME, e.SLOT])).toEqual([
      ['demo-s1', '1'],
      ['demo-s3', '3'],
    ]);
  });
});

describe('retireArea / auditProject', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('retire refuses while open or unpushed, then archives, removes the worktree and the local branch', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = {
      ...ctxFor(f),
      manifest: validateManifest({
        ...manifestRaw(),
        archive: { paths: ['evidence'], keepDays: 30, keepPerArea: 5 },
      }),
    };
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    await expect(retireArea(ctx, { area: 'shop/cart' })).rejects.toMatchObject({
      code: 'EFFORT_OPEN',
    });
    await finishEffort(ctx, { area: 'shop/cart' });
    commitFile(r.effort.worktree, 'w2.txt', '2', 'after finish');
    await expect(retireArea(ctx, { area: 'shop/cart' })).rejects.toMatchObject({
      code: 'UNPUSHED',
    });
    new Git(r.effort.worktree).push('feature/shop/cart');
    ensureExcluded(r.effort.worktree, ['evidence/']);
    mkdirSync(join(r.effort.worktree, 'evidence'));
    writeFileSync(join(r.effort.worktree, 'evidence/run.txt'), 'x');
    const out = await retireArea(ctx, { area: 'shop/cart' });
    expect(existsSync(r.effort.worktree)).toBe(false);
    expect(new Git(f.main).branchExists('feature/shop/cart')).toBe(false);
    expect(out.archived).toHaveLength(1);
    expect(out.message).toBe(
      `Retired shop/cart: removed ${out.removed}; archived 1 path; deleted feature/shop/cart.`,
    );
    expect(existsSync(join(out.archived[0], 'run.txt'))).toBe(true);
    expect(ctx.registry.efforts({ area: 'shop/cart' })).toEqual([]);
  });

  it('audit is empty when clean, then lists a dirty area and a foreign worktree', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    expect(await auditProject(ctx)).toEqual([]);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    writeFileSync(join(r.effort.worktree, 'dirty.txt'), 'x');
    new Git(f.main).worktreeAdd(join(f.main, '.claude/worktrees/tmp/x'), 'tmp/x', 'origin/develop');
    const findings = await auditProject(ctx);
    expect(findings.map((x) => x.kind).sort()).toEqual(['dirty', 'foreign-branch']);
    expect(findings.find((x) => x.kind === 'dirty')?.area).toBe('shop/cart');
  });

  it('audit lists an instance whose state folder is gone', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const kept = mkdtempSync(join(tmpdir(), 'wk-state-'));
    const gone = mkdtempSync(join(tmpdir(), 'wk-state-'));
    rmSync(gone, { recursive: true, force: true });
    const instance = (name: string, stateDir: string) =>
      ctx.registry.allocateInstance('demo', manifest, ctx.owner, {
        name,
        root: f.main,
        repos: {},
        stateDir,
        state: 'running',
        step: null,
        idleHours: 2,
      });
    instance('x', gone);
    instance('y', kept);
    const findings = (await auditProject(ctx)).filter((x) => x.kind === 'instance-orphaned');
    rmSync(kept, { recursive: true, force: true });
    expect(findings).toEqual([
      {
        kind: 'instance-orphaned',
        detail: `instance x holds slot 1, and its state folder ${gone} is gone`,
      },
    ]);
  });
});

describe('fix pass', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('C1: a leftover directory at the area path is refused, and the main checkout is untouched', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    mkdirSync(join(f.main, '.claude/worktrees/shop/cart'), { recursive: true });
    writeFileSync(join(f.main, '.claude/worktrees/shop/cart/.DS_Store'), '');
    const statusBefore = new Git(f.main).run(['status', '--porcelain']);
    await expect(
      startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' }),
    ).rejects.toMatchObject({ code: 'WORKTREE_INVALID' });
    expect(new Git(f.main).currentBranch()).toBe('develop');
    expect(new Git(f.main).run(['status', '--porcelain'])).toBe(statusBefore);
    expect(existsSync(join(f.main, '.env.slot'))).toBe(false);
    expect(ctx.registry.efforts()).toEqual([]);
  });

  it('I3: two concurrent starts on one area admit exactly one', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const results = await Promise.allSettled([
      startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' }),
      startEffort(
        { ...ctx, owner: { session: 's2', pid: 2 } },
        { area: 'shop/cart', type: 'feature', mode: 'fullstack' },
      ),
    ]);
    const ok = results.filter((r) => r.status === 'fulfilled');
    const refused = results.filter((r): r is PromiseRejectedResult => r.status === 'rejected');
    expect(ok).toHaveLength(1);
    expect(refused).toHaveLength(1);
    expect((refused[0].reason as { code: string }).code).toBe('EFFORT_OPEN');
    expect(ctx.registry.leases({ kind: 'slot' })).toHaveLength(1);
  });

  it('I4: the effort is recorded before services start, pids land on the lease as they spawn, and reap leaves a starting effort alone', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    let seenDuringStart: string | undefined;
    let pidsDuringStart: Record<string, number> | undefined;
    const runner: FakeRunner = {
      calls: [],
      stopped: [],
      start: async (a) => {
        seenDuringStart = ctx.registry.openEffortFor('demo', 'shop/cart')?.state;
        a.onSpawn?.('backend', 4242, 'sig');
        pidsDuringStart = ctx.registry.leases({ kind: 'slot' })[0]?.pids;
        const reaped = await reapLeases(ctx, { now: new Date(Date.now() + 100 * 3_600_000) });
        expect(reaped.reaped).toEqual([]);
        return { pids: { backend: 4242 }, signatures: { backend: 'sig' } };
      },
      stop: async () => {},
    };
    const ctx = ctxFor(f, runner);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(seenDuringStart).toBe('starting');
    expect(pidsDuringStart).toEqual({ backend: 4242 });
    expect(r.effort.state).toBe('active');
    expect(r.leases[0].signatures).toEqual({ backend: 'sig' });
  });

  it('I5: a slot whose port is busy is skipped, and a lease whose port still answers is not garbage even without its worktree', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    ctx.ports.held.add(43101);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(r.leases[0].value).toBe(2);
    ctx.registry.updateEffort(r.effort.id, { worktree: '/nonexistent/worktree' });
    ctx.registry.patchLease(r.leases[0].id, { ports: { frontend: 43002, backend: 43101 } });
    const kept = await reapLeases(ctx, { now: new Date() });
    expect(kept.reaped).toEqual([]);
  });

  it('I5b: releasing a lease whose worktree is gone still signals its pids, skipping the stop commands', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    ctx.registry.updateEffort(r.effort.id, { worktree: '/nonexistent/worktree' });
    const late = new Date(Date.parse(r.leases[0].expires) + 1000);
    await reapLeases(ctx, { now: late });
    expect(ctx.runner.calls).toEqual(['start', 'stop']);
    expect(ctx.runner.stopped).toEqual([{ backend: process.pid }]);
  });

  it('I6: when one lease of an effort expires the whole effort is released and parked once; finish accepts the parked effort', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const cross = validateManifest({
      ...manifestRaw(),
      areas: { ...manifestRaw().areas, 'platform/auth': { module: 'auth', commons: ['auth'] } },
    });
    const c = { ...ctx, manifest: cross };
    const r = await startEffort(c, { area: 'platform/auth', type: 'fix', mode: 'fullstack' });
    expect(r.leases.map((l) => l.kind).sort()).toEqual(['commons', 'slot']);
    const fiveHours = new Date(Date.now() + 5 * 3_600_000);
    const out = await reapLeases(c, { now: fiveHours });
    expect(out.reaped).toHaveLength(2);
    expect(c.registry.leases()).toEqual([]);
    expect(c.registry.efforts({ area: 'platform/auth' })[0].state).toBe('parked');
    const done = await finishEffort(c, { area: 'platform/auth' });
    expect(done.effort.state).toBe('finished');
  });

  it('I7: status and env touch the leases, so idle expiry is measured from use', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    const before = r.leases[0].expires;
    await new Promise((res) => setTimeout(res, 1100));
    statusFor(ctx, 'shop/cart');
    const afterStatus = ctx.registry.leases({ kind: 'slot' })[0].expires;
    expect(Date.parse(afterStatus)).toBeGreaterThan(Date.parse(before));
    await new Promise((res) => setTimeout(res, 1100));
    effortEnv(ctx, 'shop/cart');
    expect(Date.parse(ctx.registry.leases({ kind: 'slot' })[0].expires)).toBeGreaterThan(
      Date.parse(afterStatus),
    );
  });

  it("I11: notices come only from the branch's own changes, persist across starts, and start reports them", async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const first = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    commitFile(first.effort.worktree, 'app-ui/app/shop/cart/page.tsx', '1', 'cart only');
    commitFile(f.main, 'api/auth/login.ts', '1', 'develop changes auth');
    new Git(f.main).push('develop');
    await finishEffort(ctx, { area: 'shop/cart' });
    expect(statusFor(ctx, 'shop/team').areas[0].notices).toEqual([]);
    const auth = await startEffort(ctx, { area: 'platform/auth', type: 'fix', mode: 'frontend' });
    commitFile(auth.effort.worktree, 'api/auth/x.ts', '2', 'auth change');
    await finishEffort(ctx, { area: 'platform/auth' });
    expect(statusFor(ctx, 'shop/team').areas[0].notices).toHaveLength(1);
    const again = await startEffort(ctx, { area: 'shop/team', type: 'feature', mode: 'frontend' });
    expect(again.notices).toHaveLength(1);
    expect(statusFor(ctx, 'shop/team').areas[0].notices).toHaveLength(1);
  });

  it('I12: archives nest per area with second resolution, retention never touches a sibling area, and a file path archives', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const m = validateManifest({
      ...manifestRaw(),
      areas: { ...manifestRaw().areas, 'shop/cart-v2': { module: 'cart2' } },
      archive: { paths: ['evidence', 'trace.log'], keepDays: 30, keepPerArea: 2 },
    });
    const ctx = { ...ctxFor(f), manifest: m };
    const root = join(f.main, '.slot-archive');
    for (const d of [
      'shop/cart/20200101-000001',
      'shop/cart/20200101-000002',
      'shop/cart/20200101-000003',
      'shop/cart-v2/20200101-000001',
    ]) {
      mkdirSync(join(root, d), { recursive: true });
    }
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    await finishEffort(ctx, { area: 'shop/cart' });
    ensureExcluded(r.effort.worktree, ['evidence/', 'trace.log']);
    mkdirSync(join(r.effort.worktree, 'evidence'));
    writeFileSync(join(r.effort.worktree, 'evidence/run.txt'), 'x');
    writeFileSync(join(r.effort.worktree, 'trace.log'), 'trace');
    const out = await retireArea(ctx, { area: 'shop/cart' });
    expect(out.archived).toHaveLength(2);
    expect(out.archived[1].endsWith('trace.log')).toBe(true);
    expect(existsSync(join(root, 'shop/cart-v2/20200101-000001'))).toBe(true);
    const { readdirSync } = await import('node:fs');
    expect(readdirSync(join(root, 'shop/cart')).length).toBeLessThanOrEqual(2);
  });
});

function manifestRaw() {
  return {
    project: 'demo',
    baseBranch: 'develop',
    worktreeRoot: '.claude/worktrees',
    ports: { services: { frontend: { base: 43000 }, backend: { base: 43100 } } },
    services: {
      backend: { start: 'true', stop: 'true', health: 'true' },
      frontend: { start: 'true', stop: 'true', health: 'true' },
    },
    scopes: { frontend: ['app-ui/app/{group}/{section}/**'], backend: ['svc/{module}/**'] },
    areas: {
      'shop/cart': { module: 'cart' },
      'shop/team': { module: 'team' },
      'platform/auth': { commons: ['auth'] },
    },
    commons: { auth: ['api/auth/**'] },
    refresh: [{ when: 'lock.json', run: 'touch refreshed.marker' }],
  };
}

describe('parallel waves, promote, join ref-counting & squash-merge recovery', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('runs parallel backend + narrowed frontend tasks in the same area and converges them with --into-area', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const api = await startEffort(ctx, {
      area: 'shop/cart',
      task: 'api',
      type: 'feature',
      mode: 'backend',
    });
    const viewA = await startEffort(
      { ...ctx, owner: { session: 's2', pid: 2 } },
      {
        area: 'shop/cart',
        task: 'search-input',
        type: 'feature',
        mode: 'frontend',
        scopes: ['app-ui/app/shop/cart/SearchInput/**'],
      },
    );
    const viewB = await startEffort(
      { ...ctx, owner: { session: 's3', pid: 3 } },
      {
        area: 'shop/cart',
        task: 'user-card',
        type: 'feature',
        mode: 'frontend',
        scopes: ['app-ui/app/shop/cart/UserCard/**'],
      },
    );
    expect(api.effort.branch).toBe('feature/shop/cart--api');
    expect(viewA.effort.worktree).toContain('_tasks/shop/cart--search-input');
    commitFile(api.effort.worktree, 'svc/cart/handler.go', 'package cart', 'api work');
    commitFile(
      viewA.effort.worktree,
      'app-ui/app/shop/cart/SearchInput/index.tsx',
      'export const S = 1;',
      'view A',
    );
    commitFile(
      viewB.effort.worktree,
      'app-ui/app/shop/cart/UserCard/index.tsx',
      'export const U = 2;',
      'view B',
    );

    const finApi = await finishEffort(ctx, { area: 'shop/cart', task: 'api', intoArea: true });
    expect(finApi.mergedIntoArea).toBe(true);
    expect(finApi.message).toBe(
      'Finished shop/cart--api: merged feature/shop/cart--api into the area branch; removed its worktree.',
    );
    expect(existsSync(api.effort.worktree)).toBe(false);
    await finishEffort(
      { ...ctx, owner: { session: 's2', pid: 2 } },
      { area: 'shop/cart', task: 'search-input', intoArea: true },
    );
    await finishEffort(
      { ...ctx, owner: { session: 's3', pid: 3 } },
      { area: 'shop/cart', task: 'user-card', intoArea: true },
    );

    const areaEffort = await startEffort(ctx, {
      area: 'shop/cart',
      type: 'feature',
      mode: 'frontend',
    });
    expect(existsSync(join(areaEffort.effort.worktree, 'svc/cart/handler.go'))).toBe(true);
    expect(
      existsSync(join(areaEffort.effort.worktree, 'app-ui/app/shop/cart/SearchInput/index.tsx')),
    ).toBe(true);
    expect(
      existsSync(join(areaEffort.effort.worktree, 'app-ui/app/shop/cart/UserCard/index.tsx')),
    ).toBe(true);

    const promoted = await promoteEffort(ctx, { area: 'shop/cart', mode: 'fullstack' });
    expect(promoted.effort.mode).toBe('fullstack');
    expect(promoted.leases.some((l) => l.kind === 'slot')).toBe(true);
  });

  it('reference-counts --join participants and refuses incompatible mode on --join', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    const other = { ...ctx, owner: { session: 's2', pid: 2 } };
    await expect(
      startEffort(other, { area: 'shop/cart', type: 'feature', mode: 'fullstack', join: true }),
    ).rejects.toMatchObject({ code: 'MODE_MISMATCH' });
    const joined = await startEffort(other, {
      area: 'shop/cart',
      type: 'feature',
      mode: 'frontend',
      join: true,
    });
    expect(joined.effort.participants).toEqual([{ session: 's2', pid: 2 }]);
    const left = await finishEffort(other, { area: 'shop/cart' });
    expect(left.left).toBe(true);
    expect(left.message).toBe('Left shop/cart; s1 carries on with it.');
    expect(left.pushed).toBe(false);
    expect(ctx.registry.openEffortFor('demo', 'shop/cart')).toBeDefined();
    commitFile(joined.effort.worktree, 'app-ui/app/shop/cart/j.tsx', 'j', 'joined work');
    const final = await finishEffort(ctx, { area: 'shop/cart' });
    expect(final.pushed).toBe(true);
  });

  it('recovers cleanly when a previous branch was squash-merged into baseBranch', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const first = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    commitFile(first.effort.worktree, 'app-ui/app/shop/cart/page.tsx', 'v1', 'feat commit');
    await finishEffort(ctx, { area: 'shop/cart' });
    commitFile(f.main, 'app-ui/app/shop/cart/page.tsx', 'v1', 'squash merged PR');
    new Git(f.main).push('develop');
    const next = await startEffort(ctx, { area: 'shop/cart', type: 'fix', mode: 'frontend' });
    expect(next.effort.branch).toBe('fix/shop/cart');
  });

  it('emits 0 notices when an effort made no commits of its own', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'platform/auth', type: 'chore', mode: 'frontend' });
    expect(r.effort.baseSha).toBeDefined();
    const done = await finishEffort(ctx, { area: 'platform/auth' });
    expect(done.notices).toBe(0);
  });

  it('passes ttlMinutes from expiry.storybookHours to storybrokr.up, throttles storybrokr.touch to 60s, and sweeps downHost on finish/reap/retire', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const sb = fakeSb();
    const customManifest = validateManifest({
      ...manifestRaw(),
      storybook: { hostRoot: 'app-ui' },
      expiry: { slotHours: 12, commonsHours: 4, storybookHours: 2.5 },
    });
    const ctx = { ...ctxFor(f, fakeRunner(), sb), manifest: customManifest };
    const r = await startEffort(ctx, {
      area: 'shop/cart',
      type: 'feature',
      mode: 'frontend',
      story: 'components/cart/Cart.stories.tsx',
    });
    const expectedHost = join(r.effort.worktree, 'app-ui');
    expect(sb.ups).toEqual([
      {
        story: 'components/cart/Cart.stories.tsx',
        hostRoot: expectedHost,
        ttlMinutes: 150,
      },
    ]);
    expect(effortEnv(ctx, 'shop/cart').STORYBROKR_HOST).toBe(expectedHost);
    // Immediate status/env within 60s of start should NOT call storybrokr.touch
    statusFor(ctx, 'shop/cart');
    expect(sb.touches).toEqual([]);

    // Backdate lastActivity by > 60s so next touchEffort forwards to storybrokr.touch
    ctx.registry.updateEffort(r.effort.id, {
      lastActivity: new Date(Date.now() - 65_000).toISOString(),
    });
    statusFor(ctx, 'shop/cart');
    expect(sb.touches).toEqual(['sb_1']);

    await finishEffort(ctx, { area: 'shop/cart' });
    expect(sb.downs).toEqual(['sb_1']);
    expect(sb.downHosts).toEqual([expectedHost]);

    await retireArea(ctx, { area: 'shop/cart' });
    expect(sb.downHosts).toEqual([expectedHost, expectedHost]);
  });
});

describe('W3: pushes and origin-only branches', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('a rejected push leaves the leases, the services and the effort untouched', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { gitIn } = await import('../core/testing/fixture-repo.js');
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    commitFile(r.effort.worktree, 'cart.txt', '1', 'c1');
    // meanwhile someone else put a different commit on origin's feature/shop/cart
    gitIn(f.main, 'checkout', '-q', '-b', 'tmp-other', 'develop');
    commitFile(f.main, 'other.txt', 'x', 'other');
    gitIn(f.main, 'push', '-q', 'origin', 'tmp-other:refs/heads/feature/shop/cart');
    gitIn(f.main, 'checkout', '-q', 'develop');
    gitIn(f.main, 'branch', '-q', '-D', 'tmp-other');

    await expect(finishEffort(ctx, { area: 'shop/cart' })).rejects.toThrow(/push/i);

    expect(ctx.registry.leases({ effort: r.effort.id })).toHaveLength(1);
    expect(ctx.runner.calls).not.toContain('stop');
    expect(ctx.registry.openEffortFor('demo', 'shop/cart')?.state).toBe('active');
  });

  it('an area branch that exists only on origin is checked out from it, not recreated from the base', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { gitIn } = await import('../core/testing/fixture-repo.js');
    gitIn(f.main, 'checkout', '-q', '-b', 'feature/shop/cart', 'develop');
    commitFile(f.main, 'cart.txt', '1', 'earlier cart work');
    gitIn(f.main, 'push', '-q', 'origin', 'feature/shop/cart');
    gitIn(f.main, 'checkout', '-q', 'develop');
    gitIn(f.main, 'branch', '-q', '-D', 'feature/shop/cart');

    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });

    expect(gitIn(r.effort.worktree, 'log', '--format=%s', '-n', '3')).toContain(
      'earlier cart work',
    );
    expect(new Git(r.effort.worktree).unpushedCount('develop')).toBe(0);
    const done = await finishEffort(ctx, { area: 'shop/cart' });
    expect(done.pushed).toBe(true);
  });
});

describe('W2: a start that died before its first lease', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('is parked by reap once the grace period has passed, and left alone inside it', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    for (const l of ctx.registry.leases({ effort: r.effort.id })) ctx.registry.release(l.id);
    // the shape a SIGKILL during fetch/worktree add/refresh leaves behind
    ctx.registry.updateEffort(r.effort.id, { state: 'starting' });
    expect((await reapLeases(ctx)).reaped).toEqual([]);
    expect(ctx.registry.openEffortFor('demo', 'shop/cart')?.state).toBe('starting');

    const old = new Date(Date.now() - 31 * 60_000).toISOString();
    ctx.registry.updateEffort(r.effort.id, { started: old, lastActivity: old });
    await reapLeases(ctx);
    expect(ctx.registry.openEffortFor('demo', 'shop/cart')).toBeUndefined();
    const parked = ctx.registry.efforts({ project: 'demo', area: 'shop/cart', state: 'parked' });
    expect(parked).toHaveLength(1);
    expect(parked[0]?.parkedReason).toMatch(/start/i);
    // the area is free again
    const again = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(again.effort.state).toBe('active');
  });
});

describe("W5: the machine's probe: a port held on any address is busy, and answers", () => {
  // on ports the system hands out, never a fixed one another program may hold
  for (const addr of ['127.0.0.1', '0.0.0.0', '::']) {
    it(`a port listened on ${addr} is busy`, async () => {
      const held = await listening(addr);
      try {
        expect(await machinePorts.busy({ backend: held.port })).toEqual([`backend=${held.port}`]);
      } finally {
        await held.close();
      }
    });
  }

  it('a port listened on answers; a lease without ports answers nothing', async () => {
    const held = await listening('127.0.0.1');
    try {
      expect(await machinePorts.answers({ backend: held.port })).toBe(true);
    } finally {
      await held.close();
    }
    expect(await machinePorts.answers(undefined)).toBe(false);
    expect(await machinePorts.busy({})).toEqual([]);
  });
});

const manifestSource = {
  project: 'demo',
  baseBranch: 'develop',
  worktreeRoot: '.claude/worktrees',
  ports: { services: { frontend: { base: 43000 }, backend: { base: 43100 } } },
  services: {
    backend: { start: 'true', stop: 'true', health: 'true' },
    frontend: { start: 'true', stop: 'true', health: 'true' },
  },
  scopes: { frontend: ['app-ui/app/{group}/{section}/**'], backend: ['svc/{module}/**'] },
  areas: {
    'shop/cart': { module: 'cart' },
    'shop/team': { module: 'team' },
    'platform/auth': { commons: ['auth'] },
  },
  commons: { auth: ['api/auth/**'] },
  refresh: [{ when: 'lock.json', run: 'touch refreshed.marker' }],
};

describe('W6: expired leases do not hold slots', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('start reaps expired leases first, and a genuine shortage names the way out', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const one = validateManifest({ ...manifestSource, slots: { count: 2, reserved: [0] } });
    const ctx = { ...ctxFor(f), manifest: one };
    const a = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    const lease = ctx.registry.leases({ effort: a.effort.id, kind: 'slot' })[0]!;
    ctx.registry.patchLease(lease.id, { expires: new Date(Date.now() - 60_000).toISOString() });

    const b = await startEffort(ctx, { area: 'shop/team', type: 'feature', mode: 'fullstack' });
    expect(b.leases[0]?.value).toBe(1);
    expect(
      ctx.registry.efforts({ project: 'demo', area: 'shop/cart', state: 'parked' }),
    ).toHaveLength(1);

    await expect(
      startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' }),
    ).rejects.toThrow(/work status|work finish|work reap/);
  });
});

describe('W9: promote claims its slot before it changes the effort', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('leaves mode and scopes untouched when no slot is free', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const one = validateManifest({ ...manifestSource, slots: { count: 2, reserved: [0] } });
    const ctx = { ...ctxFor(f), manifest: one };
    await startEffort(ctx, { area: 'shop/team', type: 'feature', mode: 'fullstack' });
    const fe = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });

    await expect(promoteEffort(ctx, { area: 'shop/cart', mode: 'fullstack' })).rejects.toThrow(
      /slot/i,
    );
    const after = ctx.registry.openEffortFor('demo', 'shop/cart');
    expect(after?.mode).toBe('frontend');
    expect(after?.scopes).toEqual(fe.effort.scopes);
    expect(ctx.registry.leases({ effort: fe.effort.id, kind: 'slot' })).toEqual([]);
  });
});

describe('W10: the database reset is owed until a start with a database runs it', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('a frontend start after a migration change does not consume the reset; the next fullstack start runs it', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const m = validateManifest({
      ...manifestSource,
      ports: {
        services: {
          frontend: { base: 43000 },
          backend: { base: 43100 },
          postgres: { base: 45400 },
        },
      },
      services: {
        ...manifestSource.services,
        postgres: { start: 'true', stop: 'true', health: 'true', reset: 'touch reset.marker' },
      },
      refresh: [{ when: 'migrations/**', mark: 'db-reset' }],
    });
    const ctx = { ...ctxFor(f), manifest: m };
    // a migration lands on develop before any effort on the area
    commitFile(f.main, 'migrations/V1.sql', 'create table t();', 'migration');
    new Git(f.main).push('develop');

    const fe = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    expect(existsSync(join(fe.effort.worktree, 'reset.marker'))).toBe(false);
    await finishEffort(ctx, { area: 'shop/cart' });

    const fs = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(existsSync(join(fs.effort.worktree, 'reset.marker'))).toBe(true);
  });
});

describe('W11: a refused retire changes nothing', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('does not bring Storybook down before the dirty/unpushed checks', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const sb = fakeSb();
    const ctx = ctxFor(f, fakeRunner(), sb);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    sb.downHosts.length = 0;
    writeFileSync(join(r.effort.worktree, 'dirty.txt'), 'x');

    await expect(retireArea(ctx, { area: 'shop/cart' })).rejects.toThrow(/uncommitted/);
    expect(sb.downHosts).toEqual([]);
  });
});

describe('W12: finish --into-area targets the area branch that exists', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('merges a fix task into the feature area branch instead of inventing fix/<area>', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const area = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    commitFile(area.effort.worktree, 'app-ui/app/shop/cart/a.tsx', 'a', 'area work');
    await finishEffort(ctx, { area: 'shop/cart' });

    const task = await startEffort(ctx, {
      area: 'shop/cart',
      task: 'hotfix',
      type: 'fix',
      mode: 'backend',
    });
    commitFile(task.effort.worktree, 'svc/cart/fix.ts', 'f', 'the fix');
    const done = await finishEffort(ctx, { area: 'shop/cart', task: 'hotfix', intoArea: true });
    expect(done.mergedIntoArea).toBe(true);

    const main = new Git(f.main);
    expect(main.branchExists('fix/shop/cart')).toBe(false);
    expect(main.run(['log', '--format=%s', 'feature/shop/cart', '-n', '5'])).toContain('the fix');
  });
});

describe('§3.5: storybrokr sweeps', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('a backend effort never calls downHost at finish, reap or retire', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const sb = fakeSb();
    const ctx = ctxFor(f, fakeRunner(), sb);
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'backend' });
    await finishEffort(ctx, { area: 'shop/cart' });
    await retireArea(ctx, { area: 'shop/cart' });
    expect(sb.downHosts).toEqual([]);
  });
});

describe('§18.3 work pr', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  async function started(f: { main: string }, pritty = fakePritty()) {
    const ctx = ctxFor(f, fakeRunner(), fakeSb(), pritty);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    commitFile(r.effort.worktree, 'app-ui/app/shop/cart/a.tsx', 'a', 'feat(cart): a');
    return { ctx, r };
  }

  it('refuses a dirty worktree before anything is pushed or asked of pritty', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { ctx, r } = await started(f);
    writeFileSync(join(r.effort.worktree, 'dirty.txt'), 'x');
    await expect(prEffort(ctx, { area: 'shop/cart', title: 't' })).rejects.toMatchObject({
      code: 'DIRTY_WORKTREE',
    });
    expect(ctx.pritty.calls).toEqual([]);
    expect(new Git(f.main).remoteBranchExists('feature/shop/cart')).toBe(false);
  });

  it('pushes first, then runs pritty with --no-push, the manifest base, the given words, and stores the PR', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { ctx, r } = await started(f);
    const out = await prEffort(ctx, {
      area: 'shop/cart',
      title: 'feat(cart): a',
      bodyFile: '/tmp/body.md',
      draft: true,
    });
    expect(new Git(f.main).remoteBranchExists('feature/shop/cart')).toBe(true);
    expect(ctx.pritty.calls.map((c) => c.kind)).toEqual(['pr']);
    expect(ctx.pritty.calls[0]?.o).toMatchObject({
      cwd: r.effort.worktree,
      base: 'develop',
      title: 'feat(cart): a',
      bodyFile: '/tmp/body.md',
      draft: true,
    });
    expect(out.created).toBe(true);
    expect(out.pr).toMatchObject({ number: 101, draft: true });
    expect(ctx.registry.openEffortFor('demo', 'shop/cart')?.pr).toEqual(out.pr);
    expect(statusFor(ctx, 'shop/cart').areas[0]?.effort?.pr).toEqual(out.pr);
  });

  it('a second call returns the stored open PR without creating another; given words update it in place', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { ctx } = await started(f);
    const first = await prEffort(ctx, { area: 'shop/cart', title: 't', body: 'b' });
    ctx.pritty.calls.length = 0;
    const again = await prEffort(ctx, { area: 'shop/cart' });
    expect(again).toMatchObject({ created: false, pr: first.pr });
    expect(ctx.pritty.calls.map((c) => c.kind)).toEqual(['check']);
    ctx.pritty.calls.length = 0;
    const updated = await prEffort(ctx, { area: 'shop/cart', title: 'new title' });
    expect(updated.created).toBe(false);
    expect(ctx.pritty.calls.map((c) => c.kind)).toEqual(['check', 'pr']);
  });

  it('a stored PR that is no longer open is refused with PR_CLOSED unless --force', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { ctx } = await started(f);
    const first = await prEffort(ctx, { area: 'shop/cart', title: 't', body: 'b' });
    ctx.pritty.open = null; // merged on GitHub
    ctx.pritty.last = { number: first.pr.number, url: first.pr.url, state: 'MERGED' };
    await expect(
      prEffort(ctx, { area: 'shop/cart', title: 't2', body: 'b' }),
    ).rejects.toMatchObject({
      code: 'PR_CLOSED',
      message: expect.stringMatching(/was merged/),
    });
    ctx.pritty.last = { number: first.pr.number, url: first.pr.url, state: 'CLOSED' };
    await expect(
      prEffort(ctx, { area: 'shop/cart', title: 't2', body: 'b' }),
    ).rejects.toMatchObject({ message: expect.stringMatching(/was closed without merging/) });
    const forced = await prEffort(ctx, { area: 'shop/cart', title: 't2', body: 'b', force: true });
    expect(forced.created).toBe(true);
    expect(forced.pr.number).not.toBe(first.pr.number);
    expect(ctx.registry.openEffortFor('demo', 'shop/cart')?.pr?.number).toBe(forced.pr.number);
  });

  it('warns, without refusing, when the branch is far behind the base', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { ctx } = await started(f);
    for (let i = 0; i < 21; i++) commitFile(f.main, `base-${i}.txt`, String(i), `base ${i}`);
    new Git(f.main).push('develop');
    const out = await prEffort(ctx, { area: 'shop/cart', title: 't', body: 'b' });
    expect(out.behindBase).toBeGreaterThan(20);
    expect(out.warnings.join('\n')).toMatch(/behind/);
    expect(out.created).toBe(true);
  });

  it('refuses a pritty below 0.1.2 before touching anything', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { ctx } = await started(f, fakePritty('0.1.1'));
    await expect(prEffort(ctx, { area: 'shop/cart', title: 't' })).rejects.toMatchObject({
      code: 'PRITTY_FAILED',
    });
    expect(new Git(f.main).remoteBranchExists('feature/shop/cart')).toBe(false);
  });

  it('finds the effort from a cwd inside its worktree when no area is given', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { ctx, r } = await started(f);
    const out = await prEffort(ctx, {
      cwd: join(r.effort.worktree, 'app-ui'),
      title: 't',
      body: 'b',
    });
    expect(out.effort.area).toBe('shop/cart');
    await expect(prEffort(ctx, { cwd: f.main, title: 't' })).rejects.toMatchObject({
      code: 'EFFORT_NOT_FOUND',
    });
  });
});

describe('finish and retire branch hygiene', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('finish does not push a branch with no commits of its own, and pushes once it has some', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const main = new Git(f.main);
    await startEffort(ctx, { area: 'shop/cart', type: 'chore', mode: 'frontend' });
    const empty = await finishEffort(ctx, { area: 'shop/cart' });
    expect(empty.pushed).toBe(false);
    expect(main.remoteBranchExists('chore/shop/cart')).toBe(false);

    const again = await startEffort(ctx, { area: 'shop/cart', type: 'chore', mode: 'frontend' });
    commitFile(again.effort.worktree, 'app-ui/app/shop/cart/a.tsx', 'a', 'cart work');
    const done = await finishEffort(ctx, { area: 'shop/cart' });
    expect(done.pushed).toBe(true);
    expect(main.remoteBranchExists('chore/shop/cart')).toBe(true);
  });

  it('retire deletes a local branch that is merged into the base even when GitHub removed the remote, and keeps an unmerged one', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const { gitIn } = await import('../core/testing/fixture-repo.js');
    const ctx = ctxFor(f);
    const main = new Git(f.main);
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    commitFile(r.effort.worktree, 'app-ui/app/shop/cart/a.tsx', 'a', 'cart work');
    await finishEffort(ctx, { area: 'shop/cart' });
    // the PR merges (merge commit) and GitHub auto-deletes the remote branch
    gitIn(f.main, 'merge', '-q', '--no-ff', '-m', 'Merge feature/shop/cart', 'feature/shop/cart');
    main.push('develop');
    gitIn(f.main, 'push', '-q', 'origin', '--delete', 'feature/shop/cart');

    const out = await retireArea(ctx, { area: 'shop/cart' });
    expect(out.branchesDeleted).toEqual(['feature/shop/cart']);
    expect(main.branchExists('feature/shop/cart')).toBe(false);

    // unmerged work whose remote is gone is on neither origin nor the base: retire refuses
    const t = await startEffort(ctx, { area: 'shop/team', type: 'feature', mode: 'frontend' });
    commitFile(t.effort.worktree, 'app-ui/app/shop/team/b.tsx', 'b', 'team work');
    await finishEffort(ctx, { area: 'shop/team' });
    gitIn(f.main, 'push', '-q', 'origin', '--delete', 'feature/shop/team');
    await expect(retireArea(ctx, { area: 'shop/team' })).rejects.toMatchObject({
      code: 'UNPUSHED',
    });
    expect(main.branchExists('feature/shop/team')).toBe(true);
  });
});

describe('notices and retire', () => {
  let cleanup = () => {};
  afterEach(() => cleanup());

  it('retiring an area clears the notices its branches left on other areas, and the ones it received', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const a = await startEffort(ctx, { area: 'platform/auth', type: 'chore', mode: 'frontend' });
    commitFile(a.effort.worktree, 'api/auth/x.ts', 'x', 'auth change');
    const done = await finishEffort(ctx, { area: 'platform/auth' });
    expect(done.notices).toBeGreaterThan(0);
    const cartBefore = statusFor(ctx).areas.find((x) => x.area === 'shop/cart')?.notices ?? [];
    expect(cartBefore).toHaveLength(1);
    // and platform/auth itself received one from another branch
    ctx.registry.addNotice('demo', 'platform/auth', {
      from: 'feature/shop/team',
      text: 'x',
      at: new Date().toISOString(),
    });

    await retireArea(ctx, { area: 'platform/auth' });

    const after = statusFor(ctx);
    expect(after.areas.find((x) => x.area === 'shop/cart')?.notices).toEqual([]);
    expect(after.areas.find((x) => x.area === 'shop/team')?.notices).toEqual([]);
    expect(after.areas.find((x) => x.area === 'platform/auth')?.notices).toEqual([]);
  });
});

describe('database reset: --reset-db, seed after a reset, purge at retire', () => {
  let cleanup = () => {};
  let marks = '';
  beforeEach(() => {
    marks = mkdtempSync(join(tmpdir(), 'wk-marks-'));
    process.env.MARKS = marks;
  });
  afterEach(() => {
    cleanup();
    delete process.env.MARKS;
  });
  const mark = (name: string) => existsSync(join(marks, name));

  /** postgres first in key order; reset/seed/purge leave markers under $MARKS (outside the worktree, so finish stays clean); seed only succeeds after the runner started. */
  const withDb = (over: Record<string, unknown> = {}) =>
    validateManifest({
      ...manifestSource,
      ports: {
        services: {
          frontend: { base: 43000 },
          backend: { base: 43100 },
          postgres: { base: 45400 },
        },
      },
      services: {
        postgres: {
          start: 'true',
          stop: 'true',
          health: 'true',
          reset: 'touch "$MARKS/reset"',
          seed: 'test -f "$MARKS/started" && touch "$MARKS/seed"',
          purge: 'echo "$SLOT" >> "$MARKS/purged"',
        },
        ...manifestSource.services,
      },
      ...over,
    });
  const markingRunner = () => {
    const r = fakeRunner();
    r.start = async (a) => {
      r.calls.push('start');
      r.lastEnv = a.env;
      writeFileSync(join(process.env.MARKS ?? '', 'started'), '');
      return { pids: { postgres: process.pid, backend: process.pid } };
    };
    return r;
  };
  /** postgres.purge appends the Compose project and the slot it ran with to $MARKS/purge.log. */
  const withLoggingPurge = (over: Record<string, unknown> = {}) => {
    const db = withDb(over);
    return validateManifest({
      ...db,
      services: {
        ...db.services,
        postgres: {
          ...db.services.postgres,
          purge: 'echo "$COMPOSE_PROJECT_NAME $SLOT" >> "$MARKS/purge.log"',
        },
      },
    });
  };

  it("an effort's services, `work env --slot` and retire's purge all get the slot's Compose project", async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const runner = markingRunner();
    const ctx = { ...ctxFor(f, runner), manifest: withLoggingPurge() };
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(runner.lastEnv.COMPOSE_PROJECT_NAME).toBe('demo-s1');
    expect(slotEnv(ctx.manifest, 4).COMPOSE_PROJECT_NAME).toBe('demo-s4');
    expect(ctx.registry.slotUse('demo', 1)).toMatchObject({ by: r.effort.id });
    await finishEffort(ctx, { area: 'shop/cart' });
    expect(runner.stopEnvs.at(-1)?.COMPOSE_PROJECT_NAME).toBe('demo-s1');
    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purged).toBe(1);
    expect(readFileSync(join(marks, 'purge.log'), 'utf8')).toBe('demo-s1 1\n');
    // the area's own entry is cleared once its purge ran
    expect(ctx.registry.slotUse('demo', 1)).toBeUndefined();
  });

  it('retire skips the purge when an instance used the slot since', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = { ...ctxFor(f, markingRunner()), manifest: withLoggingPurge() };
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    ctx.registry.recordSlotUse({ project: 'demo', slot: 1, by: 'instance:x', at: 'T' });

    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purged).toBeUndefined();
    expect(retired.purgeSkipped).toBe(
      'slot 1 was used since by instance x; its own purge covers it',
    );
    expect(mark('purge.log')).toBe(false);
    // an instance with no lease is stopped, not gone: its data waits for its next up
    expect(ctx.registry.instanceLease('demo', 'x')).toBeUndefined();
    expect(ctx.registry.slotUse('demo', 1)).toMatchObject({ by: 'instance:x' });
  });

  it("a failed start leaves its slot to nobody: retire purges the area's own slot", async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const runner = markingRunner();
    const ctx = { ...ctxFor(f, runner), manifest: withLoggingPurge() };
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    runner.start = async () => {
      throw new WorkkitError('HEALTH_TIMEOUT', 'service "backend" was not healthy');
    };
    await expect(
      startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' }),
    ).rejects.toMatchObject({ code: 'HEALTH_TIMEOUT' });
    // the failed start's effort is gone; its record of slot 1 names no effort
    const orphan = ctx.registry.slotUse('demo', 1);
    expect(ctx.registry.efforts({ project: 'demo' }).some((e) => e.id === orphan?.by)).toBe(false);

    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purged).toBe(1);
    expect(readFileSync(join(marks, 'purge.log'), 'utf8')).toBe('demo-s1 1\n');
    expect(ctx.registry.slotUse('demo', 1)).toBeUndefined();
  });

  it("a finished task effort leaves its slot to nobody: the area's retire purges it", async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = { ...ctxFor(f, markingRunner()), manifest: withLoggingPurge() };
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    const task = await startEffort(ctx, {
      area: 'shop/cart',
      task: 'api',
      type: 'feature',
      mode: 'fullstack',
    });
    expect(ctx.registry.slotUse('demo', 1)).toMatchObject({ by: task.effort.id });
    await finishEffort(ctx, { area: 'shop/cart', task: 'api' });

    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purged).toBe(1);
    expect(readFileSync(join(marks, 'purge.log'), 'utf8')).toBe('demo-s1 1\n');
  });

  it('retire skips the purge when another area used the slot since, and names it', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = {
      ...ctxFor(f, markingRunner()),
      manifest: withLoggingPurge({ slots: { count: 2, reserved: [0] } }),
    };
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    await startEffort(ctx, { area: 'shop/team', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/team' });

    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purgeSkipped).toBe(
      'slot 1 was used since by shop/team; its own purge covers it',
    );
    expect(mark('purge.log')).toBe(false);
  });

  it('retire skips the purge while an instance holds the slot', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = {
      ...ctxFor(f, markingRunner()),
      manifest: withLoggingPurge({ slots: { count: 2, reserved: [0] } }),
    };
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    ctx.registry.allocateInstance('demo', ctx.manifest, ctx.owner, {
      name: 'x',
      root: '/path/to/meta',
      repos: {},
      stateDir: '/path/to/state',
      state: 'running',
      step: null,
      idleHours: 2,
    });

    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purgeSkipped).toBe('slot 1 is held by instance x');
    expect(mark('purge.log')).toBe(false);
  });

  it('retire holds the slot while its purge runs, and releases it after', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const base = ctxFor(f, markingRunner());
    const db = withDb();
    // the purge copies the registry as it is while the purge runs
    const ctx = {
      ...base,
      manifest: validateManifest({
        ...db,
        services: {
          ...db.services,
          postgres: {
            ...db.services.postgres,
            purge: `cp '${registryFile(base.home)}' "$MARKS/during.json"`,
          },
        },
      }),
    };
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purged).toBe(1);
    const during = JSON.parse(readFileSync(join(marks, 'during.json'), 'utf8')) as RegistryFile;
    expect(during.leases.map((l) => [l.kind, l.value, l.effort])).toEqual([
      ['slot', 1, r.effort.id],
    ]);
    expect(ctx.registry.leases()).toEqual([]);
  });

  it('a retire killed during its purge: the rerun takes its hold over and purges', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = { ...ctxFor(f, markingRunner()), manifest: withLoggingPurge() };
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    // what a retire killed during its purge leaves: its hold of slot 1, under the area's effort
    const dead = { pid: 2_147_483_646, started: 'gone' };
    const hold = ctx.registry.holdSlot('demo', ctx.manifest, ctx.owner, 1, r.effort.id, dead);
    expect(hold.held?.heldBy).toEqual(dead);

    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect([retired.purged, retired.purgeSkipped]).toEqual([1, undefined]);
    expect(readFileSync(join(marks, 'purge.log'), 'utf8')).toBe('demo-s1 1\n');
    expect(ctx.registry.leases()).toEqual([]);
    expect(ctx.registry.slotUse('demo', 1)).toBeUndefined();
  });

  it('a retire whose purge another live retire is running skips it, and says so', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = { ...ctxFor(f, markingRunner()), manifest: withLoggingPurge() };
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    ctx.registry.holdSlot('demo', ctx.manifest, ctx.owner, 1, r.effort.id, thisProcess());
    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purgeSkipped).toBe('slot 1 is being purged by another retire of shop/cart');
    expect(mark('purge.log')).toBe(false);
  });

  it('a live retire whose start signature changed (a clock step) is not taken over, nor freed until its hold expires', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = { ...ctxFor(f, markingRunner()), manifest: withLoggingPurge() };
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    const stepped = { pid: process.pid, started: 'read before a clock step' };
    const hold = ctx.registry.holdSlot('demo', ctx.manifest, ctx.owner, 1, r.effort.id, stepped);
    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purgeSkipped).toBe('slot 1 is being purged by another retire of shop/cart');
    expect(mark('purge.log')).toBe(false);
    expect((await reapLeases(ctx, { now: new Date() })).reaped).toEqual([]);
    expect(ctx.registry.leases().map((l) => l.id)).toEqual([hold.held?.id]);
    // once the hold is past its hours, the changed signature counts: the reap frees it
    const later = new Date(Date.now() + (ctx.manifest.expiry.slotHours + 1) * 3_600_000);
    const out = await reapLeases(ctx, { now: later });
    expect(out.reaped.map((l) => l.id)).toEqual([hold.held?.id]);
  });

  it("reap never frees a retire's hold while the retire runs, even when its effort is gone", async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f);
    const live = ctx.registry.holdSlot('demo', manifest, ctx.owner, 2, 'eff_gone', thisProcess());
    // positive control: the same hold, its retire gone, is an orphan the reap frees
    const dead = ctx.registry.holdSlot('demo', manifest, ctx.owner, 3, 'eff_gone', {
      pid: 2_147_483_646,
      started: 'gone',
    });
    const out = await reapLeases(ctx, { now: new Date() });
    expect(out.reaped.map((l) => l.id)).toEqual([dead.held?.id]);
    expect(ctx.registry.leases().map((l) => l.id)).toEqual([live.held?.id]);
  });

  it("an effort that takes a slot an instance left purges it first, in the instance's folder", async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const db = withDb();
    // the purge says where it ran, with which slot, and whether the effort's services had started
    const ctx = {
      ...ctxFor(f, markingRunner()),
      manifest: validateManifest({
        ...db,
        services: {
          ...db.services,
          postgres: {
            ...db.services.postgres,
            purge:
              'echo "$COMPOSE_PROJECT_NAME $SLOT $(pwd -P) $(test -f "$MARKS/started" && echo after || echo before)" >> "$MARKS/purge.log"',
          },
        },
      }),
    };
    const root = realpathSync(mkdtempSync(join(tmpdir(), 'wk-instance-root-')));
    ctx.registry.recordSlotUse({ project: 'demo', slot: 1, by: 'instance:x', at: 'T', root });
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    rmSync(root, { recursive: true, force: true });
    expect(readFileSync(join(marks, 'purge.log'), 'utf8')).toBe(`demo-s1 1 ${root} before\n`);
    expect(ctx.registry.slotUse('demo', 1)).toMatchObject({ by: r.effort.id });
    // a slot another effort left is not purged: that is the effort's own reset to make
    await finishEffort(ctx, { area: 'shop/cart' });
    await startEffort(ctx, { area: 'shop/team', type: 'feature', mode: 'fullstack' });
    expect(readFileSync(join(marks, 'purge.log'), 'utf8')).toBe(`demo-s1 1 ${root} before\n`);
  });

  it('the purge of a slot whose instance folder is gone runs in the main checkout', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const db = withDb();
    const ctx = {
      ...ctxFor(f, markingRunner()),
      manifest: validateManifest({
        ...db,
        services: {
          ...db.services,
          postgres: {
            ...db.services.postgres,
            purge: 'echo "$(pwd -P) $LOG_DIR" >> "$MARKS/purge.log"',
          },
        },
      }),
    };
    const lines: string[] = [];
    ctx.log = (line) => lines.push(line);
    const gone = mkdtempSync(join(tmpdir(), 'wk-instance-root-'));
    rmSync(gone, { recursive: true, force: true });
    ctx.registry.recordSlotUse({
      project: 'demo',
      slot: 1,
      by: 'instance:x',
      at: 'T',
      root: gone,
      stateDir: '/path/to/state',
    });
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(readFileSync(join(marks, 'purge.log'), 'utf8')).toBe(
      `${realpathSync(f.main)} /path/to/state/logs\n`,
    );
    expect(lines).toContain(
      `slot 1: purging from the main checkout ${f.main}, because instance x's folder ${gone} is gone`,
    );
  });

  it('a failing purge of a slot an instance left fails the start and keeps the record', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const db = withDb();
    const ctx = {
      ...ctxFor(f, markingRunner()),
      manifest: validateManifest({
        ...db,
        services: { ...db.services, postgres: { ...db.services.postgres, purge: 'exit 3' } },
      }),
    };
    ctx.registry.recordSlotUse({ project: 'demo', slot: 1, by: 'instance:x', at: 'T' });
    const err = await startEffort(ctx, {
      area: 'shop/cart',
      type: 'feature',
      mode: 'fullstack',
    }).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(WorkkitError);
    const { code, message, details } = err as WorkkitError;
    expect([code, exitCodeFor(code)]).toEqual(['SLOT_PURGE_FAILED', 1]);
    expect(details).toMatchObject({ slot: 1, instance: 'x', cause: 'INTERNAL' });
    expect(message).toBe(
      'slot 1: clearing what instance x left failed (INTERNAL: refresh command failed (3): exit 3); fix its cause and start again, or run `work stack down --instance x --purge` from the stack repository',
    );
    expect(ctx.registry.leases()).toEqual([]);
    expect(ctx.registry.slotUse('demo', 1)).toMatchObject({ by: 'instance:x' });
    expect(mark('started')).toBe(false);
  });

  it("SLOT_PURGE_FAILED never shows a declared secret's value", async () => {
    // made up: no real secret is ever read by these tests
    const secret = 'sk_test_unit_0123456789abcdef';
    const saved = process.env.PAYMENTS_TEST_KEY;
    process.env.PAYMENTS_TEST_KEY = secret;
    try {
      const f = makeRepo();
      cleanup = f.cleanup;
      const db = withDb();
      const lines: string[] = [];
      const ctx = {
        ...ctxFor(f, markingRunner()),
        log: (line: string) => lines.push(line),
        manifest: validateManifest({
          ...db,
          stack: { secrets: ['PAYMENTS_TEST_KEY'] },
          services: {
            ...db.services,
            // the command itself, its output and its failure all carry the value
            postgres: {
              ...db.services.postgres,
              purge: `echo "$PAYMENTS_TEST_KEY" >&2; test "$PAYMENTS_TEST_KEY" = "${secret}" && exit 3`,
            },
          },
        }),
      };
      ctx.registry.recordSlotUse({ project: 'demo', slot: 1, by: 'instance:x', at: 'T' });
      const err = await startEffort(ctx, {
        area: 'shop/cart',
        type: 'feature',
        mode: 'fullstack',
      }).catch((e: unknown) => e);
      expect(err).toBeInstanceOf(WorkkitError);
      const { code, message, details } = err as WorkkitError;
      expect(code).toBe('SLOT_PURGE_FAILED');
      expect(message.includes(secret)).toBe(false);
      expect(JSON.stringify(details).includes(secret)).toBe(false);
      expect(lines.some((line) => line.includes(secret))).toBe(false);
      // masked, not dropped
      expect(message.includes('[secret]')).toBe(true);
    } finally {
      if (saved === undefined) delete process.env.PAYMENTS_TEST_KEY;
      else process.env.PAYMENTS_TEST_KEY = saved;
    }
  });

  it('a registry with no record of the slot still purges, as before', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = { ...ctxFor(f, markingRunner()), manifest: withLoggingPurge() };
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    // a registry written before slots were recorded
    ctx.registry.update((reg) => {
      reg.slotsUsed = [];
    });

    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purged).toBe(1);
    expect(readFileSync(join(marks, 'purge.log'), 'utf8')).toBe('demo-s1 1\n');
  });

  it('the manifest keeps postgres.seed and postgres.purge', () => {
    const m = withDb();
    expect(m.services.postgres?.seed).toBe('test -f "$MARKS/started" && touch "$MARKS/seed"');
    expect(m.services.postgres?.purge).toBe('echo "$SLOT" >> "$MARKS/purged"');
  });

  it('--reset-db forces the reset on a fullstack start and seeds once the services are up', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = { ...ctxFor(f, markingRunner()), manifest: withDb() };
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    expect(mark('reset')).toBe(false);
    expect(mark('seed')).toBe(false);
    await finishEffort(ctx, { area: 'shop/cart' });

    const r = await startEffort(ctx, {
      area: 'shop/cart',
      type: 'feature',
      mode: 'fullstack',
      resetDb: true,
    });
    expect(mark('reset')).toBe(true);
    expect(mark('seed')).toBe(true);
    expect(r.marks).toContain('db-reset');
    expect(r.effort.lastSlot).toBeTypeOf('number');
  });

  it('promote seeds after it runs an owed reset', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = {
      ...ctxFor(f, markingRunner()),
      manifest: withDb({ refresh: [{ when: 'migrations/**', mark: 'db-reset' }] }),
    };
    commitFile(f.main, 'migrations/V1.sql', 'create table t();', 'migration');
    new Git(f.main).push('develop');
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    await promoteEffort(ctx, { area: 'shop/cart', mode: 'fullstack' });
    expect(mark('reset')).toBe(true);
    expect(mark('seed')).toBe(true);
    await finishEffort(ctx, { area: 'shop/cart' });
  });

  it('retire purges the slot the area last used when that slot is free', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = { ...ctxFor(f, markingRunner()), manifest: withDb() };
    const r = await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    const slot = r.leases.find((l) => l.kind === 'slot')?.value as number;
    await finishEffort(ctx, { area: 'shop/cart' });

    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purged).toBe(slot);
    expect(readFileSync(join(marks, 'purged'), 'utf8').trim()).toBe(String(slot));
  });

  it('retire skips the purge, and says so, when another effort now holds that slot', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = {
      ...ctxFor(f, markingRunner()),
      manifest: withDb({ slots: { count: 2, reserved: [0] } }),
    };
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await finishEffort(ctx, { area: 'shop/cart' });
    // the only slot (1) now belongs to another area
    await startEffort(ctx, { area: 'shop/team', type: 'feature', mode: 'fullstack' });

    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purged).toBeUndefined();
    expect(retired.purgeSkipped).toMatch(/slot 1/);
    expect(mark('purged')).toBe(false);
    await finishEffort(ctx, { area: 'shop/team' });
  });

  it("a postgres that runs in a sibling repository is the stack's: an effort never resets, seeds or purges it", async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const db = withDb({ refresh: [{ when: 'migrations/**', mark: 'db-reset' }] });
    const m = validateManifest({
      ...db,
      stack: { repos: { api: 'shop-api' }, secrets: [] },
      services: { ...db.services, postgres: { ...db.services.postgres, repo: 'api' } },
    });
    const ctx = { ...ctxFor(f, markingRunner()), manifest: m };
    // start with --reset-db
    const started = await startEffort(ctx, {
      area: 'shop/cart',
      type: 'feature',
      mode: 'fullstack',
      resetDb: true,
    });
    expect(started.warnings).toContain(
      '--reset-db: the database is the stack\'s (repository "api"); nothing was reset',
    );
    await finishEffort(ctx, { area: 'shop/cart' });
    // promote with a reset owed since a frontend start
    commitFile(f.main, 'migrations/V1.sql', 'create table t();', 'migration');
    new Git(f.main).push('develop');
    await startEffort(ctx, { area: 'shop/team', type: 'feature', mode: 'frontend' });
    await promoteEffort(ctx, { area: 'shop/team', mode: 'fullstack' });
    // work reset
    const refused = resetEffort(ctx, { area: 'shop/team' });
    await expect(refused).rejects.toMatchObject({ code: 'MANIFEST_INVALID' });
    await expect(refused).rejects.toThrow(/runs in repository "api"/);
    await finishEffort(ctx, { area: 'shop/team' });
    // retire's purge
    const retired = await retireArea(ctx, { area: 'shop/cart' });
    expect(retired.purged).toBeUndefined();
    expect([mark('reset'), mark('seed'), mark('purged')]).toEqual([false, false, false]);
  });
});

describe('work reset: a fresh database for an open fullstack effort', () => {
  let cleanup = () => {};
  let marks = '';
  beforeEach(() => {
    marks = mkdtempSync(join(tmpdir(), 'wk-marks-'));
    process.env.MARKS = marks;
  });
  afterEach(() => {
    cleanup();
    delete process.env.MARKS;
  });
  const mark = (name: string) => existsSync(join(marks, name));
  const withDb = () =>
    validateManifest({
      ...manifestSource,
      ports: {
        services: {
          frontend: { base: 43000 },
          backend: { base: 43100 },
          postgres: { base: 45400 },
        },
      },
      services: {
        postgres: {
          start: 'true',
          stop: 'true',
          health: 'true',
          reset: 'touch "$MARKS/reset"',
          seed: 'test -f "$MARKS/restarted" && touch "$MARKS/seed"',
        },
        ...manifestSource.services,
      },
    });
  /** The second start writes `restarted`, so the seed proves it ran after the services came back. */
  const countingRunner = () => {
    const r = fakeRunner();
    let starts = 0;
    r.start = async () => {
      r.calls.push('start');
      starts++;
      if (starts === 2) writeFileSync(join(process.env.MARKS ?? '', 'restarted'), '');
      return { pids: { postgres: process.pid, backend: process.pid } };
    };
    return r;
  };

  it('stops the app services but not postgres, resets, restarts, then seeds', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const runner = countingRunner();
    const ctx = { ...ctxFor(f, runner), manifest: withDb() };
    const started = await startEffort(ctx, {
      area: 'shop/cart',
      type: 'feature',
      mode: 'fullstack',
    });

    const r = await resetEffort(ctx, { area: 'shop/cart' });

    expect(runner.calls).toEqual(['start', 'stop', 'start']);
    expect(Object.keys(runner.stopped[0] ?? {})).toEqual(['backend']);
    expect(mark('reset')).toBe(true);
    expect(mark('seed')).toBe(true);
    expect(r.seeded).toBe(true);
    expect(r.effort.id).toBe(started.effort.id);
    expect(
      ctx.registry.leases({ effort: started.effort.id }).find((l) => l.kind === 'slot')?.pids,
    ).toEqual({ postgres: process.pid, backend: process.pid });
    await finishEffort(ctx, { area: 'shop/cart' });
  });

  it('restarts only the services of its own repository', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const runner = countingRunner();
    const counting = runner.start;
    runner.start = async (a) => {
      runner.onlyServices = a.onlyServices;
      return counting(a);
    };
    const db = withDb();
    const stacked = validateManifest({
      ...db,
      stack: { repos: { api: 'shop-api' } },
      ports: { services: { ...db.ports.services, queue: { base: 47400 } } },
      services: {
        ...db.services,
        queue: { repo: 'api', start: 'true', stop: 'true', health: 'true' },
      },
    });
    const ctx = { ...ctxFor(f, runner), manifest: stacked };
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    runner.onlyServices = undefined;

    const r = await resetEffort(ctx, { area: 'shop/cart' });
    expect(runner.calls).toEqual(['start', 'stop', 'start']);
    expect(runner.onlyServices).toEqual(['postgres', 'backend', 'frontend']);
    expect(r.seeded).toBe(true);
    await finishEffort(ctx, { area: 'shop/cart' });
  });

  it('refuses without an open effort, and for an effort that holds no slot', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = { ...ctxFor(f, countingRunner()), manifest: withDb() };
    await expect(resetEffort(ctx, { area: 'shop/cart' })).rejects.toMatchObject({
      code: 'EFFORT_NOT_FOUND',
    });
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'frontend' });
    await expect(resetEffort(ctx, { area: 'shop/cart' })).rejects.toMatchObject({
      code: 'LEASE_NOT_FOUND',
    });
    expect(mark('reset')).toBe(false);
    await finishEffort(ctx, { area: 'shop/cart' });
  });

  it('refuses when the manifest has no postgres reset command', async () => {
    const f = makeRepo();
    cleanup = f.cleanup;
    const ctx = ctxFor(f, countingRunner());
    await startEffort(ctx, { area: 'shop/cart', type: 'feature', mode: 'fullstack' });
    await expect(resetEffort(ctx, { area: 'shop/cart' })).rejects.toMatchObject({
      code: 'MANIFEST_INVALID',
    });
    await finishEffort(ctx, { area: 'shop/cart' });
  });
});

describe('archivePaths: retention', () => {
  it('keeps only its own timestamped folders in count: area shop never deletes area shop/cart’s archive', () => {
    const repo = makeRepo();
    const worktree = mkdtempSync(join(tmpdir(), 'wk-archive-'));
    try {
      const repoRoot = repo.main;
      mkdirSync(join(worktree, 'evidence'));
      writeFileSync(join(worktree, 'evidence', 'run.log'), 'evidence');
      const m = validateManifest({
        ...manifest,
        archive: { paths: ['evidence'], keepDays: 30, keepPerArea: 1 },
      });
      const [cart] = archivePaths(repoRoot, m, 'shop/cart', worktree);
      // an old one: retention by age would take it too
      const old = new Date(Date.now() - 60 * 86_400_000);
      utimesSync(join(repoRoot, ARCHIVE_DIR, 'shop', 'cart'), old, old);
      const [shop] = archivePaths(repoRoot, m, 'shop', worktree);
      expect(readFileSync(join(cart, 'run.log'), 'utf8')).toBe('evidence');
      expect(readFileSync(join(shop, 'run.log'), 'utf8')).toBe('evidence');
      expect(readdirSync(join(repoRoot, ARCHIVE_DIR, 'shop')).sort()).toEqual([
        basename(dirname(shop)),
        'cart',
      ]);
    } finally {
      repo.cleanup();
      rmSync(worktree, { recursive: true, force: true });
    }
  });
});
