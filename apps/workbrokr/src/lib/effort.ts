import {
  appendFileSync,
  cpSync,
  existsSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { connect, createServer } from 'node:net';
import { dirname, join } from 'node:path';
import {
  assertNotProtected,
  commonsTouched,
  type Effort,
  effortServices,
  emitWorktreeConfig,
  ensureExcluded,
  expandScopes,
  Git,
  globsOverlap,
  instanceNameOf,
  type Lease,
  type Manifest,
  type Mode,
  modeServices,
  type Notice,
  newId,
  type Owner,
  portsForSlot,
  type Registry,
  runRefresh,
  selectRefresh,
  serviceModes,
  slotVars,
  storybookHostFor,
  TASK_SLUG,
  WorkkitError,
} from '../core/index.js';
import { holdGone, purgeSlot, reapInstances, thisProcess } from './instances.js';
import { secretMasker } from './mask.js';
import { assertPrittyVersion, type PrittyClient, type PrRecord } from './pritty.js';
import type { StorybrokrClient } from './storybrokr.js';

export type { PrittyClient, PrRecord } from './pritty.js';
export type { StorybrokrClient } from './storybrokr.js';

export interface ServiceRunner {
  start(a: {
    m: Manifest;
    cwd: string;
    env: NodeJS.ProcessEnv;
    logDir: string;
    mode?: 'backend' | 'fullstack';
    onlyServices?: string[];
    onLog?: (l: string) => void;
    cwdFor?: (service: string) => string;
    onService?: (service: string) => void;
    onSpawn?: (service: string, pid: number, signature: string) => void;
  }): Promise<{ pids: Record<string, number>; signatures?: Record<string, string> }>;
  stop(o: {
    m: Manifest;
    cwd: string;
    cwdFor?: (service: string) => string;
    env: NodeJS.ProcessEnv;
    pids: Record<string, number>;
    signatures?: Record<string, string>;
    skipStopCommands?: boolean;
    onLog?: (l: string) => void;
  }): Promise<void>;
}

export interface Ctx {
  home: string;
  repoRoot: string;
  manifest: Manifest;
  registry: Registry;
  owner: Owner;
  runner: ServiceRunner;
  storybrokr: StorybrokrClient;
  pritty: PrittyClient;
  log: (line: string) => void;
}

export interface StartOptions {
  area: string;
  task?: string;
  type: string;
  mode: Mode;
  scopes?: string[];
  join?: boolean;
  sync?: boolean;
  story?: string;
  /** Force the postgres `reset` (and `seed`) on this start, migration or not. */
  resetDb?: boolean;
}

export interface StartResult {
  effort: Effort;
  leases: Lease[];
  sync: 'up-to-date' | 'ff' | 'merge' | 'skipped';
  refreshed: string[];
  marks: string[];
  joined: boolean;
  warnings: string[];
  /** informational notices other efforts left for this area */
  notices: Notice[];
}

export const worktreePathFor = (ctx: Ctx, area: string, task?: string) =>
  task
    ? join(ctx.repoRoot, ctx.manifest.worktreeRoot, '_tasks', `${area}--${task}`)
    : join(ctx.repoRoot, ctx.manifest.worktreeRoot, area);
export const branchFor = (type: string, area: string, task?: string) =>
  task ? `${type}/${area}--${task}` : `${type}/${area}`;
const effortLabel = (area: string, task?: string) => (task ? `${area}--${task}` : area);
const now = () => new Date().toISOString();
const STARTING_GRACE_MS = 30 * 60_000;
const JOIN_WAIT_MS = 60_000;
const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));

const realpathOr = (p: string) => {
  try {
    return realpathSync(p);
  } catch {
    return p;
  }
};

function fetchBaseOnce(ctx: Ctx): void {
  new Git(ctx.repoRoot).tryRun(['fetch', '-q', 'origin', ctx.manifest.baseBranch]);
}

function hoursFor(m: Manifest, kind: Lease['kind']): number {
  return {
    slot: m.expiry.slotHours,
    storybook: m.expiry.storybookHours,
    commons: m.expiry.commonsHours,
  }[kind];
}

function modeCovers(existing: Mode, requested: Mode): boolean {
  if (existing === 'fullstack') return true;
  return existing === requested;
}

const STORYBROKR_TOUCH_THROTTLE_MS = 60_000;

/** Activity on an effort extends every lease it holds (spec §8.4: idle is measured from the last touch). */
export function touchEffort(ctx: Ctx, effort: Effort): void {
  const prevMs = Date.parse(effort.lastActivity);
  const shouldTouchStorybrokr =
    Number.isNaN(prevMs) || Date.now() - prevMs >= STORYBROKR_TOUCH_THROTTLE_MS;
  for (const l of ctx.registry.leases({ effort: effort.id })) {
    ctx.registry.touch(l.id, hoursFor(ctx.manifest, l.kind));
    if (l.kind === 'storybook' && shouldTouchStorybrokr) {
      void Promise.resolve(ctx.storybrokr.touch?.(String(l.value))).catch(() => {});
    }
  }
  ctx.registry.updateEffort(effort.id, { lastActivity: now() });
}

// ── ports ────────────────────────────────────────────────────────────────────

/** True when binding `port` on `host` fails with EADDRINUSE; other failures (no IPv6, etc.) read as free. */
function bindFails(port: number, host: string): Promise<boolean> {
  return new Promise((resolve) => {
    const srv = createServer();
    srv.once('error', (err: NodeJS.ErrnoException) => resolve(err.code === 'EADDRINUSE'));
    srv.listen(port, host, () => srv.close(() => resolve(false)));
  });
}

/**
 * A port is busy when any of the loopback, IPv4 wildcard or IPv6 wildcard binds
 * fails: on macOS a 127.0.0.1 bind succeeds while 0.0.0.0 or :: is held (Docker
 * publishes on 0.0.0.0, Storybook and Next listen on ::), which handed a running
 * stack's slot out a second time.
 */
async function portBusy(port: number): Promise<boolean> {
  for (const host of ['127.0.0.1', '0.0.0.0', '::']) if (await bindFails(port, host)) return true;
  return false;
}

/** `service=port` for each of `ports` that something holds already. */
export async function busyPorts(ports: Record<string, number>): Promise<string[]> {
  const out: string[] = [];
  for (const [service, port] of Object.entries(ports))
    if (await portBusy(port)) out.push(`${service}=${port}`);
  return out;
}

function portAnswersOn(port: number, host: string): Promise<boolean> {
  return new Promise((resolve) => {
    const sock = connect({ port, host });
    const done = (v: boolean) => {
      sock.destroy();
      resolve(v);
    };
    sock.setTimeout(300, () => done(false));
    sock.once('connect', () => done(true));
    sock.once('error', () => done(false));
  });
}

/** Something accepts on the port over IPv4 loopback or IPv6 loopback. */
async function portAnswers(port: number): Promise<boolean> {
  return (await portAnswersOn(port, '127.0.0.1')) || (await portAnswersOn(port, '::1'));
}

export async function anyPortAnswers(ports: Record<string, number> | undefined): Promise<boolean> {
  for (const port of Object.values(ports ?? {})) if (await portAnswers(port)) return true;
  return false;
}

async function claimFreeSlot(ctx: Ctx, effortId: string, warnings: string[]): Promise<Lease> {
  const m = ctx.manifest;
  const exclude = new Set<number>();
  const busyNotes: string[] = [];
  for (;;) {
    const candidate = ctx.registry.allocateSlot(m.project, m, ctx.owner, effortId, exclude);
    const busy = await busyPorts(candidate.ports ?? {});
    if (busy.length === 0) {
      if (busyNotes.length) warnings.push(...busyNotes);
      // what an instance left on the slot is cleared while the slot is held; a failing purge
      // frees it again and keeps the record, so the next holder purges
      try {
        purgeInstanceLeftovers(ctx, candidate.value as number);
      } catch (err) {
        ctx.registry.release(candidate.id);
        throw err;
      }
      ctx.registry.recordSlotUse({
        project: m.project,
        slot: candidate.value as number,
        by: effortId,
        at: new Date().toISOString(),
      });
      return candidate;
    }
    ctx.registry.release(candidate.id);
    exclude.add(candidate.value as number);
    busyNotes.push(`slot ${candidate.value}: ${busy.join(', ')} already in use`);
    ctx.log(busyNotes[busyNotes.length - 1]);
  }
}

/**
 * When an instance used `slot` last, its stack services' purge, as `work stack up` clears a slot
 * someone else left: in the folders the instance ran from, with the slot's variables. A folder
 * that is gone (an agent's copy removed since) is the main checkout's own: its sibling for a
 * repository, else the main checkout. A failing purge throws SLOT_PURGE_FAILED.
 */
