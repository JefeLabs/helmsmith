import { dirname, join } from 'node:path';
import { describe, expect, it } from 'vitest';
import {
  type Effort,
  exitCodeFor,
  type Lease,
  type RegistryFile,
  WorkkitError,
} from '../core/index.js';
import { gitIn, makeRepo } from '../core/testing/index.js';
import { PAGE_LIMITS, type SyncItem, type SyncPage, syncPage } from './plugin-sync.js';

const owner = { session: 's1', pid: 1 };
/** For the made-up paths below: every root is taken as its worktree's own checkout. */
const anyRoot = () => true;

function effort(over: Partial<Effort> = {}): Effort {
  return {
    id: 'eff_7f3a0001',
    project: 'alpha',
    area: 'checkout',
    task: 't-12',
    type: 'feature',
    mode: 'fullstack',
    branch: 'feature/checkout',
    worktree: '/path/to/alpha/.claude/worktrees/checkout',
    owner,
    state: 'active',
    scopes: ['src/checkout/**'],
    commons: [],
    leases: ['lease_1b2c0001'],
    notices: [],
    started: '2026-12-01T08:00:00.000Z',
    lastActivity: '2026-12-01T10:30:00.000Z',
    pr: { number: 12, url: 'https://example.com/octo/alpha/pull/12', draft: false },
    ...over,
  };
}

function lease(over: Partial<Lease> = {}): Lease {
  return {
    id: 'lease_1b2c0001',
    project: 'alpha',
    kind: 'slot',
    value: 3,
    ports: { frontend: 3003, backend: 8446 },
    pids: { frontend: 4101, backend: 4102 },
    signatures: { frontend: 'sig-a', backend: 'sig-b' },
    owner,
    effort: 'eff_7f3a0001',
    created: '2026-12-01T08:00:00.000Z',
    touched: '2026-12-01T10:30:00.000Z',
    expires: '2026-12-01T22:30:00.000Z',
    ...over,
  };
}

function registry(over: Partial<RegistryFile> = {}): RegistryFile {
  return {
    version: 1,
    projects: { alpha: { root: '/path/to/alpha', ranges: {} } },
    leases: [lease()],
    efforts: [effort()],
    notices: [],
    ...over,
  };
}

const only = (page: SyncPage): SyncItem => {
  expect(page.upserts).toHaveLength(1);
  return page.upserts[0];
};

const refusal = (fn: () => unknown): WorkkitError => {
  try {
    fn();
  } catch (err) {
    expect(err).toBeInstanceOf(WorkkitError);
    return err as WorkkitError;
  }
  throw new Error('expected a refusal');
};

describe('work plugin sync effort: one record per effort', () => {
  it("carries the contract's fields, with the project folder taken from the projects table", () => {
    const item = only(syncPage(registry(), 'effort', undefined, PAGE_LIMITS, anyRoot));
    expect(item).toEqual({
      id: 'eff_7f3a0001',
      title: 'checkout (t-12)',
      url: 'https://example.com/octo/alpha/pull/12',
      updated_at: '2026-12-01T10:30:00.000Z',
      version: expect.stringMatching(/^[0-9a-f]{64}$/),
      fields: {
        project: 'alpha',
        area: 'checkout',
        task: 't-12',
        branch_type: 'feature',
        mode: 'fullstack',
        state: 'active',
        branch: 'feature/checkout',
        worktree: '/path/to/alpha/.claude/worktrees/checkout',
        project_root: '/path/to/alpha',
        pull_request: 'https://example.com/octo/alpha/pull/12',
        started_at: '2026-12-01T08:00:00.000Z',
      },
    });
  });

  it('leaves out a task, a pull request and a project folder it does not have', () => {
    const item = only(
      syncPage(
        registry({ projects: {}, efforts: [effort({ task: undefined, pr: undefined })] }),
        'effort',
      ),
    );
    expect(item.title).toBe('checkout');
    expect(item.url).toBeNull();
    expect(Object.keys(item.fields)).toEqual([
      'project',
      'area',
      'branch_type',
      'mode',
      'state',
      'branch',
      'worktree',
      'started_at',
    ]);
  });

  it('lists every state the registry holds under its own name', () => {
    const states = ['starting', 'active', 'parked', 'finished'] as const;
    const page = syncPage(
      registry({ efforts: states.map((state, i) => effort({ id: `eff_${i}`, state })) }),
      'effort',
    );
    expect(page.upserts.map((i) => i.fields.state)).toEqual([...states]);
  });
});

