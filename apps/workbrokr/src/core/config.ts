import {
  appendFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  realpathSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join } from 'node:path';
import { WorkkitError } from './errors.js';
import { Git } from './git.js';
import type { Manifest } from './types.js';

/** Substitute `${NAME}` placeholders; an unknown name is a manifest error, never an empty string. */
export function renderTemplate(s: string, vars: Record<string, string>): string {
  return s.replace(/\$\{([A-Z0-9_]+)\}/g, (_, name: string) => {
    if (!(name in vars)) {
      throw new WorkkitError(
        'MANIFEST_INVALID',
        `template references ${name}, which this effort does not define`,
      );
    }
    return vars[name];
  });
}

export interface EmitConfigArgs {
  m: Manifest;
  worktree: string;
  /** absent for a frontend effort: no .slot is written and SLOT is empty */
  slot?: number;
  ports: Record<string, number>;
  storybookPort?: number;
  area: string;
  branch: string;
}

export interface EmittedConfig {
  envFile: string;
  slotFile?: string;
  logDir: string;
  vars: Record<string, string>;
}

/** Resolves the Storybook host root inside a worktree (`worktree/<storybook.hostRoot>` or `worktree`). */
export function storybookHostFor(m: Manifest, worktree?: string): string {
  if (!worktree) return '';
  return m.storybook?.hostRoot ? join(worktree, m.storybook.hostRoot) : worktree;
}

/** The variables a slot derives, in the shape templates and `work env` expose. */
export function slotVars(
  m: Manifest,
  o: {
    slot?: number;
    ports: Record<string, number>;
    storybookPort?: number;
    area?: string;
    branch?: string;
    worktree?: string;
    logDir?: string;
    /** stack.repos key → folder, as `REPO_<KEY>` */
    repos?: Record<string, string>;
  },
): Record<string, string> {
  const vars: Record<string, string> = {
    SLOT: o.slot === undefined ? '' : String(o.slot),
    PROJECT: m.project,
    AREA: o.area ?? '',
    BRANCH: o.branch ?? '',
    WORKTREE: o.worktree ?? '',
    LOG_DIR: o.logDir ?? '',
    STORYBROKR_HOST: storybookHostFor(m, o.worktree),
  };
  for (const service of Object.keys(m.ports.services)) {
    const p = o.ports[service];
    vars[`PORT_${service.toUpperCase()}`] = p === undefined ? '' : String(p);
  }
  for (const key of Object.keys(m.stack?.repos ?? {}))
    vars[`REPO_${key.toUpperCase()}`] = o.repos?.[key] ?? '';
  // The storybrokr instance port wins; a manifest that also declares a `storybook`
  // port service supplies the slot-derived fallback through the loop above.
  if (o.storybookPort !== undefined) vars.PORT_STORYBOOK = String(o.storybookPort);
  else if (vars.PORT_STORYBOOK === undefined) vars.PORT_STORYBOOK = '';
  // each slot is its own Compose project, and with no slot the name is left unset; a template
  // that names one keeps its own, rendered last so it may build on every variable above, the
  // default name included
  if (o.slot === undefined) return vars;
  vars.COMPOSE_PROJECT_NAME = `${m.project}-s${o.slot}`;
  const own = m.env.template.COMPOSE_PROJECT_NAME;
  if (own !== undefined) {
    const name = renderTemplate(own, vars);
    // the value is not repeated: it may hold a folder or a branch
    if (!COMPOSE_PROJECT.test(name))
      throw new WorkkitError(
        'MANIFEST_INVALID',
        `env.template.COMPOSE_PROJECT_NAME does not render to a Compose project name for slot ${o.slot}: lowercase letters, digits, "-" and "_", starting with a letter or digit`,
        { slot: o.slot },
      );
    vars.COMPOSE_PROJECT_NAME = name;
  }
  return vars;
}

/** What Compose accepts as a project name. */
const COMPOSE_PROJECT = /^[a-z0-9][a-z0-9_-]*$/;

