import { appendFileSync, existsSync, realpathSync, statSync } from 'node:fs';
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';
import {
  emitInstanceConfig,
  Git,
  INSTANCE_NAME,
  type InstanceInfo,
  instanceEffort,
  type Lease,
  loadManifest,
  MAX_IDLE_HOURS,
  type Manifest,
  type RefreshEntry,
  runRefresh,
  selectRefresh,
  serviceModes,
  WorkkitError,
} from '../core/index.js';
import { busyPorts, type Ctx } from './effort.js';
import {
  type InstanceView,
  instanceEnv,
  instanceView,
  isDeadStart,
  purgeSlot,
  serviceFolder,
  stopInstance,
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
  const services = Object.entries(m.services)
    .filter(([name, spec]) => serviceModes(name, spec).includes('fullstack'))
    .map(([name, spec]) => ({
      name,
      repo: spec.repo ?? null,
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

/** The instance a second `up` of its name finds, returned as it is (a running one is touched). */
function existingInstance(ctx: Ctx, lease: Lease): InstanceView {
  const info = lease.instance as InstanceInfo;
  const { name } = info;
  const slot = lease.value;
  if (info.state === 'running') {
    ctx.registry.touch(lease.id, info.idleHours);
    const touched = ctx.registry.instanceLease(lease.project, name) ?? lease;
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
  if (!INSTANCE_NAME.test(name))
    throw new WorkkitError(
      'USAGE',
      `"${name}" is not an instance name: letters, digits, ".", "_", "-", at most 64`,
      { instance: name },
    );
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
    idleHours,
  };

  // the slot: a dead start of this name is cleared first; a slot whose ports are busy is skipped
  const exclude = new Set<number>();
  let lease: Lease;
  for (;;) {
    const r = ctx.registry.allocateInstance(m.project, m, ctx.owner, info, exclude);
    if (!r.created) {
      if (!isDeadStart(r.lease)) return existingInstance(ctx, r.lease);
      await stopInstance(ctx, r.lease, instanceEnv(m, r.lease, base));
      ctx.registry.release(r.lease.id);
      continue;
    }
    const busy = await busyPorts(r.lease.ports ?? {});
    if (busy.length === 0) {
      lease = r.lease;
      break;
    }
    ctx.registry.release(r.lease.id);
    exclude.add(r.lease.value as number);
    ctx.log(`slot ${r.lease.value}: ${busy.join(', ')} already in use`);
  }

  const id = lease.id;
  const slot = lease.value as number;
  const cwdFor = (service: string) => serviceFolder(m, info, service);
  const pids: Record<string, number> = {};
  const signatures: Record<string, string> = {};
  let env: NodeJS.ProcessEnv = base;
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
   * slot. A stop that fails keeps the lease, with the pids, so the next `up` or a reap can stop
   * them. Run once; a second call waits on the first.
   */
  const stopSpawned = async () => {
    if (Object.keys(pids).length > 0) {
      try {
        await ctx.runner.stop({ m, cwd: root, cwdFor, env, pids, signatures, onLog: ctx.log });
      } catch (err) {
        ctx.log(
          `could not stop what ${name} had started (${err instanceof Error ? err.message : String(err)}); its lease is kept, so the next up or a reap can stop it`,
        );
        try {
          ctx.registry.patchLease(id, { pids: { ...pids }, signatures: { ...signatures } });
        } catch {
          // the lease is gone (a down ran meanwhile): nothing is left to keep the pids on
        }
        return;
      }
    }
    ctx.registry.release(id);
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
    const refreshLog = join(cfg.logDir, 'refresh.log');
    // a refresh or purge command's output can print a secret: masked before it reaches the file
    const log = (line: string) => {
      const safe = masker.text(line);
      appendFileSync(refreshLog, `${new Date().toISOString()} ${safe}\n`);
      ctx.log(safe);
    };
    // the data the slot's last holder left is cleared before anything of this instance runs;
    // the slot is recorded as this instance's only once that succeeded
    const by = instanceEffort(name);
    const previous = ctx.registry.slotUse(m.project, slot);
    if (previous && previous.by !== by) {
      ctx.registry.patchInstance(id, { step: `Clearing slot ${slot}` });
      purgeSlot(ctx, { slot, at: info, env, log });
    }
    ctx.registry.recordSlotUse({
      project: m.project,
      slot,
      by,
      at: new Date().toISOString(),
      root,
      repos: folders.repos,
    });
    // one selection per repository: stamped apart, so two entries with one `when` both run
    for (const [repo, entries] of refreshGroups(m)) {
      const folder = repo === undefined ? root : folders.repos[repo];
      ctx.registry.patchInstance(id, { step: `Preparing ${basename(folder)}` });
      const stampFile = join(stateDir, 'refresh-stamps', `${repo ?? '_root'}.json`);
      const sel = selectRefresh(entries, [], { worktree: folder, stampFile });
      runRefresh(sel.runs, folder, log, env, {
        stampFile,
        pendingStamps: sel.pendingStamps,
        restoreFiles: sel.cleanWhenFiles,
      });
    }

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
        ctx.registry.patchInstance(id, { step: `Starting ${service}` });
      },
      onSpawn: (service, pid, signature) => {
        pids[service] = pid;
        signatures[service] = signature;
        ctx.registry.patchLease(id, { pids: { ...pids }, signatures: { ...signatures } });
      },
    });
    Object.assign(pids, result.pids);
    Object.assign(signatures, result.signatures ?? {});
    if (abandoning)
      throw new WorkkitError('SERVICE_FAILED', `the start of ${name} was interrupted`);
    ctx.registry.patchLease(id, { pids: { ...pids }, signatures: { ...signatures } });

    ctx.registry.patchInstance(id, { state: 'running', step: null });
    ctx.registry.touch(id, idleHours);
    const running = ctx.registry.leases({ project: m.project }).find((l) => l.id === id);
    if (!running) throw new WorkkitError('LEASE_NOT_FOUND', `no instance lease ${id}`);
    const view = instanceView(m, running, {
      message: '',
      healthy: Object.fromEntries(Object.keys(pids).map((service) => [service, true])),
    });
    view.message = `${name} runs on slot ${slot}: ${view.services.map((s) => `${s.name} ${s.port}`).join(', ')}.`;
    return view;
  } catch (err) {
    await abandon();
    throw err;
  } finally {
    process.off('SIGINT', onSignal);
    process.off('SIGTERM', onSignal);
  }
}