describe("project_root: only the effort's own checkout", () => {
  it('names the root for a worktree of that checkout, wherever it lies, and never for another checkout of the project', () => {
    const repo = makeRepo();
    try {
      const outer = dirname(repo.main);
      // the manifest's worktreeRoot may lie outside the repository: no prefix test will do
      const inFirst = join(outer, 'first-worktrees', 'a');
      gitIn(repo.main, 'worktree', 'add', '-q', '-b', 'feature/a', inFirst);
      const second = join(outer, 'second');
      gitIn(outer, 'clone', '-q', repo.origin, second);
      const inSecond = join(second, '.claude', 'worktrees', 'b');
      gitIn(second, 'worktree', 'add', '-q', '-b', 'feature/b', inSecond);
      const r = registry({
        // as the registry holds it: maybe through a symlink (a temp folder on macOS is one)
        projects: { alpha: { root: repo.main, ranges: {} } },
        efforts: [
          effort({ id: 'eff_a', worktree: inFirst }),
          effort({ id: 'eff_b', worktree: inSecond }),
          effort({ id: 'eff_c', worktree: join(outer, 'gone') }),
        ],
      });
      const roots = syncPage(r, 'effort').upserts.map((i) => [i.id, i.fields.project_root]);
      expect(roots).toEqual([
        ['eff_a', repo.main],
        ['eff_b', undefined],
        ['eff_c', undefined],
      ]);
    } finally {
      repo.cleanup();
    }
  });
});

