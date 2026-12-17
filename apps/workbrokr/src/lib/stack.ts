import { appendFileSync, existsSync, mkdirSync, realpathSync, statSync } from 'node:fs';
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import {
  emitInstanceConfig,
  Git,
  INSTANCE_NAME,
  type InstanceInfo,
  type InstancePatch,
  instanceEffort,
  type Lease,
  loadManifest,
  MAX_IDLE_HOURS,
  type Manifest,
  portsForSlot,
  probe,
  type RefreshEntry,
  runRefresh,
  type StepBy,
  selectRefresh,
  slotVars,
  WorkkitError,
} from '../core/index.js';
import { anyPortAnswers, busyPorts, type Ctx } from './effort.js';
import {
  type InstanceView,
  instanceEnv,
  instanceView,
  ownStep,
  purgeFolders,
  purgeSlot,
  type ReapedInstance,
  reapInstances,
  recordedFolder,
  sameStep,
  serviceFolder,
  stackServices,
  stepGone,
  stopInstance,
  thisProcess,
} from './instances.js';
import { type Masker, secretMasker } from './mask.js';

export interface StackFolders {
  root: string;
  repos: Record<string, string>;
}

export interface RepoPlace {
  key: string;
  name: string;
  folder: string;
  present: boolean;
}

/**
 * `repos` from --repos wins per key; else <dirname(mainRoot)>/<name>. Unknown keys and relative paths: USAGE.
 * Every folder that exists is returned as its real path (realpathSync), as Git.root() returns the root;
 * an absent one (or a path that is not a directory) as given, with present: false.
 */
export function resolveStackFolders(
  m: Manifest,
  mainRoot: string,
  root: string,
  repos: Record<string, string> = {},
): { folders: StackFolders; places: RepoPlace[] } {
  const declared = m.stack?.repos ?? {};
  for (const [key, folder] of Object.entries(repos)) {
    if (!Object.hasOwn(declared, key))
      throw new WorkkitError('USAGE', `--repos names "${key}", which stack.repos does not declare`);
    if (!isAbsolute(folder))
      throw new WorkkitError(
        'USAGE',
        `--repos gives "${key}" a relative folder; give an absolute one`,
      );
  }
  const places = Object.entries(declared).map(([key, name]): RepoPlace => {
    const given = Object.hasOwn(repos, key) ? repos[key] : undefined;
    const folder = given ?? join(dirname(mainRoot), name);
    const present = statSync(folder, { throwIfNoEntry: false })?.isDirectory() === true;
    return { key, name, folder: present ? realpathSync(folder) : folder, present };
  });
  const folders = { root, repos: Object.fromEntries(places.map((p) => [p.key, p.folder])) };
  return { folders, places };
}

/** Parses --repos: a JSON object of key to absolute folder; anything else is USAGE. */
export function parseReposArg(json: string): Record<string, string> {
  let raw: unknown;
  try {
    raw = JSON.parse(json);
  } catch {
    throw new WorkkitError(
      'USAGE',
      '--repos is not JSON; give an object of key to absolute folder',
    );
  }
  if (typeof raw !== 'object' || raw === null || Array.isArray(raw))
    throw new WorkkitError('USAGE', '--repos must be a JSON object of key to absolute folder');
  const entries = Object.entries(raw);
  for (const [key, folder] of entries) {
    if (typeof folder !== 'string' || !isAbsolute(folder))
      throw new WorkkitError('USAGE', `--repos gives "${key}" no absolute folder`);
  }
  // own data properties, so a "__proto__" key survives and is refused as undeclared later
  return Object.fromEntries(entries) as Record<string, string>;
}

export interface StackDescription {
  project: string;
  root: string;
  mainRoot: string;
  repositories: RepoPlace[];
  services: { name: string; repo: string | null; portBase: number }[];
  secrets: string[];
  browser: { open: string; allow: string[] } | null;
  snapshots: string[];
  measures: string[];
  slots: { count: number; reserved: number[] };
  message: string;
}

/**
 * What a stack needs, read from the main checkout of the folder `cwd` stands in (an agent's copy
 * included). It opens no registry and writes nothing.
 */
export async function describeStack(o: {
  cwd: string;
  repos?: Record<string, string>;
}): Promise<StackDescription> {
  const git = new Git(o.cwd);
  const root = git.root();
  const mainRoot = git.mainRoot();
  const m = await loadManifest(mainRoot);
  const { places } = resolveStackFolders(m, mainRoot, root, o.repos);
  const services = stackServices(m).map((name) => ({
    name,
    repo: m.services[name].repo ?? null,
    // validateManifest refuses a service without a port base
    portBase: m.ports.services[name].base,
  }));
  const k = Object.keys(m.stack?.repos ?? {}).length;
  return {
    project: m.project,
    root,
    mainRoot,
    repositories: places,
    services,
    secrets: m.stack?.secrets ?? [],
    browser: m.stack?.browser ?? null,
    snapshots: [],
    measures: [],
    slots: m.slots,
    message: `${m.project}: ${services.length} services over ${k + 1} repositories, read from ${mainRoot}.`,
  };
}

export interface StackUpOptions {
  /** a folder inside the stack repository's copy the instance runs from */
  cwd: string;
  instance: string;
  repos?: Record<string, string>;
  /** absolute, outside every folder of the stack; default <home>/instances/<project>/<instance> */
  stateDir?: string;
  /** default: the manifest's expiry.slotHours */
  idleHours?: number;
  /** the environment the stack's commands run with; default this process's */
  env?: NodeJS.ProcessEnv;
}

