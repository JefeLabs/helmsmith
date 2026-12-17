import { existsSync } from 'node:fs';
import { join } from 'node:path';
import {
  type InstanceInfo,
  type InstanceState,
  isAlive,
  type Lease,
  type Manifest,
  pidSignature,
  runRefresh,
  type StepBy,
  serviceModes,
  slotVars,
  WorkkitError,
} from '../core/index.js';
import type { Ctx } from './effort.js';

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
  return Object.entries(m.services)
    .filter(([name, spec]) => serviceModes(name, spec).includes('fullstack'))
    .map(([name]) => name);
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
    stale: isStale(lease),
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

/** Every stack service's `purge`, reverse start order, each in its service's folder, with the slot's env. Returns the services purged. A failing command throws. */
export function purgeSlot(
  ctx: Ctx,
  o: {
    slot: number;
    at: Pick<InstanceInfo, 'root' | 'repos'>;
    env: NodeJS.ProcessEnv;
    log: (line: string) => void;
  },
): string[] {
  const m = ctx.manifest;
  const purged: string[] = [];
  for (const service of stackServices(m).reverse()) {
    const purge = m.services[service].purge;
    if (!purge) continue;
    o.log(`slot ${o.slot}: purging ${service}`);
    // a service moved into a repository the instance has no folder for is purged from the root
    runRefresh([purge], recordedFolder(m, o.at, service), o.log, o.env);
    purged.push(service);
  }
  return purged;
}

let self: StepBy | undefined;

/** This `work` process, as a step records the process doing it. */
export function thisProcess(): StepBy {
  self ??= { pid: process.pid, started: pidSignature(process.pid) };
  return self;
}

/**
 * The instance's step belongs to a command that is gone (killed part way): its recorded process
 * is dead, or its pid is now another process's. A step recorded with no process (a `starting`
 * lease from before steps recorded one) is judged by the lease's owner.
 */
export function isStale(lease: Lease): boolean {
  const info = lease.instance;
  if (!info || info.step === null) return false;
  const by =
    info.stepBy ?? (info.state === 'starting' ? { pid: lease.owner.pid, started: '' } : null);
  if (!by) return false;
  if (!isAlive(by.pid)) return true;
  if (by.started === '') return false;
  // a start time `ps` could not read is no proof the command is gone
  const now = pidSignature(by.pid);
  return now !== '' && now !== by.started;
}
