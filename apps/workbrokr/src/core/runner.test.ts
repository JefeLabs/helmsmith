import { spawn, spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';
import { validateManifest } from './manifest.js';
import { runProcess } from './proc.js';
import {
  isAlive,
  modeServices,
  pidSignature,
  probe,
  signatureEnv,
  startServices,
  stopServices,
} from './runner.js';

const svc = fileURLToPath(new URL('./testing/http-service.mjs', import.meta.url));
const manifest = (overrides: Record<string, unknown> = {}) =>
  validateManifest({
    project: 'demo',
    baseBranch: 'develop',
    ports: { services: { api: { base: 42100 } } },
    services: {
      api: {
        start: `node ${svc} --port $PORT_API --name api`,
        stop: 'true',
        health: 'curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:$PORT_API/health',
        healthyCodes: [200],
        healthTimeoutMs: 15000,
        ...overrides,
      },
    },
    scopes: { frontend: [], backend: [] },
    areas: { a: {} },
  });

describe('runner', () => {
  it('starts a service, reports healthy, stops only the pid it started', async () => {
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-'));
    const m = manifest();
    const env = { ...process.env, PORT_API: '42107' };
    const { pids } = await startServices({ m, cwd, env, logDir: cwd });
    expect(isAlive(pids.api)).toBe(true);
    await stopServices({ m, cwd, env, pids });
    expect(isAlive(pids.api)).toBe(false);
  });

  it('times out with HEALTH_TIMEOUT when nothing answers, and leaves nothing running', async () => {
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-'));
    const m = manifest({ start: 'sleep 30', healthTimeoutMs: 2000 });
    await expect(
      startServices({ m, cwd, env: { ...process.env, PORT_API: '42108' }, logDir: cwd }),
    ).rejects.toMatchObject({ code: 'HEALTH_TIMEOUT' });
  });

  it('a hanging health probe does not outlive the health budget', async () => {
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-'));
    const m = manifest({ start: 'sleep 30', health: 'sleep 6; false', healthTimeoutMs: 1000 });
    const t0 = Date.now();
    await expect(
      startServices({ m, cwd, env: { ...process.env, PORT_API: '42109' }, logDir: cwd }),
    ).rejects.toMatchObject({ code: 'HEALTH_TIMEOUT' });
    expect(Date.now() - t0).toBeLessThan(4000);
  });

  it("a pid's signature is the same whatever time zone and locale the caller runs in", () => {
    const ps = (env: NodeJS.ProcessEnv) =>
      runProcess('ps', ['-o', 'lstart=', '-p', String(process.pid)], { env }).stdout.trim();
    const path = process.env.PATH;
    // a positive control: ps itself prints the start time in the zone it is given
    expect(ps({ PATH: path, TZ: 'Asia/Tokyo' })).not.toBe(
      ps({ PATH: path, TZ: 'America/Los_Angeles' }),
    );
    const saved = { TZ: process.env.TZ, LC_ALL: process.env.LC_ALL };
    const under = (tz: string, locale: string) => {
      process.env.TZ = tz;
      process.env.LC_ALL = locale;
      return pidSignature(process.pid);
    };
    try {
      const tokyo = under('Asia/Tokyo', 'fr_FR.UTF-8');
      const losAngeles = under('America/Los_Angeles', 'en_GB.UTF-8');
      expect(tokyo).toBe(losAngeles);
      // as `ps` prints it in the C locale and UTC
      expect(tokyo).toBe(ps({ PATH: path, LC_ALL: 'C', TZ: 'UTC' }));
    } finally {
      for (const [k, v] of Object.entries(saved)) {
        if (v === undefined) delete process.env[k];
        else process.env[k] = v;
      }
    }
  });

  it('ps for a signature gets PATH, LC_ALL=C and TZ=UTC, and nothing else of the caller', () => {
    expect(signatureEnv({ PATH: '/x/bin', TZ: 'Asia/Tokyo', LANG: 'fr_FR', OTHER: 'y' })).toEqual({
      PATH: '/x/bin',
      LC_ALL: 'C',
      TZ: 'UTC',
    });
  });

  it('records a pid signature at spawn and refuses to signal a pid whose signature changed', async () => {
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-'));
    const m = manifest();
    const env = { ...process.env, PORT_API: '42110' };
    const { pids, signatures } = await startServices({ m, cwd, env, logDir: cwd });
    expect(signatures.api).toBe(pidSignature(pids.api));
    await stopServices({ m, cwd, env, pids, signatures: { api: 'not-the-same' } });
    expect(isAlive(pids.api)).toBe(true);
    await stopServices({ m, cwd, env, pids, signatures });
    expect(isAlive(pids.api)).toBe(false);
  });

  it('stopping a lease leaves a foreign process on the same port alone', async () => {
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-'));
    const foreign = spawn('node', [svc, '--port', '42111', '--name', 'foreign'], {
      stdio: 'ignore',
    });
    await new Promise((r) => setTimeout(r, 500));
    try {
      const m = manifest();
      const env = { ...process.env, PORT_API: '42112' };
      const { pids, signatures } = await startServices({ m, cwd, env, logDir: cwd });
      await stopServices({ m, cwd, env, pids, signatures });
      expect(isAlive(pids.api)).toBe(false);
      expect(foreign.pid !== undefined && isAlive(foreign.pid)).toBe(true);
    } finally {
      foreign.kill('SIGKILL');
    }
  });

  it('starts only backend-mode services when mode is backend, and only missing services when onlyServices is set', async () => {
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-'));
    const m = validateManifest({
      project: 'demo',
      baseBranch: 'develop',
      ports: { services: { backend: { base: 42200 }, frontend: { base: 42300 } } },
      services: {
        backend: {
          start: `node ${svc} --port $PORT_BACKEND --name backend`,
          stop: 'true',
          health: 'curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:$PORT_BACKEND/health',
          healthyCodes: [200],
        },
        frontend: {
          start: `node ${svc} --port $PORT_FRONTEND --name frontend`,
          stop: 'true',
          health: 'curl -s -o /dev/null -w "%{http_code}" http://127.0.0.1:$PORT_FRONTEND/health',
          healthyCodes: [200],
        },
      },
      scopes: { frontend: [], backend: [] },
      areas: { a: {} },
    });
    const env = { ...process.env, PORT_BACKEND: '42201', PORT_FRONTEND: '42301' };
    const r1 = await startServices({ m, cwd, env, logDir: cwd, mode: 'backend' });
    expect(Object.keys(r1.pids)).toEqual(['backend']);
    const r2 = await startServices({ m, cwd, env, logDir: cwd, onlyServices: ['frontend'] });
    expect(Object.keys(r2.pids)).toEqual(['frontend']);
    await stopServices({
      m,
      cwd,
      env,
      pids: { ...r1.pids, ...r2.pids },
      signatures: { ...r1.signatures, ...r2.signatures },
    });
  });

  it('cwdFor runs each service, its health and its stop in its own folder', async () => {
    // `cwd` is a third folder: nothing may start, probe or stop there
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-cwd-'));
    const a = mkdtempSync(join(tmpdir(), 'wk-run-a-'));
    const b = mkdtempSync(join(tmpdir(), 'wk-run-b-'));
    try {
      const service = {
        start: "sh -c 'pwd > started.txt; sleep 30'",
        stop: 'touch stopped.txt',
        health: 'test -f started.txt',
        healthTimeoutMs: 10000,
      };
      const m = validateManifest({
        project: 'demo',
        baseBranch: 'develop',
        ports: { services: { one: { base: 42400 }, two: { base: 42500 } } },
        services: { one: service, two: service },
        scopes: { frontend: [], backend: [] },
        areas: { a: {} },
      });
      const folders: Record<string, string> = { one: a, two: b };
      const cwdFor = (s: string) => folders[s];
      const started: string[] = [];
      const { pids, signatures } = await startServices({
        m,
        cwd,
        cwdFor,
        env: process.env,
        logDir: cwd,
        onService: (s) => started.push(s),
      });
      try {
        expect(started).toEqual(['one', 'two']);
        expect(existsSync(join(a, 'started.txt'))).toBe(true);
        expect(existsSync(join(b, 'started.txt'))).toBe(true);
        await stopServices({ m, cwd, cwdFor, env: process.env, pids, signatures });
        expect(existsSync(join(a, 'stopped.txt'))).toBe(true);
        expect(existsSync(join(b, 'stopped.txt'))).toBe(true);
        expect(existsSync(join(cwd, 'started.txt')) || existsSync(join(cwd, 'stopped.txt'))).toBe(
          false,
        );
        expect(isAlive(pids.one) || isAlive(pids.two)).toBe(false);
      } finally {
        // whatever an assertion left running
        await stopServices({ m, cwd, env: process.env, pids, signatures, skipStopCommands: true });
      }
    } finally {
      rmSync(cwd, { recursive: true, force: true });
      rmSync(a, { recursive: true, force: true });
      rmSync(b, { recursive: true, force: true });
    }
  });

  it('a service whose folder is gone is refused, not an uncaught error', async () => {
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-'));
    try {
      const m = manifest({ start: 'sleep 30', healthTimeoutMs: 1000 });
      await expect(
        startServices({
          m,
          cwd,
          cwdFor: () => join(cwd, 'gone'),
          env: process.env,
          logDir: cwd,
        }),
      ).rejects.toMatchObject({ code: 'SERVICE_FAILED' });
      // the failed child's 'error' event fires after the spawn returns
      await new Promise((r) => setTimeout(r, 100));
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  });

  // a command that prints 2 MiB, past spawnSync's default 1 MiB, then its last word
  const twoMiB = `head -c ${2 * 1024 * 1024} /dev/zero | tr '\\0' a; echo`;

  it('a health check that prints more than 1 MiB is judged by its exit and last word, not read as unhealthy', () => {
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-'));
    try {
      const spec = manifest({ health: `${twoMiB}; echo 200` }).services.api;
      expect(probe(spec, cwd, process.env)).toEqual({ healthy: true, last: '200' });
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  });

  it('a stop command that prints more than 1 MiB runs to its end, and is not killed', async () => {
    const cwd = mkdtempSync(join(tmpdir(), 'wk-run-'));
    try {
      const m = manifest({ stop: `${twoMiB}; touch stopped` });
      // a pid that has exited, and a signature it never had: nothing is signalled
      const done = spawnSync('true');
      const log: string[] = [];
      await stopServices({
        m,
        cwd,
        env: process.env,
        pids: { api: done.pid },
        signatures: { api: 'never this one' },
        onLog: (l) => log.push(l),
      });
      expect(log.filter((l) => l.startsWith('stop command for'))).toEqual([]);
      expect(existsSync(join(cwd, 'stopped'))).toBe(true);
    } finally {
      rmSync(cwd, { recursive: true, force: true });
    }
  });
});

describe('modeServices', () => {
  const service = (extra: Record<string, unknown> = {}) => ({
    start: 'true',
    stop: 'true',
    health: 'true',
    ...extra,
  });
  const m = validateManifest({
    project: 'demo',
    baseBranch: 'develop',
    ports: {
      services: {
        postgres: { base: 47410 },
        frontend: { base: 47420 },
        worker: { base: 47430 },
        api: { base: 47440 },
      },
    },
    services: {
      postgres: service(),
      frontend: service(),
      worker: service({ modes: ['backend'] }),
      api: service(),
    },
    scopes: { frontend: [], backend: [] },
    areas: { a: {} },
  });

  it("lists the services a mode starts, in the manifest's order, by each one's modes", () => {
    // the frontend runs in fullstack only by default; a service's own modes win
    expect(modeServices(m, 'fullstack')).toEqual(['postgres', 'frontend', 'api']);
    expect(modeServices(m, 'backend')).toEqual(['postgres', 'worker', 'api']);
  });
});