/** `p` with its deepest existing ancestor resolved to a real path, the rest kept as given. */
function realAsFarAsItExists(p: string): string {
  let head = p;
  const rest: string[] = [];
  while (!existsSync(head) && dirname(head) !== head) {
    rest.unshift(basename(head));
    head = dirname(head);
  }
  return join(realpathSync(head), ...rest);
}

const isWithin = (p: string, folder: string): boolean => {
  const r = relative(folder, p);
  return r === '' || (r !== '..' && !r.startsWith(`..${sep}`) && !isAbsolute(r));
};

/** A given state folder, resolved: absolute, and outside every folder of the stack. */
function checkStateDir(given: string, folders: string[]): string {
  if (!isAbsolute(given))
    throw new WorkkitError('USAGE', `--state-dir ${given} is relative; give an absolute folder`);
  const dir = resolve(given);
  const real = realAsFarAsItExists(dir);
  for (const folder of folders)
    if (isWithin(real, folder))
      throw new WorkkitError(
        'USAGE',
        `--state-dir ${dir} is inside ${folder}; an instance writes nothing into a repository's folder`,
      );
  return dir;
}

/**
 * The instance a second `up` of its name finds, returned as it is. A running one is touched, and
 * the step a restart killed part way left on it is cleared.
 */
function existingInstance(ctx: Ctx, lease: Lease): InstanceView | undefined {
  const info = lease.instance as InstanceInfo;
  const { name } = info;
  const slot = lease.value;
  if (info.state === 'running') {
    const stale = stepGone(lease);
    const touched = ctx.registry.patchInstanceIf(
      lease.id,
      (i) => i.state === 'running' && (!stale || sameStep(i, info)),
      {
        ...(stale ? { instance: { step: null, stepBy: null } } : {}),
        touchHours: info.idleHours,
      },
    );
    if (!touched) {
      // another command changed it meanwhile: answered as it is now; gone, it is started anew
      const now = ctx.registry.instanceLease(lease.project, name);
      if (!now) return undefined;
      if (now.instance?.state !== 'running') return existingInstance(ctx, now);
      return instanceView(ctx.manifest, now, {
        message: `${name} is already running on slot ${now.value}, from the folders it was started with.`,
      });
    }
    return instanceView(ctx.manifest, touched, {
      message: `${name} is already running on slot ${slot}, from the folders it was started with.`,
    });
  }
  const message =
    info.state === 'starting'
      ? `${name} is starting on slot ${slot}: ${info.step}.`
      : `${name} is stopping; start it again once it has stopped.`;
  return instanceView(ctx.manifest, lease, { message });
}

/** `m.refresh`'s entries by repository (none: the root), the groups in the order of their first entry. */
function refreshGroups(m: Manifest): Map<string | undefined, RefreshEntry[]> {
  const groups = new Map<string | undefined, RefreshEntry[]>();
  for (const e of m.refresh) {
    const group = groups.get(e.repo);
    if (group) group.push(e);
    else groups.set(e.repo, [e]);
  }
  return groups;
}

/**
 * Runs the refresh entries of each repository (none: the root) in its own folder, one selection
 * per repository, stamped apart in the state folder, so two entries with one `when` both run.
 * `only`, when given, names the repositories to refresh.
 */
function refreshRepositories(
  m: Manifest,
  at: Pick<InstanceInfo, 'root' | 'repos' | 'stateDir'>,
  env: NodeJS.ProcessEnv,
  log: (line: string) => void,
  onRepository: (folder: string) => void,
  only?: Set<string | undefined>,
): void {
  for (const [repo, entries] of refreshGroups(m)) {
    if (only && !only.has(repo)) continue;
    const folder = repo === undefined ? at.root : at.repos[repo];
    onRepository(folder);
    const stampFile = join(at.stateDir, 'refresh-stamps', `${repo ?? '_root'}.json`);
    const sel = selectRefresh(entries, [], { worktree: folder, stampFile });
    runRefresh(sel.runs, folder, log, env, {
      stampFile,
      pendingStamps: sel.pendingStamps,
      restoreFiles: sel.cleanWhenFiles,
    });
  }
}

/**
 * The log of an instance's refresh and purge commands: each line masked (their output can print a
 * secret), appended to `refresh.log` in its log folder, and given to the context's log.
 */
function refreshLogger(ctx: Ctx, logDir: string, masker: Masker): (line: string) => void {
  const refreshLog = join(logDir, 'refresh.log');
  return (line) => {
    const safe = masker.text(line);
    appendFileSync(refreshLog, `${new Date().toISOString()} ${safe}\n`);
    ctx.log(safe);
  };
}

/** USAGE unless `name` is an instance name. */
function checkInstanceName(name: string): void {
  if (!INSTANCE_NAME.test(name))
    throw new WorkkitError(
      'USAGE',
      `"${name}" is not an instance name: letters, digits, ".", "_", "-", at most 64`,
      { instance: name },
    );
}

const instanceNotFound = (project: string, name: string) =>
  new WorkkitError(
    'INSTANCE_NOT_FOUND',
    `no instance "${name}" in ${project}: \`work stack status\` lists them`,
    { instance: name },
  );

/** The lease of the instance `name`; INSTANCE_NOT_FOUND when the registry records none. */
function leaseOfInstance(ctx: Ctx, name: string): Lease {
  const project = ctx.manifest.project;
  const lease = ctx.registry.instanceLease(project, name);
  if (!lease) throw instanceNotFound(project, name);
  return lease;
}

