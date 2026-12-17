import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { z } from 'zod';
import { WorkkitError } from './errors.js';
import type { Manifest } from './types.js';

export const MANIFEST_FILES = [
  'helmsmith.config.ts',
  'helmsmith.config.mjs',
  'helmsmith.config.json',
] as const;

/**
 * Branch names the manifest may protect or base on. Git allows more (`$`, `"`, `;`, backticks), but
 * these names are baked into the installed hook scripts, so only shell-inert characters pass.
 */
export const BRANCH_NAME = /^[A-Za-z0-9][A-Za-z0-9._/-]*$/;
const BRANCH_NAME_HINT = 'must be a plain ref name: letters, digits, ".", "_", "/", "-"';
export const TASK_SLUG = /^(?!.*--)[a-z0-9][a-z0-9_-]{0,47}$/;
/** A key of `stack.repos`, as services and refresh entries name it. */
export const STACK_KEY = /^[a-z][a-z0-9_]{0,31}$/;
/** A folder beside the stack repository: one plain name, never `.` or `..`, never a path. */
export const FOLDER_NAME = /^(?!\.{1,2}$)[A-Za-z0-9._-]{1,100}$/;
/** An environment variable the stack must be given. */
export const SECRET_NAME = /^[A-Z][A-Z0-9_]{0,63}$/;
/** A host name, without scheme, port or path. */
export const HOST_NAME = /^[a-z0-9]([a-z0-9-]*[a-z0-9])?(\.[a-z0-9]([a-z0-9-]*[a-z0-9])?)*$/;

const RESERVED_ENV_NAMES = new Set([
  'SLOT',
  'PROJECT',
  'AREA',
  'BRANCH',
  'WORKTREE',
  'LOG_DIR',
  'STORYBROKR_HOST',
  'MODE',
  'COMPOSE_PROJECT_NAME',
  'SNAPSHOT_FILE',
  'PATH',
  'HOME',
]);
const RESERVED_ENV_PREFIXES = ['PORT_', 'REPO_', 'HELMSMITH_', 'LD_', 'DYLD_'];

/** A name workbrokr sets itself or the system needs: a stack secret may not take it. */
export function isReservedEnvName(name: string): boolean {
  return RESERVED_ENV_NAMES.has(name) || RESERVED_ENV_PREFIXES.some((p) => name.startsWith(p));
}

const Service = z.object({
  start: z.string().min(1),
  stop: z.string().min(1),
  health: z.string().min(1),
  healthyCodes: z.array(z.number().int()).optional(),
  reset: z.string().optional(),
  /** Run after the services are up whenever `reset` ran (postgres only): seeds the fresh database. */
  seed: z.string().optional(),
  /**
   * Drops the slot's containers and volumes. `work retire` runs postgres's in the area's worktree
   * when the slot it last used is free; `work stack up` runs every stack service's, in its folder,
   * when the slot's last user was someone else.
   */
  purge: z.string().optional(),
  healthTimeoutMs: z.number().int().positive().optional(),
  modes: z.array(z.enum(['backend', 'fullstack'])).optional(),
  repo: z.string().optional(),
});

const ExtraScopes = z.union([
  z.array(z.string()),
  z.object({
    frontend: z.array(z.string()).optional(),
    backend: z.array(z.string()).optional(),
  }),
]);

