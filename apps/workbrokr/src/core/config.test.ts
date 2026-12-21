import { existsSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { emitInstanceConfig, emitWorktreeConfig, renderTemplate, slotVars } from './config.js';
import { Git } from './git.js';
import { validateManifest } from './manifest.js';
import { portsForSlot } from './ports.js';
import { makeRepo } from './testing/fixture-repo.js';
import { minimal, stackManifest } from './testing/manifests.js';

describe('config', () => {
  it('renders known variables and refuses unknown ones', () => {
    // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
    expect(renderTemplate('p=${PORT_BACKEND}', { PORT_BACKEND: '8444' })).toBe('p=8444');
    // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
    expect(() => renderTemplate('${NOPE}', {})).toThrow(/NOPE/);
  });

  it('writes .slot, the env file and the log dir for a fullstack effort', () => {
    const wt = mkdtempSync(join(tmpdir(), 'wk-cfg-'));
    const out = emitWorktreeConfig({
      m: validateManifest(minimal),
      worktree: wt,
      slot: 3,
      ports: { frontend: 3003, backend: 8446 },
      area: 'shop/cart',
      branch: 'feature/shop/cart',
    });
    expect(readFileSync(join(wt, '.slot'), 'utf8')).toBe('3\n');
    expect(readFileSync(out.envFile, 'utf8')).toContain('PORT_BACKEND=8446');
    expect(readFileSync(out.envFile, 'utf8')).toContain('SLOT=3');
    expect(out.logDir).toBe(join(wt, '.logs'));
    expect(existsSync(out.logDir)).toBe(true);
    expect(out.vars.AREA).toBe('shop/cart');
    expect(out.vars.STORYBROKR_HOST).toBe(wt);
    expect(readFileSync(out.envFile, 'utf8')).toContain(`STORYBROKR_HOST=${wt}`);
  });

  it('writes no .slot, an empty SLOT, and resolves STORYBROKR_HOST with storybook.hostRoot when configured', () => {
    const wt = mkdtempSync(join(tmpdir(), 'wk-cfg-'));
    const out = emitWorktreeConfig({
      m: validateManifest({ ...minimal, storybook: { hostRoot: 'app-ui' } }),
      worktree: wt,
      ports: {},
      storybookPort: 6103,
      area: 'shop/cart',
      branch: 'feature/shop/cart',
    });
    expect(existsSync(join(wt, '.slot'))).toBe(false);
    expect(readFileSync(out.envFile, 'utf8')).toContain('SLOT=\n');
    expect(out.vars.PORT_STORYBOOK).toBe('6103');
    expect(out.vars.STORYBROKR_HOST).toBe(join(wt, 'app-ui'));
    expect(readFileSync(out.envFile, 'utf8')).toContain(`STORYBROKR_HOST=${join(wt, 'app-ui')}`);
  });

  it('keeps the emitted files out of git status through the repo-wide exclude file', () => {
    const f = makeRepo();
    try {
      const g = new Git(f.main);
      const wt = join(f.main, '.claude/worktrees/shop/cart');
      g.worktreeAdd(wt, 'feature/shop/cart', 'origin/develop');
      emitWorktreeConfig({
        m: validateManifest(minimal),
        worktree: wt,
        slot: 2,
        ports: { frontend: 3002, backend: 8445 },
        area: 'shop/cart',
        branch: 'feature/shop/cart',
      });
      expect(new Git(wt).isDirty()).toBe(false);
      expect(g.isDirty()).toBe(false);
    } finally {
      f.cleanup();
    }
  });
});

describe('COMPOSE_PROJECT_NAME and REPO_<KEY>', () => {
  const m = validateManifest(minimal);
  it('a slot names its Compose project; no slot leaves the name unset', () => {
    expect(slotVars(m, { slot: 3, ports: portsForSlot(m, 3) }).COMPOSE_PROJECT_NAME).toBe(
      'demo-s3',
    );
    expect(Object.hasOwn(slotVars(m, { ports: {} }), 'COMPOSE_PROJECT_NAME')).toBe(false);
  });
  it('with no slot, the env file has no COMPOSE_PROJECT_NAME line and other lines see it empty', () => {
    const own = validateManifest({
      ...minimal,
      env: {
        file: '.env.slot',
        // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
        template: { COMPOSE_PROJECT_NAME: 'x-${SLOT}', C: 'c-${COMPOSE_PROJECT_NAME}' },
      },
    });
    const wt = mkdtempSync(join(tmpdir(), 'wk-cfg-'));
    const out = emitWorktreeConfig({
      m: own,
      worktree: wt,
      ports: {},
      area: 'shop/cart',
      branch: 'feature/shop/cart',
    });
    expect(readFileSync(out.envFile, 'utf8')).toBe('C=c-\n');
    expect(Object.hasOwn(out.vars, 'COMPOSE_PROJECT_NAME')).toBe(false);
  });
  it('a template whose rendered name Compose would refuse is refused, without the value', () => {
    for (const template of [
      // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
      { COMPOSE_PROJECT_NAME: '${BRANCH}-${SLOT}' },
      // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
      { COMPOSE_PROJECT_NAME: 'Shop-${SLOT}' },
    ]) {
      const own = validateManifest({ ...minimal, env: { file: '.env.slot', template } });
      let err: unknown;
      try {
        slotVars(own, { slot: 2, ports: portsForSlot(own, 2), branch: 'feature/shop/cart' });
      } catch (e) {
        err = e;
      }
      expect(err).toMatchObject({
        code: 'MANIFEST_INVALID',
        message:
          'env.template.COMPOSE_PROJECT_NAME does not render to a Compose project name for slot 2: lowercase letters, digits, "-" and "_", starting with a letter or digit',
      });
    }
  });
  it('a template that sets COMPOSE_PROJECT_NAME keeps its own', () => {
    const own = validateManifest({
      ...minimal,
      // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
      env: { file: '.env.slot', template: { COMPOSE_PROJECT_NAME: 'mine-${SLOT}' } },
    });
    expect(slotVars(own, { slot: 2, ports: portsForSlot(own, 2) }).COMPOSE_PROJECT_NAME).toBe(
      'mine-2',
    );
  });
  it('a template that builds on the default renders it once, and the env file says the same', () => {
    const own = validateManifest({
      ...minimal,
      env: {
        file: '.env.slot',
        // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest placeholder syntax
        template: { COMPOSE_PROJECT_NAME: 'x-${COMPOSE_PROJECT_NAME}', SLOT: '${SLOT}' },
      },
    });
    const wt = mkdtempSync(join(tmpdir(), 'wk-cfg-'));
    const out = emitWorktreeConfig({
      m: own,
      worktree: wt,
      slot: 3,
      ports: portsForSlot(own, 3),
      area: 'shop/cart',
      branch: 'feature/shop/cart',
    });
    expect(out.vars.COMPOSE_PROJECT_NAME).toBe('x-demo-s3');
    expect(readFileSync(out.envFile, 'utf8')).toBe('COMPOSE_PROJECT_NAME=x-demo-s3\nSLOT=3\n');
    const state = mkdtempSync(join(tmpdir(), 'wk-cfg-'));
    const inst = emitInstanceConfig({
      m: own,
      stateDir: state,
      slot: 2,
      ports: portsForSlot(own, 2),
      root: '/path/to/shop-meta',
      repos: {},
    });
    expect(readFileSync(inst.envFile, 'utf8')).toBe('COMPOSE_PROJECT_NAME=x-demo-s2\nSLOT=2\n');
  });
  it('REPO_<KEY> for each stack repository', () => {
    const s = validateManifest(stackManifest);
    expect(slotVars(s, { slot: 1, ports: {}, repos: { api: '/path/to/shop-api' } })).toMatchObject({
      REPO_API: '/path/to/shop-api',
      REPO_WEB: '',
    });
  });
});

describe('W7: PORT_STORYBOOK with a storybook port service in the manifest', () => {
  it('keeps the storybrokr instance port when one is given, else falls back to the slot-derived port', async () => {
    const { validateManifest } = await import('./manifest.js');
    const { minimal } = await import('./testing/manifests.js');
    const { slotVars } = await import('./config.js');
    const m = validateManifest({
      ...minimal,
      ports: {
        services: {
          frontend: { base: 43000 },
          backend: { base: 43100 },
          storybook: { base: 6100 },
        },
      },
    });
    const withInstance = slotVars(m, {
      slot: 3,
      ports: { frontend: 43003, backend: 43103, storybook: 6103 },
      storybookPort: 6150,
    });
    expect(withInstance.PORT_STORYBOOK).toBe('6150');
    const slotOnly = slotVars(m, {
      slot: 3,
      ports: { frontend: 43003, backend: 43103, storybook: 6103 },
    });
    expect(slotOnly.PORT_STORYBOOK).toBe('6103');
    const frontendNoSlot = slotVars(m, { ports: {}, storybookPort: 6150 });
    expect(frontendNoSlot.PORT_STORYBOOK).toBe('6150');
  });
});