/** INSTANCE_STOPPING: a down ran while this start or restart of `name` did. */
const stoppingMeanwhile = (name: string, verb: 'start' | 'restart') =>
  new WorkkitError(
    'INSTANCE_STOPPING',
    `${name} was stopped during its ${verb} (a \`work stack down\` ran meanwhile); what the ${verb} had started is stopped again`,
    { instance: name },
  );

/** What an instance is doing, as a sentence: where it runs, or the step it is at. */
function instanceMessage(v: InstanceView): string {
  if (v.stale)
    return `${v.instance} is ${v.state} on slot ${v.slot}: ${v.step}, but the command doing it is gone; \`work stack up\` or \`work stack down\` recovers it.`;
  if (v.state !== 'running')
    return `${v.instance} is ${v.state} on slot ${v.slot}${v.step ? `: ${v.step}` : ''}.`;
  const ports = v.services.map((s) => `${s.name} ${s.port ?? '-'}`).join(', ');
  const unhealthy = v.services.filter((s) => s.healthy === false).map((s) => s.name);
  const note = unhealthy.length > 0 ? ` Not healthy: ${unhealthy.join(', ')}.` : '';
  return `${v.instance} runs on slot ${v.slot}: ${ports}.${note}`;
}

/** The secrets `m` declares that are absent or empty in `env`, in manifest order. */
export function missingSecrets(m: Manifest, env: NodeJS.ProcessEnv): string[] {
  return (m.stack?.secrets ?? []).filter((name) => !(Object.hasOwn(env, name) && env[name]));
}

/** SECRET_MISSING when a declared secret is absent or empty in `env`; `verb` is the command's own. */
function requireSecrets(m: Manifest, env: NodeJS.ProcessEnv, verb: string): void {
  const names = missingSecrets(m, env);
  if (names.length === 0) return;
  throw new WorkkitError(
    'SECRET_MISSING',
    `the stack needs ${names.join(', ')} in the environment of \`work stack ${verb}\`; ${names.length > 1 ? 'they are' : 'it is'} missing or empty`,
    { missing: names },
  );
}

/**
 * Runs a stack verb with the stack's declared secrets, as `env` holds them, masked in all it says:
 * every line given to the context's `log`, the result it returns and the error it throws. The verb
 * gets the masker too, for what it writes to a file itself.
 */
export async function withMasking<T>(
  ctx: Ctx,
  env: NodeJS.ProcessEnv,
  run: (ctx: Ctx, masker: Masker) => Promise<T>,
): Promise<T> {
  const masker = secretMasker(ctx.manifest.stack?.secrets ?? [], env);
  const masked: Ctx = { ...ctx, log: (line) => ctx.log(masker.text(line)) };
  try {
    return masker.deep(await run(masked, masker));
  } catch (err) {
    throw masker.error(err);
  }
}

/**
 * Start one instance of the stack: check the call, lease a slot, write the instance's state into
 * its state folder, refresh each repository, start every service in its repository's folder. A
 * second `up` of a name returns the instance as it is. Any failure after the lease stops what had
 * spawned and releases the slot. The stack's declared secrets must be in `o.env` (they reach its
 * commands through the environment only) and are masked in everything it logs, writes or returns.
 */
export async function stackUp(ctx: Ctx, o: StackUpOptions): Promise<InstanceView> {
  const env = o.env ?? process.env;
  return withMasking(ctx, env, (c, masker) => up(c, o, env, masker));
}