const Schema = z.object({
  project: z.string().regex(/^[a-z0-9][a-z0-9-]*$/),
  baseBranch: z.string().regex(BRANCH_NAME, BRANCH_NAME_HINT),
  protectedBranches: z.array(z.string().regex(BRANCH_NAME, BRANCH_NAME_HINT)).optional(),
  worktreeRoot: z.string().default('.claude/worktrees'),
  branch: z
    .object({ types: z.array(z.string().regex(/^[a-z]+$/)).min(1) })
    .default({ types: ['feature', 'chore', 'fix'] }),
  slots: z
    .object({
      count: z.number().int().min(1).max(100),
      reserved: z.array(z.number().int().min(0)),
    })
    .default({ count: 10, reserved: [0] }),
  ports: z.object({
    services: z.record(z.string(), z.object({ base: z.number().int().min(1024).max(65535) })),
  }),
  services: z.record(z.string(), Service),
  storybook: z.object({ hostRoot: z.string() }).optional(),
  logs: z.object({ dir: z.string() }).default({ dir: '.logs' }),
  env: z.object({ file: z.string(), template: z.record(z.string(), z.string()) }).optional(),
  seed: z.array(z.string().min(1)).optional(),
  refresh: z
    .array(
      z.object({
        when: z.string().optional(),
        always: z.boolean().optional(),
        run: z.string().optional(),
        mark: z.string().optional(),
        restoreWhenIfClean: z.boolean().optional(),
        repo: z.string().optional(),
      }),
    )
    .default([]),
  scopes: z.object({ frontend: z.array(z.string()), backend: z.array(z.string()) }),
  areas: z.record(
    z.string().regex(/^(?!.*--)[a-z0-9-]+(\/[a-z0-9-]+)*$/),
    z.object({
      module: z.string().optional(),
      commons: z.array(z.string()).optional(),
      extraScopes: ExtraScopes.optional(),
      sharedScopes: z.array(z.string()).optional(),
    }),
  ),
  commons: z.record(z.string(), z.array(z.string())).default({}),
  expiry: z
    .object({
      slotHours: z.number().positive(),
      commonsHours: z.number().positive(),
      storybookHours: z.number().positive(),
    })
    .default({ slotHours: 12, commonsHours: 4, storybookHours: 2 }),
  archive: z
    .object({
      paths: z.array(z.string()),
      keepDays: z.number().int().positive(),
      keepPerArea: z.number().int().positive(),
    })
    .default({ paths: [], keepDays: 30, keepPerArea: 5 }),
  stack: z
    .object({
      repos: z.record(z.string().regex(STACK_KEY), z.string().regex(FOLDER_NAME)).default({}),
      secrets: z.array(z.string().regex(SECRET_NAME)).default([]),
      browser: z
        .object({ open: z.string(), allow: z.array(z.string().regex(HOST_NAME)).default([]) })
        .optional(),
    })
    .optional(),
});

/** Variables the env template may reference. */
export function templateVariables(m: {
  ports: { services: Record<string, unknown> };
  stack?: { repos?: Record<string, string> };
}): Set<string> {
  const vars = new Set([
    'SLOT',
    'LOG_DIR',
    'PROJECT',
    'AREA',
    'BRANCH',
    'WORKTREE',
    'PORT_STORYBOOK',
    'STORYBROKR_HOST',
    'COMPOSE_PROJECT_NAME',
  ]);
  for (const s of Object.keys(m.ports.services)) vars.add(`PORT_${s.toUpperCase()}`);
  for (const key of Object.keys(m.stack?.repos ?? {})) vars.add(`REPO_${key.toUpperCase()}`);
  return vars;
}

function defaultEnv(services: string[]): Manifest['env'] {
  const template: Record<string, string> = {
    // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest template placeholder
    SLOT: '${SLOT}',
    // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest template placeholder
    LOG_DIR: '${LOG_DIR}',
    // biome-ignore lint/suspicious/noTemplateCurlyInString: manifest template placeholder
    STORYBROKR_HOST: '${STORYBROKR_HOST}',
  };
  for (const s of services) template[`PORT_${s.toUpperCase()}`] = `\${PORT_${s.toUpperCase()}}`;
  return { file: '.env.slot', template };
}

/** What the `stack` section and the `repo` keys get wrong, one sentence each. */
function stackProblems(m: z.infer<typeof Schema>): string[] {
  const problems: string[] = [];
  const repos = m.stack?.repos ?? {};
  for (const [name, spec] of Object.entries(m.services)) {
    if (spec.repo !== undefined && !Object.hasOwn(repos, spec.repo))
      problems.push(
        `service "${name}" names repo "${spec.repo}", which stack.repos does not declare`,
      );
  }
  m.refresh.forEach((e, i) => {
    if (e.repo !== undefined && !Object.hasOwn(repos, e.repo))
      problems.push(`refresh[${i}] names repo "${e.repo}", which stack.repos does not declare`);
  });
  const keyFor = new Map<string, string>();
  for (const [key, folder] of Object.entries(repos)) {
    const first = keyFor.get(folder);
    if (first === undefined) keyFor.set(folder, key);
    else problems.push(`stack.repos.${first} and stack.repos.${key} both name "${folder}"`);
  }
  const seen = new Set<string>();
  const twice = new Set<string>();
  for (const name of m.stack?.secrets ?? []) {
    if (seen.has(name)) twice.add(name);
    seen.add(name);
  }
  for (const name of seen) {
    if (isReservedEnvName(name))
      problems.push(
        `stack.secrets names ${name}, which workbrokr sets itself or the system needs; choose another name`,
      );
  }
  for (const name of twice) problems.push(`stack.secrets names ${name} twice`);
  const open = m.stack?.browser?.open;
  if (
    open !== undefined &&
    !(Object.hasOwn(m.services, open) && Object.hasOwn(m.ports.services, open))
  )
    problems.push(`stack.browser.open names "${open}", which is not a service with a port`);
  return problems;
}

