import { randomBytes } from 'node:crypto';
import {
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { WorkkitError } from './errors.js';
import { lockDir, registryFile } from './paths.js';
import { portsForSlot } from './ports.js';
import type {
  Effort,
  InstanceInfo,
  Lease,
  LeaseKind,
  Manifest,
  Notice,
  Owner,
  ProjectEntry,
  RegistryFile,
  SlotUse,
  StepBy,
} from './types.js';

export const newId = (prefix: string) => `${prefix}_${randomBytes(4).toString('hex')}`;

/** The `effort` an instance's lease holds in place of an effort id. */
const INSTANCE_EFFORT_PREFIX = 'instance:';
export const instanceEffort = (name: string) => `${INSTANCE_EFFORT_PREFIX}${name}`;
/** The instance an `effort` field names, when it names one. */
export const instanceNameOf = (effort: string): string | undefined =>
  effort.startsWith(INSTANCE_EFFORT_PREFIX)
    ? effort.slice(INSTANCE_EFFORT_PREFIX.length)
    : undefined;
export const INSTANCE_NAME = /^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$/;
/** An instance's idle time is in (0, MAX_IDLE_HOURS] hours. */
export const MAX_IDLE_HOURS = 168;

/** What `Registry.patchInstanceIf` writes in its one update. */
export interface InstancePatch {
  instance?: Partial<Omit<InstanceInfo, 'name'>>;
  pids?: Record<string, number>;
  signatures?: Record<string, string>;
  /** touch the lease: it expires this many hours from now */
  touchHours?: number;
  /** the slot's record of use, replacing the (project, slot) entry */
  slotUse?: SlotUse;
}

/** The lowest slot of `project` that no lease holds, is not reserved and is not in `exclude`. */
function freeSlot(
  r: RegistryFile,
  project: string,
  m: Manifest,
  exclude: Set<number>,
): number | undefined {
  const taken = new Set(
    r.leases.filter((l) => l.project === project && l.kind === 'slot').map((l) => l.value),
  );
  const reserved = new Set(m.slots.reserved);
  for (let n = 0; n < m.slots.count; n++) {
    if (!taken.has(n) && !reserved.has(n) && !exclude.has(n)) return n;
  }
  return undefined;
}

/** Replaces `use`'s (project, slot) entry in `r`; returns the one it replaced. */
function putSlotUse(r: RegistryFile, use: SlotUse): SlotUse | undefined {
  const uses = r.slotsUsed ?? [];
  const i = uses.findIndex((u) => u.project === use.project && u.slot === use.slot);
  const replaced = i >= 0 ? uses[i] : undefined;
  if (i >= 0) uses[i] = use;
  else uses.push(use);
  r.slotsUsed = uses;
  return replaced;
}

const reservedList = (m: Manifest) => [...new Set(m.slots.reserved)].join(',');

const EMPTY: RegistryFile = { version: 1, projects: {}, leases: [], efforts: [] };
// The lock is held for microseconds, so anything older than the stale threshold belongs to a
// dead process; the wait must exceed it, or every command fails for the gap between the two.
const LOCK_STALE_MS = 10_000;
const LOCK_WAIT_MS = 15_000;

/** Synchronous sleep: the lock is held for microseconds, so a busy wait with a pause is fine. */
function sleep(ms: number): void {
  Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms);
}

/**
 * The registry under `home` as it is on disk, read once and changing nothing: no folder is
 * made, no lock is taken (every write renames a whole file into place, so a read never sees
 * half of one). A missing home or file reads as empty; a file that does not parse is refused.
 */
export function readRegistry(home: string): RegistryFile {
  const file = registryFile(home);
  if (!existsSync(file)) return structuredClone(EMPTY);
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(file, 'utf8'));
  } catch (err) {
    throw new WorkkitError(
      'INTERNAL',
      `${file} is corrupt (${err instanceof Error ? err.message : String(err)}); nothing was changed. Move it aside (mv ${file} ${file}.corrupt-$(date +%s)) to start fresh, knowing its leases and running pids are lost`,
      { file },
    );
  }
  const r = parsed as Partial<RegistryFile> | null;
  if (!r || typeof r !== 'object' || r.version !== 1) {
    throw new WorkkitError(
      'INTERNAL',
      `${file} has an unknown registry version (${String(r?.version)}); this build reads version 1`,
      { file },
    );
  }
  // a key this build does not know, written by a later one, survives the next write
  return {
    ...r,
    version: 1,
    projects: r.projects ?? {},
    leases: r.leases ?? [],
    efforts: r.efforts ?? [],
    notices: r.notices ?? [],
    slotsUsed: r.slotsUsed ?? [],
  };
}