async function up(
  ctx: Ctx,
  o: StackUpOptions,
  base: NodeJS.ProcessEnv,
  masker: Masker,
): Promise<InstanceView> {
  const m = ctx.manifest;
  const name = o.instance;
  checkInstanceName(name);
  const idleHours = o.idleHours ?? m.expiry.slotHours;
  if (!Number.isFinite(idleHours) || idleHours <= 0 || idleHours > MAX_IDLE_HOURS)
    throw new WorkkitError(
      'USAGE',
      `--idle-hours must be more than 0 and at most ${MAX_IDLE_HOURS}; ${String(idleHours)} is not`,
      { idleHours: String(idleHours) },
    );
  const root = new Git(o.cwd).root();
  const { folders, places } = resolveStackFolders(m, ctx.repoRoot, root, o.repos);
  const absent = places.find((p) => !p.present);
  if (absent)
    throw new WorkkitError(
      'REPO_MISSING',
      `the stack needs repository "${absent.key}" (${absent.name}) at ${absent.folder}, and there is no folder there`,
      { key: absent.key, name: absent.name, folder: absent.folder },
    );
  const stateDir =
    o.stateDir === undefined
      ? join(ctx.home, 'instances', m.project, name)
      : checkStateDir(o.stateDir, [root, ...Object.values(folders.repos)]);
  // after the checks of the call itself, before any lease: a wrong command line is refused for that
  requireSecrets(m, base, 'up');
  const info: InstanceInfo = {
    name,
    root,
    repos: folders.repos,
    stateDir,
    state: 'starting',
    step: 'Leasing a slot',
    stepBy: thisProcess(),
    idleHours,
  };

  // the slot: a start or stop of this name killed part way is cleared first; a slot whose ports
  // are busy is skipped
  const exclude = new Set<number>();
  let lease: Lease;
  for (;;) {
    const r = ctx.registry.allocateInstance(m.project, m, ctx.owner, info, exclude);
    if (!r.created) {
      const was = r.lease.instance as InstanceInfo;
      if (was.state === 'running' || !stepGone(r.lease)) {
        const existing = existingInstance(ctx, r.lease);
        if (existing) return existing;
        continue;
      }
      await stopInstance(ctx, r.lease, instanceEnv(m, r.lease, base));
      // released only while no other command has taken it over meanwhile
      ctx.registry.releaseInstanceIf(r.lease.id, (i) => i.state === was.state && sameStep(i, was));
      continue;
    }
    const busy = await busyPorts(r.lease.ports ?? {});
    if (busy.length === 0) {
      lease = r.lease;
      break;
    }
    // released only while still this start's: a down that took it meanwhile has it, and wins
    const mine = (i: InstanceInfo) => i.state === 'starting' && ownStep(i, info.stepBy as StepBy);
    if (!ctx.registry.releaseInstanceIf(r.lease.id, mine)) throw stoppingMeanwhile(name, 'start');
    exclude.add(r.lease.value as number);
    ctx.log(`slot ${r.lease.value}: ${busy.join(', ')} already in use`);
  }

  const id = lease.id;
  const slot = lease.value as number;
  const cwdFor = (service: string) => serviceFolder(m, info, service);
  const pids: Record<string, number> = {};
  const signatures: Record<string, string> = {};
  let env: NodeJS.ProcessEnv = base;
  // set when a down took the instance meanwhile: the lease is the down's from then on
  let stoppedMeanwhile = false;
  const me = info.stepBy as StepBy;
  /** The instance is still this start's: starting, under the step this process set. */
  const ours = (i: InstanceInfo) => i.state === 'starting' && ownStep(i, me);
  /**
   * Every write of this start: one update that holds only while the instance is still this
   * start's. A down meanwhile (the lease stopping or gone) makes it throw INSTANCE_STOPPING.
   */
  const write = (patch: InstancePatch): Lease => {
    const l = ctx.registry.patchInstanceIf(id, ours, patch);
    if (l) return l;
    stoppedMeanwhile = true;
    throw stoppingMeanwhile(name, 'start');
  };
  // set the moment a signal starts the abandon: from then on nothing new is spawned
  let abandoning = false;
  const refuseIfAbandoning = (service: string) => {
    if (abandoning)
      throw new WorkkitError(
        'SERVICE_FAILED',
        `service "${service}" was not started: the start of ${name} was interrupted`,
        { service },
      );
  };
  /**
   * Stop what this start spawned, from its own live maps (the lease may be gone), and free the
   * slot. While the lease is still this start's (checked in one registry update, which records the
   * step), no one else can hold the slot: the stop commands run too, since a service that detaches
   * (a container) stops only through its own. Once a down has taken the instance, it has run them
   * while it held the slot, and the slot may be another's by now: only this start's own processes
   * are signalled, each while its pid still carries the signature recorded at spawn. A stop that
   * fails keeps the lease, with the pids, so the next `up` or a reap can stop them. After a down,
   * the lease is the down's: it is neither written nor released here. Run once; a second call
   * waits on the first.
   */
  const stopSpawned = async () => {
    if (Object.keys(pids).length > 0) {
      const own =
        !stoppedMeanwhile &&
        ctx.registry.patchInstanceIf(id, ours, {
          instance: { step: `Stopping what ${name} had started` },
        }) !== undefined;
      if (!own) stoppedMeanwhile = true;
      try {
        await ctx.runner.stop({
          m,
          cwd: root,
          cwdFor,
          env,
          pids,
          signatures,
          skipStopCommands: !own,
          onLog: ctx.log,
        });
      } catch (err) {
        ctx.log(
          `could not stop what ${name} had started (${err instanceof Error ? err.message : String(err)}); its lease is kept, so the next up or a reap can stop it`,
        );
        if (stoppedMeanwhile) return;
        // the lease is gone, or a down has it, when this writes nothing
        const kept = ctx.registry.patchInstanceIf(id, ours, {
          pids: { ...pids },
          signatures: { ...signatures },
        });
        if (!kept) stoppedMeanwhile = true;
        return;
      }
    }
    if (stoppedMeanwhile) return;
    // a down that stopped what this start waited on has the lease: it is not released here
    if (!ctx.registry.releaseInstanceIf(id, ours)) stoppedMeanwhile = true;
  };
  let abandoned: Promise<void> | undefined;
  const abandon = () => {
    abandoned ??= stopSpawned();
    return abandoned;
  };
  const onSignal = () => {
    abandoning = true;
    abandon()
      .catch((err) => ctx.log(err instanceof Error ? err.message : String(err)))
      .finally(() => process.exit(130));
  };
  process.once('SIGINT', onSignal);
  process.once('SIGTERM', onSignal);

  try {
    const cfg = emitInstanceConfig({
      m,
      stateDir,
      slot,
      ports: lease.ports ?? {},
      root,
      repos: folders.repos,
    });
    env = { ...base, ...cfg.vars };
    const log = refreshLogger(ctx, cfg.logDir, masker);
    // the data the slot's last holder left is cleared before anything of this instance runs;
    // each purge, and the record of the slot as this instance's once they succeeded, only while
    // the instance is still this start's (checked in the same update): after a down, the slot
    // may be another's
    const by = instanceEffort(name);
    const previous = ctx.registry.slotUse(m.project, slot);
    if (previous && previous.by !== by)
      purgeSlot(ctx, {
        slot,
        at: info,
        env,
        log,
        before: () => write({ instance: { step: `Clearing slot ${slot}` } }),
      });
    write({
      slotUse: {
        project: m.project,
        slot,
        by,
        at: new Date().toISOString(),
        root,
        repos: folders.repos,
        stateDir,
      },
    });
    refreshRepositories(m, info, env, log, (folder) =>
      write({ instance: { step: `Preparing ${basename(folder)}` } }),
    );

    const result = await ctx.runner.start({
      m,
      cwd: root,
      cwdFor,
      env,
      logDir: cfg.logDir,
      mode: 'fullstack',
      onLog: ctx.log,
      onService: (service) => {
        refuseIfAbandoning(service);
        write({ instance: { step: `Starting ${service}` } });
      },
      onSpawn: (service, pid, signature) => {
        pids[service] = pid;
        signatures[service] = signature;
        write({ pids: { ...pids }, signatures: { ...signatures } });
      },
    });
    Object.assign(pids, result.pids);
    Object.assign(signatures, result.signatures ?? {});
    if (abandoning)
      throw new WorkkitError('SERVICE_FAILED', `the start of ${name} was interrupted`);

    const running = write({
      pids: { ...pids },
      signatures: { ...signatures },
      instance: { state: 'running', step: null, stepBy: null },
      touchHours: idleHours,
    });
    const view = instanceView(m, running, {
      message: '',
      healthy: Object.fromEntries(Object.keys(pids).map((service) => [service, true])),
    });
    view.message = instanceMessage(view);
    return view;
  } catch (err) {
    await abandon();
    // a down meanwhile is what made the start fail: that is what is said
    if (stoppedMeanwhile && !(err instanceof WorkkitError && err.code === 'INSTANCE_STOPPING'))
      throw stoppingMeanwhile(name, 'start');
    throw err;
  } finally {
    process.off('SIGINT', onSignal);
    process.off('SIGTERM', onSignal);
  }
}