/**
 * The env file's lines: the template rendered, except the Compose project name, which is the one
 * already derived for a slot and no line at all without one.
 */
function envLines(m: Manifest, vars: Record<string, string>, slot: number | undefined): string[] {
  const lines: string[] = [];
  for (const [k, v] of Object.entries(m.env.template)) {
    if (k === 'COMPOSE_PROJECT_NAME') {
      if (slot !== undefined) lines.push(`${k}=${vars.COMPOSE_PROJECT_NAME}`);
    } else lines.push(`${k}=${renderTemplate(v, { COMPOSE_PROJECT_NAME: '', ...vars })}`);
  }
  return lines;
}

/**
 * Make sure git never sees the emitted files: patterns go into the repo's shared
 * `info/exclude` (one per clone, applies to every worktree), so no .gitignore edit is needed.
 */
export function ensureExcluded(worktree: string, patterns: string[]): void {
  const r = new Git(worktree).tryRun(['rev-parse', '--path-format=absolute', '--git-common-dir']);
  if (r.code !== 0) return; // not a git checkout (tests, scratch dirs): nothing to exclude from
  const common = realpathSync(r.out.trim());
  const file = join(common, 'info', 'exclude');
  mkdirSync(join(common, 'info'), { recursive: true });
  const present = new Set(
    existsSync(file)
      ? readFileSync(file, 'utf8')
          .split('\n')
          .map((l) => l.trim())
      : [],
  );
  const missing = patterns.filter((p) => !present.has(p));
  if (missing.length === 0) return;
  appendFileSync(
    file,
    `${present.size ? '\n' : ''}# written by @helmsmith/workbrokr: per-worktree config and logs\n${missing.join('\n')}\n`,
  );
}

/** Write `.slot`, the env file and the log dir into the worktree; nothing is tracked by git. */
export function emitWorktreeConfig(a: EmitConfigArgs): EmittedConfig {
  ensureExcluded(a.worktree, [
    '.slot',
    a.m.env.file,
    `${a.m.logs.dir.replace(/\/+$/, '')}/`,
    `${a.m.worktreeRoot.replace(/\/+$/, '')}/`,
  ]);
  const logDir = join(a.worktree, a.m.logs.dir);
  mkdirSync(logDir, { recursive: true });
  const vars = slotVars(a.m, { ...a, logDir });
  const envFile = join(a.worktree, a.m.env.file);
  writeFileSync(envFile, `${envLines(a.m, vars, a.slot).join('\n')}\n`);
  let slotFile: string | undefined;
  if (a.slot !== undefined) {
    slotFile = join(a.worktree, '.slot');
    writeFileSync(slotFile, `${a.slot}\n`);
  }
  return slotFile ? { envFile, slotFile, logDir, vars } : { envFile, logDir, vars };
}

export interface EmitInstanceArgs {
  m: Manifest;
  stateDir: string;
  slot: number;
  ports: Record<string, number>;
  /** the stack repository's folder: WORKTREE */
  root: string;
  /** stack.repos key → folder: REPO_<KEY> */
  repos: Record<string, string>;
}

/** The env file and .slot in stateDir, logs in <stateDir>/logs; nothing in any repository; no info/exclude. */
export function emitInstanceConfig(a: EmitInstanceArgs): EmittedConfig {
  const logDir = join(a.stateDir, 'logs');
  mkdirSync(logDir, { recursive: true });
  const vars = slotVars(a.m, {
    slot: a.slot,
    ports: a.ports,
    worktree: a.root,
    logDir,
    repos: a.repos,
  });
  const envFile = join(a.stateDir, a.m.env.file);
  mkdirSync(dirname(envFile), { recursive: true });
  writeFileSync(envFile, `${envLines(a.m, vars, a.slot).join('\n')}\n`);
  const slotFile = join(a.stateDir, '.slot');
  writeFileSync(slotFile, `${a.slot}\n`);
  return { envFile, slotFile, logDir, vars };
}
