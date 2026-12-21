import { existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import {
  type InstanceInfo,
  type InstanceState,
  isAlive,
  type Lease,
  type Manifest,
  modeServices,
  pidSignature,
  runRefresh,
  type StepBy,
  slotVars,
  WorkkitError,
} from '../core/index.js';
import type { Ctx } from './effort.js';
import { secretMasker } from './mask.js';

/** What `work stack` prints of an instance, and what `--json` returns. */
export interface InstanceView {
  instance: string;
  project: string;
  state: InstanceState;
  step: string | null;
  /** the command doing the step is gone (killed part way): `up` or `down` recovers it */
  stale: boolean;
  slot: number;
  services: {
    name: string;
    repo: string | null;
    folder: string;
    port: number | null;
    healthy: boolean | null;
  }[];
  root: string;
  repos: Record<string, string>;
  stateDir: string;
  logDir: string;
  envFile: string;
  idleHours: number;
  startedAt: string;
  touchedAt: string;
  expiresAt: string;
  message: string;
}

function instanceOf(lease: Lease): InstanceInfo {
  if (!lease.instance)
    throw new WorkkitError('INTERNAL', `lease ${lease.id} holds no instance`, { lease: lease.id });
  return lease.instance;
}

/** The folder a service runs in: its repository's, or the root when it names none. */
export function serviceFolder(
  m: Manifest,
  at: Pick<InstanceInfo, 'root' | 'repos'>,
  service: string,
): string {
  const repo = m.services[service]?.repo;
  if (repo === undefined) return at.root;
  const folder = at.repos[repo];
  if (folder === undefined)
    throw new WorkkitError(
      'INTERNAL',
      `service "${service}" runs in repository "${repo}", which this instance has no folder for`,
      { service, repo },
    );
  return folder;
}

/**
 * The folder a recorded instance's service is found in: its repository's, else the root. The
 * manifest may have moved the service into a repository the instance has no folder for since it
 * started; what it recorded is still reported and stopped.
 */
export function recordedFolder(
  m: Manifest,
  at: Pick<InstanceInfo, 'root' | 'repos'>,
  service: string,
): string {
  const repo = m.services[service]?.repo;
  return (repo === undefined ? undefined : at.repos[repo]) ?? at.root;
}

/** `base` plus the variables of the instance's slot and folders (AREA and BRANCH empty). */
export function instanceEnv(m: Manifest, lease: Lease, base: NodeJS.ProcessEnv): NodeJS.ProcessEnv {
  const info = instanceOf(lease);
  const vars = slotVars(m, {
    slot: lease.value as number,
    ports: lease.ports ?? {},
    worktree: info.root,
    logDir: join(info.stateDir, 'logs'),
    repos: info.repos,
  });
  return { ...base, ...vars };
}

/** The stack's services, in start order. */
export function stackServices(m: Manifest): string[] {
  return modeServices(m, 'fullstack');
}

export function instanceView(
  m: Manifest,
  lease: Lease,
  o: { message: string; healthy?: Record<string, boolean> },
): InstanceView {
  const info = instanceOf(lease);
  return {
    instance: info.name,
    project: lease.project,
    state: info.state,
    step: info.step,
    stale: stepGone(lease),
    slot: lease.value as number,
    services: stackServices(m).map((name) => ({
      name,
      repo: m.services[name].repo ?? null,
      folder: recordedFolder(m, info, name),
      port: lease.ports?.[name] ?? null,
      healthy: o.healthy?.[name] ?? null,
    })),
    root: info.root,
    repos: info.repos,
    stateDir: info.stateDir,
    logDir: join(info.stateDir, 'logs'),
    envFile: join(info.stateDir, m.env.file),
    idleHours: info.idleHours,
    startedAt: lease.created,
    touchedAt: lease.touched,
    expiresAt: lease.expires,
    message: o.message,
  };
}

/** Stop commands (in each service's folder, else the root; skipped when the root is gone), then only the recorded pids. Does not release. */
export async function stopInstance(ctx: Ctx, lease: Lease, env: NodeJS.ProcessEnv): Promise<void> {
  const info = instanceOf(lease);
  const pids = lease.pids ?? {};
  if (Object.keys(pids).length === 0) return;
  const m = ctx.manifest;
  await ctx.runner.stop({
    m,
    cwd: info.root,
    // a service moved into a repository this instance has no folder for is stopped from the root
    cwdFor: (service) => recordedFolder(m, info, service),
    env,
    pids,
    signatures: lease.signatures,
    skipStopCommands: !existsSync(info.root),
    onLog: ctx.log,
  });
}

/**
 * Every stack service's `purge`, reverse start order, each in its service's folder, with the
 * slot's env. `before`, when given, runs before each purge and stops the rest by throwing: the
 * caller checks there that the slot is still its own. Returns the services purged. A failing
 * command throws.
 */
export function purgeSlot(
  ctx: Ctx,
  o: {
    slot: number;
    at: Pick<InstanceInfo, 'root' | 'repos'>;
    env: NodeJS.ProcessEnv;
    log: (line: string) => void;
    before?: (service: string) => void;
  },
): string[] {
  const m = ctx.manifest;
  const purged: string[] = [];
  for (const service of stackServices(m).reverse()) {
    const purge = m.services[service].purge;
    if (!purge) continue;
    o.before?.(service);
    o.log(`slot ${o.slot}: purging ${service}`);
    // a service moved into a repository the instance has no folder for is purged from the root
    runRefresh([purge], recordedFolder(m, o.at, service), o.log, o.env);
    purged.push(service);
  }
  return purged;
}

/**
 * The folders to purge `slot` from for the instance `instance`, from the ones it `recorded`: each
 * that is gone (an agent's copy removed since) is the main checkout's own, its sibling for a
 * repository, else the main checkout, said in `log`; so is a repository of a record that names
 * no folders. A repository with neither, or one a record with folders leaves out, is left out
 * (its services are purged from the root).
 */
export function purgeFolders(
  ctx: Ctx,
  o: {
    slot: number;
    instance: string;
    recorded: { root?: string; repos?: Record<string, string> };
    log: (line: string) => void;
  },
): Pick<InstanceInfo, 'root' | 'repos'> {
  const m = ctx.manifest;
  const present = (p: string | undefined) => (p !== undefined && existsSync(p) ? p : undefined);
  /** The recorded folder, else `fallback`, said in the log when the recorded one is gone. */
  const folderOr = (recorded: string | undefined, fallback: string | undefined, what: string) => {
    const folder = present(recorded);
    if (folder !== undefined || fallback === undefined) return folder;
    if (recorded !== undefined)
      o.log(
        `slot ${o.slot}: purging from ${what} ${fallback}, because instance ${o.instance}'s folder ${recorded} is gone`,
      );
    return fallback;
  };
  const root = folderOr(o.recorded.root, ctx.repoRoot, 'the main checkout') ?? ctx.repoRoot;
  const repos: Record<string, string> = {};
  for (const [key, name] of Object.entries(m.stack?.repos ?? {})) {
    // a repository the instance recorded no folder for (the manifest moved a service since):
    // its services are purged from the root, as they were stopped
    if (o.recorded.repos !== undefined && !Object.hasOwn(o.recorded.repos, key)) continue;
    const sibling = present(join(dirname(ctx.repoRoot), name));
    const folder = folderOr(o.recorded.repos?.[key], sibling, `the main checkout's ${name}`);
    if (folder) repos[key] = folder;
  }
  return { root, repos };
}

let self: StepBy | undefined;

/** This `work` process, as a step records the process doing it. */
export function thisProcess(): StepBy {
  self ??= { pid: process.pid, started: pidSignature(process.pid) };
  return self;
}

/**
 * The process `by` reads as another one now: its pid is dead, or its start time differs. A start
 * time recorded empty, or one `ps` could not read now, is no proof. Alone this is not "gone" (a
 * clock stepped under a live process moves its start time): `ownerGone` decides that.
 */
function processGone(by: StepBy): boolean {
  if (!isAlive(by.pid)) return true;
  if (by.started === '') return false;
  const now = pidSignature(by.pid);
  return now !== '' && now !== by.started;
}

/**
 * The process `by`, which holds a step or a hold on a lease expiring at `expires`, is gone: its
 * pid is dead, or its start time no longer matches and the lease is past its expiry. A start time
 * that reads differently alone (a clock stepped under a live process) never counts before then.
 */
export function ownerGone(by: StepBy, expires: string, at: Date = new Date()): boolean {
  if (!isAlive(by.pid)) return true;
  return processGone(by) && Date.parse(expires) < at.getTime();
}

/**
 * The instance's step belongs to a command that is gone, by `ownerGone`. A step recorded with no
 * process (a `starting` lease from before steps recorded one) is judged by the lease's owner.
 */
export function stepGone(lease: Lease, at: Date = new Date()): boolean {
  const info = lease.instance;
  if (!info || info.step === null) return false;
  const by =
    info.stepBy ?? (info.state === 'starting' ? { pid: lease.owner.pid, started: '' } : null);
  return by !== null && ownerGone(by, lease.expires, at);
}

/** The process holding a slot to purge it (retire) is gone, by `ownerGone`. */
export function holdGone(lease: Lease, at: Date = new Date()): boolean {
  const by = lease.heldBy;
  return by !== undefined && ownerGone(by, lease.expires, at);
}

/** `i`'s step is the one `me` set: recorded by this same process (its pid and start time). */
export const ownStep = (i: InstanceInfo, me: StepBy): boolean =>
  i.stepBy?.pid === me.pid && i.stepBy?.started === me.started;

/** `i` still holds the step `was` held: the same sentence, set by the same process. */
export const sameStep = (i: InstanceInfo, was: InstanceInfo): boolean =>
  i.step === was.step &&
  i.stepBy?.pid === was.stepBy?.pid &&
  i.stepBy?.started === was.stepBy?.started;

export interface ReapedInstance {
  instance: string;
  slot: number;
  reason: 'idle' | 'start-died';
  expiredAt: string;
  lease: Lease;
}

/**
 * Why a reap at `at` stops the instance, if it does: a start whose command is gone
 * (`start-died`); otherwise once it is past its idle time (`idle`). An instance a live command is
 * at work on (a start, restart or stop) is never reaped. Gone is `ownerGone`'s rule, so a live pid
 * whose start time reads differently (a clock stepped under it) waits for the expiry.
 */
function reapReason(lease: Lease, at: Date): ReapedInstance['reason'] | undefined {
  const info = lease.instance;
  if (!info) return undefined;
  const gone = stepGone(lease, at);
  if (info.step !== null && !gone) return undefined;
  if (info.state === 'starting' && gone) return 'start-died';
  return Date.parse(lease.expires) < at.getTime() ? 'idle' : undefined;
}

/**
 * Expired instances and dead starts of ctx's project: stopped (no purge) and released; their
 * slotsUsed entries kept, so the slot's next holder purges. Never an effort. Each is taken in one
 * update, only while it is as it was read (and, when idle, still expired), so an instance touched,
 * started or stopped meanwhile is left alone; one a down takes over during the stop is the
 * down's, and is not listed. A stop that fails puts the instance back as it was, for the next
 * reap, `up` or `down`, and the others are still reaped.
 */
export async function reapInstances(
  ctx: Ctx,
  o: { dryRun?: boolean; now?: Date },
): Promise<{ reaped: ReapedInstance[] }> {
  const m = ctx.manifest;
  const at = o.now ?? new Date();
  const due: ReapedInstance[] = [];
  for (const lease of ctx.registry.instanceLeases(m.project)) {
    const reason = reapReason(lease, at);
    if (!reason || !lease.instance) continue;
    due.push({
      instance: lease.instance.name,
      slot: lease.value as number,
      reason,
      expiredAt: reason === 'idle' ? lease.expires : at.toISOString(),
      lease,
    });
  }
  if (o.dryRun) return { reaped: due };
  // a stop command can print a secret of the stack: masked as `up` masks it
  const masker = secretMasker(m.stack?.secrets ?? [], process.env);
  const masked: Ctx = { ...ctx, log: (line) => ctx.log(masker.text(line)) };
  const reaped: ReapedInstance[] = [];
  for (const r of due) if (await stopReaped(masked, r, at)) reaped.push(r);
  return { reaped };
}

/** Takes the instance `r` names as it was read, stops it and releases it; false when it did not. */
async function stopReaped(ctx: Ctx, r: ReapedInstance, at: Date): Promise<boolean> {
  const was = r.lease.instance as InstanceInfo;
  const me = thisProcess();
  const step = 'Stopping';
  const claimed = ctx.registry.patchInstanceIf(
    r.lease.id,
    (i, l) =>
      i.state === was.state &&
      sameStep(i, was) &&
      (r.reason === 'start-died' || Date.parse(l.expires) < at.getTime()),
    { instance: { state: 'stopping', step, stepBy: me } },
  );
  // touched, taken by another command or released meanwhile: left as it is
  if (!claimed) return false;
  const ours = (i: InstanceInfo) => i.state === 'stopping' && i.step === step && ownStep(i, me);
  try {
    await stopInstance(ctx, claimed, instanceEnv(ctx.manifest, claimed, process.env));
  } catch (err) {
    ctx.log(
      `could not stop ${r.instance} (${err instanceof Error ? err.message : String(err)}); its lease is kept, so the next reap, up or down can stop it`,
    );
    ctx.registry.patchInstanceIf(r.lease.id, ours, {
      instance: { state: was.state, step: was.step, stepBy: was.stepBy ?? null },
    });
    return false;
  }
  // a down that took it over meanwhile releases it itself, and it is that down's to report
  return ctx.registry.releaseInstanceIf(r.lease.id, ours);
}