/** How long `status` gives each service's health check. */
const STATUS_PROBE_MS = 2_000;

/**
 * Each stack service's health, probed once in its folder with the instance's env. A service with
 * no recorded process (one a failed restart left down) is not healthy, unprobed.
 */
function probeInstance(m: Manifest, lease: Lease): Record<string, boolean> {
  const info = lease.instance as InstanceInfo;
  const env = instanceEnv(m, lease, process.env);
  const healthy: Record<string, boolean> = {};
  for (const service of stackServices(m)) {
    // a service added to the manifest since the start has no port of this instance: not probed
    if (lease.ports?.[service] === undefined) continue;
    if (lease.pids?.[service] === undefined) {
      healthy[service] = false;
      continue;
    }
    const spec = m.services[service];
    healthy[service] = probe(spec, recordedFolder(m, info, service), env, STATUS_PROBE_MS).healthy;
  }
  return healthy;
}

/**
 * The project's instances, or the one named, as they are recorded. With `probe` (the default) a
 * running instance's services are each probed once. Reading the status is not activity: it does
 * not touch.
 */
export async function stackStatus(
  ctx: Ctx,
  o: { instance?: string; probe?: boolean },
): Promise<{ project: string; instances: InstanceView[]; message: string }> {
  const m = ctx.manifest;
  let leases: Lease[];
  if (o.instance === undefined) leases = ctx.registry.instanceLeases(m.project);
  else {
    checkInstanceName(o.instance);
    leases = [leaseOfInstance(ctx, o.instance)];
  }
  const instances = leases.map((lease) => {
    const probed = o.probe !== false && lease.instance?.state === 'running';
    const view = instanceView(m, lease, {
      message: '',
      healthy: probed ? probeInstance(m, lease) : undefined,
    });
    view.message = instanceMessage(view);
    return view;
  });
  return {
    project: m.project,
    instances,
    message: `${instances.length} instance(s) of ${m.project}.`,
  };
}

/**
 * Moves the instance's idle stop to its idle hours from now, in one update, and only while no
 * down or reap is stopping it: then INSTANCE_STOPPING; once released, INSTANCE_NOT_FOUND.
 */
export async function stackTouch(ctx: Ctx, o: { instance: string }): Promise<InstanceView> {
  checkInstanceName(o.instance);
  const project = ctx.manifest.project;
  const lease = leaseOfInstance(ctx, o.instance);
  const { name, idleHours } = lease.instance as InstanceInfo;
  const touched = ctx.registry.patchInstanceIf(lease.id, (i) => i.state !== 'stopping', {
    touchHours: idleHours,
  });
  if (!touched) {
    // a down or a reap took it meanwhile: gone, as an unknown name is, or still stopping
    if (!ctx.registry.instanceLease(project, name)) throw instanceNotFound(project, name);
    throw new WorkkitError('INSTANCE_STOPPING', `${name} is being stopped; it was not touched`, {
      instance: name,
    });
  }
  return instanceView(ctx.manifest, touched, {
    message: `${name} stops after ${idleHours} h unused, at ${touched.expires}.`,
  });
}

/**
 * Restart one service of a running instance, or all of them: stop them, run the refresh entries
 * of their repositories, start them again, touch it. The stack's declared secrets must be in
 * `o.env`, as for `up`, and are masked in all it says. A failure leaves the other services running
 * and the instance recorded, without the service that failed, and is thrown as RESTART_FAILED.
 */
export async function stackRestart(
  ctx: Ctx,
  o: { instance: string; service?: string; env?: NodeJS.ProcessEnv },
): Promise<InstanceView> {
  const env = o.env ?? process.env;
  return withMasking(ctx, env, (c, masker) => restart(c, o, env, masker));
}

