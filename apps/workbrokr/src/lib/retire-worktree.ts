import { randomUUID } from 'node:crypto';
import {
  existsSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmdirSync,
  rmSync,
  type Stats,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, join, resolve, sep } from 'node:path';
import {
  type Effort,
  Git,
  homeDir,
  type Manifest,
  Registry,
  readRegistry,
  WorkkitError,
} from '../core/index.js';
import { archivePaths } from './effort.js';

export interface RetireWorktreeOptions {
  /** Where the command stands: any folder of the repository. */
  cwd: string;
  /** The worktree to retire, as given (relative to `cwd`, or a symlink to it). */
  path: string;
  /** Remove the folder and keep the branch, whatever it holds. */
  keepBranch?: boolean;
  /** The repository's manifest, when it has one: its archive paths, and the registry's efforts. */
  manifest?: Manifest;
  /** HELMSMITH_HOME (default: the environment's), read only with a manifest. */
  home?: string;
  /** What deletes one entry at the folder's top level; a test throws from it to cut a removal off. */
  removeEntry?: (path: string) => void;
}

export interface RetireWorktreeResult {
  removed: string;
  branch: string;
  branchDeleted: boolean;
  archived: string[];
  message: string;
}

/**
 * The real path of `p`. For a path that does not exist (a worktree whose folder is gone), the real
 * path of its longest existing ancestor followed by the rest, so both spellings of one place match.
 */
export function canonical(p: string): string {
  const rest: string[] = [];
  let head = p;
  while (!existsSync(head)) {
    const up = dirname(head);
    if (up === head) return p;
    rest.unshift(basename(head));
    head = up;
  }
  return join(realpathSync(head), ...rest);
}

interface Listed {
  /** As `git worktree list` prints it: what is removed, never the argument as given. */
  path: string;
  real: string;
  head?: string;
  /** Short name (`feat/x`), absent when HEAD is detached. */
  branch?: string;
  bare: boolean;
  /** The reason, '' when none was given; absent when not locked. */
  locked?: string;
}

function listWorktrees(git: Git): Listed[] {
  const entries: Listed[] = [];
  let cur: Listed | undefined;
  for (const line of git.run(['worktree', 'list', '--porcelain']).split('\n')) {
    if (line.startsWith('worktree ')) {
      const path = line.slice('worktree '.length);
      cur = { path, real: canonical(path), bare: false };
      entries.push(cur);
    } else if (!cur) continue;
    else if (line.startsWith('HEAD ')) cur.head = line.slice('HEAD '.length);
    else if (line.startsWith('branch refs/heads/'))
      cur.branch = line.slice('branch refs/heads/'.length);
    else if (line === 'bare') cur.bare = true;
    else if (line === 'locked' || line.startsWith('locked '))
      cur.locked = line.slice('locked '.length);
  }
  if (entries.length === 0)
    throw new WorkkitError('GIT_FAILED', 'git worktree list printed no main worktree');
  return entries;
}

/** The name of the registration (`<common>/worktrees/<name>`) whose gitdir points into `real`. */
function registrationOf(common: string, real: string): string | undefined {
  const dir = join(common, 'worktrees');
  if (!existsSync(dir)) return undefined;
  for (const name of readdirSync(dir)) {
    const file = join(dir, name, 'gitdir');
    if (!existsSync(file)) continue;
    // `worktree.useRelativePaths` stores it relative to the registration
    const gitFile = resolve(join(dir, name), readFileSync(file, 'utf8').trim());
    if (canonical(dirname(gitFile)) === real) return name;
  }
  return undefined;
}

/** What a stopped operation leaves in a worktree's own git folder; its commits live only there. */
function operationIn(admin: string): string | undefined {
  const has = (f: string) => existsSync(join(admin, f));
  if (has('rebase-merge')) return 'rebase';
  if (has('rebase-apply')) return has('rebase-apply/applying') ? 'am' : 'rebase';
  if (has('MERGE_HEAD')) return 'merge';
  if (has('CHERRY_PICK_HEAD')) return 'cherry-pick';
  if (has('REVERT_HEAD')) return 'revert';
  if (has('BISECT_START') || has('BISECT_LOG')) return 'bisect';
  if (has('sequencer')) return 'cherry-pick';
  return undefined;
}

/** `git status` of the worktree through its own registration, never by finding a `.git` upwards. */
function statusLines(git: Git, admin: string, folder: string): string[] {
  return git
    .run([
      '--no-optional-locks',
      '--git-dir',
      admin,
      '--work-tree',
      folder,
      'status',
      '--porcelain',
      '--untracked-files=normal',
      '--ignore-submodules=none',
    ])
    .split('\n')
    .filter((l) => l.length > 0);
}

