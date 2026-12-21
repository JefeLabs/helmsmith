export type Mode = 'frontend' | 'backend' | 'fullstack';
export type EffortState = 'starting' | 'active' | 'parked' | 'finished';
export type LeaseKind = 'slot' | 'storybook' | 'commons';

export interface ServiceSpec {
  start: string;
  stop: string;
  health: string;
  /** stdout of `health` (trimmed, last token) must be one of these; absent = exit code 0 is healthy */
  healthyCodes?: number[];
  reset?: string;
  /** postgres only: run after the services are up whenever `reset` ran */
  seed?: string;
  /** postgres only: run by `work retire` in the worktree when the slot it last used is free */
  purge?: string;
  /** default 180_000 */
  healthTimeoutMs?: number;
  /** Which slot-bearing modes start this service. Default: ['fullstack'] for 'frontend', else ['backend', 'fullstack']. */
  modes?: ('backend' | 'fullstack')[];
  /** A key of `stack.repos`: the service runs in that sibling repository, started by `work stack up`, never by an effort. */
  repo?: string;
}

export interface RefreshEntry {
  when?: string;
  always?: boolean;
  run?: string;
  mark?: string;
  /** Restore clean `when`-matched files if the refresh command dirties them (default true when `when` is set). */
  restoreWhenIfClean?: boolean;
  /** A key of `stack.repos`: the entry belongs to that sibling repository; an effort's start skips it. */
  repo?: string;
}

export interface StackSpec {
  /** key → the name of a folder beside the stack repository */
  repos: Record<string, string>;
  /** environment variables `work stack up` and `restart` must be given */
  secrets: string[];
  browser?: { open: string; allow: string[] };
}

export type ExtraScopesSpec =
  | string[]
  | {
      frontend?: string[];
      backend?: string[];
    };

export interface AreaSpec {
  module?: string;
  commons?: string[];
  extraScopes?: ExtraScopesSpec;
  sharedScopes?: string[];
}

export interface ArchiveSpec {
  paths: string[];
  keepDays: number;
  keepPerArea: number;
}

export interface Manifest {
  project: string;
  baseBranch: string;
  protectedBranches: string[];
  worktreeRoot: string;
  branch: { types: string[] };
  slots: { count: number; reserved: number[] };
  /** slot-0 port per service; slot N = base + N; the project claims [base, base + count) per service */
  ports: { services: Record<string, { base: number }> };
  /** insertion order = start order */
  services: Record<string, ServiceSpec>;
  storybook?: { hostRoot: string };
  logs: { dir: string };
  env: { file: string; template: Record<string, string> };
  seed?: string[];
  refresh: RefreshEntry[];
  scopes: { frontend: string[]; backend: string[] };
  areas: Record<string, AreaSpec>;
  commons: Record<string, string[]>;
  expiry: { slotHours: number; commonsHours: number; storybookHours: number };
  archive: ArchiveSpec;
  stack?: StackSpec;
}

export interface Owner {
  session: string;
  pid: number;
}

export interface Notice {
  from: string;
  text: string;
  at: string;
}

export type InstanceState = 'starting' | 'running' | 'stopping';

/** A running copy of a project's stack, which holds a slot lease with no effort. */
export interface InstanceInfo {
  name: string;
  /** the stack repository's folder this instance runs from */
  root: string;
  /** stack.repos key → the folder it runs from */
  repos: Record<string, string>;
  stateDir: string;
  state: InstanceState;
  /** what a start, restart or stop is doing now, as a sentence; null when idle */
  step: string | null;
  /** the `work` process doing the step; when it is gone, the step is stale */
  stepBy?: StepBy | null;
  idleHours: number;
}

/** A process: its pid and its start time as `ps` prints it, so a reused pid is told apart. */
export interface StepBy {
  pid: number;
  started: string;
}

/** Who used a slot last, so its purge commands run only when it is someone else's turn. */
export interface SlotUse {
  project: string;
  slot: number;
  /** an effort id, or `instance:<name>` */
  by: string;
  at: string;
  /** an instance's folders, where its purge commands run */
  root?: string;
  repos?: Record<string, string>;
  /** an instance's state folder */
  stateDir?: string;
}

export interface Lease {
  id: string;
  project: string;
  kind: LeaseKind;
  /** slot number, storybrokr instance id, or commons name */
  value: string | number;
  ports?: Record<string, number>;
  /** service → pid this lease started (fullstack): the only processes reap/finish may stop */
  pids?: Record<string, number>;
  /** service → start-time signature of that pid, checked before any signal (pid reuse) */
  signatures?: Record<string, string>;
  owner: Owner;
  /** an effort id, or `instance:<name>` for an instance's lease */
  effort: string;
  created: string;
  touched: string;
  expires: string;
  /** set on the slot lease an instance holds */
  instance?: InstanceInfo;
  /** set on a slot held only to purge it (retire): the `work` process holding it */
  heldBy?: StepBy;
}

export interface Effort {
  id: string;
  project: string;
  area: string;
  task?: string;
  type: string;
  mode: Mode;
  branch: string;
  worktree: string;
  owner: Owner;
  participants?: Owner[];
  baseSha?: string;
  state: EffortState;
  scopes: string[];
  commons: string[];
  leases: string[];
  notices: Notice[];
  started: string;
  lastActivity: string;
  parkedReason?: string;
  /** The pull request `work pr` opened or adopted for this effort. */
  pr?: { number: number; url: string; draft: boolean };
  /** The slot this effort last held; `work retire` purges it when it is free. */
  lastSlot?: number;
}

export interface ProjectEntry {
  root: string;
  /** per service: [base, base + count) */
  ranges: Record<string, { base: number; count: number }>;
}

export interface AreaNotice {
  project: string;
  area: string;
  notice: Notice;
}

export interface RegistryFile {
  version: 1;
  projects: Record<string, ProjectEntry>;
  leases: Lease[];
  efforts: Effort[];
  /** informational, per area, kept until the area is retired */
  notices?: AreaNotice[];
  /** per (project, slot): who used it last */
  slotsUsed?: SlotUse[];
}