async function restart(
  ctx: Ctx,
  o: { instance: string; service?: string },
  base: NodeJS.ProcessEnv,
  masker: Masker,
): Promise<InstanceView> {
  const m = ctx.manifest;
  const name = o.instance;
  checkInstanceName(name);
  const services = stackServices(m);
  if (o.service !== undefined && !services.includes(o.service))
    throw new WorkkitError('USAGE', `no service "${o.service}" in the stack`, {
      service: o.service,
    });
  // a name that does not exist is said so before the environment is looked at
  const lease = leaseOfInstance(ctx, name);
  requireSecrets(m, base, 'restart');
  const info = lease.instance as InstanceInfo;
  if (info.state !== 'running') return notRunning(m, lease);
  if (info.step !== null && !stepGone(lease)) throw instanceBusy(name, info.step);

  const names = o.service === undefined ? services : [o.service];
  // a service whose repository this instance has no folder for could not start again: refused
  // before anything stops
  const cwdFor = (service: string) => serviceFolder(m, info, service);
  for (const service of names) cwdFor(service);
  const id = lease.id;
  const slot = lease.value as number;
  const env = instanceEnv(m, lease, base);
  const logDir = join(info.stateDir, 'logs');
  const pids = { ...(lease.pids ?? {}) };
  const signatures = { ...(lease.signatures ?? {}) };
  const spawned: Record<string, number> = {};
  // the service being started when a failure came
  let starting: string | undefined;

  // the step is taken in one update, so of two restarts at once the second is busy; a step whose
  // command is gone is taken over
  const step = `Restarting ${o.service ?? 'the stack'}`;
  const me = thisProcess();
  const taken = ctx.registry.patchInstanceIf(
    id,
    (i) => i.state === 'running' && (i.step === null || sameStep(i, info)),
    { instance: { step, stepBy: me } },
  );
  if (!taken) {
    const now = ctx.registry.instanceLease(m.project, name);
    if (!now) throw instanceNotFound(m.project, name);
    if (now.instance?.state !== 'running') return notRunning(m, now);
    throw instanceBusy(name, now.instance.step ?? step);
  }
  // set when a down took the instance meanwhile: the lease is the down's from then on
  let stoppedMeanwhile = false;
  /** Every write of this restart: one update that holds only while its step is still set. */
  const write = (patch: InstancePatch): Lease => {
    const l = ctx.registry.patchInstanceIf(
      id,
      (i) => i.state === 'running' && i.step === step && ownStep(i, me),
      patch,
    );
    if (l) return l;
    stoppedMeanwhile = true;
    throw stoppingMeanwhile(name, 'restart');
  };
  const record = () => write({ pids: { ...pids }, signatures: { ...signatures } });
  let done: Lease;
  try {
    const running = Object.fromEntries(
      names.filter((s) => pids[s] !== undefined).map((s) => [s, pids[s]]),
    );
    if (Object.keys(running).length > 0)
      await ctx.runner.stop({
        m,
        cwd: info.root,
        cwdFor: (service) => recordedFolder(m, info, service),
        env,
        pids: running,
        signatures,
        onLog: ctx.log,
      });
    for (const service of names) {
      delete pids[service];
      delete signatures[service];
    }
    record();
    mkdirSync(logDir, { recursive: true });
    const repos = new Set(names.map((service) => m.services[service].repo));
    refreshRepositories(m, info, env, refreshLogger(ctx, logDir, masker), () => {}, repos);
    const result = await ctx.runner.start({
      m,
      cwd: info.root,
      cwdFor,
      env,
      logDir,
      mode: 'fullstack',
      onlyServices: names,
      onLog: ctx.log,
      onService: (service) => {
        starting = service;
      },
      onSpawn: (service, pid, signature) => {
        spawned[service] = pid;
        pids[service] = pid;
        signatures[service] = signature;
        record();
      },
    });
    Object.assign(pids, result.pids);
    Object.assign(signatures, result.signatures ?? {});
    done = write({
      pids: { ...pids },
      signatures: { ...signatures },
      instance: { state: 'running', step: null, stepBy: null },
      touchHours: info.idleHours,
    });
  } catch (err) {
    await dropSpawned(ctx, { m, info, env, spawned, signatures });
    if (!stoppedMeanwhile) {
      for (const service of Object.keys(spawned)) {
        delete pids[service];
        delete signatures[service];
      }
      try {
        write({
          pids: { ...pids },
          signatures: { ...signatures },
          instance: { step: null, stepBy: null },
        });
      } catch {
        // a down took it meanwhile (said below), or the record failed: the failure is what is said
      }
    }
    // a down has the instance now: nothing is recorded, and that is what is said
    if (stoppedMeanwhile) {
      if (err instanceof WorkkitError && err.code === 'INSTANCE_STOPPING') throw err;
      throw stoppingMeanwhile(name, 'restart');
    }
    throw restartFailed(name, starting ?? o.service ?? null, names, err);
  }
  return instanceView(m, done, {
    message: `${name} restarted ${names.join(', ')} on slot ${slot}.`,
    healthy: Object.fromEntries(names.map((service) => [service, true])),
  });
}

/** A restart of an instance that is not running: the instance as it is. */
const notRunning = (m: Manifest, lease: Lease): InstanceView => {
  const info = lease.instance as InstanceInfo;
  return instanceView(m, lease, {
    message: `${info.name} is ${info.state}; restart it once it runs.`,
  });
};