/** Commits on `head` that no other branch, tag or remote-tracking branch holds; local refs only. */
function unheldCount(git: Git, branch: string, head: string): number {
  const out = git.run([
    'rev-list',
    '--count',
    head,
    '--not',
    `--exclude=${branch}`,
    '--branches',
    '--tags',
    '--remotes',
  ]);
  const n = Number(out.trim());
  if (!Number.isInteger(n)) throw new WorkkitError('GIT_FAILED', `git rev-list printed "${out}"`);
  return n;
}

/**
 * Written once every check has passed and before anything is deleted. It names the registration
 * (its name, and a token written into it and into the folder's marker) and the HEAD the checks
 * judged, so a rerun finishes this removal and nothing that later took the same path.
 */
interface Mark {
  version: 1;
  token: string;
  name: string;
  path: string;
  head: string;
  branch: string;
  deleteBranch: boolean;
  archived: string[];
}

/**
 * Written at the folder's root after the mark and before any deletion, holding the mark's token,
 * and deleted last: the folder's identity on any file system, where an inode number is not.
 */
const MARKER = '.workbrokr-retiring';

function markerIn(folder: string): string | undefined {
  try {
    const file = join(folder, MARKER);
    return lstatSync(file).isFile() ? readFileSync(file, 'utf8').trim() : undefined;
  } catch {
    return undefined;
  }
}

/** What stands at a mark's path. Only nothing, or a folder whose marker holds its token, is ours. */
function foundAt(path: string, token: string): 'gone' | 'marked' | 'empty' | 'other' {
  let st: Stats;
  try {
    st = lstatSync(path);
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code === 'ENOENT' || code === 'ENOTDIR') return 'gone';
    throw err;
  }
  if (!st.isDirectory()) return 'other';
  if (readdirSync(path).length === 0) return 'empty';
  return markerIn(path) === token ? 'marked' : 'other';
}

const notMarked = (folder: string) =>
  new WorkkitError(
    'FOLDER_NOT_MARKED',
    `${folder} is not provably the folder a cut-off \`work retire\` was deleting: it holds no ${MARKER} with that removal's token, so it is kept. Move it away or delete it yourself, then retire again to finish the removal`,
    { folder },
  );

const TOKEN_FILE = 'workbrokr-retiring';
const marksDir = (common: string) => join(common, 'workbrokr', 'retiring');
const readToken = (admin: string) => {
  const f = join(admin, TOKEN_FILE);
  return existsSync(f) ? readFileSync(f, 'utf8').trim() : undefined;
};

function marksFor(common: string, real: string): { file: string; mark: Mark }[] {
  const dir = marksDir(common);
  if (!existsSync(dir)) return [];
  const found: { file: string; mark: Mark }[] = [];
  for (const f of readdirSync(dir).filter((n) => n.endsWith('.json'))) {
    try {
      const mark = JSON.parse(readFileSync(join(dir, f), 'utf8')) as Mark;
      if (mark.version === 1 && canonical(mark.path) === real)
        found.push({ file: join(dir, f), mark });
    } catch {
      // an unreadable mark is no mark: the full checks run
    }
  }
  return found;
}

function writeMark(common: string, mark: Mark): string {
  mkdirSync(marksDir(common), { recursive: true });
  const file = join(marksDir(common), `${mark.token}.json`);
  writeFileSync(`${file}.tmp`, `${JSON.stringify(mark, null, 2)}\n`);
  renameSync(`${file}.tmp`, file);
  return file;
}

interface Scene {
  git: Git;
  common: string;
  entries: Listed[];
  entry?: Listed;
}

/**
 * `live`: the removal to finish. `blocked`: a folder stands at the path that is not provably the
 * removal's own; it is refused and the mark kept. `stale`: the mark is dropped and the full checks
 * run.
 */