export class Registry {
  private constructor(
    private readonly home: string,
    private readonly now: () => Date,
  ) {}

  static open(home: string, now: () => Date = () => new Date()): Registry {
    mkdirSync(home, { recursive: true });
    return new Registry(home, now);
  }

  /** The registry as it is on disk. A file that does not parse is refused, never replaced. */
  read(): RegistryFile {
    return readRegistry(this.home);
  }

  /** Lock, re-read, mutate, write atomically, unlock. The only way state changes. */
  update<T>(fn: (r: RegistryFile) => T): T {
    const lock = lockDir(this.home);
    const started = Date.now();
    for (;;) {
      try {
        mkdirSync(lock);
        break;
      } catch {
        try {
          if (Date.now() - statSync(lock).mtimeMs > LOCK_STALE_MS) {
            // claim the stale lock by renaming it: two waiters cannot both win the rename,
            // so neither deletes a fresh lock the other just took
            const claimed = `${lock}.stale.${process.pid}.${Date.now()}`;
            renameSync(lock, claimed);
            rmSync(claimed, { recursive: true, force: true });
            continue;
          }
        } catch {
          continue; // the lock vanished between the failed mkdir and the stat: retry at once
        }
        if (Date.now() - started > LOCK_WAIT_MS) {
          throw new WorkkitError(
            'INTERNAL',
            `registry lock ${lock} held for over ${LOCK_WAIT_MS} ms`,
          );
        }
        sleep(25);
      }
    }
    try {
      const r = this.read();
      const out = fn(r);
      const file = registryFile(this.home);
      const tmp = `${file}.${process.pid}.tmp`;
      writeFileSync(tmp, `${JSON.stringify(r, null, 2)}\n`);
      renameSync(tmp, file);
      return out;
    } finally {
      rmSync(lock, { recursive: true, force: true });
    }
  }

  project(name: string): ProjectEntry | undefined {
    return this.read().projects[name];
  }

  upsertProject(name: string, entry: ProjectEntry): void {
    this.update((r) => {
      r.projects[name] = entry;
    });
  }

  leases(filter: Partial<Pick<Lease, 'project' | 'kind' | 'effort'>> = {}): Lease[] {
    return this.read().leases.filter((l) =>
      Object.entries(filter).every(([k, v]) => (l as unknown as Record<string, unknown>)[k] === v),
    );
  }

  efforts(filter: Partial<Pick<Effort, 'project' | 'area' | 'task' | 'state'>> = {}): Effort[] {
    return this.read().efforts.filter((e) =>
      Object.entries(filter).every(([k, v]) => (e as unknown as Record<string, unknown>)[k] === v),
    );
  }

  activeEffortFor(project: string, area: string, task?: string): Effort | undefined {
    return this.efforts({ project, area, state: 'active' }).find(
      (e) => (e.task ?? undefined) === (task ?? undefined),
    );
  }

  /** An effort that is being started counts as open: nobody else may start on the same (area, task) meanwhile. */
  openEffortFor(project: string, area: string, task?: string): Effort | undefined {
    return this.efforts({ project, area }).find(
      (e) =>
        (e.state === 'starting' || e.state === 'active') &&
        (e.task ?? undefined) === (task ?? undefined),
    );
  }

  addNotice(project: string, area: string, notice: Notice): void {
    this.update((r) => {
      const existing = r.notices ?? [];
      const dup = existing.findIndex(
        (n) =>
          n.project === project &&
          n.area === area &&
          n.notice.from === notice.from &&
          n.notice.text === notice.text,
      );
      if (dup >= 0) {
        existing[dup] = { project, area, notice };
        r.notices = existing;
      } else {
        r.notices = [...existing, { project, area, notice }];
      }
    });
  }

  notices(project: string, area: string): Notice[] {
    return (this.read().notices ?? [])
      .filter((n) => n.project === project && n.area === area)
      .map((n) => n.notice);
  }