function purgeInstanceLeftovers(ctx: Ctx, slot: number): void {
  const m = ctx.manifest;
  const use = ctx.registry.slotUse(m.project, slot);
  const instance = use && instanceNameOf(use.by);
  if (!use || instance === undefined) return;
  // a purge command can print a secret of the stack: masked as `work stack` masks it
  const masker = secretMasker(m.stack?.secrets ?? [], process.env);
  const log = (line: string) => ctx.log(masker.text(line));
  log(`slot ${slot}: clearing what instance ${instance} left`);
  const present = (p: string | undefined) => (p !== undefined && existsSync(p) ? p : undefined);
  /** The recorded folder, else `fallback`, said in the log when the recorded one is gone. */
  const folderOr = (recorded: string | undefined, fallback: string | undefined, what: string) => {
    const folder = present(recorded);
    if (folder !== undefined || fallback === undefined) return folder;
    if (recorded !== undefined)
      log(
        `slot ${slot}: purging from ${what} ${fallback}, because instance ${instance}'s folder ${recorded} is gone`,
      );
    return fallback;
  };
  const root = folderOr(use.root, ctx.repoRoot, 'the main checkout') ?? ctx.repoRoot;
  const repos: Record<string, string> = {};
  for (const [key, name] of Object.entries(m.stack?.repos ?? {})) {
    const sibling = present(join(dirname(ctx.repoRoot), name));
    const folder = folderOr(use.repos?.[key], sibling, `the main checkout's ${name}`);
    if (folder) repos[key] = folder;
  }
  const vars = slotVars(m, {
    slot,
    ports: portsForSlot(m, slot),
    worktree: root,
    repos,
    ...(use.stateDir ? { logDir: join(use.stateDir, 'logs') } : {}),
  });
  try {
    purgeSlot(ctx, { slot, at: { root, repos }, env: { ...process.env, ...vars }, log });
  } catch (err) {
    throw slotPurgeFailed(slot, instance, masker.error(err));
  }
}

/** SLOT_PURGE_FAILED for `err`: names the slot, the instance that left it and the way out, and keeps the failure's own code and details. */
function slotPurgeFailed(slot: number, instance: string, err: unknown): WorkkitError {
  const cause = err instanceof WorkkitError ? err.code : 'INTERNAL';
  const details = err instanceof WorkkitError ? err.details : undefined;
  const why = err instanceof Error ? err.message : String(err);
  return new WorkkitError(
    'SLOT_PURGE_FAILED',
    `slot ${slot}: clearing what instance ${instance} left failed (${cause}: ${why}); fix its cause and start again, or run \`work stack down --instance ${instance} --purge\` from the stack repository`,
    { ...details, slot, instance, cause },
  );
}

// ── start ────────────────────────────────────────────────────────────────────

function guardStart(
  ctx: Ctx,
  o: StartOptions,
): { branch: string; scopes: string[]; commons: string[]; warnings: string[] } {
  const m = ctx.manifest;
  const spec = m.areas[o.area];
  if (!spec)
    throw new WorkkitError(
      'AREA_UNKNOWN',
      `unknown area "${o.area}" (known: ${Object.keys(m.areas).join(', ')})`,
      { area: o.area },
    );
  if (o.task !== undefined && !TASK_SLUG.test(o.task))
    throw new WorkkitError(
      'TASK_INVALID',
      `invalid task slug "${o.task}" (must match /^[a-z0-9][a-z0-9_-]{0,47}$/ with no "--")`,
      { task: o.task },
    );
  if (!m.branch.types.includes(o.type))
    throw new WorkkitError(
      'TYPE_UNKNOWN',
      `unknown type "${o.type}" (allowed: ${m.branch.types.join(', ')})`,
      { type: o.type },
    );
  if (o.mode !== 'frontend' && o.mode !== 'backend' && o.mode !== 'fullstack')
    throw new WorkkitError(
      'MODE_UNKNOWN',
      `unknown mode "${o.mode}" (frontend | backend | fullstack)`,
    );
  const branch = branchFor(o.type, o.area, o.task);
  assertNotProtected(m, branch);
  const scopes = expandScopes(m, o.area, o.mode, o.scopes, Boolean(o.task));
  const commons = spec.commons ?? [];
  const warnings: string[] = [];
  if (commons.length > 0) {
    for (const e of ctx.registry.efforts({ project: m.project })) {
      if (
        (e.area === o.area && (e.task ?? undefined) === (o.task ?? undefined)) ||
        (e.state !== 'active' && e.state !== 'starting') ||
        !existsSync(e.worktree)
      )
        continue;
      const changed = new Git(e.worktree)
        .tryRun(['diff', '--name-only', '--no-renames', `origin/${m.baseBranch}...HEAD`])
        .out.split('\n')
        .filter(Boolean);
      const hit = commonsTouched(m, changed).filter((c) => commons.includes(c));
      if (hit.length > 0)
        warnings.push(
          `${effortLabel(e.area, e.task)} (${e.branch}, ${e.owner.session}) already has commits under commons ${hit.join(', ')}: coordinate or wait for its merge`,
        );
    }
  }
  return { branch, scopes, commons, warnings };
}

/** One registry transaction: nobody else may be open on the same (area, task) or hold an overlapping scope; the effort is written as `starting`. */
function reserveEffort(
  ctx: Ctx,
  o: StartOptions,
  branch: string,
  scopes: string[],
  commons: string[],
): Effort {
  const m = ctx.manifest;
  const effort: Effort = {
    id: newId('eff'),
    project: m.project,
    area: o.area,
    ...(o.task ? { task: o.task } : {}),
    type: o.type,
    mode: o.mode,
    branch,
    worktree: worktreePathFor(ctx, o.area, o.task),
    owner: ctx.owner,
    state: 'starting',
    scopes,
    commons,
    leases: [],
    notices: [],
    started: now(),
    lastActivity: now(),
  };
  ctx.registry.update((r) => {
    const open = r.efforts.filter(
      (e) => e.project === m.project && (e.state === 'active' || e.state === 'starting'),
    );
    const onTarget = open.find(
      (e) => e.area === o.area && (e.task ?? undefined) === (o.task ?? undefined),
    );
    if (onTarget) {
      const label = effortLabel(o.area, o.task);
      throw new WorkkitError(
        'EFFORT_OPEN',
        `an effort is open on ${label} (${onTarget.branch}, ${onTarget.mode}) owned by ${onTarget.owner.session} since ${onTarget.started}; finish it, or pass --join to work in the same checkout`,
        { owner: onTarget.owner.session, effort: onTarget.id, branch: onTarget.branch },
      );
    }
    for (const e of open) {
      const pairs = globsOverlap(scopes, e.scopes);
      if (pairs.length > 0) {
        const otherLabel = effortLabel(e.area, e.task);
        throw new WorkkitError(
          'SCOPE_CONFLICT',
          `scope overlaps the open effort on ${otherLabel} (${e.branch}, owner ${e.owner.session}): ${pairs.join('; ')}`,
          { with: otherLabel, owner: e.owner.session, effort: e.id, pairs },
        );
      }
    }
    r.efforts.push(effort);
  });
  return effort;
}

/** The area branch a task converges into: the one that exists (locally or on origin), the task's own type first; a new area gets the task's type. */
function areaBranchFor(ctx: Ctx, area: string, preferredType: string): string {
  const main = new Git(ctx.repoRoot);
  const types = [preferredType, ...ctx.manifest.branch.types.filter((t) => t !== preferredType)];
  for (const type of types) {
    const b = branchFor(type, area);
    if (main.branchExists(b) || main.remoteRef(b)) return b;
  }
  return branchFor(preferredType, area);
}

/** The directory at the worktree path must be THIS repo's registered worktree, never the main checkout seen through a bare directory. */
function ensureWorktree(
  ctx: Ctx,
  area: string,
  branch: string,
  task?: string,
): { wg: Git; created: boolean } {
  const m = ctx.manifest;
  const path = worktreePathFor(ctx, area, task);
  const main = new Git(ctx.repoRoot);
  if (!existsSync(path)) {
    main.worktreeAdd(path, branch, `origin/${m.baseBranch}`);
    const wg = new Git(path);
    wg.repairSubmodules(ctx.repoRoot, ctx.log);
    return { wg, created: true };
  }
  const registered = main
    .run(['worktree', 'list', '--porcelain'])
    .split('\n')
    .filter((l) => l.startsWith('worktree '))
    .map((l) => realpathOr(l.slice(9)));
  const real = realpathOr(path);
  const wg = new Git(path);
  const topLevel = wg.tryRun(['rev-parse', '--show-toplevel']);
  if (
    !registered.includes(real) ||
    topLevel.code !== 0 ||
    realpathOr(topLevel.out.trim()) !== real ||
    wg.isMainCheckout()
  ) {
    throw new WorkkitError(
      'WORKTREE_INVALID',
      `${path} exists but is not this repository's worktree for ${effortLabel(area, task)} (a leftover directory?); move it away, or \`git worktree prune\` and retry`,
      { worktree: path },
    );
  }
  wg.repairSubmodules(ctx.repoRoot, ctx.log);
  const current = wg.currentBranch();
  if (current !== branch) {
    if (wg.isDirty())
      throw new WorkkitError(
        'DIRTY_WORKTREE',
        `${path} has uncommitted changes on ${current}; commit or park them before switching to ${branch}`,
        { worktree: path },
      );
    const unshipped = wg.commitsNotOn(m.baseBranch);
    if (unshipped.length > 0 && !wg.isEquivalentToBase(m.baseBranch)) {
      throw new WorkkitError(
        'EFFORT_OPEN',
        `${current} holds ${unshipped.length} commit(s) not yet on ${m.baseBranch}: ship or finish it first, or --join it`,
        { branch: current, area },
      );
    }
    wg.checkout(branch, `origin/${m.baseBranch}`);
    if (
      !wg.isDirty() &&
      wg.commitsNotOn(m.baseBranch).length > 0 &&
      wg.isEquivalentToBase(m.baseBranch)
    ) {
      wg.run(['reset', '--hard', `origin/${m.baseBranch}`]);
    }
  } else if (
    !wg.isDirty() &&
    wg.commitsNotOn(m.baseBranch).length > 0 &&
    wg.isEquivalentToBase(m.baseBranch)
  ) {
    wg.run(['reset', '--hard', `origin/${m.baseBranch}`]);
  }
  return { wg, created: false };
}