/** INSTANCE_BUSY: another command is at `step` on the instance now. */
const instanceBusy = (name: string, step: string) =>
  new WorkkitError('INSTANCE_BUSY', `${name} is busy: ${step}; try again once that is done`, {
    instance: name,
    step,
  });

/**
 * RESTART_FAILED for `err`, naming the service that did not come back (null when the failure came
 * before any service started) and keeping the failure's own code and details.
 */
function restartFailed(
  name: string,
  service: string | null,
  names: string[],
  err: unknown,
): WorkkitError {
  const cause = err instanceof WorkkitError ? err.code : 'INTERNAL';
  const details = err instanceof WorkkitError ? err.details : undefined;
  const why = err instanceof Error ? err.message : String(err);
  return new WorkkitError(
    'RESTART_FAILED',
    `${service ?? names.join(', ')} of ${name} did not restart: ${why}`,
    { ...details, instance: name, service, cause },
  );
}

/** Stops the processes a failed restart spawned (a runner stops its own on a failed health already). */
async function dropSpawned(
  ctx: Ctx,
  o: {
    m: Manifest;
    info: InstanceInfo;
    env: NodeJS.ProcessEnv;
    spawned: Record<string, number>;
    signatures: Record<string, string>;
  },
): Promise<void> {
  if (Object.keys(o.spawned).length === 0) return;
  try {
    await ctx.runner.stop({
      m: o.m,
      cwd: o.info.root,
      cwdFor: (service) => recordedFolder(o.m, o.info, service),
      env: o.env,
      pids: o.spawned,
      signatures: o.signatures,
      skipStopCommands: true,
      onLog: ctx.log,
    });
  } catch (err) {
    ctx.log(
      `could not stop what the restart of ${o.info.name} had started (${err instanceof Error ? err.message : String(err)})`,
    );
  }
}

export interface StackDownResult {
  instance: string;
  stopped: boolean;
  slot: number | null;
  /** the slot whose data was removed; null when no purge ran */
  purged: number | null;
  /** why a purge asked for did not run; null when it ran or was not asked for */
  purgeSkipped: string | null;
  message: string;
}

/**
 * Stop an instance and free its slot. With `purge`, the slot's data is removed while the slot is
 * still held, then its record of use is cleared; a failed purge keeps that record (so the slot's
 * next holder purges) and is thrown once the slot is released. An instance that is not running
 * is no error; with `purge`, the slot it last used is still cleared when no one holds it now. An
 * instance another live command is stopping (a down, a reap, a purge) is INSTANCE_BUSY.
 */
export async function stackDown(
  ctx: Ctx,
  o: { instance: string; purge?: boolean; env?: NodeJS.ProcessEnv },
): Promise<StackDownResult> {
  const env = o.env ?? process.env;
  return withMasking(ctx, env, (c) => down(c, o, env));
}

/** INSTANCE_STOPPING: another command took over the stop of `name` from this down. */
const stopTakenOver = (name: string) =>
  new WorkkitError(
    'INSTANCE_STOPPING',
    `the stop of ${name} was taken over by another command meanwhile (one that took this \`work stack down\` for gone); this down purged no more and left the slot to it`,
    { instance: name },
  );

/**
 * The steps of a down after it took the instance (`stopping`, its step this process's): the
 * check before each purge, and the release, each in one update that holds only while the stop is
 * still this down's. The release also clears the slot's record when the slot was purged.
 */
function ownStop(ctx: Ctx, lease: Lease, me: StepBy) {
  const name = (lease.instance as InstanceInfo).name;
  const slot = lease.value as number;
  const ours = (i: InstanceInfo) => i.state === 'stopping' && ownStep(i, me);
  let lost = false;
  return {
    /** Before each purge: throws INSTANCE_STOPPING once the stop is not this down's. */
    beforePurge: () => {
      if (
        ctx.registry.patchInstanceIf(lease.id, ours, {
          instance: { step: `Clearing slot ${slot}` },
        })
      )
        return;
      lost = true;
      throw stopTakenOver(name);
    },
    /** Frees the slot, and clears its record when `purged`; false once the stop is not this down's. */
    release: (purged: boolean): boolean =>
      !lost &&
      ctx.registry.releaseInstanceIf(
        lease.id,
        ours,
        purged ? { clearSlotUse: instanceEffort(name) } : {},
      ),
  };
}

async function down(
  ctx: Ctx,
  o: { instance: string; purge?: boolean },
  base: NodeJS.ProcessEnv,
): Promise<StackDownResult> {
  const m = ctx.manifest;
  const name = o.instance;
  checkInstanceName(name);
  const me = thisProcess();
  // the stop is taken in one update, so an up or a restart running meanwhile writes nothing more
  // and stops what it spawns; a stop whose command is gone is taken over, one whose command lives
  // is refused
  let stopping: Lease | undefined;
  while (!stopping) {
    const lease = ctx.registry.instanceLease(m.project, name);
    if (!lease) return purgeInstanceLastSlot(ctx, name, Boolean(o.purge), base);
    const was = lease.instance as InstanceInfo;
    if (was.state === 'stopping' && !stepGone(lease))
      throw instanceBusy(name, was.step ?? 'Stopping');
    // changed meanwhile: looked at again
    stopping = ctx.registry.patchInstanceIf(
      lease.id,
      (i) =>
        was.state === 'stopping'
          ? i.state === 'stopping' && sameStep(i, was)
          : i.state !== 'stopping',
      { instance: { state: 'stopping', step: 'Stopping', stepBy: me } },
    );
  }
  const slot = stopping.value as number;
  const own = ownStop(ctx, stopping, me);
  let purged: number | null = null;
  try {
    await stopInstance(ctx, stopping, instanceEnv(m, stopping, base));
    if (o.purge) {
      // folders removed since the start (an agent's copies) are the main checkout's own
      const info = stopping.instance as InstanceInfo;
      const at = purgeFolders(ctx, { slot, instance: name, recorded: info, log: ctx.log });
      const vars = slotVars(m, {
        slot,
        ports: stopping.ports ?? {},
        worktree: at.root,
        logDir: join(info.stateDir, 'logs'),
        repos: at.repos,
      });
      purgeSlot(ctx, {
        slot,
        at,
        env: { ...base, ...vars },
        log: ctx.log,
        before: own.beforePurge,
      });
      purged = slot;
    }
  } catch (err) {
    // a failed stop or purge still frees the slot while it is this down's; the record is kept
    own.release(false);
    throw err;
  }
  if (!own.release(purged !== null)) throw stopTakenOver(name);
  return {
    instance: name,
    stopped: true,
    slot,
    purged,
    purgeSkipped: null,
    message: `${name} stopped; slot ${slot} is free.${purgedSentence(purged)}`,
  };
}