  clearNotices(project: string, area: string): void {
    this.update((r) => {
      r.notices = (r.notices ?? []).filter((n) => !(n.project === project && n.area === area));
    });
  }

  clearNoticesFrom(project: string, branches: string[]): void {
    const set = new Set(branches);
    this.update((r) => {
      r.notices = (r.notices ?? []).filter(
        (n) => !(n.project === project && set.has(n.notice.from)),
      );
    });
  }

  pruneNoticesWhere(project: string, area: string, remove: (n: Notice) => boolean): void {
    this.update((r) => {
      r.notices = (r.notices ?? []).filter(
        (n) => !(n.project === project && n.area === area && remove(n.notice)),
      );
    });
  }

  allocateSlot(
    project: string,
    m: Manifest,
    owner: Owner,
    effort: string,
    exclude: Set<number> = new Set(),
  ): Lease {
    return this.update((r) => {
      const slot = freeSlot(r, project, m, exclude);
      if (slot === undefined) {
        throw new WorkkitError(
          'NO_FREE_SLOT',
          `no free slot in ${project} (0..${m.slots.count - 1}, reserved ${reservedList(m)}): \`work status\` lists the efforts holding them; \`work finish\` or \`work reap\` frees one`,
        );
      }
      const lease = this.lease(
        project,
        'slot',
        slot,
        owner,
        effort,
        m.expiry.slotHours,
        portsForSlot(m, slot),
      );
      r.leases.push(lease);
      return lease;
    });
  }

  /**
   * The slot lease of the instance `info.name` in `project`: the one it holds already, or a new
   * one on the lowest free slot (the same search as an effort's), expiring `info.idleHours` from
   * now. One read and write, so two calls for one name never lease two slots.
   */
  allocateInstance(
    project: string,
    m: Manifest,
    owner: Owner,
    info: InstanceInfo,
    exclude: Set<number> = new Set(),
  ): { lease: Lease; created: boolean } {
    const hours = info.idleHours;
    if (!Number.isFinite(hours) || hours <= 0 || hours > MAX_IDLE_HOURS) {
      throw new WorkkitError(
        'USAGE',
        `an instance's idle hours must be more than 0 and at most ${MAX_IDLE_HOURS}; ${String(hours)} is not`,
        { idleHours: String(hours) },
      );
    }
    return this.update((r) => {
      const existing = r.leases.find(
        (l) => l.project === project && l.instance?.name === info.name,
      );
      if (existing) return { lease: existing, created: false };
      const slot = freeSlot(r, project, m, exclude);
      if (slot === undefined) {
        throw new WorkkitError(
          'NO_FREE_SLOT',
          `no free slot in ${project} (0..${m.slots.count - 1}, reserved ${reservedList(m)}): \`work status\` lists the efforts and instances holding them; \`work stack down\`, \`work finish\` or \`work reap\` frees one`,
        );
      }
      const lease: Lease = {
        ...this.lease(
          project,
          'slot',
          slot,
          owner,
          instanceEffort(info.name),
          info.idleHours,
          portsForSlot(m, slot),
        ),
        instance: info,
      };
      r.leases.push(lease);
      return { lease, created: true };
    });
  }

  instanceLease(project: string, name: string): Lease | undefined {
    return this.read().leases.find((l) => l.project === project && l.instance?.name === name);
  }

  instanceLeases(project: string): Lease[] {
    return this.read().leases.filter((l) => l.project === project && l.instance !== undefined);
  }

  /** An instance keeps its name: `allocateInstance` relies on one lease per name. */
  patchInstance(leaseId: string, patch: Partial<Omit<InstanceInfo, 'name'>>): Lease {
    return this.update((r) => {
      const l = r.leases.find((x) => x.id === leaseId);
      if (!l?.instance) throw new WorkkitError('LEASE_NOT_FOUND', `no instance lease ${leaseId}`);
      l.instance = { ...l.instance, ...patch };
      return l;
    });
  }