function appendLog(file: string, line: string): void {
  appendFileSync(file, `${new Date().toISOString()} ${line}\n`);
}

/** Refresh marks (e.g. db-reset) a start saw but could not act on, per worktree, until one can (spec §8.1 step 5). */
const PENDING_MARKS = '.pending-marks.json';
function readPendingMarks(logDir: string): string[] {
  try {
    const raw = JSON.parse(readFileSync(join(logDir, PENDING_MARKS), 'utf8')) as unknown;
    return Array.isArray(raw) ? raw.filter((x): x is string => typeof x === 'string') : [];
  } catch {
    return [];
  }
}
function writePendingMarks(logDir: string, marks: string[]): void {
  mkdirSync(logDir, { recursive: true });
  writeFileSync(join(logDir, PENDING_MARKS), `${JSON.stringify(marks)}\n`);
}

/** The `postgres` service an effort resets, seeds and purges: none when it runs in a sibling repository, whose database is the stack's. */
function effortDatabase(m: Manifest): Manifest['services'][string] | undefined {
  const db = m.services.postgres;
  return db?.repo === undefined ? db : undefined;
}

/** One sentence per service of `mode` that runs in a sibling repository, which an effort leaves to `work stack up`. */
function stackServiceWarnings(m: Manifest, mode: 'backend' | 'fullstack'): string[] {
  return Object.entries(m.services).flatMap(([name, { repo, ...spec }]) =>
    repo === undefined || !serviceModes(name, spec).includes(mode)
      ? []
      : [
          `service "${name}" runs in repository "${repo}" (${m.stack?.repos[repo] ?? repo}): \`work stack up\` starts it, an effort does not`,
        ],
  );
}

export async function startEffort(ctx: Ctx, o: StartOptions): Promise<StartResult> {
  const m = ctx.manifest;
  // pre-flight (spec §8.4): expired leases and dead starts must not hold slots or areas
  await reapLeases(ctx).catch((err) =>
    ctx.log(`pre-flight reap: ${err instanceof Error ? err.message : String(err)}`),
  );
  fetchBaseOnce(ctx);
  const { branch, scopes, commons, warnings } = guardStart(ctx, o);
  const notices = ctx.registry.notices(m.project, o.area);

  let open = ctx.registry.openEffortFor(m.project, o.area, o.task);
  if (open && o.join) {
    const deadline = Date.now() + JOIN_WAIT_MS;
    while (open && open.state === 'starting' && Date.now() < deadline) {
      await sleep(200);
      open = ctx.registry.openEffortFor(m.project, o.area, o.task);
    }
    if (open?.state !== 'active') {
      throw new WorkkitError(
        'EFFORT_NOT_FOUND',
        `effort on ${effortLabel(o.area, o.task)} did not become active in time to join`,
        { area: o.area, task: o.task },
      );
    }
    if (!modeCovers(open.mode, o.mode)) {
      const label = effortLabel(o.area, o.task);
      throw new WorkkitError(
        'MODE_MISMATCH',
        `open effort on ${label} is in ${open.mode} mode, which does not cover ${o.mode}; run \`work promote --area ${o.area}${o.task ? ` --task ${o.task}` : ''} --mode fullstack\` first`,
        { area: o.area, task: o.task, openMode: open.mode, requestedMode: o.mode },
      );
    }
    const currentLeases = ctx.registry.leases({ effort: open.id });
    if (o.story && !currentLeases.some((l) => l.kind === 'storybook')) {
      const hostRoot = storybookHostFor(m, open.worktree);
      const inst = await ctx.storybrokr.up(o.story, hostRoot, {
        ttlMinutes: Math.ceil(m.expiry.storybookHours * 60),
      });
      const sbLease = ctx.registry.addLease(
        'storybook',
        m.project,
        inst.id,
        ctx.owner,
        open.id,
        m.expiry.storybookHours,
        { ports: { storybook: inst.port } },
      );
      open = ctx.registry.updateEffort(open.id, {
        leases: [...open.leases, sbLease.id],
      });
    }
    const existingParticipants = open.participants ?? [];
    const isAlreadyMember =
      open.owner.session === ctx.owner.session ||
      existingParticipants.some((p) => p.session === ctx.owner.session);
    if (!isAlreadyMember) {
      open = ctx.registry.updateEffort(open.id, {
        participants: [...existingParticipants, ctx.owner],
      });
    }
    touchEffort(ctx, open);
    return {
      effort: open,
      leases: ctx.registry.leases({ effort: open.id }),
      sync: 'skipped',
      refreshed: [],
      marks: [],
      joined: true,
      warnings,
      notices,
    };
  }

  const effort = reserveEffort(ctx, o, branch, scopes, commons);
  const leases: Lease[] = [];
  const abandon = async (stopPids: boolean) => {
    for (const l of ctx.registry.leases({ effort: effort.id })) {
      if (stopPids && l.kind === 'slot' && l.pids && Object.keys(l.pids).length > 0) {
        await ctx.runner
          .stop({
            m,
            cwd: effort.worktree,
            env: leaseEnv(ctx, effort, l),
            pids: l.pids,
            signatures: l.signatures,
            onLog: ctx.log,
          })
          .catch(() => undefined);
      } else if (stopPids && l.kind === 'storybook') {
        await ctx.storybrokr.down(String(l.value)).catch(() => undefined);
      }
      ctx.registry.release(l.id);
    }
    ctx.registry.removeEfforts((e) => e.id === effort.id);
  };
  const onSignal = () => {
    abandon(true).finally(() => process.exit(130));
  };
  process.once('SIGINT', onSignal);
  process.once('SIGTERM', onSignal);

  try {
    const { wg, created } = ensureWorktree(ctx, o.area, branch, o.task);
    const worktree = wg.root();
    ctx.registry.updateEffort(effort.id, { worktree });
    effort.worktree = worktree;
    const logDir = join(worktree, m.logs.dir);
    mkdirSync(logDir, { recursive: true });
    const refreshLog = join(logDir, 'refresh.log');
    const stampFile = join(logDir, '.refresh-stamps.json');

    if (created && m.seed && m.seed.length > 0) {
      runRefresh(
        m.seed,
        worktree,
        (l) => {
          appendLog(refreshLog, l);
          ctx.log(l);
        },
        { ...process.env, WORKTREE: worktree, MAIN_ROOT: ctx.repoRoot },
      );
    }

    let sync: StartResult['sync'] = 'skipped';
    let changed: string[] = [];
    if (o.sync !== false) {
      const r = wg.syncFrom(m.baseBranch);
      if (r.kind === 'conflict') {
        throw new WorkkitError(
          'SYNC_CONFLICT',
          `merging origin/${m.baseBranch} into ${branch} conflicts in ${r.conflicted.join(', ')}; resolve in ${worktree}, commit, then rerun with --no-sync`,
          { conflicted: r.conflicted, worktree },
        );
      }
      sync = r.kind;
      if (r.kind === 'ff' || r.kind === 'merge') changed = wg.changedPaths(r.before, r.after);
      ctx.registry.pruneNoticesWhere(
        m.project,
        o.area,
        (n) => wg.isAncestor(`origin/${n.from}`, 'HEAD') || wg.isAncestor(n.from, 'HEAD'),
      );
    }
    // an entry of a sibling repository is `work stack up`'s to run, not an effort's
    const sel = selectRefresh(
      m.refresh.filter((e) => !e.repo),
      changed,
      { worktree, stampFile },
    );
    runRefresh(
      sel.runs,
      worktree,
      (l) => {
        appendLog(refreshLog, l);
        ctx.log(l);
      },
      process.env,
      {
        stampFile,
        pendingStamps: sel.pendingStamps,
        restoreFiles: sel.cleanWhenFiles,
      },
    );

    const baseSha = wg.rev('HEAD');
    if (o.mode === 'frontend' && sel.marks.length > 0) {
      // no database in this mode: the marks stay owed until a start or promote that has one
      writePendingMarks(logDir, [...new Set([...readPendingMarks(logDir), ...sel.marks])]);
    }

    for (const name of commons)
      leases.push(
        ctx.registry.addLease(
          'commons',
          m.project,
          name,
          ctx.owner,
          effort.id,
          m.expiry.commonsHours,
        ),
      );

    if (o.mode === 'fullstack' || o.mode === 'backend') {
      const slot = await claimFreeSlot(ctx, effort.id, warnings);
      leases.push(slot);
      const cfg = emitWorktreeConfig({
        m,
        worktree,
        slot: slot.value as number,
        ports: slot.ports ?? {},
        area: o.area,
        branch,
      });
      const env = { ...process.env, ...cfg.vars };
      const owedMarks = [
        ...new Set([...sel.marks, ...readPendingMarks(logDir), ...(o.resetDb ? ['db-reset'] : [])]),
      ];
      let didReset = false;
      const db = effortDatabase(m);
      const stackDb = m.services.postgres?.repo;
      if (o.resetDb && stackDb !== undefined)
        warnings.push(
          `--reset-db: the database is the stack's (repository "${stackDb}"); nothing was reset`,
        );
      if (owedMarks.includes('db-reset') && db?.reset) {
        runRefresh([db.reset], worktree, (l) => appendLog(refreshLog, l), env);
        didReset = true;
        writePendingMarks(
          logDir,
          owedMarks.filter((x) => x !== 'db-reset'),
        );
      }
      ctx.registry.updateEffort(effort.id, { lastSlot: slot.value as number });
      const pids: Record<string, number> = {};
      const signatures: Record<string, string> = {};
      warnings.push(...stackServiceWarnings(m, o.mode));
      const result = await ctx.runner.start({
        m,
        cwd: worktree,
        env,
        logDir,
        mode: o.mode,
        onlyServices: effortServices(m, o.mode),
        onLog: ctx.log,
        onSpawn: (service, pid, signature) => {
          pids[service] = pid;
          signatures[service] = signature;
          ctx.registry.patchLease(slot.id, { pids: { ...pids }, signatures: { ...signatures } });
        },
      });
      ctx.registry.patchLease(slot.id, {
        pids: result.pids,
        signatures: result.signatures ?? signatures,
      });
      if (didReset && db?.seed) {
        runRefresh([db.seed], worktree, (l) => appendLog(refreshLog, l), env);
      }
    } else {
      let storybookPort: number | undefined;
      if (o.story) {
        const hostRoot = storybookHostFor(m, worktree);
        const inst = await ctx.storybrokr.up(o.story, hostRoot, {
          ttlMinutes: Math.ceil(m.expiry.storybookHours * 60),
        });
        storybookPort = inst.port;
        leases.push(
          ctx.registry.addLease(
            'storybook',
            m.project,
            inst.id,
            ctx.owner,
            effort.id,
            m.expiry.storybookHours,
            { ports: { storybook: inst.port } },
          ),
        );
      }
      emitWorktreeConfig({ m, worktree, ports: {}, storybookPort, area: o.area, branch });
    }

    const active = ctx.registry.updateEffort(effort.id, {
      state: 'active',
      baseSha,
      leases: leases.map((l) => l.id),
      lastActivity: now(),
    });
    return {
      effort: active,
      leases: ctx.registry.leases({ effort: effort.id }),
      sync,
      refreshed: sel.runs,
      marks: o.resetDb ? [...new Set([...sel.marks, 'db-reset'])] : sel.marks,
      joined: false,
      warnings,
      notices,
    };
  } catch (err) {
    await abandon(true);
    throw err;
  } finally {
    process.off('SIGINT', onSignal);
    process.off('SIGTERM', onSignal);
  }
}