describe('work plugin sync lease: one record per lease', () => {
  it('carries its effort as parent, its value as text, its ports as name=port tags and the services it started', () => {
    const item = only(syncPage(registry(), 'lease'));
    expect(item).toEqual({
      id: 'lease_1b2c0001',
      title: 'slot 3',
      url: null,
      updated_at: '2026-12-01T10:30:00.000Z',
      version: expect.stringMatching(/^[0-9a-f]{64}$/),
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
  });

  it('lists a Storybook lease, which started no service, and a shared area, which has no ports', () => {
    const page = syncPage(
      registry({
        leases: [
          lease({
            id: 'lease_a',
            kind: 'storybook',
            value: 'sb-42',
            ports: { storybook: 6106 },
            pids: undefined,
            signatures: undefined,
          }),
          lease({
            id: 'lease_b',
            kind: 'commons',
            value: 'auth',
            ports: undefined,
            pids: undefined,
            signatures: undefined,
          }),
        ],
      }),
      'lease',
    );
    expect(page.upserts.map((i) => [i.title, i.fields.ports, i.fields.services])).toEqual([
      ['storybook sb-42', ['storybook=6106'], []],
      ['commons auth', [], []],
    ]);
  });
});

describe('work plugin sync instance: one record per instance lease', () => {
  const instanceLease = (step: string | null = null): Lease =>
    lease({
      id: 'lease_9a8b0001',
      project: 'shop',
      value: 3,
      ports: { db: 47403, api: 47503, web: 47603 },
      pids: { db: 4101, api: 4102 },
      signatures: { db: 'sig-a', api: 'sig-b' },
      effort: 'instance:unit-a-branch',
      created: '2026-12-01T08:00:00.000Z',
      touched: '2026-12-01T08:30:00.000Z',
      expires: '2026-12-01T10:30:00.000Z',
      instance: {
        name: 'unit-a-branch',
        root: '/path/to/meta',
        repos: { api: '/path/to/api' },
        stateDir: '/path/to/state',
        state: 'running',
        step,
        idleHours: 2,
      },
    });

  it('instance: one item per instance lease, fields in the contract shape', () => {
    const reg = registry({ efforts: [], leases: [instanceLease()] });
    const item = only(syncPage(reg, 'instance', undefined, PAGE_LIMITS, anyRoot));
    expect(item.id).toBe('shop/unit-a-branch');
    expect(item.title).toBe('unit-a-branch (slot 3)');
    expect(item.url).toBeNull();
    expect(item.updated_at).toBe('2026-12-01T08:30:00.000Z');
    expect(item.fields).toEqual({
      project: 'shop',
      instance: 'unit-a-branch',
      state: 'running',
      slot: '3',
      ports: ['db=47403', 'api=47503', 'web=47603'],
      services: ['db', 'api'],
      root: '/path/to/meta',
      state_dir: '/path/to/state',
      idle_hours: '2',
      started_at: '2026-12-01T08:00:00.000Z',
      expires_at: '2026-12-01T10:30:00.000Z',
      touched_at: '2026-12-01T08:30:00.000Z',
    });
    expect(
      only(syncPage(reg, 'lease', undefined, PAGE_LIMITS, anyRoot)).fields.effort,
    ).toBeUndefined();
    expect(syncPage(reg, 'effort', undefined, PAGE_LIMITS, anyRoot).upserts).toEqual([]);
  });

  it('lists the step a start is on, after its state, and no lease that is no instance', () => {
    const reg = registry({ leases: [lease(), instanceLease('starting api')] });
    const item = only(syncPage(reg, 'instance'));
    expect(Object.keys(item.fields).slice(0, 4)).toEqual(['project', 'instance', 'state', 'step']);
    expect(item.fields.step).toBe('starting api');
  });
});

describe('version: changes when the listed record does, and only then', () => {
  const versionOf = (r: RegistryFile, kind: 'effort' | 'lease') =>
    only(syncPage(r, kind, undefined, PAGE_LIMITS, anyRoot)).version;

  it('is the same for the same record, whatever the registry holds besides', () => {
    const v = versionOf(registry(), 'effort');
    expect(versionOf(registry(), 'effort')).toBe(v);
    // owner, participants, notices and scopes are not listed
    const unlisted = effort({ owner: { session: 's2', pid: 9 }, notices: [], scopes: ['x/**'] });
    expect(versionOf(registry({ efforts: [unlisted] }), 'effort')).toBe(v);
  });

  it('changes with a worktree or a project folder that moved without any activity', () => {
    const v = versionOf(registry(), 'effort');
    const moved = effort({ worktree: '/path/to/alpha/.claude/worktrees/checkout-2' });
    expect(versionOf(registry({ efforts: [moved] }), 'effort')).not.toBe(v);
    const rooted = registry({ projects: { alpha: { root: '/path/to/alpha-2', ranges: {} } } });
    expect(versionOf(rooted, 'effort')).not.toBe(v);
  });

  it('changes with the services a lease started, though it was not touched', () => {
    const v = versionOf(registry(), 'lease');
    const fewer = lease({ pids: { backend: 4102 } });
    expect(versionOf(registry({ leases: [fewer] }), 'lease')).not.toBe(v);
  });
});

describe('a page and its cursor', () => {
  const ids = (page: SyncPage) => page.upserts.map((i) => i.id);
  const five = registry({
    efforts: ['eff_d', 'eff_b', 'eff_e', 'eff_a', 'eff_c'].map((id) => effort({ id })),
  });

  it('holds every record in id order, done and complete, with no deletes and no cursor', () => {
    const page = syncPage(five, 'effort');
    expect(Object.keys(page)).toEqual([
      'upserts',
      'deletes',
      'next_cursor',
      'done',
      'snapshot_complete',
    ]);
    expect(ids(page)).toEqual(['eff_a', 'eff_b', 'eff_c', 'eff_d', 'eff_e']);
    expect(page).toMatchObject({
      deletes: [],
      next_cursor: null,
      done: true,
      snapshot_complete: true,
    });
    for (const item of page.upserts) {
      expect(Object.keys(item)).toEqual(['id', 'title', 'url', 'updated_at', 'version', 'fields']);
    }
  });

  it('is an empty, done, complete page for an empty registry', () => {
    expect(syncPage(registry({ efforts: [], leases: [] }), 'lease')).toEqual({
      upserts: [],
      deletes: [],
      next_cursor: null,
      done: true,
      snapshot_complete: true,
    });
  });

  it('past the page size, walks every record once by its cursor, and only the last page is done', () => {
    const limits = { maxItems: 2, maxBytes: 4 * 1024 * 1024 };
    const first = syncPage(five, 'effort', undefined, limits);
    expect(ids(first)).toEqual(['eff_a', 'eff_b']);
    expect(first).toMatchObject({ done: false, snapshot_complete: false });
    expect(first.next_cursor).toEqual(expect.any(String));
    const second = syncPage(five, 'effort', first.next_cursor ?? undefined, limits);
    expect(ids(second)).toEqual(['eff_c', 'eff_d']);
    expect(second.next_cursor).not.toBe(first.next_cursor);
    expect(second.done).toBe(false);
    const last = syncPage(five, 'effort', second.next_cursor ?? undefined, limits);
    expect(ids(last)).toEqual(['eff_e']);
    expect(last).toMatchObject({ next_cursor: null, done: true, snapshot_complete: true });
  });

  it('a cursor can be given back as it is: never empty, no leading -, no line break, at most 4 KiB', () => {
    const limits = { maxItems: 1, maxBytes: 4 * 1024 * 1024 };
    const dashed = registry({ efforts: [effort({ id: '-x' }), effort({ id: '-y' })] });
    const page = syncPage(dashed, 'effort', undefined, limits);
    const cursor = page.next_cursor ?? '';
    expect(cursor.length).toBeGreaterThan(0);
    expect(cursor.startsWith('-')).toBe(false);
    expect(Buffer.byteLength(cursor)).toBeLessThanOrEqual(4096);
    expect(ids(syncPage(dashed, 'effort', cursor, limits))).toEqual(['-y']);
  });

  it('neither repeats nor skips a record when others come or go between pages', () => {
    const limits = { maxItems: 2, maxBytes: 4 * 1024 * 1024 };
    const first = syncPage(five, 'effort', undefined, limits);
    const changed = registry({
      efforts: ['eff_0', 'eff_b', 'eff_c', 'eff_d', 'eff_e'].map((id) => effort({ id })),
    });
    const second = syncPage(changed, 'effort', first.next_cursor ?? undefined, limits);
    expect(ids(second)).toEqual(['eff_c', 'eff_d']);
  });

  it('stops a page before its bytes pass the budget, and never sends an empty page that is not done', () => {
    const one = Buffer.byteLength(JSON.stringify(syncPage(five, 'effort').upserts[0]));
    const page = syncPage(five, 'effort', undefined, { maxItems: 500, maxBytes: one * 2 + 10 });
    expect(ids(page)).toEqual(['eff_a', 'eff_b']);
    expect(page.done).toBe(false);
    const tiny = syncPage(five, 'effort', undefined, { maxItems: 500, maxBytes: 1 });
    expect(ids(tiny)).toEqual(['eff_a']);
  });

  it("continues after a cursor's own id when that record was removed between pages", () => {
    const limits = { maxItems: 2, maxBytes: 4 * 1024 * 1024 };
    const first = syncPage(five, 'effort', undefined, limits);
    expect(first.next_cursor).toBe('effort:eff_b');
    const without = registry({
      efforts: ['eff_a', 'eff_c', 'eff_d', 'eff_e'].map((id) => effort({ id })),
    });
    expect(ids(syncPage(without, 'effort', first.next_cursor ?? undefined, limits))).toEqual([
      'eff_c',
      'eff_d',
    ]);
  });

  it('is an empty, done, complete page for a cursor past the last id', () => {
    expect(syncPage(five, 'effort', 'effort:eff_z')).toEqual({
      upserts: [],
      deletes: [],
      next_cursor: null,
      done: true,
      snapshot_complete: true,
    });
  });

  it("treats a cursor it does not know as none, another resource's included: the first page", () => {
    const limits = { maxItems: 2, maxBytes: 4 * 1024 * 1024 };
    for (const cursor of ['garbage', 'lease:eff_c', 'effort:', 'effort', 'EFFORT:eff_c']) {
      expect(ids(syncPage(five, 'effort', cursor, limits)), cursor).toEqual(['eff_a', 'eff_b']);
    }
  });
});

describe('refusals: exit 2 with a code', () => {
  it('refuses a resource it does not list', () => {
    const err = refusal(() => syncPage(registry(), 'slot'));
    expect(err.code).toBe('RESOURCE_UNKNOWN');
    expect(err.message).toBe(
      'work plugin sync lists effort, lease and instance; "slot" is none of them',
    );
    expect(err.details).toEqual({ resource: 'slot', resources: ['effort', 'lease', 'instance'] });
    expect(exitCodeFor(err.code)).toBe(2);
  });

  it('refuses a cursor no listing could have printed', () => {
    const [ls, ps] = [0x2028, 0x2029].map((c) => String.fromCodePoint(c));
    for (const cursor of [
      '',
      '-effort:x',
      'a\nb',
      'a\rb',
      'a\u0085b',
      `a${ls}b`,
      `a${ps}b`,
      'a\0b',
      'x'.repeat(4097),
    ]) {
      const err = refusal(() => syncPage(registry(), 'effort', cursor));
      expect(err.code, JSON.stringify(cursor.slice(0, 10))).toBe('CURSOR_INVALID');
      expect(exitCodeFor(err.code)).toBe(2);
    }
  });
});

describe('a value the contract would refuse never reaches the page', () => {
  it('cuts a title to 512 characters, counting characters and not UTF-16 units', () => {
    const area = '\u{1F600}'.repeat(600);
    const item = only(
      syncPage(registry({ efforts: [effort({ area, task: undefined })] }), 'effort'),
    );
    expect([...item.title]).toHaveLength(512);
    expect(item.fields.area).toBe(area);
  });

  it('keeps at most 50 tags of at most 128 characters', () => {
    const ports = Object.fromEntries(
      Array.from({ length: 60 }, (_, i) => [`${'s'.repeat(200)}${i}`, 4000 + i]),
    );
    const item = only(syncPage(registry({ leases: [lease({ ports, pids: ports })] }), 'lease'));
    for (const key of ['ports', 'services']) {
      const tags = item.fields[key] as string[];
      expect(tags).toHaveLength(50);
      for (const tag of tags) expect([...tag].length).toBeLessThanOrEqual(128);
    }
  });

  it('gives a pull request only when it is a plain web address', () => {
    const withPr = (url: string) => {
      const efforts = [effort({ pr: { number: 1, url, draft: false } })];
      return only(syncPage(registry({ efforts }), 'effort'));
    };
    for (const url of [
      'javascript:alert(1)',
      'https://exa mple.com/pull/1',
      'https:///pull/1',
      'http:example.com',
      'ftp://example.com/x',
      `https://example.com/${'x'.repeat(4096)}`,
      'https://example.com:99999/x',
    ]) {
      const item = withPr(url);
      expect(item.url, url.slice(0, 40)).toBeNull();
      expect(item.fields).not.toHaveProperty('pull_request');
    }
    for (const url of [
      'HTTPS://example.com/a',
      'http://[::1]:8080/a',
      'https://user@example.com',
    ]) {
      const item = withPr(url);
      expect(item.url).toBe(url);
      expect(item.fields.pull_request).toBe(url);
    }
  });

  it('leaves out a time that is not RFC 3339', () => {
    const efforts = [effort({ started: 'yesterday', lastActivity: '2026-12-01' })];
    const item = only(syncPage(registry({ efforts }), 'effort'));
    expect(item.updated_at).toBeNull();
    expect(item.fields).not.toHaveProperty('started_at');
  });

  it('leaves out a date or an hour that does not exist, which Date.parse would take', () => {
    for (const bad of [
      '2026-02-30T10:00:00Z',
      '2026-04-31T10:00:00Z',
      '2025-02-29T10:00:00Z',
      '2026-12-01T24:00:00Z',
      '2026-12-01T10:00:00+24:00',
    ]) {
      const efforts = [effort({ started: bad, lastActivity: bad })];
      const item = only(syncPage(registry({ efforts }), 'effort'));
      expect(item.updated_at, bad).toBeNull();
      expect(item.fields, bad).not.toHaveProperty('started_at');
    }
    for (const good of ['2028-02-29T23:59:59Z', '2026-12-01T10:30:00.123+05:30']) {
      const efforts = [effort({ started: good, lastActivity: good })];
      const item = only(syncPage(registry({ efforts }), 'effort'));
      expect([item.updated_at, item.fields.started_at], good).toEqual([good, good]);
    }
  });

  it('leaves out a parent that is no id, and a value that is no text', () => {
    const item = only(
      syncPage(
        registry({
          leases: [lease({ effort: '', value: { odd: true } as unknown as string })],
        }),
        'lease',
      ),
    );
    expect(item.fields).not.toHaveProperty('effort');
    expect(item.fields).not.toHaveProperty('value');
  });

  it('skips a record whose id could not be a cursor, and lists a repeated id once', () => {
    const page = syncPage(
      registry({
        efforts: [
          effort({ id: '' }),
          effort({ id: 'eff_a\nb' }),
          effort({ id: 'x'.repeat(4096) }),
          effort({ id: 'eff_ok', area: 'first' }),
          effort({ id: 'eff_ok', area: 'second' }),
        ],
      }),
      'effort',
    );
    expect(page.upserts.map((i) => [i.id, i.fields.area])).toEqual([['eff_ok', 'first']]);
  });

  it('makes a lone UTF-16 surrogate U+FFFD, which a strict JSON reader takes, in text, tags and ids', () => {
    const lone = String.fromCharCode(0xd800);
    const replaced = String.fromCodePoint(0xfffd);
    const escaped = `${String.fromCharCode(92)}ud8`; // how JSON.stringify writes a lone one
    const r = registry({
      efforts: [effort({ id: `eff_${lone}`, area: `cart${lone}`, task: undefined })],
      leases: [lease({ effort: `eff_${lone}`, ports: { [`web${lone}`]: 3003 }, pids: {} })],
    });
    const e = only(syncPage(r, 'effort'));
    const l = only(syncPage(r, 'lease'));
    for (const page of [e, l]) expect(JSON.stringify(page).toLowerCase()).not.toContain(escaped);
    expect(e.id).toBe(`eff_${replaced}`);
    expect([e.title, e.fields.area]).toEqual([`cart${replaced}`, `cart${replaced}`]);
    expect(l.fields.effort).toBe(e.id);
    expect(l.fields.ports).toEqual([`web${replaced}=3003`]);
  });

  it('still lists on a Node without toWellFormed (18 or 19), leaving values as they are', () => {
    const saved = Object.getOwnPropertyDescriptor(String.prototype, 'toWellFormed');
    expect(saved).toBeDefined();
    delete (String.prototype as { toWellFormed?: unknown }).toWellFormed;
    try {
      expect(only(syncPage(registry(), 'effort')).fields.area).toBe('checkout');
    } finally {
      Object.defineProperty(String.prototype, 'toWellFormed', saved as PropertyDescriptor);
    }
  });

  it('skips a record whose fields are over 64 KiB', () => {
    const page = syncPage(
      registry({
        efforts: [
          effort({ id: 'eff_big', worktree: `/path/${'x'.repeat(70_000)}` }),
          effort({ id: 'eff_ok' }),
        ],
      }),
      'effort',
    );
    expect(page.upserts.map((i) => i.id)).toEqual(['eff_ok']);
  });
});