export function validateManifest(raw: unknown): Manifest {
  const parsed = Schema.safeParse(raw);
  if (!parsed.success) {
    throw new WorkkitError(
      'MANIFEST_INVALID',
      parsed.error.issues.map((i) => `${i.path.join('.')}: ${i.message}`).join('; '),
    );
  }
  const m = parsed.data;
  const problems: string[] = [];
  const areas = Object.keys(m.areas).sort();
  for (const a of areas) {
    for (const b of areas) {
      if (a !== b && b.startsWith(`${a}/`)) {
        problems.push(`area "${a}" is an ancestor of "${b}": areas must be leaves`);
      }
    }
  }
  for (const s of Object.keys(m.services)) {
    if (!m.ports.services[s]) problems.push(`service "${s}" has no port base under ports.services`);
  }
  for (const s of Object.keys(m.ports.services)) {
    if (!m.services[s] && s !== 'storybook') problems.push(`port "${s}" names no service`);
  }
  for (const r of m.slots.reserved) {
    if (r >= m.slots.count) problems.push(`reserved slot ${r} is outside 0..${m.slots.count - 1}`);
  }
  const env = m.env ?? defaultEnv(Object.keys(m.ports.services));
  const allowed = templateVariables(m);
  const compose = env.template.COMPOSE_PROJECT_NAME;
  if (compose !== undefined && !/\$\{(SLOT|COMPOSE_PROJECT_NAME)\}/.test(compose))
    problems.push(
      // biome-ignore lint/suspicious/noTemplateCurlyInString: the message names the placeholders
      'env.template.COMPOSE_PROJECT_NAME must contain ${SLOT} or ${COMPOSE_PROJECT_NAME}, so that each slot is its own Compose project',
    );
  for (const [k, v] of Object.entries(env.template)) {
    for (const [, name] of v.matchAll(/\$\{([A-Z0-9_]+)\}/g)) {
      if (!allowed.has(name)) {
        problems.push(
          `env.template.${k} references ${name}, which no slot derives (allowed: ${[...allowed].join(', ')})`,
        );
      }
    }
  }
  for (const [area, spec] of Object.entries(m.areas)) {
    for (const c of spec.commons ?? []) {
      if (!m.commons[c])
        problems.push(`area "${area}" names commons "${c}", which is not declared`);
    }
  }
  problems.push(...stackProblems(m));
  if (problems.length) throw new WorkkitError('MANIFEST_INVALID', problems.join('; '));
  return { ...m, protectedBranches: m.protectedBranches ?? [m.baseBranch], env } as Manifest;
}

export async function loadManifest(repoRoot: string): Promise<Manifest> {
  for (const name of MANIFEST_FILES) {
    const file = join(repoRoot, name);
    if (!existsSync(file)) continue;
    if (name.endsWith('.json')) return validateManifest(JSON.parse(readFileSync(file, 'utf8')));
    // Node >= 24 strips types from an imported .ts file natively; the query string defeats the
    // module cache so a re-read inside one process sees edits.
    const mod = (await import(`${pathToFileURL(file).href}?t=${Date.now()}`)) as {
      default?: unknown;
    };
    return validateManifest(mod.default);
  }
  throw new WorkkitError(
    'MANIFEST_NOT_FOUND',
    `no ${MANIFEST_FILES.join(' | ')} in ${repoRoot}; run \`work init\``,
  );
}