// ── promote ──────────────────────────────────────────────────────────────────

export interface PromoteOptions {
  area: string;
  task?: string;
  mode: 'backend' | 'fullstack';
}

export interface PromoteResult {
  effort: Effort;
  leases: Lease[];
  startedServices: string[];
  warnings: string[];
}

export async function promoteEffort(ctx: Ctx, o: PromoteOptions): Promise<PromoteResult> {
  const m = ctx.manifest;
  if (o.mode !== 'backend' && o.mode !== 'fullstack') {
    throw new WorkkitError('MODE_UNKNOWN', `promote target mode must be backend or fullstack`);
  }
  const open = ctx.registry.openEffortFor(m.project, o.area, o.task);
  if (!open) {
    throw new WorkkitError(
      'EFFORT_NOT_FOUND',
      `no open effort on ${effortLabel(o.area, o.task)} to promote`,
      { area: o.area, task: o.task },
    );
  }
  if (
    (open.mode === 'fullstack' && o.mode === 'backend') ||
    (open.mode === 'frontend' && o.mode === 'backend')
  ) {
    throw new WorkkitError(
      'MODE_MISMATCH',
      `cannot transition effort on ${effortLabel(o.area, o.task)} from ${open.mode} to ${o.mode}`,
      { from: open.mode, to: o.mode },
    );
  }
  const modeScopes = expandScopes(m, o.area, o.mode);
  const nextScopes = open.task ? [...new Set([...open.scopes, ...modeScopes])] : modeScopes;
  const refuseOverlap = (r: { efforts: Effort[] }): void => {
    const others = r.efforts.filter(
      (e) =>
        e.project === m.project &&
        e.id !== open.id &&
        (e.state === 'active' || e.state === 'starting'),
    );
    for (const e of others) {
      const pairs = globsOverlap(nextScopes, e.scopes);
      if (pairs.length > 0) {
        const otherLabel = effortLabel(e.area, e.task);
        throw new WorkkitError(
          'SCOPE_CONFLICT',
          `promoting ${effortLabel(o.area, o.task)} to ${o.mode} overlaps ${otherLabel} (${e.branch}): ${pairs.join('; ')}`,
          { with: otherLabel, owner: e.owner.session, effort: e.id, pairs },
        );
      }
    }
  };
  ctx.registry.update(refuseOverlap);

  // Claim the slot BEFORE the effort changes mode: a failed claim leaves it exactly as it was.
  const warnings: string[] = [];
  let slot = ctx.registry.leases({ effort: open.id, kind: 'slot' })[0];
  const sb = ctx.registry.leases({ effort: open.id, kind: 'storybook' })[0];
  const claimed = !slot;
  if (!slot) slot = await claimFreeSlot(ctx, open.id, warnings);
  try {
    ctx.registry.update((r) => {
      refuseOverlap(r);
      const idx = r.efforts.findIndex((e) => e.id === open.id);
      if (idx >= 0) {
        r.efforts[idx] = {
          ...r.efforts[idx],
          mode: o.mode,
          scopes: nextScopes,
          leases: claimed ? [...open.leases, slot.id] : r.efforts[idx].leases,
          lastActivity: now(),
        };
      }
    });
  } catch (err) {
    if (claimed) ctx.registry.release(slot.id);
    throw err;
  }
  // a database reset owed since a start without a database (W10)
  const owed = readPendingMarks(join(open.worktree, m.logs.dir));
  let didReset = false;
  const db = effortDatabase(m);
  if (owed.includes('db-reset') && db?.reset) {
    didReset = true;
    const cfgForReset = emitWorktreeConfig({
      m,
      worktree: open.worktree,
      slot: slot.value as number,
      ports: slot.ports ?? {},
      area: o.area,
      branch: open.branch,
    });
    runRefresh([db.reset], open.worktree, ctx.log, {
      ...process.env,
      ...cfgForReset.vars,
    });
    writePendingMarks(
      join(open.worktree, m.logs.dir),
      owed.filter((x) => x !== 'db-reset'),
    );
  }
  const cfg = emitWorktreeConfig({
    m,
    worktree: open.worktree,
    slot: slot.value as number,
    ports: slot.ports ?? {},
    storybookPort: sb?.ports?.storybook,
    area: o.area,
    branch: open.branch,
  });
  const env = { ...process.env, ...cfg.vars };
  const logDir = join(open.worktree, m.logs.dir);
  mkdirSync(logDir, { recursive: true });

  const existingPids = { ...(slot.pids ?? {}) };
  const existingSigs = { ...(slot.signatures ?? {}) };
  const wanted = effortServices(m, o.mode) ?? modeServices(m, o.mode);
  const missingServices = wanted.filter((name) => !existingPids[name]);
  warnings.push(...stackServiceWarnings(m, o.mode));

  if (missingServices.length > 0) {
    const result = await ctx.runner.start({
      m,
      cwd: open.worktree,
      env,
      logDir,
      mode: o.mode,
      onlyServices: missingServices,
      onLog: ctx.log,
      onSpawn: (service, pid, signature) => {
        existingPids[service] = pid;
        existingSigs[service] = signature;
        ctx.registry.patchLease(slot.id, {
          pids: { ...existingPids },
          signatures: { ...existingSigs },
        });
      },
    });
    ctx.registry.patchLease(slot.id, {
      pids: { ...existingPids, ...result.pids },
      signatures: { ...existingSigs, ...(result.signatures ?? {}) },
    });
  }

  if (didReset && db?.seed) {
    runRefresh([db.seed], open.worktree, ctx.log, env);
  }

  const updated = ctx.registry.updateEffort(open.id, {
    lastActivity: now(),
    lastSlot: slot.value as number,
  });
  touchEffort(ctx, updated);
  return {
    effort: updated,
    leases: ctx.registry.leases({ effort: open.id }),
    startedServices: missingServices,
    warnings,
  };
}

// ── reset ────────────────────────────────────────────────────────────────────

export interface ResetOptions {
  area: string;
  task?: string;
}

export interface ResetResult {
  effort: Effort;
  lease: Lease;
  /** Services the runner brought back after the reset. */
  restarted: string[];
  seeded: boolean;
}

/**
 * A fresh database for an open effort that holds a slot: stop what the lease started except
 * postgres (reverse order), run `services.postgres.reset`, start the mode's services again with
 * their health checks, then `services.postgres.seed` if the manifest has one. Counts as activity.
 */