  /**
   * In one read and write, and only while `holds(instance, lease)` is true: sets the instance
   * fields, pids and signatures given, touches it for `touchHours` and records the slot's use.
   * Returns the lease, or undefined (nothing written) when the lease is gone or `holds` says no.
   */
  patchInstanceIf(
    leaseId: string,
    holds: (info: InstanceInfo, lease: Lease) => boolean,
    patch: InstancePatch,
  ): Lease | undefined {
    return this.update((r) => {
      const l = r.leases.find((x) => x.id === leaseId);
      if (!l?.instance || !holds(l.instance, l)) return undefined;
      if (patch.instance) l.instance = { ...l.instance, ...patch.instance };
      if (patch.pids) l.pids = patch.pids;
      if (patch.signatures) l.signatures = patch.signatures;
      if (patch.touchHours !== undefined) this.touchLease(l, patch.touchHours);
      if (patch.slotUse) putSlotUse(r, patch.slotUse);
      return l;
    });
  }

  /**
   * Releases an instance's lease in one read and write, only while `holds(instance)` is true, and
   * with `clearSlotUse` removes its slot's record of use when that record is `clearSlotUse`'s.
   * Returns whether it did; false (nothing written) when the lease is gone or `holds` says no.
   */
  releaseInstanceIf(
    leaseId: string,
    holds: (info: InstanceInfo) => boolean,
    o: { clearSlotUse?: string } = {},
  ): boolean {
    return this.update((r) => {
      const i = r.leases.findIndex((x) => x.id === leaseId);
      const l = r.leases[i];
      if (!l?.instance || !holds(l.instance)) return false;
      r.leases.splice(i, 1);
      if (o.clearSlotUse !== undefined)
        r.slotsUsed = (r.slotsUsed ?? []).filter(
          (u) => !(u.project === l.project && u.slot === l.value && u.by === o.clearSlotUse),
        );
      return true;
    });
  }

  /**
   * A lease of `slot` itself for the instance `info.name`, in one read and write, only while the
   * slot's record of use is still `usedBy`'s. Refused, with nothing written, as `held` when any
   * lease holds that slot or the instance holds one already, and as `used-since` when the record
   * names someone else now, or is gone.
   */
  holdSlotForInstance(
    project: string,
    m: Manifest,
    owner: Owner,
    slot: number,
    info: InstanceInfo,
    usedBy: string,
  ): { held: Lease; refused?: undefined } | { held?: undefined; refused: 'held' | 'used-since' } {
    return this.update((r) => {
      const taken = r.leases.some(
        (l) =>
          l.project === project &&
          ((l.kind === 'slot' && l.value === slot) || l.instance?.name === info.name),
      );
      if (taken) return { refused: 'held' as const };
      const use = (r.slotsUsed ?? []).find((u) => u.project === project && u.slot === slot);
      if (use?.by !== usedBy) return { refused: 'used-since' as const };
      const lease: Lease = {
        ...this.lease(
          project,
          'slot',
          slot,
          owner,
          instanceEffort(info.name),
          info.idleHours,
          portsForSlot(m, slot),
        ),
        instance: info,
      };
      r.leases.push(lease);
      return { held: lease };
    });
  }

  /** Replaces the (project, slot) entry; returns the one it replaced. */
  recordSlotUse(use: SlotUse): SlotUse | undefined {
    return this.update((r) => putSlotUse(r, use));
  }

  slotUse(project: string, slot: number): SlotUse | undefined {
    return (this.read().slotsUsed ?? []).find((u) => u.project === project && u.slot === slot);
  }

  /**
   * Removes, in one read and write, the entries no slot can use: `m.project`'s outside its slots
   * (0..count-1), and those of a project the registry has no entry for. An entry whose slot a
   * lease still holds is kept. Returns how many were removed.
   */
  pruneSlotUses(m: Manifest): number {
    return this.update((r) => {
      const uses = r.slotsUsed ?? [];
      const leased = (u: SlotUse) =>
        r.leases.some((l) => l.project === u.project && l.kind === 'slot' && l.value === u.slot);
      const kept = uses.filter(
        (u) =>
          leased(u) ||
          (Object.hasOwn(r.projects, u.project) &&
            !(u.project === m.project && (u.slot < 0 || u.slot >= m.slots.count))),
      );
      r.slotsUsed = kept;
      return uses.length - kept.length;
    });
  }

