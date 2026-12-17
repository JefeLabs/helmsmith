import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { WorkkitError } from './errors.js';
import { isReservedEnvName, loadManifest, validateManifest } from './manifest.js';
import { minimal, stackManifest } from './testing/manifests.js';

const refusal = (fn: () => unknown): WorkkitError => {
  try {
    fn();
  } catch (err) {
    expect(err).toBeInstanceOf(WorkkitError);
    return err as WorkkitError;
  }
  throw new Error('expected a refusal');
};

describe('validateManifest', () => {
  it('fills defaults', () => {
    const m = validateManifest(minimal);
    expect(m.protectedBranches).toEqual(['develop']);
    expect(m.branch.types).toEqual(['feature', 'chore', 'fix']);
    expect(m.slots).toEqual({ count: 10, reserved: [0] });
    expect(m.expiry).toEqual({ slotHours: 12, commonsHours: 4, storybookHours: 2 });
    expect(m.worktreeRoot).toBe('.claude/worktrees');
    expect(m.env.file).toBe('.env.slot');
    // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest template placeholder
    expect(m.env.template.STORYBROKR_HOST).toBe('${STORYBROKR_HOST}');
  });
  it('rejects an area that is an ancestor of another', () => {
    expect(() => validateManifest({ ...minimal, areas: { shop: {}, 'shop/cart': {} } })).toThrow(
      /shop.*ancestor.*shop\/cart/,
    );
  });
  it('rejects a service without a port, a port without a service, and a reserved slot out of range', () => {
    expect(() =>
      validateManifest({ ...minimal, ports: { services: { frontend: { base: 3000 } } } }),
    ).toThrow(/backend.*port/);
    expect(() => validateManifest({ ...minimal, slots: { count: 3, reserved: [5] } })).toThrow(
      /reserved/,
    );
  });
  it('rejects a template variable the env cannot resolve', () => {
    expect(() =>
      // biome-ignore lint/suspicious/noTemplateCurlyInString: a manifest placeholder, on purpose
      validateManifest({ ...minimal, env: { file: '.env', template: { X: '${PORT_NOPE}' } } }),
    ).toThrow(/PORT_NOPE/);
  });
  it('accepts seed, service modes, structured extraScopes, and sharedScopes', () => {
    const m = validateManifest({
      ...minimal,
      seed: ['.scripts-tools/worktree-seed.sh .'],
      services: {
        ...minimal.services,
        backend: { ...minimal.services.backend, modes: ['backend', 'fullstack'] },
      },
      areas: {
        'org/dashboard': {
          module: 'dashboard',
          extraScopes: { frontend: ['app-ui/widgets/**'], backend: ['svc/shared/**'] },
          sharedScopes: ['app-ui/components/discover-schools/dashboards/**'],
        },
      },
    });
    expect(m.seed).toEqual(['.scripts-tools/worktree-seed.sh .']);
    expect(m.areas['org/dashboard'].sharedScopes).toEqual([
      'app-ui/components/discover-schools/dashboards/**',
    ]);
  });
  it('rejects area names containing double-dash (--)', () => {
    expect(() =>
      validateManifest({ ...minimal, areas: { 'org/my--area': { module: 'x' } } }),
    ).toThrow(/areas/);
  });
});

describe('loadManifest', () => {
  const dirs: string[] = [];
  afterEach(() => {
    for (const d of dirs) rmSync(d, { recursive: true, force: true });
  });
  const dir = () => {
    const d = mkdtempSync(join(tmpdir(), 'wk-man-'));
    dirs.push(d);
    return d;
  };

  it('loads .json, .mjs and .ts', async () => {
    const a = dir();
    writeFileSync(join(a, 'helmsmith.config.json'), JSON.stringify(minimal));
    expect((await loadManifest(a)).project).toBe('demo');
    const b = dir();
    writeFileSync(join(b, 'helmsmith.config.mjs'), `export default ${JSON.stringify(minimal)};`);
    expect((await loadManifest(b)).project).toBe('demo');
    const c = dir();
    writeFileSync(
      join(c, 'helmsmith.config.ts'),
      `const m = ${JSON.stringify(minimal)} as const;\nexport default m;`,
    );
    expect((await loadManifest(c)).project).toBe('demo');
  });
  it('names the repo when no manifest exists', async () => {
    await expect(loadManifest(dir())).rejects.toMatchObject({ code: 'MANIFEST_NOT_FOUND' });
  });
});

describe('branch names', () => {
  it('rejects a protected branch or base branch that is not a plain ref name', () => {
    expect(() =>
      validateManifest({ ...minimal, protectedBranches: ['develop', '"; rm -rf /; "'] }),
    ).toThrow(/protectedBranches/);
    expect(() => validateManifest({ ...minimal, baseBranch: 'dev $(id)' })).toThrow(/baseBranch/);
    expect(validateManifest({ ...minimal, baseBranch: 'release/v1.2' }).baseBranch).toBe(
      'release/v1.2',
    );
  });
});