export async function resetEffort(ctx: Ctx, o: ResetOptions): Promise<ResetResult> {
  const m = ctx.manifest;
  const stackDb = m.services.postgres?.repo;
  if (stackDb !== undefined)
    throw new WorkkitError(
      'MANIFEST_INVALID',
      `services.postgres runs in repository "${stackDb}": its database belongs to the stack, which an effort does not reset`,
      { repo: stackDb },
    );
  const db = effortDatabase(m);
  const reset = db?.reset;
  if (!reset)
    throw new WorkkitError(
      'MANIFEST_INVALID',
      'services.postgres.reset is not set in the manifest, so nothing can reset the database',
    );
  const label = effortLabel(o.area, o.task);
  const open = ctx.registry.openEffortFor(m.project, o.area, o.task);
  if (!open)
    throw new WorkkitError('EFFORT_NOT_FOUND', `no open effort on ${label}`, {
      area: o.area,
      task: o.task,
    });
  const slot = ctx.registry.leases({ effort: open.id, kind: 'slot' })[0];
  if (!slot)
    throw new WorkkitError(
      'LEASE_NOT_FOUND',
      `${label} holds no slot (mode ${open.mode}); \`work promote --area ${o.area} --mode fullstack\` first`,
      { area: o.area, task: o.task, mode: open.mode },
    );
  const env = leaseEnv(ctx, open, slot);
  const logDir = join(open.worktree, m.logs.dir);
  mkdirSync(logDir, { recursive: true });

  const notPostgres = (entries: Record<string, unknown> | undefined) =>
    Object.fromEntries(Object.entries(entries ?? {}).filter(([name]) => name !== 'postgres'));
  const pids = notPostgres(slot.pids) as Record<string, number>;
  if (Object.keys(pids).length > 0) {
    await ctx.runner.stop({
      m,
      cwd: open.worktree,
      env,
      pids,
      signatures: notPostgres(slot.signatures) as Record<string, string>,
      onLog: ctx.log,
    });
  }
  ctx.log(`resetting the database: ${reset}`);
  runRefresh([reset], open.worktree, ctx.log, env);

  const newPids: Record<string, number> = {};
  const newSigs: Record<string, string> = {};
  const mode = open.mode === 'frontend' ? 'fullstack' : open.mode;
  const result = await ctx.runner.start({
    m,
    cwd: open.worktree,
    env,
    logDir,
    mode,
    onlyServices: effortServices(m, mode),
    onLog: ctx.log,
    onSpawn: (service, pid, signature) => {
      newPids[service] = pid;
      newSigs[service] = signature;
      ctx.registry.patchLease(slot.id, { pids: { ...newPids }, signatures: { ...newSigs } });
    },
  });
  ctx.registry.patchLease(slot.id, {
    pids: result.pids,
    signatures: result.signatures ?? newSigs,
  });
  let seeded = false;
  if (db?.seed) {
    runRefresh([db.seed], open.worktree, ctx.log, env);
    seeded = true;
  }
  const updated = ctx.registry.updateEffort(open.id, { lastActivity: now() });
  touchEffort(ctx, updated);
  const lease = ctx.registry.leases({ effort: open.id, kind: 'slot' })[0] ?? slot;
  return { effort: updated, lease, restarted: Object.keys(result.pids), seeded };
}

// ── status / env ─────────────────────────────────────────────────────────────

export interface AreaStatus {
  area: string;
  effort?: Effort;
  leases: Lease[];
  /** commits on origin/<base> the area's branch does not have (0 without a worktree) */
  behindBase: number;
  notices: Notice[];
  worktree?: string;
}

export interface StatusReport {
  project: string;
  areas: AreaStatus[];
  leases: Lease[];
}

function behindBase(ctx: Ctx, worktree: string): number {
  if (!existsSync(worktree)) return 0;
  return new Git(worktree).behindCount(ctx.manifest.baseBranch);
}

/** Every area of the project (or one), with its open effort, leases, drift from the base branch and notices. Asking about one area counts as activity on it. */
export function statusFor(ctx: Ctx, area?: string, task?: string): StatusReport {
  const m = ctx.manifest;
  fetchBaseOnce(ctx);
  const names = (area ? [area] : Object.keys(m.areas)).sort();
  const areas: AreaStatus[] = names.map((name) => {
    const effort = ctx.registry.openEffortFor(m.project, name, area ? task : undefined);
    if (effort && area) touchEffort(ctx, effort);
    const worktree = worktreePathFor(ctx, name, area ? task : undefined);
    const out: AreaStatus = {
      area: area && task ? `${name}--${task}` : name,
      leases: effort ? ctx.registry.leases({ effort: effort.id }) : [],
      behindBase: behindBase(ctx, worktree),
      notices: ctx.registry.notices(m.project, name),
    };
    if (effort) out.effort = effort;
    if (existsSync(worktree)) out.worktree = worktree;
    return out;
  });
  return { project: m.project, areas, leases: ctx.registry.leases({ project: m.project }) };
}

/** The slot-derived variables for a slot number alone: what a Makefile asks before any effort exists. */
export function slotEnv(m: Manifest, slot: number): Record<string, string> {
  return slotVars(m, { slot, ports: portsForSlot(m, slot) });
}

/** The variables the open effort's config was emitted with, plus MODE. Counts as activity. */
export function effortEnv(ctx: Ctx, area: string, task?: string): Record<string, string> {
  const m = ctx.manifest;
  const effort = ctx.registry.openEffortFor(m.project, area, task);
  if (!effort)
    throw new WorkkitError(
      'EFFORT_NOT_FOUND',
      `no open effort on ${effortLabel(area, task)}; \`work start --area ${area} …\` first`,
      { area, task },
    );
  touchEffort(ctx, effort);
  const slot = ctx.registry.leases({ effort: effort.id, kind: 'slot' })[0];
  const sb = ctx.registry.leases({ effort: effort.id, kind: 'storybook' })[0];
  const vars = slotVars(m, {
    slot: slot ? (slot.value as number) : undefined,
    ports: slot?.ports ?? {},
    storybookPort: sb?.ports?.storybook,
    area,
    branch: effort.branch,
    worktree: effort.worktree,
    logDir: join(effort.worktree, m.logs.dir),
  });
  return { ...vars, MODE: effort.mode };
}

// ── finish / reap ────────────────────────────────────────────────────────────

function leaseEnv(ctx: Ctx, effort: Effort, lease: Lease): NodeJS.ProcessEnv {
  const vars = slotVars(ctx.manifest, {
    slot: lease.kind === 'slot' ? (lease.value as number) : undefined,
    ports: lease.ports ?? {},
    area: effort.area,
    branch: effort.branch,
    worktree: effort.worktree,
    logDir: join(effort.worktree, ctx.manifest.logs.dir),
  });
  return { ...process.env, ...vars };
}

/** Stop what a lease started (and only that), bring its Storybook down, release it. Without the worktree the stop commands are skipped but the pids are still signalled. */
async function releaseLease(ctx: Ctx, effort: Effort | undefined, lease: Lease): Promise<void> {
  try {
    if (lease.kind === 'slot' && lease.pids && Object.keys(lease.pids).length > 0) {
      const hasWorktree = effort !== undefined && existsSync(effort.worktree);
      await ctx.runner.stop({
        m: ctx.manifest,
        cwd: hasWorktree && effort ? effort.worktree : ctx.repoRoot,
        env: effort
          ? leaseEnv(ctx, effort, lease)
          : { ...process.env, ...slotEnv(ctx.manifest, lease.value as number) },
        pids: lease.pids,
        signatures: lease.signatures,
        skipStopCommands: !hasWorktree,
        onLog: ctx.log,
      });
    } else if (lease.kind === 'storybook') {
      await ctx.storybrokr.down(String(lease.value));
    }
  } catch (err) {
    ctx.log(
      `while releasing ${lease.kind} ${lease.value}: ${err instanceof Error ? err.message : String(err)}`,
    );
  }
  ctx.registry.release(lease.id);
}

/** Bring every storybrokr instance of the worktree's host down: never for a backend effort (no Storybook, and the CLI would start a daemon), and a failure is logged, not swallowed. */
async function sweepStorybook(ctx: Ctx, effort: Pick<Effort, 'worktree' | 'mode'>): Promise<void> {
  if (effort.mode === 'backend' || !ctx.storybrokr.downHost) return;
  try {
    const stopped = await ctx.storybrokr.downHost(storybookHostFor(ctx.manifest, effort.worktree));
    if (stopped.length > 0) ctx.log(`storybrokr: stopped ${stopped.join(', ')}`);
  } catch (err) {
    ctx.log(`storybrokr sweep failed: ${err instanceof Error ? err.message : String(err)}`);
  }
}

/** Tell every other area that a commons set changed on this branch (informational only, kept until the area is retired or synced). */
function leaveNotices(ctx: Ctx, effort: Effort, commons: string[]): number {
  if (commons.length === 0) return 0;
  const notice: Notice = {
    from: effort.branch,
    text: `commons ${commons.join(', ')} changed on ${effort.branch}: sync and re-verify`,
    at: now(),
  };
  let count = 0;
  for (const area of Object.keys(ctx.manifest.areas)) {
    if (area === effort.area) continue;
    ctx.registry.addNotice(ctx.manifest.project, area, notice);
    count++;
  }
  return count;
}

export interface FinishOptions {
  area: string;
  task?: string;
  park?: boolean;
  intoArea?: boolean;
  force?: boolean;
}

export interface FinishResult {
  effort: Effort;
  pushed: boolean;
  parked: boolean;
  mergedIntoArea?: boolean;
  left?: boolean;
  notices: number;
  /** One plain line saying what happened. */
  message: string;
}

function finishMessage(effort: Effort, r: Omit<FinishResult, 'effort' | 'message'>): string {
  const label = effortLabel(effort.area, effort.task);
  if (r.left) return `Left ${label}; ${effort.owner.session} carries on with it.`;
  const done: string[] = [];
  if (r.parked) done.push(`committed its changes as wip(${label})`);
  if (r.mergedIntoArea) done.push(`merged ${effort.branch} into the area branch`);
  else done.push(r.pushed ? `pushed ${effort.branch}` : 'had nothing to push');
  if (r.notices > 0)
    done.push(`left ${r.notices} notice${r.notices === 1 ? '' : 's'} on other areas`);
  const worktree = effort.task
    ? 'removed its worktree'
    : `its worktree stays until \`work retire --area ${effort.area}\``;
  return `Finished ${label}: ${done.join(', ')}; ${worktree}.`;
}

function finishResult(effort: Effort, r: Omit<FinishResult, 'effort' | 'message'>): FinishResult {
  return { effort, ...r, message: finishMessage(effort, r) };
}

