// `work plugin sync <resource> [--cursor <cursor>]` through the built bin, against a registry in a
// temporary HELMSMITH_HOME, run from `/` as a caller with no project runs it. Each page is checked
// against the command-plugin contract it serves: SmithAgents' workbrokr plugin, whose example
// pages are copied in fixtures/contract (made-up values) and whose declared fields are below.
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { afterAll, describe, expect, it } from 'vitest';
import { gitIn, makeRepo } from '../../src/core/testing/index.js';
import { APP_ROOT, makeHome, runCli } from './helpers.js';

type FieldType = 'text' | 'enum' | 'link' | 'datetime' | 'tags' | 'ref';
type Fields = Record<string, { type: FieldType; values?: string[] }>;

/** The `[[resources.fields]]` of the plugin's manifest, in its order. */
type Kind = 'effort' | 'lease' | 'instance';
const CONTRACT: Record<Kind, Fields> = {
  effort: {
    project: { type: 'text' },
    area: { type: 'text' },
    task: { type: 'text' },
    branch_type: { type: 'text' },
    mode: { type: 'enum', values: ['fullstack', 'frontend', 'backend'] },
    state: { type: 'enum', values: ['starting', 'active', 'parked', 'finished'] },
    branch: { type: 'text' },
    worktree: { type: 'text' },
    project_root: { type: 'text' },
    pull_request: { type: 'link' },
    started_at: { type: 'datetime' },
  },
  lease: {
    effort: { type: 'ref' },
    kind: { type: 'enum', values: ['slot', 'storybook', 'commons'] },
    value: { type: 'text' },
    ports: { type: 'tags' },
    services: { type: 'tags' },
    expires_at: { type: 'datetime' },
    touched_at: { type: 'datetime' },
  },
  instance: {
    project: { type: 'text' },
    instance: { type: 'text' },
    state: { type: 'enum', values: ['starting', 'running', 'stopping'] },
    step: { type: 'text' },
    slot: { type: 'text' },
    ports: { type: 'tags' },
    services: { type: 'tags' },
    root: { type: 'text' },
    state_dir: { type: 'text' },
    idle_hours: { type: 'text' },
    started_at: { type: 'datetime' },
    expires_at: { type: 'datetime' },
    touched_at: { type: 'datetime' },
  },
};

const FIXTURES = join(APP_ROOT, 'tests', 'e2e', 'fixtures', 'contract');
const fixture = (kind: string) =>
  JSON.parse(readFileSync(join(FIXTURES, `${kind}-page.json`), 'utf8'));