function judge(s: Scene, m: Mark): 'live' | 'blocked' | 'stale' {
  const found = foundAt(m.path, m.token);
  if (!s.entry) {
    // git no longer knows the path (`git worktree prune` ran): only the marked folder, without a
    // `.git` of its own, is finished
    if (found === 'gone') return 'live';
    if (found !== 'marked') return 'blocked';
    return existsSync(join(m.path, '.git')) ? 'stale' : 'live';
  }
  const admin = join(s.common, 'worktrees', m.name);
  // a new worktree made at the path has a registration of another name, or without the token
  if (registrationOf(s.common, s.entry.real) !== m.name || readToken(admin) !== m.token)
    return 'stale';
  // the removal empties the folder before it goes: an empty one is that, or new
  if (found === 'empty') return 'blocked';
  // the marker comes before any deletion: a full folder without it was never touched
  if (found === 'other' || s.entry.head !== m.head) return 'stale';
  if (found === 'gone') return 'live';
  // a cut-off removal only takes files away; anything changed, added or untracked is new work
  return statusLines(s.git, admin, m.path).every((l) => l.startsWith(' D ') || l === `?? ${MARKER}`)
    ? 'live'
    : 'stale';
}

const isOpen = (e: Effort) => e.state === 'starting' || e.state === 'active';

/**
 * Retire one linked worktree of the repository `cwd` stands in, with or without a manifest:
 * refuse what would lose work, archive the manifest's paths, mark, remove the folder and its
 * registration, and delete its branch only when other refs hold every commit on it.
 */
export async function retireWorktree(o: RetireWorktreeOptions): Promise<RetireWorktreeResult> {
  const here = new Git(o.cwd);
  const common = canonical(
    here.run(['rev-parse', '--path-format=absolute', '--git-common-dir']).trim(),
  );
  const entries = listWorktrees(here);
  const main = entries[0];
  // every later git call runs from the main checkout: the cwd may be the folder being removed
  const git = new Git(main.bare ? common : main.path);
  const target = canonical(resolve(o.cwd, o.path));
  if (target === main.real)
    throw new WorkkitError(
      'MAIN_CHECKOUT',
      `${main.path} is the main checkout; only a linked worktree can be retired`,
      { worktree: main.path },
    );
  const entry = entries.find((e) => e.real === target);
  const s: Scene = { git, common, entries, entry };

  let live: Mark | undefined;
  let liveFile = '';
  let blocked: Mark | undefined;
  for (const { file, mark } of marksFor(common, target)) {
    const verdict = live ? 'stale' : judge(s, mark);
    if (verdict === 'live') {
      live = mark;
      liveFile = file;
    } else if (verdict === 'blocked') blocked ??= mark;
    else {
      if (markerIn(mark.path) === mark.token) rmSync(join(mark.path, MARKER), { force: true });
      rmSync(file, { force: true });
    }
  }
  // kept for the rerun that finishes once the folder is moved
  if (!live && blocked) throw notMarked(blocked.path);

  if (!live && !entry)
    throw new WorkkitError(
      'WORKTREE_INVALID',
      `${o.path} is not a worktree of this repository (see \`git worktree list\`)`,
      { path: target },
    );
  if (entry?.locked !== undefined)
    throw new WorkkitError(
      'WORKTREE_LOCKED',
      `${entry.path} is locked${entry.locked ? ` (${entry.locked})` : ''}; \`git worktree unlock\` it first`,
      { worktree: entry.path, reason: entry.locked },
    );

  const home = o.home ?? homeDir();
  const records = o.manifest
    ? readRegistry(home).efforts.filter((e) => canonical(e.worktree) === target)
    : [];
  const open = records.find(isOpen);
  if (open)
    throw new WorkkitError(
      'EFFORT_OPEN',
      `an effort is open in ${target} (${open.owner.session}); \`work finish\` it first`,
      { owner: open.owner.session, worktree: target },
    );

  let mark = live;
  let markFile = liveFile;
  if (!mark) {
    // with no live mark there is a listed entry: WORKTREE_INVALID above otherwise
    const e = entry as Listed;
    const name = checks(s, e, Boolean(o.keepBranch));
    const head = e.head as string;
    const branch = e.branch as string;
    const deleteBranch = !o.keepBranch && unheldCount(git, branch, head) === 0;
    const folder = existsSync(e.path);
    const labelled = records[0];
    const label = labelled
      ? labelled.task
        ? `${labelled.area}--${labelled.task}`
        : labelled.area
      : `_worktree/${name}`;
    // archive copies and deletes nothing of the worktree: done before the mark, so a mark is
    // followed directly by the removal
    const archived = o.manifest && folder ? archivePaths(main.path, o.manifest, label, e.path) : [];
    const token = randomUUID();
    writeFileSync(join(common, 'worktrees', name, TOKEN_FILE), `${token}\n`);
    mark = { version: 1, token, name, path: e.path, head, branch, deleteBranch, archived };
    markFile = writeMark(common, mark);
    // after the mark: a cut-off between the two leaves an untouched folder, checked in full again
    if (folder) writeFileSync(join(e.path, MARKER), `${token}\n`);
  }

  if (records.length > 0)
    Registry.open(home).removeEfforts((e) => !isOpen(e) && canonical(e.worktree) === target);

  const found = foundAt(mark.path, mark.token);
  if (found === 'marked') {
    // everything else first, the marker last: until the folder is empty it proves itself ours
    const removeEntry =
      o.removeEntry ?? ((p: string) => rmSync(p, { recursive: true, force: true }));
    for (const n of readdirSync(mark.path)) if (n !== MARKER) removeEntry(join(mark.path, n));
    rmSync(join(mark.path, MARKER));
    rmdirSync(mark.path);
  } else if (found !== 'gone') throw notMarked(mark.path); // taken since the checks: the mark stays
  const admin = join(common, 'worktrees', mark.name);
  if (existsSync(admin) && readToken(admin) === mark.token) {
    // with the folder gone, git drops only the registration; an older git that will not is
    // helped by hand, as the token proves the registration is this one
    const r = git.tryRun(['worktree', 'remove', '--force', mark.path]);
    if (r.code !== 0) rmSync(admin, { recursive: true, force: true });
  }

  let kept = '';
  let branchDeleted = false;
  if (mark.deleteBranch && !o.keepBranch) {
    const tip = git.tryRun(['rev-parse', '--verify', '-q', `refs/heads/${mark.branch}`]);
    if (tip.code !== 0) branchDeleted = true;
    else if (tip.out.trim() !== mark.head || unheldCount(git, mark.branch, mark.head) > 0)
      kept = ', which moved after the checks';
    else {
      const del = git.tryRun(['branch', '-q', '-D', mark.branch]);
      branchDeleted = del.code === 0;
      if (!branchDeleted) kept = `, which git would not delete: ${del.err.trim().split('\n')[0]}`;
    }
  }
  rmSync(markFile, { force: true });

  const what = branchDeleted
    ? `Removed the worktree ${mark.path} and deleted its branch ${mark.branch}: every commit on it is on another branch, tag or remote-tracking branch`
    : `Removed the worktree ${mark.path} and kept its branch ${mark.branch}${kept}`;
  return {
    removed: mark.path,
    branch: mark.branch,
    branchDeleted,
    archived: mark.archived,
    message: `${what}${live ? '; this finished a removal that was cut off' : ''}.`,
  };
}