/** Stop the runner, release every lease, push the branch (or merge --into-area), leave notices; area worktrees stay, task worktrees are cleaned up. */
export async function finishEffort(ctx: Ctx, o: FinishOptions): Promise<FinishResult> {
  const m = ctx.manifest;
  const effort =
    ctx.registry.openEffortFor(m.project, o.area, o.task) ??
    ctx.registry
      .efforts({ project: m.project, area: o.area, state: 'parked' })
      .filter((e) => (e.task ?? undefined) === (o.task ?? undefined))
      .sort((a, b) => b.started.localeCompare(a.started))[0];
  if (!effort)
    throw new WorkkitError(
      'EFFORT_NOT_FOUND',
      `no open or parked effort on ${effortLabel(o.area, o.task)}`,
      { area: o.area, task: o.task },
    );

  if (!o.force && effort.participants && effort.participants.length > 0) {
    if (ctx.owner.session === effort.owner.session) {
      const [nextOwner, ...rest] = effort.participants;
      const updated = ctx.registry.updateEffort(effort.id, {
        owner: nextOwner,
        participants: rest,
        lastActivity: now(),
      });
      touchEffort(ctx, updated);
      return finishResult(updated, { pushed: false, parked: false, left: true, notices: 0 });
    }
    if (effort.participants.some((p) => p.session === ctx.owner.session)) {
      const updated = ctx.registry.updateEffort(effort.id, {
        participants: effort.participants.filter((p) => p.session !== ctx.owner.session),
        lastActivity: now(),
      });
      touchEffort(ctx, updated);
      return finishResult(updated, { pushed: false, parked: false, left: true, notices: 0 });
    }
  }

  const label = effortLabel(effort.area, effort.task);
  const g = new Git(effort.worktree);
  let parked = false;
  if (g.isDirty()) {
    if (!o.park) {
      throw new WorkkitError(
        'DIRTY_WORKTREE',
        `${effort.worktree} has uncommitted changes: commit them, or \`work finish --park\` to commit them as wip(${label}) and push`,
        { worktree: effort.worktree },
      );
    }
    g.run(['add', '-A']);
    g.run(['commit', '-q', '-m', `wip(${label}): parked ${now()}`]);
    parked = true;
  }

  if (o.intoArea) {
    if (!effort.task) {
      throw new WorkkitError(
        'MANIFEST_INVALID',
        '--into-area requires a task sub-effort (--task <slug>)',
        { area: effort.area },
      );
    }
    fetchBaseOnce(ctx);
    const parentBranch = areaBranchFor(ctx, effort.area, effort.type);
    const { wg: areaGit } = ensureWorktree(ctx, effort.area, parentBranch);
    if (areaGit.isDirty()) {
      throw new WorkkitError(
        'DIRTY_WORKTREE',
        `parent area worktree ${areaGit.cwd} has uncommitted changes; commit or clean it before merging task ${effort.branch} --into-area`,
        { worktree: areaGit.cwd },
      );
    }
    const merged = areaGit.tryRun(['merge', '--no-edit', '-q', effort.branch]);
    if (merged.code !== 0) {
      const conflicted = areaGit
        .tryRun(['diff', '--name-only', '--diff-filter=U'])
        .out.split('\n')
        .map((l) => l.trim())
        .filter(Boolean);
      areaGit.tryRun(['merge', '--abort']);
      throw new WorkkitError(
        'SYNC_CONFLICT',
        `merging ${effort.branch} into ${parentBranch} conflicts in ${conflicted.join(', ')}; resolve in ${effort.worktree} before retrying \`work finish --into-area\``,
        { conflicted, worktree: areaGit.cwd },
      );
    }
  }

  // Push first: a rejected push must leave the services running and the leases held,
  // so the effort can be synced and finished again instead of standing active with nothing.
  // A branch with no commits of its own that is not on origin yet is not pushed: an empty
  // remote branch is noise for GitHub and for the next retire.
  fetchBaseOnce(ctx);
  const shouldPush =
    !o.intoArea && (g.ownCommitCount(m.baseBranch) > 0 || g.remoteBranchExists(effort.branch));
  if (shouldPush) {
    try {
      g.push(effort.branch);
    } catch (err) {
      throw new WorkkitError(
        'PUSH_REJECTED',
        `push of ${effort.branch} was rejected (${err instanceof Error ? err.message : String(err)}); nothing was stopped or released. Merge origin/${effort.branch} into the worktree and run \`work finish\` again.`,
        { branch: effort.branch, worktree: effort.worktree },
      );
    }
  }

  for (const lease of ctx.registry.leases({ effort: effort.id }))
    await releaseLease(ctx, effort, lease);
  await sweepStorybook(ctx, effort);

  let notices = 0;
  if (!o.intoArea) {
    if (g.commitsNotOn(m.baseBranch).length > 0 && !g.isEquivalentToBase(m.baseBranch)) {
      const since = g.changedSince(m.baseBranch);
      const sinceSet = new Set(since);
      const changed = effort.baseSha
        ? g.changedPaths(effort.baseSha, 'HEAD').filter((p) => sinceSet.has(p))
        : since;
      notices = leaveNotices(ctx, effort, commonsTouched(m, changed));
    }
  }

  if (effort.task) {
    archiveWorktree(ctx, label, effort.worktree);
    const main = new Git(ctx.repoRoot);
    main.worktreeRemove(effort.worktree);
    if (o.intoArea) {
      main.deleteLocalBranch(effort.branch);
    }
    const finished: Effort = { ...effort, state: 'finished', lastActivity: now() };
    ctx.registry.removeEfforts((e) => e.id === effort.id);
    return finishResult(finished, {
      pushed: shouldPush,
      parked,
      mergedIntoArea: Boolean(o.intoArea),
      notices,
    });
  }

  const finished = ctx.registry.updateEffort(effort.id, { state: 'finished', lastActivity: now() });
  return finishResult(finished, { pushed: shouldPush, parked, notices });
}

/**
 * Expire idle efforts as a whole: when any lease is expired (or garbage) every lease of that effort
 * is released and the effort parked. Then the instances past their idle time, and starts of one
 * whose command is gone, are stopped and released (`reapInstances`); their leases join `reaped`.
 */
export async function reapLeases(
  ctx: Ctx,
  o: { dryRun?: boolean; now?: Date } = {},
): Promise<{ reaped: Lease[] }> {
  const m = ctx.manifest;
  const at = o.now ?? new Date();
  const efforts = new Map(ctx.registry.efforts({ project: m.project }).map((e) => [e.id, e]));
  // an instance's lease has no effort and may have no process yet: it is never an orphan here;
  // a slot held to purge it (retire) is never freed while the process holding it runs
  const leases = ctx.registry
    .leases({ project: m.project })
    .filter((l) => !l.instance && !(l.heldBy && !holdGone(l, at)));
  const doomed = new Set<string>();
  for (const l of leases) {
    const effort = efforts.get(l.effort);
    // a start in progress is never reaped; a start that died is, once real time has moved on
    if (effort?.state === 'starting' && Date.now() - Date.parse(effort.started) < STARTING_GRACE_MS)
      continue;
    const expired = Date.parse(l.expires) < at.getTime();
    const orphaned = !effort || !existsSync(effort.worktree);
    const garbage = orphaned && !(await anyPortAnswers(l.ports));
    if (expired || garbage) doomed.add(l.effort);
  }
  // A start that died before its first lease leaves a `starting` effort nothing
  // above can reach (reap walks leases); past the grace period it is parked too.
  for (const e of efforts.values()) {
    if (e.state !== 'starting' || doomed.has(e.id)) continue;
    if (leases.some((l) => l.effort === e.id)) continue;
    if (Date.now() - Date.parse(e.started) < STARTING_GRACE_MS) continue;
    doomed.add(e.id);
  }
  const reaped = leases.filter((l) => doomed.has(l.effort));
  const instances = async () =>
    (await reapInstances(ctx, { dryRun: o.dryRun, now: at })).reaped.map((r) => r.lease);
  if (o.dryRun) return { reaped: [...reaped, ...(await instances())] };
  for (const lease of reaped) await releaseLease(ctx, efforts.get(lease.effort), lease);
  for (const id of doomed) {
    const effort = efforts.get(id);
    if (effort) {
      await sweepStorybook(ctx, effort);
      if (effort.state === 'active' || effort.state === 'starting') {
        const hadLease = leases.some((l) => l.effort === effort.id);
        ctx.registry.updateEffort(effort.id, {
          state: 'parked',
          parkedReason: hadLease
            ? `idle: a lease expired by ${at.toISOString()}`
            : `start died before its first lease (started ${effort.started})`,
          lastActivity: now(),
        });
      }
    }
  }
  return { reaped: [...reaped, ...(await instances())] };
}

// ── retire / audit ───────────────────────────────────────────────────────────

export const ARCHIVE_DIR = '.slot-archive';

function dirSize(path: string): number {
  if (!existsSync(path)) return 0;
  let total = 0;
  for (const entry of readdirSync(path, { withFileTypes: true })) {
    const p = join(path, entry.name);
    total += entry.isDirectory() ? dirSize(p) : statSync(p).size;
  }
  return total;
}

function archiveWorktree(ctx: Ctx, area: string, worktree: string): string[] {
  return archivePaths(ctx.repoRoot, ctx.manifest, area, worktree);
}