/** RFC 3339, of a day and an hour that exist, as a strict reader (chrono) takes it. */
const isTime = (v: unknown) => {
  const m =
    typeof v === 'string'
      ? /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(\.\d+)?(Z|[+-](\d{2}):(\d{2}))$/.exec(v)
      : null;
  if (!m) return false;
  const [y, mo, d, h, mi, s] = m.slice(1, 7).map(Number);
  const day = new Date(Date.UTC(y, mo - 1, d));
  const dayOk =
    day.getUTCFullYear() === y && day.getUTCMonth() === mo - 1 && day.getUTCDate() === d;
  const offsetOk = m[8] === 'Z' || (Number(m[9]) <= 23 && Number(m[10]) <= 59);
  return dayOk && h <= 23 && mi <= 59 && s <= 59 && offsetOk;
};
/** A plain http(s) address with a host, and a port of 0 to 65535 when it has one. */
const isWebUrl = (v: unknown) => {
  if (typeof v !== 'string' || /[\s\p{Cc}]/u.test(v)) return false;
  const m =
    /^https?:\/\/(?:[^/?#]*@)?(\[[0-9a-fA-F:.]+\]|[^/?#:@[\]]+)(?::(\d*))?(?:[/?#]|$)/i.exec(v);
  return m !== null && (m[2] === undefined || m[2] === '' || Number(m[2]) <= 65_535);
};
const bytes = (s: string) => Buffer.byteLength(s, 'utf8');

/** Every rule of a page this suite can check without the daemon: members, types, limits, fields. */
function checkPage(page: any, kind: Kind): void {
  expect(Object.keys(page).sort()).toEqual([
    'deletes',
    'done',
    'next_cursor',
    'snapshot_complete',
    'upserts',
  ]);
  expect(Array.isArray(page.upserts) && page.upserts.length <= 500).toBe(true);
  expect(Array.isArray(page.deletes) && page.deletes.length <= 500).toBe(true);
  expect(page.next_cursor === null || typeof page.next_cursor === 'string').toBe(true);
  expect(typeof page.done).toBe('boolean');
  expect(typeof page.snapshot_complete).toBe('boolean');
  const ids = new Set<string>();
  for (const item of page.upserts) {
    expect(Object.keys(item).sort()).toEqual([
      'fields',
      'id',
      'title',
      'updated_at',
      'url',
      'version',
    ]);
    expect(typeof item.id === 'string' && item.id.length > 0 && bytes(item.id) <= 4096).toBe(true);
    expect(ids.has(item.id), `repeated id ${item.id}`).toBe(false);
    ids.add(item.id);
    expect(typeof item.title === 'string' && [...item.title].length <= 512).toBe(true);
    expect(item.url === null || (isWebUrl(item.url) && bytes(item.url) <= 4096)).toBe(true);
    expect(item.updated_at === null || isTime(item.updated_at)).toBe(true);
    expect(typeof item.version === 'string' && bytes(item.version) <= 4096).toBe(true);
    expect(item.fields !== null && typeof item.fields === 'object').toBe(true);
    expect(bytes(JSON.stringify(item.fields))).toBeLessThanOrEqual(64 * 1024);
    for (const [key, value] of Object.entries(item.fields)) {
      const decl = CONTRACT[kind][key];
      expect(decl, `${kind} field ${key} is declared`).toBeDefined();
      if (value === null) continue;
      const where = `${item.id}.${key}`;
      switch (decl.type) {
        case 'text':
          expect(typeof value, where).toBe('string');
          break;
        case 'enum':
          expect(decl.values, where).toContain(value);
          break;
        case 'link':
          expect(isWebUrl(value), where).toBe(true);
          break;
        case 'datetime':
          expect(isTime(value), where).toBe(true);
          break;
        case 'ref':
          expect(typeof value === 'string' && value.length > 0 && bytes(value) <= 4096, where).toBe(
            true,
          );
          break;
        case 'tags':
          expect(Array.isArray(value) && value.length <= 50, where).toBe(true);
          for (const tag of value as unknown[]) {
            expect(typeof tag === 'string' && [...tag].length <= 128, where).toBe(true);
          }
          break;
      }
    }
  }
}

const shapeOf = (v: unknown) => (v === null ? 'null' : Array.isArray(v) ? 'array' : typeof v);
const shapes = (item: any) => ({
  item: Object.fromEntries(Object.entries(item).map(([k, v]) => [k, shapeOf(v)])),
  fields: Object.fromEntries(Object.entries(item.fields).map(([k, v]) => [k, shapeOf(v)])),
});

const owner = { session: 'made-up-session', pid: 4242 };

/** A registry as workbrokr writes it, with made-up projects, paths and ids. */
function registry(efforts: unknown[], leases: unknown[], root = '/path/to/alpha') {
  return {
    version: 1,
    projects: { alpha: { root, ranges: {} } },
    leases,
    efforts,
    notices: [],
  };
}

const fullEffort = {
  id: 'eff_7f3a0001',
  project: 'alpha',
  area: 'checkout',
  task: 't-12',
  type: 'feature',
  mode: 'fullstack',
  branch: 'feature/checkout',
  worktree: '/path/to/alpha/.claude/worktrees/checkout--t-12',
  owner,
  state: 'active',
  scopes: ['src/checkout/**'],
  commons: [],
  leases: ['lease_1b2c0001'],
  notices: [],
  started: '2026-12-01T08:00:00.000Z',
  lastActivity: '2026-12-01T10:30:00.000Z',
  pr: { number: 12, url: 'https://example.com/octo/alpha/pull/12', draft: false },
  lastSlot: 3,
};
const areaEffort = {
  ...fullEffort,
  id: 'eff_2c4e0002',
  area: 'search',
  task: undefined,
  mode: 'frontend',
  branch: 'feature/search',
  worktree: '/path/to/alpha/.claude/worktrees/search',
  state: 'parked',
  parkedReason: 'idle: a lease expired',
  pr: undefined,
  leases: [],
};
const slotLease = {
  id: 'lease_1b2c0001',
  project: 'alpha',
  kind: 'slot',
  value: 3,
  ports: { frontend: 3003, backend: 8446 },
  pids: { frontend: 50101, backend: 50102 },
  signatures: { frontend: 'made-up-a', backend: 'made-up-b' },
  owner,
  effort: 'eff_7f3a0001',
  created: '2026-12-01T08:00:00.000Z',
  touched: '2026-12-01T10:30:00.000Z',
  expires: '2026-12-01T22:30:00.000Z',
};
const storybookLease = {
  ...slotLease,
  id: 'lease_5d6e0002',
  kind: 'storybook',
  value: 'sb-made-up',
  ports: { storybook: 6106 },
  pids: undefined,
  signatures: undefined,
  effort: 'eff_2c4e0002',
};
const instanceLease = {
  ...slotLease,
  id: 'lease_8c9d0003',
  project: 'shop',
  ports: { db: 47703, api: 47803, web: 47903 },
  pids: { db: 50201, api: 50202 },
  signatures: { db: 'made-up-c', api: 'made-up-d' },
  effort: 'instance:unit-a-branch',
  touched: '2026-12-01T08:30:00.000Z',
  expires: '2026-12-01T10:30:00.000Z',
  instance: {
    name: 'unit-a-branch',
    root: '/path/to/meta',
    repos: { api: '/path/to/api' },
    stateDir: '/path/to/state',
    state: 'running',
    step: null,
    idleHours: 2,
  },
};

function homeWith(contents: unknown): { home: string; cleanup: () => void } {
  const made = makeHome();
  writeFileSync(join(made.home, 'registry.json'), `${JSON.stringify(contents, null, 2)}\n`);
  return made;
}

const sync = (home: string, ...args: string[]) =>
  runCli(['plugin', 'sync', ...args], { home, cwd: '/' });

describe('work plugin sync: pages in the contract shape', () => {
  // A real checkout and worktrees, as `project_root` is listed only for the root's own worktrees.
  const repo = makeRepo();
  const worktree = (name: string, branch: string) => {
    const at = join(repo.main, '.claude', 'worktrees', name);
    gitIn(repo.main, 'worktree', 'add', '-q', '-b', branch, at);
    return at;
  };
  const full = { ...fullEffort, worktree: worktree('checkout--t-12', 'feature/checkout') };
  const area = { ...areaEffort, worktree: worktree('search', 'feature/search') };
  const { home, cleanup } = homeWith(
    registry([area, full], [instanceLease, storybookLease, slotLease], repo.main),
  );
  afterAll(() => {
    cleanup();
    repo.cleanup();
  });

  it('the contract example pages pass the same check (the check reads the contract right)', () => {
    checkPage(fixture('effort'), 'effort');
    checkPage(fixture('lease'), 'lease');
    checkPage(fixture('instance'), 'instance');
    // and it is as strict as the daemon on links and times
    for (const url of ['https://:80/', 'https://example.com:99999/', 'https:///x']) {
      expect(isWebUrl(url), url).toBe(false);
    }
    for (const t of ['2026-02-30T10:00:00Z', '2026-12-01T24:00:00Z', '2026-12-01T10:00:00+24:00']) {
      expect(isTime(t), t).toBe(false);
    }
  });

  const ids: Record<Kind, string[]> = {
    effort: ['eff_2c4e0002', 'eff_7f3a0001'],
    lease: ['lease_1b2c0001', 'lease_5d6e0002', 'lease_8c9d0003'],
    instance: ['shop/unit-a-branch'],
  };
  for (const kind of ['effort', 'lease', 'instance'] as const) {
    it(`plugin sync ${kind} prints one page, nothing else, with every ${kind} in id order`, async () => {
      const r = await sync(home, kind);
      expect(r.code, r.stderr).toBe(0);
      expect(r.stderr).toBe('');
      expect(r.stdout.endsWith('\n')).toBe(true);
      expect(r.stdout.trimEnd().split('\n')).toHaveLength(1);
      const page = JSON.parse(r.stdout);
      checkPage(page, kind);
      expect(page.upserts.map((i: { id: string }) => i.id)).toEqual(ids[kind]);
      expect(page).toMatchObject({
        deletes: [],
        next_cursor: null,
        done: true,
        snapshot_complete: true,
      });
    });
  }

  it("a full effort has the example's members and fields, each of the same JSON type", async () => {
    const page = JSON.parse((await sync(home, 'effort')).stdout);
    const ours = page.upserts.find((i: { id: string }) => i.id === 'eff_7f3a0001');
    expect(shapes(ours)).toEqual(shapes(fixture('effort').upserts[0]));
    expect(ours).toMatchObject({
      title: 'checkout (t-12)',
      url: 'https://example.com/octo/alpha/pull/12',
      updated_at: '2026-12-01T10:30:00.000Z',
      fields: {
        project: 'alpha',
        area: 'checkout',
        task: 't-12',
        branch_type: 'feature',
        mode: 'fullstack',
        state: 'active',
        branch: 'feature/checkout',
        worktree: full.worktree,
        project_root: repo.main,
        pull_request: 'https://example.com/octo/alpha/pull/12',
        started_at: '2026-12-01T08:00:00.000Z',
      },
    });
    const area = page.upserts.find((i: { id: string }) => i.id === 'eff_2c4e0002');
    expect(area.title).toBe('search');
    expect(area.url).toBeNull();
    expect(area.fields).not.toHaveProperty('task');
    expect(area.fields).not.toHaveProperty('pull_request');
  });

  it("a slot lease has the example's members and fields, each of the same JSON type", async () => {
    const page = JSON.parse((await sync(home, 'lease')).stdout);
    const slot = page.upserts.find((i: { id: string }) => i.id === 'lease_1b2c0001');
    expect(shapes(slot)).toEqual(shapes(fixture('lease').upserts[0]));
    expect(slot).toMatchObject({
      title: 'slot 3',
      url: null,
      fields: {
        effort: 'eff_7f3a0001',
        kind: 'slot',
        value: '3',
        ports: ['frontend=3003', 'backend=8446'],
        services: ['frontend', 'backend'],
        expires_at: '2026-12-01T22:30:00.000Z',
        touched_at: '2026-12-01T10:30:00.000Z',
      },
    });
    const storybook = page.upserts.find((i: { id: string }) => i.id === 'lease_5d6e0002');
    expect(storybook.fields).toMatchObject({
      effort: 'eff_2c4e0002',
      kind: 'storybook',
      value: 'sb-made-up',
      ports: ['storybook=6106'],
      services: [],
    });
  });

  it("an instance has the example's members and fields, each of the same JSON type; its lease names no effort", async () => {
    const page = JSON.parse((await sync(home, 'instance')).stdout);
    const ours = page.upserts[0];
    expect(shapes(ours)).toEqual(shapes(fixture('instance').upserts[0]));
    expect(ours).toMatchObject({
      id: 'shop/unit-a-branch',
      title: 'unit-a-branch (slot 3)',
      url: null,
      updated_at: '2026-12-01T08:30:00.000Z',
      fields: {
        project: 'shop',
        instance: 'unit-a-branch',
        state: 'running',
        slot: '3',
        ports: ['db=47703', 'api=47803', 'web=47903'],
        services: ['db', 'api'],
        root: '/path/to/meta',
        state_dir: '/path/to/state',
        idle_hours: '2',
      },
    });
    const leases = JSON.parse((await sync(home, 'lease')).stdout);
    const held = leases.upserts.find((i: { id: string }) => i.id === 'lease_8c9d0003');
    expect(held.fields).not.toHaveProperty('effort');
  });

  it('a cursor it does not know prints the first page', async () => {
    const r = await sync(home, 'effort', '--cursor', 'made-up-cursor');
    expect(r.code, r.stderr).toBe(0);
    expect(JSON.parse(r.stdout).upserts).toHaveLength(2);
  });

  it("names no project_root for an effort in another checkout of the project, whose root is not the registry's", async () => {
    const second = join(dirname(repo.main), 'second');
    gitIn(dirname(repo.main), 'clone', '-q', repo.origin, second);
    const elsewhere = join(second, '.claude', 'worktrees', 'checkout');
    gitIn(second, 'worktree', 'add', '-q', '-b', 'feature/checkout', elsewhere);
    const two = homeWith(registry([{ ...fullEffort, worktree: elsewhere }], [], repo.main));
    const r = await sync(two.home, 'effort');
    two.cleanup();
    expect(r.code, r.stderr).toBe(0);
    const item = JSON.parse(r.stdout).upserts[0];
    expect(item.fields.worktree).toBe(elsewhere);
    expect(item.fields).not.toHaveProperty('project_root');
  });
});

describe('work plugin sync: reads and changes nothing', () => {
  it('leaves the registry byte for byte, holds no lock, and reads while another holds it', async () => {
    const { home, cleanup } = homeWith(registry([fullEffort], [slotLease]));
    const before = readFileSync(join(home, 'registry.json'));
    mkdirSync(join(home, 'registry.lock'));
    const started = Date.now();
    for (const kind of ['effort', 'lease', 'instance']) {
      const r = await sync(home, kind);
      expect(r.code, r.stderr).toBe(0);
    }
    expect(Date.now() - started).toBeLessThan(10_000);
    expect(readFileSync(join(home, 'registry.json')).equals(before)).toBe(true);
    expect(readdirSync(home).sort()).toEqual(['registry.json', 'registry.lock']);
    cleanup();
  });

  it('a home that does not exist is an empty, complete listing, and is not made', async () => {
    const parent = mkdtempSync(join(tmpdir(), 'workbrokr-e2e-'));
    const home = join(parent, 'not-made');
    const r = await sync(home, 'lease');
    expect(r.code, r.stderr).toBe(0);
    expect(JSON.parse(r.stdout)).toEqual({
      upserts: [],
      deletes: [],
      next_cursor: null,
      done: true,
      snapshot_complete: true,
    });
    expect(existsSync(home)).toBe(false);
    rmSync(parent, { recursive: true, force: true });
  });
});

describe('work plugin sync: more than one page', () => {
  // Long worktree paths make the first page about 3 MiB, so it must reach the pipe whole.
  const many = Array.from({ length: 501 }, (_, i) => ({
    ...fullEffort,
    id: `eff_${String(i).padStart(4, '0')}`,
    area: `area-${i}`,
    worktree: `/path/to/alpha/${'w'.repeat(6000)}-${i}`,
  }));
  const { home, cleanup } = homeWith(registry(many, []));
  afterAll(cleanup);

  it('500 records and a cursor, then the rest by that cursor, each record once', async () => {
    const first = await sync(home, 'effort');
    expect(first.code, first.stderr).toBe(0);
    expect(bytes(first.stdout)).toBeGreaterThan(3 * 1000 * 1000);
    expect(bytes(first.stdout)).toBeLessThan(5 * 1024 * 1024);
    const one = JSON.parse(first.stdout);
    checkPage(one, 'effort');
    expect(one.upserts).toHaveLength(500);
    expect(one).toMatchObject({ done: false, snapshot_complete: false });
    expect(typeof one.next_cursor).toBe('string');
    expect(one.next_cursor.startsWith('-')).toBe(false);

    const second = await sync(home, 'effort', '--cursor', one.next_cursor);
    expect(second.code, second.stderr).toBe(0);
    const two = JSON.parse(second.stdout);
    checkPage(two, 'effort');
    expect(two).toMatchObject({ next_cursor: null, done: true, snapshot_complete: true });
    const ids = [...one.upserts, ...two.upserts].map((i: { id: string }) => i.id);
    expect(new Set(ids).size).toBe(501);
    expect(ids).toEqual(many.map((e) => e.id));
  });
});

describe('work plugin sync: refusals and errors', () => {
  const { home, cleanup } = homeWith(registry([fullEffort], [slotLease]));
  afterAll(cleanup);

  const body = (stderr: string) => JSON.parse(stderr.trim().split('\n').at(-1) ?? '');
  /** A failure prints no page: stdout's one document is the same body as stderr's last line. */
  const failed = (r: { stdout: string; stderr: string }) => {
    const out = JSON.parse(r.stdout);
    expect(out).toEqual(body(r.stderr));
    expect(out).not.toHaveProperty('upserts');
    return out;
  };

  it('an unknown resource exits 2 with { code, message, details } and prints no page', async () => {
    const r = await sync(home, 'slot');
    expect(r.code).toBe(2);
    expect(failed(r)).toEqual({
      code: 'RESOURCE_UNKNOWN',
      message: expect.any(String),
      details: { resource: 'slot', resources: ['effort', 'lease', 'instance'] },
    });
  });

  it('a cursor no listing could have printed exits 2', async () => {
    for (const cursor of ['--cursor=', '--cursor=-x']) {
      const r = await sync(home, 'effort', cursor);
      expect(r.code, cursor).toBe(2);
      expect(failed(r).code).toBe('CURSOR_INVALID');
    }
  });

  it('a corrupt registry exits 1 and is left as it was', async () => {
    const broken = homeWith({});
    writeFileSync(join(broken.home, 'registry.json'), '{ not json');
    const r = await sync(broken.home, 'effort');
    expect(r.code).toBe(1);
    expect(failed(r).code).toBe('INTERNAL');
    expect(readFileSync(join(broken.home, 'registry.json'), 'utf8')).toBe('{ not json');
    broken.cleanup();
  });
});