  /**
   * A lease of `slot` itself for `effort`, held by the process `heldBy` only to purge it, in one
   * read and write, so nothing else takes the slot meanwhile. When a lease holds that slot already,
   * nothing is written and that lease is returned as `holder`, unless `takeOver(holder)` says it
   * is a hold whose process is gone: then it is replaced, in the same update.
   */
  holdSlot(
    project: string,
    m: Manifest,
    owner: Owner,
    slot: number,
    effort: string,
    heldBy: StepBy,
    takeOver: (holder: Lease) => boolean = () => false,
  ): { held: Lease; holder?: undefined } | { held?: undefined; holder: Lease } {
    return this.update((r) => {
      const i = r.leases.findIndex(
        (l) => l.project === project && l.kind === 'slot' && l.value === slot,
      );
      if (i >= 0) {
        const holder = r.leases[i];
        if (!takeOver(holder)) return { holder };
        r.leases.splice(i, 1);
      }
      const held: Lease = {
        ...this.lease(
          project,
          'slot',
          slot,
          owner,
          effort,
          m.expiry.slotHours,
          portsForSlot(m, slot),
        ),
        heldBy,
      };
      r.leases.push(held);
      return { held };
    });
  }

  /** Removes the (project, slot) entry only when it is `by`'s; true when it did. */
  clearSlotUse(project: string, slot: number, by: string): boolean {
    return this.update((r) => {
      const uses = r.slotsUsed ?? [];
      const i = uses.findIndex((u) => u.project === project && u.slot === slot && u.by === by);
      if (i < 0) return false;
      uses.splice(i, 1);
      r.slotsUsed = uses;
      return true;
    });
  }

  addLease(
    kind: LeaseKind,
    project: string,
    value: string | number,
    owner: Owner,
    effort: string,
    hours: number,
    extra: Partial<Lease> = {},
  ): Lease {
    return this.update((r) => {
      const l = { ...this.lease(project, kind, value, owner, effort, hours), ...extra };
      r.leases.push(l);
      return l;
    });
  }

  private lease(
    project: string,
    kind: LeaseKind,
    value: string | number,
    owner: Owner,
    effort: string,
    hours: number,
    ports?: Record<string, number>,
  ): Lease {
    const now = this.now();
    return {
      id: newId('lease'),
      project,
      kind,
      value,
      ...(ports ? { ports } : {}),
      owner,
      effort,
      created: now.toISOString(),
      touched: now.toISOString(),
      expires: new Date(now.getTime() + hours * 3_600_000).toISOString(),
    };
  }

  touch(leaseId: string, hours: number): void {
    this.update((r) => {
      const l = r.leases.find((x) => x.id === leaseId);
      if (!l) throw new WorkkitError('LEASE_NOT_FOUND', leaseId);
      this.touchLease(l, hours);
    });
  }

  private touchLease(l: Lease, hours: number): void {
    const now = this.now();
    l.touched = now.toISOString();
    l.expires = new Date(now.getTime() + hours * 3_600_000).toISOString();
  }

  patchLease(leaseId: string, patch: Partial<Lease>): void {
    this.update((r) => {
      const i = r.leases.findIndex((x) => x.id === leaseId);
      if (i < 0) throw new WorkkitError('LEASE_NOT_FOUND', leaseId);
      r.leases[i] = { ...r.leases[i], ...patch };
    });
  }

  release(leaseId: string): void {
    this.update((r) => {
      r.leases = r.leases.filter((l) => l.id !== leaseId);
    });
  }

  expired(now: Date = this.now()): Lease[] {
    return this.read().leases.filter((l) => Date.parse(l.expires) < now.getTime());
  }

  addEffort(e: Effort): void {
    this.update((r) => {
      r.efforts.push(e);
    });
  }

  updateEffort(id: string, patch: Partial<Effort>): Effort {
    return this.update((r) => {
      const i = r.efforts.findIndex((e) => e.id === id);
      if (i < 0) throw new WorkkitError('EFFORT_NOT_FOUND', `no effort ${id}`);
      r.efforts[i] = { ...r.efforts[i], ...patch };
      return r.efforts[i];
    });
  }

  removeEfforts(predicate: (e: Effort) => boolean): number {
    return this.update((r) => {
      const before = r.efforts.length;
      r.efforts = r.efforts.filter((e) => !predicate(e));
      return before - r.efforts.length;
    });
  }
}