/** `.slot-archive/<label>/<UTC to the second>/<path>`; retention runs only inside the label's own directory. */
export function archivePaths(
  repoRoot: string,
  m: Manifest,
  area: string,
  worktree: string,
): string[] {
  const areaRoot = join(repoRoot, ARCHIVE_DIR, area);
  const stamp = now().replace(/[-:]/g, '').replace('T', '-').slice(0, 15);
  const target = join(areaRoot, stamp);
  const archived: string[] = [];
  for (const rel of m.archive.paths) {
    const src = join(worktree, rel);
    if (!existsSync(src)) continue;
    const dst = join(target, rel);
    mkdirSync(dirname(dst), { recursive: true });
    cpSync(src, dst, { recursive: true });
    archived.push(dst);
  }
  if (archived.length > 0) ensureExcluded(repoRoot, [`${ARCHIVE_DIR}/`]);
  if (existsSync(areaRoot)) {
    // only this area's own archives, named by their stamp: an area may hold another's folder
    // (area `shop` holds `shop/cart`'s), which its retention never counts or deletes
    const stamps = readdirSync(areaRoot, { withFileTypes: true })
      .filter((d) => d.isDirectory() && /^\d{8}-\d{6}$/.test(d.name))
      .map((d) => d.name)
      .sort()
      .reverse();
    const cutoff = Date.now() - m.archive.keepDays * 86_400_000;
    stamps.forEach((d, i) => {
      const t = statSync(join(areaRoot, d)).mtimeMs;
      if (i >= m.archive.keepPerArea || t < cutoff)
        rmSync(join(areaRoot, d), { recursive: true, force: true });
    });
  }
  return archived;
}

export interface RetireResult {
  archived: string[];
  removed: string;
  branchesDeleted: string[];
  branchesKept: string[];
  /** The slot whose database `services.postgres.purge` dropped. */
  purged?: number;
  /** Why the purge did not run although a purge command exists. */
  purgeSkipped?: string;
  /** One plain line saying what happened. */
  message: string;
}

function retireMessage(area: string, existed: boolean, r: Omit<RetireResult, 'message'>): string {
  const n = r.archived.length;
  const done = [existed ? `removed ${r.removed}` : 'its worktree was already gone'];
  if (n > 0) done.push(`archived ${n} path${n === 1 ? '' : 's'}`);
  if (r.branchesDeleted.length > 0) done.push(`deleted ${r.branchesDeleted.join(', ')}`);
  if (r.branchesKept.length > 0)
    done.push(`kept ${r.branchesKept.join(', ')}, not fully on origin`);
  if (r.purged !== undefined) done.push(`dropped the database of slot ${r.purged}`);
  return `Retired ${area}: ${done.join('; ')}.`;
}

/** The only destructive verb: archive, remove the worktree, delete the local branches that are fully on origin or already in the base. */
export async function retireArea(ctx: Ctx, o: { area: string }): Promise<RetireResult> {
  const m = ctx.manifest;
  if (!m.areas[o.area])
    throw new WorkkitError('AREA_UNKNOWN', `unknown area "${o.area}"`, { area: o.area });
  const open = ctx.registry
    .efforts({ project: m.project, area: o.area })
    .find((e) => e.state === 'starting' || e.state === 'active');
  if (open)
    throw new WorkkitError(
      'EFFORT_OPEN',
      `an effort is open on ${effortLabel(open.area, open.task)} (${open.owner.session}); \`work finish\` it first`,
      { owner: open.owner.session },
    );
  const worktree = realpathOr(worktreePathFor(ctx, o.area));
  const main = new Git(ctx.repoRoot);
  let archived: string[] = [];
  let purged: number | undefined;
  let purgeSkipped: string | undefined;
  const existed = existsSync(worktree);
  if (existed) {
    const g = new Git(worktree);
    if (g.isDirty())
      throw new WorkkitError(
        'UNPUSHED',
        `${worktree} has uncommitted changes; commit and push them (or \`work finish --park\`) before retiring`,
        { worktree },
      );
    const unpushed = g.unpushedCount(m.baseBranch);
    if (unpushed > 0)
      throw new WorkkitError(
        'UNPUSHED',
        `${g.currentBranch()} has ${unpushed} commit(s) not on origin; push before retiring`,
        { worktree, unpushed },
      );
    // only now, after every refusal: sweep Storybook if any effort of the area could have had one
    const hadStorybook = ctx.registry
      .efforts({ project: m.project, area: o.area })
      .some((e) => e.mode !== 'backend');
    if (hadStorybook) await sweepStorybook(ctx, { worktree, mode: 'frontend' });
    archived = archiveWorktree(ctx, o.area, worktree);
    ({ purged, purgeSkipped } = await purgeLastSlot(ctx, o.area, worktree));
    main.worktreeRemove(worktree);
  }
  const branchesDeleted: string[] = [];
  const branchesKept: string[] = [];
  const allAreaBranches = m.branch.types.map((type) => `${type}/${o.area}`);
  fetchBaseOnce(ctx);
  for (const branch of allAreaBranches) {
    if (!main.branchExists(branch)) continue;
    // safe to drop when origin has every commit, or when the base already contains the work
    // (merged, squash-merged, or no work at all) and GitHub has removed the remote branch
    const onOrigin =
      main.remoteBranchExists(branch) &&
      main.tryRun(['rev-list', '--count', `origin/${branch}..${branch}`]).out.trim() === '0';
    const mergedIntoBase = !onOrigin && main.branchMergedInto(branch, m.baseBranch);
    if (onOrigin || mergedIntoBase) {
      main.deleteLocalBranch(branch);
      branchesDeleted.push(branch);
    } else branchesKept.push(branch);
  }
  ctx.registry.removeEfforts((e) => e.project === m.project && e.area === o.area);
  ctx.registry.clearNotices(m.project, o.area);
  ctx.registry.clearNoticesFrom(m.project, allAreaBranches);
  const r = { archived, removed: worktree, branchesDeleted, branchesKept, purged, purgeSkipped };
  return { ...r, message: retireMessage(o.area, existed, r) };
}

/**
 * Whose a slot record is, for `area`'s retire:
 * - `ours`: an effort of the area, open or finished;
 * - `nobody`: an effort id with no effort record left (a failed start, a finished task effort, a
 *   retired area), whose data nobody else will purge;
 * - `other`: an instance (stopped or not: its data waits for its next up) or another area's effort.
 */
function slotUser(
  efforts: Effort[],
  area: string,
  by: string,
): 'ours' | 'nobody' | { other: string } {
  const instance = instanceNameOf(by);
  if (instance !== undefined) return { other: `instance ${instance}` };
  const e = efforts.find((x) => x.id === by);
  if (!e) return 'nobody';
  return e.area === area ? 'ours' : { other: effortLabel(e.area, e.task) };
}

/**
 * Drop the database of the slot the area last held, in the area's worktree (the slot targets read
 * its `.slot`), but only when no effort holds that slot now and none of its ports answer: slots
 * are shared in turn, so the volume may already belong to someone else. The slot is held while
 * the purge runs (taken in one update, under the effort that last held it, recording this
 * process), so no start lands on it meanwhile, and released after; no reap frees it while this
 * process runs. A failing purge throws before the worktree is removed, so nothing is lost and
 * retire can be rerun. A retire killed part way leaves its hold: the rerun takes it over, in the
 * same update, since it is a hold under the same effort whose process is gone, and purges.
 */
async function purgeLastSlot(
  ctx: Ctx,
  area: string,
  worktree: string,
): Promise<{ purged?: number; purgeSkipped?: string }> {
  const m = ctx.manifest;
  const purge = effortDatabase(m)?.purge;
  if (!purge) return {};
  const last = ctx.registry
    .efforts({ project: m.project, area })
    .filter((e) => e.lastSlot !== undefined)
    .sort((a, b) => b.lastActivity.localeCompare(a.lastActivity))[0];
  const slot = last?.lastSlot;
  if (slot === undefined) return { purgeSkipped: 'no effort of this area ever held a slot' };
  const hold = ctx.registry.holdSlot(
    m.project,
    m,
    ctx.owner,
    slot,
    last.id,
    thisProcess(),
    (h) => h.effort === last.id && holdGone(h),
  );
  const efforts = ctx.registry.efforts({ project: m.project });
  if (hold.holder) {
    const holder = hold.holder;
    if (holder.instance)
      return { purgeSkipped: `slot ${slot} is held by instance ${holder.instance.name}` };
    const e = efforts.find((x) => x.id === holder.effort);
    if (holder.heldBy)
      return {
        purgeSkipped: `slot ${slot} is being purged by another retire of ${e ? effortLabel(e.area, e.task) : holder.owner.session}`,
      };
    return {
      purgeSkipped: `slot ${slot} is held by ${e ? effortLabel(e.area, e.task) : holder.owner.session}; its next reset or retire covers it`,
    };
  }
  try {
    // the slot's last user, when the registry recorded one: someone else's data is theirs to purge
    const use = ctx.registry.slotUse(m.project, slot);
    const user = use && slotUser(efforts, area, use.by);
    if (user && user !== 'ours' && user !== 'nobody')
      return {
        purgeSkipped: `slot ${slot} was used since by ${user.other}; its own purge covers it`,
      };
    if (await anyPortAnswers(portsForSlot(m, slot)))
      return { purgeSkipped: `slot ${slot}'s ports answer; something outside work is using it` };
    ctx.log(`purging slot ${slot}'s database: ${purge}`);
    runRefresh([purge], worktree, ctx.log, { ...process.env, ...slotEnv(m, slot) });
    if (use) ctx.registry.clearSlotUse(m.project, slot, use.by);
    return { purged: slot };
  } finally {
    ctx.registry.release(hold.held.id);
  }
}

// ── pr ───────────────────────────────────────────────────────────────────────