describe('stack section', () => {
  it('accepts the stack fixture and keeps repo keys, secrets and browser', () => {
    const m = validateManifest(stackManifest);
    expect(m.stack?.repos).toEqual({ api: 'shop-api', web: 'shop-web' });
    expect(m.services.api.repo).toBe('api');
    expect(m.stack?.browser).toEqual({ open: 'web', allow: [] });
  });
  it('a manifest with no stack section is unchanged', () => {
    expect(validateManifest(minimal).stack).toBeUndefined();
  });
  it.each([
    [
      {
        services: {
          ...stackManifest.services,
          api: { ...stackManifest.services.api, repo: 'docs' },
        },
      },
      'service "api" names repo "docs", which stack.repos does not declare',
    ],
    [
      { refresh: [{ repo: 'docs', always: true, run: 'true' }] },
      'refresh[0] names repo "docs", which stack.repos does not declare',
    ],
    [
      { stack: { ...stackManifest.stack, repos: { api: 'shop-api', web: 'shop-api' } } },
      'stack.repos.api and stack.repos.web both name "shop-api"',
    ],
    [
      { stack: { ...stackManifest.stack, secrets: ['PORT_X'] } },
      'stack.secrets names PORT_X, which workbrokr sets itself or the system needs; choose another name',
    ],
    [
      { stack: { ...stackManifest.stack, secrets: ['KEY_A', 'KEY_A'] } },
      'stack.secrets names KEY_A twice',
    ],
    [
      { stack: { ...stackManifest.stack, browser: { open: 'queue', allow: [] } } },
      'stack.browser.open names "queue", which is not a service with a port',
    ],
  ])('refuses %j with its sentence', (over, sentence) => {
    const err = refusal(() => validateManifest({ ...stackManifest, ...over }));
    expect(err.code).toBe('MANIFEST_INVALID');
    expect(err.message).toContain(sentence);
  });
  it.each([
    [{ repos: { api: 'shop-api', web: 'shop-web', API: 'shop-docs' } }, 'stack.repos'],
    [{ repos: { api: '../shop-api', web: 'shop-web' } }, 'stack.repos.api'],
    [{ repos: { api: '..', web: 'shop-web' } }, 'stack.repos.api'],
    [{ browser: { open: 'web', allow: ['https://x'] } }, 'stack.browser.allow'],
  ])('refuses %j as not plain, at %s', (over, path) => {
    // every other part of the stack stays valid, so only the pattern under test can refuse it
    const err = refusal(() =>
      validateManifest({ ...stackManifest, stack: { ...stackManifest.stack, ...over } }),
    );
    expect(err.code).toBe('MANIFEST_INVALID');
    expect(err.message).toContain(path);
  });
  it('strips stack.snapshots and stack.measures, which this release does not read', () => {
    const m = validateManifest({
      ...stackManifest,
      stack: { ...stackManifest.stack, snapshots: { seed: {} }, measures: {} },
    });
    expect(Object.keys(m.stack ?? {}).sort()).toEqual(['browser', 'repos', 'secrets']);
  });
  it('a template may reference COMPOSE_PROJECT_NAME and REPO_<KEY>', () => {
    expect(() =>
      validateManifest({
        ...stackManifest,
        env: {
          file: '.env.slot',
          // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
          template: { C: '${COMPOSE_PROJECT_NAME}', A: '${REPO_API}' },
        },
      }),
    ).not.toThrow();
    // a key the stack does not declare is still refused
    expect(() =>
      validateManifest({
        ...stackManifest,
        // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
        env: { file: '.env.slot', template: { D: '${REPO_DOCS}' } },
      }),
    ).toThrow(/REPO_DOCS/);
  });
  it('a COMPOSE_PROJECT_NAME template that drops the slot is refused', () => {
    // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
    for (const name of ['shop', 'x-${AREA}']) {
      const err = refusal(() =>
        validateManifest({
          ...minimal,
          env: { file: '.env.slot', template: { COMPOSE_PROJECT_NAME: name } },
        }),
      );
      expect(err.code).toBe('MANIFEST_INVALID');
      expect(err.message).toBe(
        // biome-ignore lint/suspicious/noTemplateCurlyInString: the message names the placeholders
        'env.template.COMPOSE_PROJECT_NAME must contain ${SLOT} or ${COMPOSE_PROJECT_NAME}, so that each slot is its own Compose project',
      );
    }
  });
  it('isReservedEnvName', () => {
    for (const n of [
      'SLOT',
      'PATH',
      'HOME',
      'COMPOSE_PROJECT_NAME',
      'PORT_WEB',
      'REPO_API',
      'HELMSMITH_HOME',
      'LD_PRELOAD',
      'DYLD_X',
      'AREA',
      'MODE',
    ])
      expect(isReservedEnvName(n)).toBe(true);
    expect(isReservedEnvName('PAYMENTS_TEST_KEY')).toBe(false);
  });
});
