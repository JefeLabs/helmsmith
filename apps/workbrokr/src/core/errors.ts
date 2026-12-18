export type ErrorCode =
  | 'MANIFEST_NOT_FOUND'
  | 'MANIFEST_INVALID'
  | 'AREA_UNKNOWN'
  | 'TASK_INVALID'
  | 'TYPE_UNKNOWN'
  | 'MODE_UNKNOWN'
  | 'MODE_MISMATCH'
  | 'SCOPE_REQUIRES_TASK'
  | 'SCOPE_OUTSIDE_AREA'
  | 'MAIN_CHECKOUT'
  | 'WORKTREE_INVALID'
  | 'PROTECTED_BRANCH'
  | 'EFFORT_OPEN'
  | 'EFFORT_NOT_FOUND'
  | 'SCOPE_CONFLICT'
  | 'COMMONS_LOCKED'
  | 'NO_FREE_SLOT'
  | 'LEASE_NOT_FOUND'
  | 'PORT_RANGE_TAKEN'
  | 'SYNC_CONFLICT'
  | 'DIRTY_WORKTREE'
  | 'UNPUSHED'
  | 'HEALTH_TIMEOUT'
  | 'SERVICE_FAILED'
  /**
   * `work stack restart` could not bring a service back: `service` names it (null when it failed
   * before any service started), `cause` the code of the failure. Exit 1.
   */
  | 'RESTART_FAILED'
  | 'STORYBROKR_FAILED'
  | 'GIT_FAILED'
  | 'PUSH_REJECTED'
  | 'PRITTY_FAILED'
  | 'PR_CLOSED'
  | 'RESOURCE_UNKNOWN'
  | 'CURSOR_INVALID'
  | 'WORKTREE_LOCKED'
  | 'DETACHED_HEAD'
  | 'OPERATION_IN_PROGRESS'
  /** A folder stands where a cut-off retire was deleting a worktree, without that retire's marker. */
  | 'FOLDER_NOT_MARKED'
  /** A cut-off retire's marked folder holds a file changed after the retire marked it. */
  | 'FOLDER_CHANGED'
  /** A submodule's repository would go with the worktree holding commits nothing else holds, or could not be read. */
  | 'SUBMODULE_UNPUSHED'
  /**
   * A git repository below a worktree's root, bare or not, that is neither the worktree nor one of
   * its submodules: outside an ignored folder, or in one holding work of its own, or unreadable.
   */
  | 'NESTED_REPOSITORY'
  /** A folder in the worktree that retire's walks cannot read, so what it holds cannot be judged. */
  | 'FOLDER_UNREADABLE'
  /**
   * A folder in the worktree that retire can list but not enter or write (root-owned build output),
   * so its removal would stop part way: refused before anything is marked, or on a rerun before more
   * is deleted, its mark kept.
   */
  | 'FOLDER_UNWRITABLE'
  /** A folder in the worktree on another file system (a mount), which the removal would cross into. */
  | 'MOUNT_POINT'
  /**
   * A name that is not valid UTF-8, which retire reads as UTF-8 and cannot look up, refused before
   * anything is marked: in the worktree, as a retire cut off part way could not be run again past
   * it; in a folder above it, on the path git lists, which would be taken for a gone folder; or
   * a submodule's repository under its registration, which would be deleted unjudged.
   */
  | 'NAME_NOT_UTF8'
  /**
   * Retire's removal could not delete an entry (EBUSY, EPERM): it stopped part way with the folder
   * still marked, and a rerun finishes once that is fixed. No rule said no: exit 1.
   */
  | 'REMOVAL_FAILED'
  /** A repository the stack declares is not where it was looked for (beside the main checkout, or --repos). */
  | 'REPO_MISSING'
  /** A secret the stack declares is absent or empty in the caller's environment. */
  | 'SECRET_MISSING'
  /** No stack instance of that name is recorded. */
  | 'INSTANCE_NOT_FOUND'
  /**
   * A `work stack down` stopped the instance while an up or a restart of it ran (that one stopped
   * what it had started), a `touch` came while it was being stopped, or another command took over
   * a down's stop (that down purged no more and freed nothing).
   */
  | 'INSTANCE_STOPPING'
  /** Another command is at work on the instance now: a restart, or a down or a reap stopping it. */
  | 'INSTANCE_BUSY'
  /**
   * An effort's start could not clear what an instance left on the slot it took: `slot`,
   * `instance` and `cause` (the purge's own code) in its details; the slot is freed, its record
   * kept. Exit 1.
   */
  | 'SLOT_PURGE_FAILED'
  /** A malformed call (an unknown or missing option): the caller's mistake, exit 1 as commander's own. */
  | 'USAGE'
  | 'INTERNAL';

const REFUSALS = new Set<ErrorCode>([
  'MANIFEST_INVALID',
  'AREA_UNKNOWN',
  'TASK_INVALID',
  'TYPE_UNKNOWN',
  'MODE_UNKNOWN',
  'MODE_MISMATCH',
  'SCOPE_REQUIRES_TASK',
  'SCOPE_OUTSIDE_AREA',
  'MAIN_CHECKOUT',
  'WORKTREE_INVALID',
  'PROTECTED_BRANCH',
  'EFFORT_OPEN',
  'EFFORT_NOT_FOUND',
  'SCOPE_CONFLICT',
  'COMMONS_LOCKED',
  'NO_FREE_SLOT',
  'LEASE_NOT_FOUND',
  'PORT_RANGE_TAKEN',
  'SYNC_CONFLICT',
  'DIRTY_WORKTREE',
  'UNPUSHED',
  'PR_CLOSED',
  'RESOURCE_UNKNOWN',
  'CURSOR_INVALID',
  'WORKTREE_LOCKED',
  'DETACHED_HEAD',
  'OPERATION_IN_PROGRESS',
  'FOLDER_NOT_MARKED',
  'FOLDER_CHANGED',
  'SUBMODULE_UNPUSHED',
  'NESTED_REPOSITORY',
  'FOLDER_UNREADABLE',
  'FOLDER_UNWRITABLE',
  'MOUNT_POINT',
  'NAME_NOT_UTF8',
  'REPO_MISSING',
  'SECRET_MISSING',
  'INSTANCE_NOT_FOUND',
  'INSTANCE_STOPPING',
  'INSTANCE_BUSY',
]);

/** 2 = refused (a rule said no), 1 = something broke. */
export function exitCodeFor(code: ErrorCode): 1 | 2 {
  return REFUSALS.has(code) ? 2 : 1;
}

export class WorkkitError extends Error {
  readonly code: ErrorCode;
  readonly details?: Record<string, unknown>;

  constructor(code: ErrorCode, message: string, details?: Record<string, unknown>) {
    super(message);
    this.name = 'WorkkitError';
    this.code = code;
    if (details) this.details = details;
  }
}

export interface ErrorBody {
  code: ErrorCode;
  message: string;
  details?: Record<string, unknown>;
}

/** Shape every surface (CLI --json, MCP) returns for a failure. */
export function toErrorBody(err: unknown): ErrorBody {
  if (err instanceof WorkkitError) {
    return err.details
      ? { code: err.code, message: err.message, details: err.details }
      : { code: err.code, message: err.message };
  }
  return { code: 'INTERNAL', message: err instanceof Error ? err.message : String(err) };
}