const purgedSentence = (purged: number | null) =>
  purged === null ? '' : ` Its data on slot ${purged} was removed.`;

/**
 * `down` of an instance with no lease: with `purge`, the slot it last used, when free and quiet.
 * The slot is held for the instance while it is purged, taken in one update as `up` takes one, so
 * no start lands on it meanwhile; it is released after.
 */
async function purgeInstanceLastSlot(
  ctx: Ctx,
  name: string,
  purge: boolean,
  base: NodeJS.ProcessEnv,
): Promise<StackDownResult> {
  const m = ctx.manifest;
  const result = (
    slot: number | null,
    o: { purged?: number; skipped?: string } = {},
  ): StackDownResult => ({
    instance: name,
    stopped: false,
    slot,
    purged: o.purged ?? null,
    purgeSkipped: o.skipped ?? null,
    message: `${name} was not running.${purgedSentence(o.purged ?? null)}`,
  });
  if (!purge) return result(null);
  const me = thisProcess();
  const by = instanceEffort(name);
  const use = (ctx.registry.read().slotsUsed ?? []).find(
    (u) => u.project === m.project && u.by === by,
  );
  if (!use) return result(null, { skipped: `${name} left no data on any slot` });
  const slot = use.slot;
  // the hold is taken only while the record still names this instance: a slot used since holds
  // someone else's data
  const hold = ctx.registry.holdSlotForInstance(
    m.project,
    m,
    ctx.owner,
    slot,
    {
      name,
      root: use.root ?? ctx.repoRoot,
      repos: use.repos ?? {},
      stateDir: use.stateDir ?? join(ctx.home, 'instances', m.project, name),
      state: 'stopping',
      step: `Clearing slot ${slot}`,
      stepBy: me,
      idleHours: m.expiry.slotHours,
    },
    by,
  );
  if (hold.refused === 'held') return result(slot, { skipped: `slot ${slot} is held now` });
  if (hold.refused) return result(slot, { skipped: `slot ${slot} was used since` });
  const held = hold.held;
  // the hold is a stop of this instance: each purge, and the release, only while it is this one's
  const own = ownStop(ctx, held, me);
  const ports = portsForSlot(m, slot);
  if (await anyPortAnswers(ports)) {
    if (!own.release(false)) throw stopTakenOver(name);
    return result(slot, { skipped: `slot ${slot}'s ports answer` });
  }
  try {
    // folders removed since (an agent's copies) are the main checkout's own
    const at = purgeFolders(ctx, { slot, instance: name, recorded: use, log: ctx.log });
    const vars = slotVars(m, {
      slot,
      ports,
      worktree: at.root,
      repos: at.repos,
      ...(use.stateDir ? { logDir: join(use.stateDir, 'logs') } : {}),
    });
    purgeSlot(ctx, { slot, at, env: { ...base, ...vars }, log: ctx.log, before: own.beforePurge });
  } catch (err) {
    own.release(false);
    throw err;
  }
  if (!own.release(true)) throw stopTakenOver(name);
  return result(slot, { purged: slot });
}

export interface StackReapResult {
  reaped: Omit<ReapedInstance, 'lease'>[];
  dryRun: boolean;
  message: string;
}

/**
 * Stop the project's instances past their idle time, and its starts whose command is gone, and
 * free their slots; their data stays, for the slot's next holder to purge. Never an effort's
 * lease. Also drops the records of use no slot can have (out of the project's range, or of a
 * project the registry no longer has). A dry run lists what it would stop and changes nothing.
 */
export async function stackReap(
  ctx: Ctx,
  o: { dryRun?: boolean; now?: Date },
): Promise<StackReapResult> {
  const dryRun = Boolean(o.dryRun);
  const { reaped } = await reapInstances(ctx, { dryRun, now: o.now });
  if (!dryRun) ctx.registry.pruneSlotUses(ctx.manifest);
  const names = reaped.map((r) => r.instance);
  const message =
    names.length === 0
      ? 'No instance was idle.'
      : `${dryRun ? 'Would stop' : 'Stopped'} ${names.length} idle instance(s): ${names.join(', ')}.`;
  return {
    reaped: reaped.map(({ instance, slot, reason, expiredAt }) => ({
      instance,
      slot,
      reason,
      expiredAt,
    })),
    dryRun,
    message,
  };
}