export interface PrOptions {
  area?: string;
  task?: string;
  /** Used when no area is given: the effort whose worktree contains this directory. */
  cwd?: string;
  draft?: boolean;
  title?: string;
  body?: string;
  bodyFile?: string;
  /** Open a new PR when the stored one is no longer open. */
  force?: boolean;
}

export interface PrResult {
  effort: Effort;
  pr: PrRecord;
  created: boolean;
  behindBase: number;
  warnings: string[];
}

/** The open or parked effort whose worktree contains `cwd` (never the main checkout). */
function effortAt(ctx: Ctx, cwd: string): Effort | undefined {
  const top = new Git(cwd).tryRun(['rev-parse', '--show-toplevel']);
  if (top.code !== 0) return undefined;
  const root = realpathOr(top.out.trim());
  return ctx.registry
    .efforts({ project: ctx.manifest.project })
    .filter((e) => e.state === 'active' || e.state === 'starting' || e.state === 'parked')
    .sort((a, b) => b.lastActivity.localeCompare(a.lastActivity))
    .find((e) => realpathOr(e.worktree) === root);
}

/**
 * Open (or adopt) the effort's pull request through pritty (spec §18.3): push first so the
 * branch is on origin whatever pritty does next, reuse a stored PR that is still open, refuse
 * when it was closed unless --force, store the result on the effort.
 */
export async function prEffort(ctx: Ctx, o: PrOptions): Promise<PrResult> {
  const m = ctx.manifest;
  assertPrittyVersion(ctx.pritty);
  const effort = o.area
    ? (ctx.registry.openEffortFor(m.project, o.area, o.task) ??
      ctx.registry
        .efforts({ project: m.project, area: o.area, state: 'parked' })
        .filter((e) => (e.task ?? undefined) === (o.task ?? undefined))
        .sort((a, b) => b.started.localeCompare(a.started))[0])
    : effortAt(ctx, o.cwd ?? process.cwd());
  if (!effort) {
    throw new WorkkitError(
      'EFFORT_NOT_FOUND',
      o.area
        ? `no open or parked effort on ${effortLabel(o.area, o.task)}`
        : `${o.cwd ?? process.cwd()} is not inside an effort's worktree; pass the area`,
      { area: o.area, task: o.task },
    );
  }
  const label = effortLabel(effort.area, effort.task);
  const g = new Git(effort.worktree);
  if (g.isDirty()) {
    throw new WorkkitError(
      'DIRTY_WORKTREE',
      `${effort.worktree} has uncommitted changes: commit them, or \`work finish --park\` to commit them as wip(${label}) and push`,
      { worktree: effort.worktree },
    );
  }
  fetchBaseOnce(ctx);
  const warnings: string[] = [];
  if (!g.hasUpstream() || g.unpushedCount(m.baseBranch) > 0) {
    try {
      g.push(effort.branch);
    } catch (err) {
      throw new WorkkitError(
        'PUSH_REJECTED',
        `push of ${effort.branch} was rejected (${err instanceof Error ? err.message : String(err)}); merge origin/${effort.branch} into the worktree and run \`work pr\` again`,
        { branch: effort.branch, worktree: effort.worktree },
      );
    }
  }
  const behind = g.behindCount(m.baseBranch);
  if (behind > BEHIND_LIMIT) {
    warnings.push(
      `${effort.branch} is ${behind} commits behind ${m.baseBranch}; consider merging origin/${m.baseBranch} before review`,
    );
  }
  const given = o.title !== undefined || o.body !== undefined || o.bodyFile !== undefined;
  const store = (pr: PrRecord): Effort => {
    const updated = ctx.registry.updateEffort(effort.id, { pr, lastActivity: now() });
    touchEffort(ctx, updated);
    return updated;
  };

  if (effort.pr) {
    const { open, last } = await ctx.pritty.check({ cwd: effort.worktree, base: m.baseBranch });
    if (open) {
      if (!given) {
        return { effort: store(open), pr: open, created: false, behindBase: behind, warnings };
      }
      const updated = await ctx.pritty.pr({
        cwd: effort.worktree,
        base: m.baseBranch,
        draft: o.draft,
        title: o.title,
        body: o.body,
        bodyFile: o.bodyFile,
      });
      const pr = { number: updated.number, url: updated.url, draft: updated.draft };
      return { effort: store(pr), pr, created: false, behindBase: behind, warnings };
    }
    if (!o.force) {
      const fate =
        last?.number === effort.pr.number
          ? last.state === 'MERGED'
            ? 'was merged'
            : 'was closed without merging'
          : 'is no longer open';
      throw new WorkkitError(
        'PR_CLOSED',
        `PR #${effort.pr.number} for ${label} ${fate} (${effort.pr.url}); pass --force to open a new one`,
        { pr: effort.pr, state: last?.state },
      );
    }
  }

  const res = await ctx.pritty.pr({
    cwd: effort.worktree,
    base: m.baseBranch,
    draft: o.draft,
    title: o.title,
    body: o.body,
    bodyFile: o.bodyFile,
  });
  const pr = { number: res.number, url: res.url, draft: res.draft };
  return { effort: store(pr), pr, created: res.created, behindBase: behind, warnings };
}

export type FindingKind =
  | 'dirty'
  | 'unpushed'
  | 'foreign-branch'
  | 'lease-aging'
  | 'behind-base'
  | 'notice-stale'
  | 'archive-size'
  | 'instance-orphaned';
export interface Finding {
  kind: FindingKind;
  area?: string;
  detail: string;
}

const BEHIND_LIMIT = 20;
const NOTICE_STALE_MS = 7 * 86_400_000;
const ARCHIVE_LIMIT_BYTES = 5 * 1024 ** 3;

function registeredWorktrees(ctx: Ctx): { path: string; branch: string }[] {
  const out: { path: string; branch: string }[] = [];
  const porcelain = new Git(ctx.repoRoot).run(['worktree', 'list', '--porcelain']);
  let current: { path: string; branch: string } | null = null;
  for (const line of porcelain.split('\n')) {
    if (line.startsWith('worktree ')) current = { path: line.slice(9), branch: '' };
    else if (line.startsWith('branch ') && current)
      current.branch = line.slice(7).replace(/^refs\/heads\//, '');
    else if (line === '' && current) {
      out.push(current);
      current = null;
    }
  }
  if (current) out.push(current);
  const wtRoot = join(realpathOr(ctx.repoRoot), ctx.manifest.worktreeRoot);
  return out.filter((w) => existsSync(w.path) && realpathOr(w.path).startsWith(wtRoot));
}

/** What would otherwise be forgotten: unsaved work, stray checkouts, aging leases, drift, stale notices, archive bulk. */
export async function auditProject(ctx: Ctx): Promise<Finding[]> {
  const m = ctx.manifest;
  fetchBaseOnce(ctx);
  const findings: Finding[] = [];
  const types = m.branch.types.join('|');
  const areaOf = (branch: string): string | null => {
    const match = new RegExp(`^(${types})/(.+?)(?:--([a-z0-9][a-z0-9_-]*))?$`).exec(branch);
    return match && m.areas[match[2]] ? match[2] : null;
  };
  for (const w of registeredWorktrees(ctx)) {
    const area = areaOf(w.branch);
    if (!area) {
      findings.push({
        kind: 'foreign-branch',
        detail: `${w.path} is on "${w.branch || 'detached HEAD'}", not a <type>/<area> branch of a declared area`,
      });
      continue;
    }
    const g = new Git(w.path);
    if (g.isDirty())
      findings.push({
        kind: 'dirty',
        area,
        detail: `${w.path} has uncommitted changes on ${w.branch}`,
      });
    const unpushed = g.unpushedCount(m.baseBranch);
    if (unpushed > 0)
      findings.push({
        kind: 'unpushed',
        area,
        detail: `${w.branch} has ${unpushed} commit(s) not on origin`,
      });
    const behind = behindBase(ctx, w.path);
    if (behind > BEHIND_LIMIT)
      findings.push({
        kind: 'behind-base',
        area,
        detail: `${w.branch} is ${behind} commits behind ${m.baseBranch}`,
      });
  }
  const nowMs = Date.now();
  for (const l of ctx.registry.leases({ project: m.project })) {
    const half = (Date.parse(l.touched) + Date.parse(l.expires)) / 2;
    if (nowMs > half)
      findings.push({
        kind: 'lease-aging',
        detail: `${l.kind} ${l.value} held by ${l.owner.session}, last used ${l.touched}, expires ${l.expires}`,
      });
  }
  // an instance whose state folder was removed under it: its env file and logs are gone
  for (const l of ctx.registry.instanceLeases(m.project)) {
    const info = l.instance;
    if (info && !existsSync(info.stateDir))
      findings.push({
        kind: 'instance-orphaned',
        detail: `instance ${info.name} holds slot ${l.value}, and its state folder ${info.stateDir} is gone`,
      });
  }
  for (const area of Object.keys(m.areas)) {
    for (const n of ctx.registry.notices(m.project, area)) {
      if (nowMs - Date.parse(n.at) > NOTICE_STALE_MS)
        findings.push({ kind: 'notice-stale', area, detail: `${n.text} (since ${n.at})` });
    }
  }
  const bytes = dirSize(join(ctx.repoRoot, ARCHIVE_DIR));
  if (bytes > ARCHIVE_LIMIT_BYTES)
    findings.push({
      kind: 'archive-size',
      detail: `${ARCHIVE_DIR} holds ${(bytes / 1024 ** 3).toFixed(1)} GB`,
    });
  return findings;
}