/** Every refusal that keeps work; returns the registration's name. */
function checks(s: Scene, e: Listed, keepBranch: boolean): string {
  const holds = (outer: string, inner: string) => inner.startsWith(outer + sep);
  const nested = s.entries.find((x) => x.real !== e.real && holds(e.real, x.real));
  if (nested)
    throw new WorkkitError(
      'WORKTREE_INVALID',
      `${e.path} holds another worktree, ${nested.path}; retire that one first`,
      { worktree: e.path, holds: nested.path },
    );
  const name = registrationOf(s.common, e.real);
  if (!name || !e.head)
    throw new WorkkitError(
      'WORKTREE_INVALID',
      `git lists ${e.path}, but its registration under ${join(s.common, 'worktrees')} was not found`,
      { worktree: e.path },
    );
  const admin = join(s.common, 'worktrees', name);
  const operation = operationIn(admin);
  if (operation)
    throw new WorkkitError(
      'OPERATION_IN_PROGRESS',
      `${e.path} has a ${operation} in progress; finish or abort it first`,
      { worktree: e.path, operation },
    );
  if (!e.branch)
    throw new WorkkitError(
      'DETACHED_HEAD',
      `${e.path} has a detached HEAD: commits on no branch would go with it; \`git switch -c <branch>\` there first`,
      { worktree: e.path, head: e.head },
    );
  if (existsSync(e.path)) {
    // a marker whose mark is gone is this tool's own leftover, never work
    const files = statusLines(s.git, admin, e.path).filter((l) => l !== `?? ${MARKER}`).length;
    if (files > 0)
      throw new WorkkitError(
        'DIRTY_WORKTREE',
        `${e.path} has uncommitted changes or untracked files; commit and push them, or delete them, before retiring it`,
        { worktree: e.path, files },
      );
  }
  if (!keepBranch) {
    const commits = unheldCount(s.git, e.branch, e.head);
    if (commits > 0)
      throw new WorkkitError(
        'UNPUSHED',
        `${e.branch} has ${commits} commit${commits === 1 ? '' : 's'} that no other branch, tag or remote-tracking branch holds; push them, or retire with --keep-branch`,
        { worktree: e.path, branch: e.branch, commits },
      );
  }
  return name;
}
