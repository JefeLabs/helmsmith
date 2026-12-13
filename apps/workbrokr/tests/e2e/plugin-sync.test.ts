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
import { join } from 'node:path';
import { afterAll, describe, expect, it } from 'vitest';
import { APP_ROOT, makeHome, runCli } from './helpers.js';

type FieldType = 'text' | 'enum' | 'link' | 'datetime' | 'tags' | 'ref';
type Fields = Record<string, { type: FieldType; values?: string[] }>;

/** The `[[resources.fields]]` of the plugin's manifest, in its order. */
const CONTRACT: Record<'effort' | 'lease', Fields> = {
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
};

const FIXTURES = join(APP_ROOT, 'tests', 'e2e', 'fixtures', 'contract');
const fixture = (kind: string) =>
  JSON.parse(readFileSync(join(FIXTURES, `${kind}-page.json`), 'utf8'));

const RFC3339 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(\.\d+)?(Z|[+-]\d{2}:\d{2})$/;
const isWebUrl = (v: unknown) =>
  typeof v === 'string' && /^https?:\/\/[^/?#\s]+/i.test(v) && !/[\s\p{Cc}]/u.test(v);
const bytes = (s: string) => Buffer.byteLength(s, 'utf8');

/** Every rule of a page this suite can check without the daemon: members, types, limits, fields. */
function checkPage(page: any, kind: 'effort' | 'lease'): void {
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
    expect(item.updated_at === null || RFC3339.test(item.updated_at)).toBe(true);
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
          expect(RFC3339.test(value as string), where).toBe(true);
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
function registry(efforts: unknown[], leases: unknown[]) {
  return {
    version: 1,
    projects: { alpha: { root: '/path/to/alpha', ranges: {} } },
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

function homeWith(contents: unknown): { home: string; cleanup: () => void } {
  const made = makeHome();
  writeFileSync(join(made.home, 'registry.json'), `${JSON.stringify(contents, null, 2)}\n`);
  return made;
}

const sync = (home: string, ...args: string[]) =>
  runCli(['plugin', 'sync', ...args], { home, cwd: '/' });

describe('work plugin sync: pages in the contract shape', () => {
  const { home, cleanup } = homeWith(
    registry([areaEffort, fullEffort], [storybookLease, slotLease]),
  );
  afterAll(cleanup);

  it('the contract example pages pass the same check (the check reads the contract right)', () => {
    checkPage(fixture('effort'), 'effort');
    checkPage(fixture('lease'), 'lease');
  });

  for (const kind of ['effort', 'lease'] as const) {
    it(`plugin sync ${kind} prints one page, nothing else, with every ${kind} in id order`, async () => {
      const r = await sync(home, kind);
      expect(r.code, r.stderr).toBe(0);
      expect(r.stderr).toBe('');
      expect(r.stdout.endsWith('\n')).toBe(true);
      expect(r.stdout.trimEnd().split('\n')).toHaveLength(1);
      const page = JSON.parse(r.stdout);
      checkPage(page, kind);
      expect(page.upserts.map((i: { id: string }) => i.id)).toEqual(
        kind === 'effort' ? ['eff_2c4e0002', 'eff_7f3a0001'] : ['lease_1b2c0001', 'lease_5d6e0002'],
      );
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
        worktree: '/path/to/alpha/.claude/worktrees/checkout--t-12',
        project_root: '/path/to/alpha',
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

  it('a cursor it does not know prints the first page', async () => {
    const r = await sync(home, 'effort', '--cursor', 'made-up-cursor');
    expect(r.code, r.stderr).toBe(0);
    expect(JSON.parse(r.stdout).upserts).toHaveLength(2);
  });
});

describe('work plugin sync: reads and changes nothing', () => {
  it('leaves the registry byte for byte, holds no lock, and reads while another holds it', async () => {
    const { home, cleanup } = homeWith(registry([fullEffort], [slotLease]));
    const before = readFileSync(join(home, 'registry.json'));
    mkdirSync(join(home, 'registry.lock'));
    const started = Date.now();
    for (const kind of ['effort', 'lease']) {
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
      details: { resource: 'slot', resources: ['effort', 'lease'] },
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
