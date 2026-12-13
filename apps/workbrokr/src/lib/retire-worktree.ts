import { isUtf8 } from 'node:buffer';
import { randomUUID } from 'node:crypto';
import {
  accessSync,
  type BigIntStats,
  constants,
  copyFileSync,
  type Dirent,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readdirSync,
  readFileSync,
  realpathSync,
  renameSync,
  rmdirSync,
  rmSync,
  type Stats,
  utimesSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, dirname, join, relative, resolve, sep } from 'node:path';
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
  /** What removes the emptied folder (rmdir); a test adds a file first, as a watcher would. */
  removeFolder?: (path: string) => void;
  /** The device a folder is on (lstat's `dev`); a test gives one folder another, as a mount has. */
  deviceOf?: (path: string) => bigint;
}

export interface RetireWorktreeResult {
  removed: string;
  branch: string;
  branchDeleted: boolean;
  archived: string[];
  /** Why the branch was kept, as the message says it (`which is checked out in <path>`), if it says. */
  keptBecause?: string;
  /** Git's line, when git would not delete the branch. */
  gitError?: string;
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

/** The folder a registration (`<common>/worktrees/<name>`) names, canonical; undefined if none. */
function folderOf(registration: string): string | undefined {
  const file = join(registration, 'gitdir');
  if (!existsSync(file)) return undefined;
  // `worktree.useRelativePaths` stores it relative to the registration
  return canonical(dirname(resolve(registration, readFileSync(file, 'utf8').trim())));
}

/** The name of the registration (`<common>/worktrees/<name>`) whose gitdir points into `real`. */
function registrationOf(common: string, real: string): string | undefined {
  const dir = join(common, 'worktrees');
  if (!existsSync(dir)) return undefined;
  return readdirSync(dir).find((name) => folderOf(join(dir, name)) === real);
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

/**
 * Commits on `head` that no other branch, tag or remote-tracking branch holds; local refs only. An
 * unborn branch (`worktree add --orphan`), listed with the zero id, holds none.
 */
function unheldCount(git: Git, branch: string, head: string): number {
  if (/^0+$/.test(head)) return 0;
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

const within = (outer: string, inner: string) => inner.startsWith(outer + sep);

/**
 * The path as the file system spells it (`realpath.native`): on a case-insensitive one (macOS),
 * two spellings of one folder become one, as git keeps a path as it was typed. `p` when gone.
 */
function spelled(p: string): string {
  try {
    return realpathSync.native(p);
  } catch {
    return p;
  }
}

/**
 * A refusal for a folder the walks cannot read (no permission to list it, or to look at what it
 * lists): what it holds cannot be judged, so nothing is deleted on its account. Any other error is
 * returned as it is.
 */
function unreadable(path: string, err: unknown): unknown {
  const code = (err as NodeJS.ErrnoException).code;
  if (code !== 'EACCES' && code !== 'EPERM') return err;
  return new WorkkitError(
    'FOLDER_UNREADABLE',
    `${path} cannot be read (${code}), so workbrokr cannot tell what retiring the worktree would delete there; make it readable, or move it out or delete it yourself, then retire again`,
    { path },
  );
}

/** A folder's entries, or FOLDER_UNREADABLE. */
function entriesOf(dir: string): Dirent[] {
  try {
    return readdirSync(dir, { withFileTypes: true });
  } catch (err) {
    throw unreadable(dir, err);
  }
}

/** A file's stats, or FOLDER_UNREADABLE naming the folder it is in, which cannot be entered. */
function statIn(dir: string, file: string): BigIntStats {
  try {
    return lstatSync(file, { bigint: true });
  } catch (err) {
    throw unreadable(dir, err);
  }
}

/**
 * Refuses a folder whose entries this user cannot delete: deleting one needs its folder writable
 * and searchable, and a build run in a container as root leaves root-owned folders behind
 * (`target/`, `node_modules`). Checked by the first walk, before the mark, so a removal never
 * stops part way for want of permission.
 */
function deletableIn(dir: string): void {
  try {
    accessSync(dir, constants.W_OK | constants.X_OK);
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code !== 'EACCES' && code !== 'EPERM' && code !== 'EROFS') throw err;
    throw new WorkkitError(
      'FOLDER_UNWRITABLE',
      `${dir} cannot be written or entered by this user (${code}), so retiring the worktree could not delete what it holds and would stop part way; give it back to this user (a container build leaves root-owned folders: \`sudo chown -R "$(id -u)" <folder>\`) or, if this user owns it, make it writable (\`chmod -R u+w <folder>\`), or delete it yourself, then retire again`,
      { path: dir },
    );
  }
}

/** What the `.git` in a folder names: nothing (not initialized), a git folder, or nothing readable. */
type GitAt =
  | { kind: 'none' }
  | { kind: 'repo'; gitDir: string }
  | { kind: 'unreadable'; why: string };

function gitDirAt(folder: string): GitAt {
  const dot = join(folder, '.git');
  let gitDir = dot;
  try {
    if (!lstatSync(dot).isDirectory()) {
      const named = /^gitdir: (.+)$/m.exec(readFileSync(dot, 'utf8'));
      if (!named) return { kind: 'unreadable', why: `${dot} names no git folder` };
      gitDir = resolve(folder, named[1].trim());
    }
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code === 'ENOENT' || code === 'ENOTDIR') return { kind: 'none' };
    return { kind: 'unreadable', why: (err as Error).message };
  }
  return existsSync(join(gitDir, 'HEAD'))
    ? { kind: 'repo', gitDir }
    : { kind: 'unreadable', why: `${dot} names ${gitDir}, which is not a git folder` };
}

/**
 * What the `.git` at a worktree's root names, when it is not the worktree's registration `admin`:
 * the folder itself for a `.git` folder (another repository's) or one that names nothing readable,
 * else the git folder it names. Undefined when it names `admin`, or is missing (a cut-off took it).
 */
function foreignGit(root: string, admin: string): string | undefined {
  const dot = join(root, '.git');
  let named: RegExpExecArray | null;
  try {
    if (!lstatSync(dot).isFile()) return dot;
    named = /^gitdir: (.+)$/m.exec(readFileSync(dot, 'utf8'));
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    return code === 'ENOENT' || code === 'ENOTDIR' ? undefined : dot;
  }
  if (!named) return dot;
  const gitDir = resolve(root, named[1].trim());
  // as the file system spells both: a `.git` written by hand may name the registration in another
  // case, and two folders never share a real path
  return spelled(gitDir) === spelled(admin) ? undefined : gitDir;
}

/**
 * The paths of `ls-files -v --stage -z` records git was told not to look at: skip-worktree (`S`,
 * `s`) or assume-unchanged (a lowercase tag), submodule entries aside. `git status` skips them.
 */
function hiddenEntries(records: string[]): string[] {
  return records
    .filter((rec) => (rec[0] === 'S' || /[a-z]/.test(rec[0])) && !rec.startsWith('160000 ', 2))
    .map((rec) => rec.slice(rec.indexOf('\t') + 1));
}

/**
 * Whether a name on disk below `top` reads as `rel` does, as workbrokr reads git's paths (UTF-8,
 * a byte that is not valid UTF-8 becoming U+FFFD), so a file git lists that way may stand there.
 * A folder on the way it has no permission to read is refused for that, FOLDER_UNREADABLE naming
 * it, as what it holds cannot be told; any other error but a missing folder is thrown as it is.
 */
function mayStand(top: string, rel: string): boolean {
  let at: Buffer[] = [Buffer.from(top)];
  for (const part of rel.split('/')) {
    const next: Buffer[] = [];
    for (const dir of at) {
      let names: Buffer[];
      try {
        names = readdirSync(dir, { encoding: 'buffer' });
      } catch (err) {
        const code = (err as NodeJS.ErrnoException).code;
        if (code === 'ENOENT' || code === 'ENOTDIR') continue;
        throw unreadable(dir.toString(), err);
      }
      for (const name of names)
        if (name.toString('utf8') === part) next.push(Buffer.concat([dir, Buffer.from(sep), name]));
    }
    if (next.length === 0) return false;
    at = next;
  }
  return true;
}

/**
 * How many of `paths` (hidden entries of the repository at `gitDir`, relative to `workTree`)
 * differ from the index, as `git status` would judge them without their bits: through a copy of
 * the index with the bits cleared, so git applies its own filters, modes and links. Paths absent
 * from disk are not compared (a sparse checkout leaves them out). The paths go on stdin, and the
 * diff takes none, keeping only their names: they may be more than one argument list holds
 * (`core.ignoreStat` marks every file git adds assume-unchanged). The reason, when git cannot tell;
 * `unnamed`, a path whose name is not valid UTF-8 and which stands on disk, when workbrokr cannot
 * tell which file it is.
 */
function hiddenChanged(
  git: Git,
  gitDir: string,
  workTree: string,
  paths: string[],
  pre: string[] = [],
): number | string | { unnamed: string } {
  const exists = (p: string) => {
    try {
      lstatSync(join(workTree, p));
      return true;
    } catch {
      return false;
    }
  };
  // a name that is not valid UTF-8 reads with U+FFFD in it, a path no file has. Absent from disk,
  // as a sparse checkout leaves an entry, it is judged as any absent path, by its bit: nothing on
  // disk to lose. But when a name on disk reads the same, which file it is cannot be told, as its
  // bytes are lost. A name that really holds U+FFFD is found by `lstat`, and compared as any other:
  // git refuses to clear the bit of a path its index does not hold, which is then "cannot tell"
  const unnamed = paths.find((p) => p.includes('�') && !exists(p) && mayStand(workTree, p));
  if (unnamed !== undefined) return { unnamed: join(workTree, unnamed) };
  const present = paths.filter(exists);
  if (present.length === 0) return 0;
  const why = (r: { out: string; err: string }) =>
    r.err.trim().split('\n')[0] || `git printed "${r.out.trim()}"`;
  const dir = mkdtempSync(join(tmpdir(), 'workbrokr-index-'));
  try {
    const env = { GIT_INDEX_FILE: join(dir, 'index') };
    copyFileSync(join(gitDir, 'index'), env.GIT_INDEX_FILE);
    // run at the work tree's top, so the paths read as they are listed
    const base = [
      '-C',
      workTree,
      ...pre,
      '--literal-pathspecs',
      '--git-dir',
      gitDir,
      '--work-tree',
      workTree,
    ];
    // one bit a call: when both flags are given, update-index applies only the last; `--stdin`
    // comes last of its options
    const paths = present.map((p) => `${p}\0`).join('');
    for (const flag of ['--no-skip-worktree', '--no-assume-unchanged']) {
      const clear = git.tryRun([...base, 'update-index', flag, '-z', '--stdin'], env, paths);
      if (clear.code !== 0) return why(clear);
    }
    // every file, as git status compares them, submodules aside (no hidden entry is one)
    const diff = git.tryRun(
      [...base, 'diff', '--no-ext-diff', '--ignore-submodules=all', '--name-only', '-z'],
      env,
    );
    if (diff.code !== 0) return why(diff);
    const hidden = new Set(present);
    return diff.out.split('\0').filter((p) => hidden.has(p)).length;
  } catch (err) {
    return (err as Error).message;
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** The folder a git folder keeps its refs in: its `commondir` when it is a linked worktree's. */
function commonOf(gitDir: string): string {
  const file = join(gitDir, 'commondir');
  return existsSync(file) ? resolve(gitDir, readFileSync(file, 'utf8').trim()) : gitDir;
}

/**
 * The first name in `dir` that is not valid UTF-8, as read (with U+FFFD), when one of its
 * `entries`, read as UTF-8, holds U+FFFD: only then is the folder listed again, as bytes, to tell
 * such a name from one that really holds U+FFFD.
 */
function notUtf8In(dir: string, entries: Dirent[]): string | undefined {
  if (!entries.some((d) => d.name.includes('�'))) return undefined;
  try {
    return readdirSync(dir, { encoding: 'buffer' })
      .find((name) => !isUtf8(name))
      ?.toString();
  } catch (err) {
    throw unreadable(dir, err);
  }
}

/**
 * Every git folder under `<gitDir>/modules`, at any depth: where git keeps a checkout's submodules.
 * One whose name is not valid UTF-8 is refused: read as UTF-8 it is a path no folder has, which
 * would be skipped, and deleted with the registration unjudged.
 */
function moduleRepos(gitDir: string, worktree: string): string[] {
  const found: string[] = [];
  const walk = (dir: string) => {
    if (!existsSync(dir)) return;
    const entries = entriesOf(dir);
    const bad = notUtf8In(dir, entries);
    if (bad !== undefined) {
      const path = join(dir, bad);
      throw new WorkkitError(
        'NAME_NOT_UTF8',
        `${path}, kept in the worktree's registration where git keeps a submodule's repository, has a name that is not valid UTF-8 (U+FFFD stands for its bytes), which workbrokr reads as UTF-8 and cannot look up, so it cannot judge whether that repository holds commits held nowhere else, and it would be deleted with the registration. Check its commits by hand (\`git -C <that folder> --work-tree=. log --branches --not --remotes\` shows those not pushed; \`--work-tree=.\` lets it run when the submodule's folder in the worktree is gone), then remove the worktree with git yourself: \`git worktree remove --force <path>\`, as git removes no worktree holding submodules without it; \`--force\` also skips git's check for uncommitted files, so look at \`git status\` there first`,
        { worktree, path, name: bad },
      );
    }
    for (const d of entries) {
      if (!d.isDirectory()) continue;
      const p = join(dir, d.name);
      if (existsSync(join(p, 'HEAD')) && existsSync(join(p, 'objects'))) {
        found.push(p);
        walk(join(p, 'modules'));
      } else walk(p); // a submodule named a/b is kept at modules/a/b
    }
  };
  walk(join(gitDir, 'modules'));
  return found;
}

/**
 * Commits a repository that is about to be deleted holds and nothing that stays holds: on its
 * HEAD, its branches or its stash, which go with it, and on none of its remote-tracking branches
 * nor any ref of `survivor` (the main checkout's copy of the same submodule, which stays; `work
 * start` clones a worktree's submodules from it, so their remote-tracking branches are its local
 * ones). The reason, when git cannot tell.
 */
function unpushedIn(git: Git, gitDir: string, survivor: string | undefined): number | string {
  const g = (args: string[]) => git.tryRun(['--git-dir', gitDir, ...args]);
  const why = (r: { out: string; err: string }) =>
    r.err.trim().split('\n')[0] || `git printed "${r.out.trim()}"`;
  const count = (revs: string[]): number | string => {
    const r = g(['rev-list', '--count', ...revs]);
    const n = Number(r.out.trim());
    return r.code === 0 && r.out.trim() !== '' && Number.isInteger(n) ? n : why(r);
  };
  const tips = new Set<string>();
  const add = (out: string) => {
    for (const t of out.split('\n')) if (t.trim()) tips.add(t.trim());
  };
  const head = g(['rev-parse', '--verify', '-q', 'HEAD']);
  if (head.code === 0) add(head.out);
  const branches = g(['for-each-ref', '--format=%(objectname)', 'refs/heads']);
  if (branches.code !== 0) return why(branches);
  add(branches.out);
  if (g(['rev-parse', '--verify', '-q', 'refs/stash']).code === 0) {
    const stash = g(['log', '-g', '--format=%H', 'refs/stash']);
    if (stash.code !== 0) return why(stash);
    add(stash.out);
  }
  const unheld: string[] = [];
  for (const t of tips) {
    const n = count([t, '--not', '--remotes']);
    if (typeof n === 'string') return n;
    if (n > 0) unheld.push(t);
  }
  // a commit the survivor lacks, or holds on no ref, makes `for-each-ref --contains` print nothing
  // or fail: either way it is not held there
  const heldThere = unheld.filter(
    (t) =>
      survivor !== undefined &&
      git
        .tryRun(['--git-dir', survivor, 'for-each-ref', '--count=1', '--contains', t])
        .out.trim() !== '',
  );
  const lost = unheld.filter((t) => !heldThere.includes(t));
  return lost.length === 0 ? 0 : count([...lost, '--not', '--remotes', ...heldThere]);
}

/**
 * Refuses submodule work the removal would delete. Git keeps a linked worktree's submodules under
 * its registration (`modules/`), deinitialized ones included, and a submodule's own `.git` folder
 * lives in the worktree's folder: either goes with the worktree, its branches and tags with it, so
 * only what its remote-tracking branches hold is held elsewhere. A submodule kept anywhere else
 * loses nothing. Uncommitted changes in an initialized submodule are `git status`'s, checked after.
 * Returns the `.git` of every initialized submodule, at any depth.
 */
function submoduleChecks(s: Scene, e: Listed, admin: string): Set<string> {
  const dying = new Map<string, { gitDir: string; shown: string }>();
  const initialized = new Set<string>();
  function cannotTell(shown: string, why: string): never {
    throw new WorkkitError(
      'SUBMODULE_UNPUSHED',
      `workbrokr cannot tell whether the submodule ${shown} of ${e.path} holds commits held nowhere else (${why}); fix or push it, or remove the worktree yourself`,
      { worktree: e.path, submodule: shown, error: why },
    );
  }
  const goes = (gitDir: string) => {
    const common = canonical(commonOf(gitDir));
    return within(canonical(admin), common) || within(canonical(e.path), common);
  };
  const walk = (gitDir: string, workTree: string, prefix: string) => {
    const args = ['--git-dir', gitDir, '--work-tree', workTree, 'ls-files', '-v', '--stage', '-z'];
    let out: string;
    if (!prefix) out = s.git.run(args);
    else {
      const r = s.git.tryRun(args);
      if (r.code !== 0) cannotTell(prefix, r.err.trim().split('\n')[0]);
      out = r.out;
    }
    // each record: its tag, a space, then `<mode> <object> <stage>\t<path>`
    const records = out.split('\0').filter((rec) => rec.length > 0);
    const where = prefix ? { submodule: prefix } : {};
    const shownIn = prefix ? `the submodule ${prefix} of ${e.path}` : e.path;
    const hidden = hiddenChanged(s.git, gitDir, workTree, hiddenEntries(records));
    if (typeof hidden === 'object')
      throw new WorkkitError(
        'DIRTY_WORKTREE',
        `${hidden.unnamed}, a file in ${shownIn} that git was told not to look at (skip-worktree or assume-unchanged), has a name that is not valid UTF-8 as git lists it, so workbrokr cannot tell which file on disk it is, nor whether it was edited, nor look it up by name. Rename it to a valid name and commit the rename, then retire again; or remove the worktree by hand`,
        { worktree: e.path, ...where, path: hidden.unnamed },
      );
    if (typeof hidden === 'string')
      throw new WorkkitError(
        'DIRTY_WORKTREE',
        `workbrokr cannot tell whether files git was told not to look at (skip-worktree or assume-unchanged) in ${shownIn} were edited (${hidden}); check them with \`git ls-files -v\`, then retire again`,
        { worktree: e.path, ...where, error: hidden },
      );
    if (hidden > 0)
      throw new WorkkitError(
        'DIRTY_WORKTREE',
        `${shownIn} has ${hidden} edited file${hidden === 1 ? '' : 's'} that git was told not to look at (skip-worktree or assume-unchanged, listed by \`git ls-files -v\` with an S or a lowercase tag), which git status does not show; commit them, or undo the edits, before retiring it`,
        { worktree: e.path, ...where, files: hidden, hidden: true },
      );
    const paths = new Set(
      records
        .filter((rec) => rec.startsWith('160000 ', 2))
        .map((rec) => rec.slice(rec.indexOf('\t') + 1)),
    );
    for (const p of paths) {
      const shown = prefix ? `${prefix}/${p}` : p;
      const folder = join(workTree, p);
      const at = gitDirAt(folder);
      if (at.kind === 'unreadable') cannotTell(shown, at.why);
      if (at.kind === 'none') {
        const files =
          existsSync(folder) && lstatSync(folder).isDirectory() ? entriesOf(folder).length : 0;
        if (files > 0)
          throw new WorkkitError(
            'DIRTY_WORKTREE',
            `${e.path} has files in ${shown}, a submodule folder that is not initialized, which git does not list; move or delete them before retiring it`,
            { worktree: e.path, files, submodule: shown },
          );
        continue;
      }
      initialized.add(join(folder, '.git'));
      if (goes(at.gitDir)) dying.set(canonical(at.gitDir), { gitDir: at.gitDir, shown });
      walk(at.gitDir, folder, shown);
    }
  };
  if (existsSync(e.path)) walk(admin, e.path, '');
  for (const gitDir of moduleRepos(admin, e.path)) {
    const key = canonical(gitDir);
    if (dying.has(key)) continue;
    const shown = relative(join(admin, 'modules'), gitDir)
      .split(sep)
      .join('/')
      .replaceAll('/modules/', '/');
    dying.set(key, { gitDir, shown });
  }
  for (const { gitDir, shown } of dying.values()) {
    // the main checkout keeps its copy of a submodule at the same place under the common folder
    const real = canonical(gitDir);
    const mirror = within(canonical(admin), real)
      ? join(s.common, relative(canonical(admin), real))
      : undefined;
    const survivor = mirror && existsSync(join(mirror, 'HEAD')) ? mirror : undefined;
    const n = unpushedIn(s.git, gitDir, survivor);
    if (typeof n === 'string') cannotTell(shown, n);
    else if (n > 0)
      throw new WorkkitError(
        'SUBMODULE_UNPUSHED',
        `the submodule ${shown} of ${e.path} has ${n} commit${n === 1 ? '' : 's'} (a stash counts) that none of its remote-tracking branches${survivor ? " nor the main checkout's copy of it" : ''} hold, and its repository goes with the worktree; push ${n === 1 ? 'it' : 'them'} first, or fetch there if already pushed`,
        { worktree: e.path, submodule: shown, commits: n },
      );
  }
  return initialized;
}

/** What the first walk of a worktree finds below its root, ignored folders included. */
interface Survey {
  /**
   * The folder of every git repository that is neither the worktree itself nor one of its
   * initialized submodules, as `git status` lists no ignored folder and only an untracked one's
   * top: one with a `.git` file or folder, which the walk goes on into, as a dependency checkout
   * may hold repositories of its own; and a bare one (`bare`), a folder holding `HEAD`, `objects`
   * and `refs`, which it never searches for more, as it never searches a `.git`.
   */
  repos: { dir: string; bare: boolean }[];
  /** Every `.gitignore` file (never one inside a repository's git folder). */
  ignoreFiles: string[];
}

/**
 * Also refuses a folder that holds entries this user cannot delete (an empty one goes by its
 * parent), the root's parent included; it never enters a `.git` or a bare repository to check. And
 * a mount point (a folder on another device than the root: sshfs, NFS, a bind mount from another
 * file system), as the removal would cross into it and delete what is there: inside a `.git`
 * folder or a bare repository too, which it enters for that alone, so a folder there it cannot
 * list is refused as well (`FOLDER_UNREADABLE`).
 */
function survey(root: string, own: Set<string>, deviceOf: (path: string) => bigint): Survey {
  const found: Survey = { repos: [], ignoreFiles: [] };
  deletableIn(dirname(root));
  const device = deviceOf(root);
  const sameDevice = (dir: string) => {
    if (dir !== root && deviceOf(dir) !== device)
      throw new WorkkitError(
        'MOUNT_POINT',
        `${dir} is a mount point inside ${root} (another file system), and retiring the worktree would delete what it holds there; unmount it, then retire again`,
        { worktree: root, path: dir },
      );
  };
  // a name that is not valid UTF-8 reads with U+FFFD in it, a path no file has: a retire cut off
  // part way could not be run again past it, as the rerun looks at every file by its name, so it is
  // refused before anything is marked. Only a folder with a name read so is listed again, as bytes,
  // to tell such a name from one that really holds U+FFFD
  const namesOf = (dir: string): Dirent[] => {
    const entries = entriesOf(dir);
    const bad = notUtf8In(dir, entries);
    if (bad !== undefined)
      throw new WorkkitError(
        'NAME_NOT_UTF8',
        `${dir} holds a name that is not valid UTF-8 (${bad}, as read), which workbrokr reads as UTF-8 and cannot look up: a retire cut off part way could not be run again past it, as the rerun looks at every file by its name. Rename it to a valid name (and commit the rename, if git tracks it), then retire again; or remove the worktree by hand`,
        { worktree: root, path: dir, name: bad },
      );
    return entries;
  };
  // below a `.git` folder or a bare repository, devices only: git judges what they hold
  const devicesBelow = (dir: string) => {
    for (const d of namesOf(dir))
      if (d.isDirectory()) {
        const p = join(dir, d.name);
        sameDevice(p);
        devicesBelow(p);
      }
  };
  const walk = (dir: string) => {
    sameDevice(dir);
    const entries = namesOf(dir);
    if (entries.length > 0) deletableIn(dir);
    const has = (name: string, folder: boolean) =>
      entries.some((d) => d.name === name && d.isDirectory() === folder);
    if (dir !== root && has('HEAD', false) && has('objects', true) && has('refs', true)) {
      found.repos.push({ dir, bare: true });
      devicesBelow(dir);
      return;
    }
    for (const d of entries) {
      const p = join(dir, d.name);
      if (d.name === '.git') {
        if ((d.isFile() || d.isDirectory()) && !own.has(p)) found.repos.push({ dir, bare: false });
        if (d.isDirectory()) {
          sameDevice(p);
          devicesBelow(p);
        }
      } else if (d.isDirectory()) walk(p);
      else if (d.name === '.gitignore' && d.isFile()) found.ignoreFiles.push(p);
    }
  };
  walk(root);
  return found;
}

/**
 * The innermost repository holding `path`, whose ignore rules apply to it: the worktree, or one of
 * its initialized submodules (`own` holds the `.git` of each), with its git folder; or why that
 * cannot be told.
 */
function holderOf(
  e: Listed,
  admin: string,
  own: Set<string>,
  path: string,
): { holder: string; gitDir: string } | string {
  const holders = [...own].map(dirname).filter((h) => within(h, path));
  const holder = holders.sort((a, b) => b.length - a.length)[0];
  if (holder === e.path) return { holder, gitDir: admin };
  const at = gitDirAt(holder);
  if (at.kind === 'repo') return { holder, gitDir: at.gitDir };
  return at.kind === 'unreadable' ? at.why : `${holder} has no .git`;
}

/**
 * The `.gitignore` files the removal deletes in a later pass than everything else (relative to
 * the worktree): each one whose folder is not ignored, so that a cut-off never leaves ignored files
 * without the rules that ignore them, and the rerun's `git status` sees only files taken away. One
 * in an ignored folder goes with that folder, still ignored by the rules above it. When git cannot
 * tell, the file is kept for the later pass, which is always safe.
 */
function deletedLast(
  s: Scene,
  e: Listed,
  admin: string,
  own: Set<string>,
  ignoreFiles: string[],
): string[] {
  const roots = new Set([...own].map(dirname));
  const groups = new Map<string, { gitDir: string; folders: string[] }>();
  for (const folder of new Set(ignoreFiles.map((f) => dirname(f)))) {
    if (roots.has(folder)) continue; // a repository's root is never ignored by it
    const h = holderOf(e, admin, own, folder);
    if (typeof h === 'string') continue;
    const group = groups.get(h.holder) ?? { gitDir: h.gitDir, folders: [] };
    group.folders.push(folder);
    groups.set(h.holder, group);
  }
  const ignored = new Set<string>();
  for (const [holder, { gitDir, folders }] of groups)
    for (let i = 0; i < folders.length; i += 500) {
      const r = s.git.tryRun([
        '-c',
        'core.quotePath=false',
        '--git-dir',
        gitDir,
        '--work-tree',
        holder,
        'check-ignore',
        '--',
        ...folders.slice(i, i + 500),
      ]);
      // it prints the ignored ones as given (0), or none (1); on any other exit none is told
      if (r.code === 0) for (const l of r.out.split('\n')) if (l) ignored.add(l);
    }
  return ignoreFiles.filter((f) => !ignored.has(dirname(f))).map((f) => relative(e.path, f));
}

/**
 * Deletes everything in `folder` but its marker and the files of `keep` (relative to it), entering
 * only the folders on the way to a kept file; everything else goes whole, by `removeEntry`.
 */
function removeAllBut(folder: string, keep: string[], removeEntry: (path: string) => void): void {
  const kept = new Set(keep);
  const onTheWay = new Set<string>();
  for (const f of keep) for (let d = dirname(f); d !== '.'; d = dirname(d)) onTheWay.add(d);
  const pass = (rel: string) => {
    for (const d of entriesOf(rel ? join(folder, rel) : folder)) {
      const r = rel ? join(rel, d.name) : d.name;
      if (r === MARKER || kept.has(r)) continue;
      if (d.isDirectory() && onTheWay.has(r)) pass(r);
      else removeEntry(join(folder, r));
    }
  };
  pass('');
}

/**
 * Before every git call on a repository found inside the worktree, whose config no git command
 * wrote for this one: `core.fsmonitor` may name a command, which `git status` runs to refresh the
 * index (git-config(1)); `-c` overrides every config file (git(1)).
 */
const NESTED = ['-c', 'core.fsmonitor=false'];

const NETWORK_SCHEMES = new Set([
  'http',
  'https',
  'ssh',
  'git',
  'ftp',
  'ftps',
  'git+ssh',
  'ssh+git',
]);

/**
 * Where a remote URL fetches from, read as git reads it: the network (a URL with a network scheme,
 * or `host:path` as scp writes it), a local path (`file:///…`, or a path: no `:`, or a `/` before
 * the first, relative ones from `base`), or somewhere workbrokr cannot place (a remote helper's
 * `x::`, any other scheme).
 */
function sourceOf(url: string, base: string): 'network' | 'unknown' | { local: string } {
  if (/^[A-Za-z][A-Za-z0-9+.-]*::/.test(url)) return 'unknown';
  const scheme = /^([A-Za-z][A-Za-z0-9+.-]*):\/\//.exec(url);
  if (scheme) {
    const name = scheme[1].toLowerCase();
    if (name === 'file')
      return url.startsWith('file:///') ? { local: url.slice('file://'.length) } : 'unknown';
    return NETWORK_SCHEMES.has(name) ? 'network' : 'unknown';
  }
  const colon = url.indexOf(':');
  const slash = url.indexOf('/');
  if (colon < 0 || (slash >= 0 && slash < colon)) return { local: resolve(base, url) };
  return colon === 0 ? 'unknown' : 'network';
}

/**
 * Whether a bare repository with no fetch refspec (the caller checks) is a cache, whose branches
 * retire counts as its remote's copies, so as held: the exact shape `git clone --bare` leaves.
 * It has no linked worktrees and no `core.worktree`, and remotes with a URL, none a mirror (with no
 * fetch refspec, a mirror is pushed to, never fetched from); each URL is on the network, or a
 * repository outside the worktree whose refs hold every one of `tips`. Not a cache: a bare clone
 * with worktrees, a clone's `.git` made bare (it keeps its refspec), a push mirror, a copy of a
 * repository that is gone or lacks its commits, a push target filled from one. The reason, when
 * workbrokr cannot tell.
 */
function isCache(git: Git, dir: string, tips: string[], worktree: string): boolean | string {
  try {
    if (readdirSync(join(dir, 'worktrees')).length > 0) return false;
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code !== 'ENOENT' && code !== 'ENOTDIR') return (err as Error).message;
  }
  const r = git.tryRun([
    ...NESTED,
    '--git-dir',
    dir,
    'config',
    '--get-regexp',
    '^(core\\.worktree|remote\\..*\\.(url|mirror))$',
  ]);
  if (r.code === 1) return false; // none configured: no remote
  if (r.code !== 0) return r.err.trim().split('\n')[0] || `git printed "${r.out.trim()}"`;
  const urls: string[] = [];
  for (const line of r.out.split('\n').filter((l) => l.length > 0)) {
    const space = line.indexOf(' ');
    const key = space < 0 ? line : line.slice(0, space);
    const value = space < 0 ? '' : line.slice(space + 1);
    if (key === 'core.worktree') return false;
    if (key.endsWith('.mirror')) {
      // anything but a plain false counts, as a value-less key is true
      if (space < 0 || !/^(false|no|off|0)$/i.test(value.trim())) return false;
    } else urls.push(value);
  }
  if (urls.length === 0) return false;
  const top = spelled(worktree);
  return urls.every((url) => {
    const from = sourceOf(url, dir);
    if (typeof from === 'string') return from === 'network';
    // a copy inside the worktree goes with it: compared as the file system spells both, as a URL
    // keeps a path as it was typed
    const real = spelled(from.local);
    if (real === top || real.startsWith(top + sep)) return false;
    const at = gitDirAt(from.local);
    const gitDir = at.kind === 'repo' ? at.gitDir : at.kind === 'none' ? from.local : undefined;
    // a commit it lacks, or holds on no ref, makes `for-each-ref --contains` print nothing or
    // fail, as does a path that is gone
    return (
      gitDir !== undefined &&
      tips.every(
        (t) =>
          git
            .tryRun([...NESTED, '--git-dir', gitDir, 'for-each-ref', '--count=1', '--contains', t])
            .out.trim() !== '',
      )
    );
  });
}

/**
 * Refuses a repository inside the worktree whose work the removal would delete. One in an ignored
 * folder (a clone, a shallow clone of one tag, a repository fetched into the folder, or a bare
 * mirror) is judged like a submodule: refused only for a change to its tracked files (a bare one
 * has none), a stash, a commit on a local branch that none of its remote-tracking branches hold,
 * or one on its HEAD that neither they nor a tag hold (so a checkout detached at a tag goes with
 * the worktree; a tag holds no local branch's commits, as a local tag goes with the repository);
 * its untracked files are not work, as the folder is ignored. Remote-tracking means what a fetch
 * writes: `refs/remotes`, and
 * every ref a configured fetch refspec's destination matches, so a mirror's `+refs/*:refs/*` holds
 * all its branches. A bare one in the exact shape `git clone --bare` leaves is a cache, whose
 * branches count as held (see `isCache`; a clone's `.git` kept under another name has the same
 * shape and is not bare). Any other is refused outright, and so is one that cannot be read. Not a
 * nested repository: a bare-shaped folder whose `HEAD` its holder tracks (a repository committed
 * as test data), which `git status` judges. A worktree of this repository found there (moved in
 * without `git worktree repair`, or listed in another spelling) is refused as WORKTREE_INVALID.
 * Every git call on one runs with `core.fsmonitor` off: its config may name a command, which
 * `git status` would run. `own`: the `.git` of the worktree and of each initialized submodule.
 */
function nestedChecks(
  s: Scene,
  e: Listed,
  admin: string,
  own: Set<string>,
  found: Survey['repos'],
): void {
  if (found.length === 0) return;
  const firstLine = (r: { out: string; err: string }) =>
    r.err.trim().split('\n')[0] || `git printed "${r.out.trim()}"`;
  function refuse(path: string, held: string, fix: string, more: Record<string, unknown>): never {
    throw new WorkkitError(
      'NESTED_REPOSITORY',
      `${path} is a git repository in an ignored folder of ${e.path} with ${held}, which would be deleted with it; ${fix}, or move it out or delete it yourself, before retiring the worktree`,
      { worktree: e.path, path, ...more },
    );
  }
  function cannotTell(path: string, why: string): never {
    throw new WorkkitError(
      'NESTED_REPOSITORY',
      `workbrokr cannot tell whether ${path}, a git repository inside ${e.path}, holds work of its own (${why}); fix it, or move it out or delete it yourself, before retiring the worktree`,
      { worktree: e.path, path, error: why },
    );
  }
  // a bare-shaped folder whose HEAD its holder tracks is tracked content, judged by git status, as
  // long as nothing under it is ignored: a status lists no ignored file, and a push into a real
  // bare repository whose refs and objects are ignored changes nothing it lists. What is ignored
  // in one, as `ls-files` lists it (a folder whole), is kept for the refusal
  const ignoredIn = new Map<string, { holder: string; entries: string[] }>();
  const tracked = (dir: string): boolean => {
    const h = holderOf(e, admin, own, dir);
    if (typeof h === 'string') return false;
    const ls = (args: string[]) =>
      s.git.tryRun([
        '-C',
        h.holder,
        '--literal-pathspecs',
        '--git-dir',
        h.gitDir,
        '--work-tree',
        h.holder,
        'ls-files',
        '-z',
        ...args,
      ]);
    const head = ls(['--', relative(h.holder, join(dir, 'HEAD'))]);
    if (head.code !== 0 || head.out.length === 0) return false;
    const ignored = ls([
      '--others',
      '--ignored',
      '--exclude-standard',
      '--directory',
      '--',
      relative(h.holder, dir),
    ]);
    if (ignored.code !== 0) return false;
    const entries = ignored.out
      .split('\0')
      .filter((p) => p.length > 0)
      .map((p) => join(h.holder, p));
    if (entries.length > 0) ignoredIn.set(dir, { holder: h.holder, entries });
    return entries.length === 0;
  };
  const repos = found.filter(({ dir, bare }) => !(bare && tracked(dir)));
  // a worktree of this repository is no dependency checkout: its own status lists its untracked
  // files, and its registration holds its HEAD and its index. Its git folder is a registration
  // itself; one deeper is a worktree's submodule (`worktrees/<name>/modules/<sub>`), whose folder
  // a checkout of a branch without it leaves behind, judged below
  const registrations = canonical(join(s.common, 'worktrees'));
  for (const { dir, bare } of repos) {
    const at = bare ? undefined : gitDirAt(dir);
    if (at?.kind === 'repo' && dirname(canonical(at.gitDir)) === registrations)
      throw new WorkkitError(
        'WORKTREE_INVALID',
        `${e.path} holds ${dir}, a worktree of this repository that git lists at another path (moved in without \`git worktree repair\`, or spelled otherwise); move it out, or repair it and retire it first`,
        { worktree: e.path, holds: dir },
      );
  }
  // judged by the ignore rules of the innermost repository holding it: the worktree, or a submodule
  const ignored = (dir: string): boolean | string => {
    const h = holderOf(e, admin, own, dir);
    if (typeof h === 'string') return h;
    const r = s.git.tryRun([
      '--git-dir',
      h.gitDir,
      '--work-tree',
      h.holder,
      'check-ignore',
      '-q',
      '--',
      dir,
    ]);
    return r.code === 0 ? true : r.code === 1 ? false : firstLine(r);
  };
  const judged = repos.map(({ dir, bare }) => ({ dir, bare, ignored: ignored(dir) }));
  for (const { dir, ignored } of judged) {
    if (typeof ignored === 'string') cannotTell(dir, ignored);
    const held = ignoredIn.get(dir);
    if (!ignored && held) {
      // the entries stay when its commits are pushed, and its tracked HEAD goes when it is moved
      const { holder, entries } = held;
      const more = entries.length - 1;
      // each path quoted for a POSIX shell, a `'` in it closed, escaped and reopened
      const quoted = (p: string) => `'${p.replaceAll("'", `'\\''`)}'`;
      const clean = `git -C ${quoted(holder)} clean -ndX -- ${quoted(relative(holder, dir))}`;
      throw new WorkkitError(
        'NESTED_REPOSITORY',
        `${dir} is a git repository inside ${e.path} whose HEAD is tracked, but it holds ignored entries, which git status cannot judge: ${entries[0]}${more > 0 ? ` and ${more} more` : ''}. Only deleting them clears this refusal; pushing its commits elsewhere or moving the repository out does not, as the entries stay, or its tracked HEAD goes with it. If they are the repository's own refs and objects, they may hold its only copy of a commit: push it elsewhere first. Then \`${clean}\` lists them, and \`-fdX\` in place of \`-ndX\` deletes them; then retire again`,
        { worktree: e.path, path: dir, ignored: entries[0], more },
      );
    }
    if (!ignored)
      throw new WorkkitError(
        'NESTED_REPOSITORY',
        `${dir} is a git repository inside ${e.path}, outside any ignored folder, that is neither the worktree nor one of its submodules, so its work may be held nowhere else; move it out, or delete it yourself, before retiring the worktree`,
        { worktree: e.path, path: dir },
      );
  }
  for (const { dir, bare } of judged) {
    const at: GitAt = bare ? { kind: 'repo', gitDir: dir } : gitDirAt(dir);
    if (at.kind !== 'repo') cannotTell(dir, at.kind === 'unreadable' ? at.why : 'its .git is gone');
    const g = (args: string[]) => s.git.tryRun([...NESTED, '--git-dir', at.gitDir, ...args]);
    // found by its shape: git must be able to read it, and says whether it is truly bare (a clone's
    // `.git` kept under another name is not, and keeps its own branches)
    let isBare = false;
    if (bare) {
      // no work tree, so no change to compare
      const r = g(['rev-parse', '--is-bare-repository']);
      if (r.code !== 0) cannotTell(dir, firstLine(r));
      isBare = r.out.trim() === 'true';
    } else {
      const status = s.git.tryRun([
        ...NESTED,
        '--no-optional-locks',
        '--git-dir',
        at.gitDir,
        '--work-tree',
        dir,
        'status',
        '--porcelain',
        '--untracked-files=no',
      ]);
      if (status.code !== 0) cannotTell(dir, firstLine(status));
      const files = status.out.split('\n').filter((l) => l.length > 0).length;
      if (files > 0)
        refuse(
          dir,
          `${files} uncommitted change${files === 1 ? '' : 's'} to its tracked files`,
          'commit and push them',
          { files },
        );
      // and the edits git status does not show: files it was told not to look at
      const listed = g(['ls-files', '-v', '--stage', '-z']);
      if (listed.code !== 0) cannotTell(dir, firstLine(listed));
      const records = listed.out.split('\0').filter((rec) => rec.length > 0);
      const hidden = hiddenChanged(s.git, at.gitDir, dir, hiddenEntries(records), NESTED);
      if (typeof hidden === 'object')
        cannotTell(
          dir,
          `${hidden.unnamed}, a file git was told not to look at, has a name that is not valid UTF-8, so which file on disk it is cannot be told: rename it to a valid name and commit that`,
        );
      if (typeof hidden === 'string') cannotTell(dir, hidden);
      if (hidden > 0)
        refuse(
          dir,
          `${hidden} edited file${hidden === 1 ? '' : 's'} git was told not to look at (skip-worktree or assume-unchanged), which git status does not show`,
          'commit and push them, or undo the edits',
          { files: hidden, hidden: true },
        );
    }
    if (g(['rev-parse', '--verify', '-q', 'refs/stash']).code === 0)
      refuse(dir, 'a stash', 'apply or drop it', { stash: true });
    const head = g(['rev-parse', '--verify', '-q', 'HEAD']);
    const headTip = head.code === 0 ? head.out.trim() : undefined;
    const branches = g(['for-each-ref', '--format=%(objectname)', 'refs/heads']);
    if (branches.code !== 0) cannotTell(dir, firstLine(branches));
    const branchTips = [...new Set(branches.out.split('\n').filter((t) => t.trim()))];
    const tips = [...new Set([...(headTip ? [headTip] : []), ...branchTips])];
    if (tips.length === 0) continue; // no commit at all: nothing to lose
    // what a fetch writes: `+refs/*:refs/*` (a mirror) gives `--glob=refs/*`; a destination with no
    // `*` names one ref, under refs/remotes as a rule, and is left out, which can only refuse more
    const refspecs = g(['config', '--get-regexp', '^remote\\..*\\.fetch$']);
    if (refspecs.code > 1) cannotTell(dir, firstLine(refspecs)); // 1: none configured
    const fetched = refspecs.out
      .split('\n')
      .map((l) => l.slice(l.indexOf(' ') + 1).replace(/^\+/, ''))
      .filter((v) => !v.startsWith('^') && v.includes(':'))
      .map((v) => v.slice(v.indexOf(':') + 1))
      .filter((dst) => dst.includes('*'))
      .map((dst) => `--glob=${dst}`);
    // a cache, in the exact shape `git clone --bare` leaves: its branches are
    // its remote's copies. A bare one of any other shape is judged strictly
    if (isBare && refspecs.code === 1) {
      const cache = isCache(s.git, dir, tips, e.path);
      if (typeof cache === 'string') cannotTell(dir, cache);
      if (cache) fetched.push('--branches');
    }
    const count = (revs: string[]): number => {
      const r = g(['rev-list', '--count', ...revs]);
      const n = Number(r.out.trim());
      if (r.code !== 0 || r.out.trim() === '' || !Number.isInteger(n))
        cannotTell(dir, firstLine(r));
      return n;
    };
    // a tag holds HEAD's commits, never a local branch's: what HEAD holds beyond its branches is
    // counted once, so the two counts add up to the commits lost
    const onBranches =
      branchTips.length > 0 ? count([...branchTips, '--not', '--remotes', ...fetched]) : 0;
    const onHead = headTip
      ? count([headTip, '--not', '--remotes', '--tags', '--branches', ...fetched])
      : 0;
    const n = onBranches + onHead;
    if (n > 0)
      refuse(
        dir,
        `${n} commit${n === 1 ? '' : 's'} on its local branches that none of its remote-tracking branches or fetched refs hold, or on its HEAD that no tag holds either`,
        `push ${n === 1 ? 'it' : 'them'}`,
        { commits: n },
      );
  }
}

/**
 * Whether a folder's only changes are files taken away, as a cut-off removal leaves it: deleted
 * files, and submodules whose own changes are only that, at any depth.
 */
function onlyTakenAway(git: Git, gitDir: string, workTree: string, top: boolean): boolean {
  const r = git.tryRun([
    '--no-optional-locks',
    '--git-dir',
    gitDir,
    '--work-tree',
    workTree,
    'status',
    '--porcelain=v2',
    '-z',
    '--untracked-files=normal',
    '--ignore-submodules=none',
  ]);
  if (r.code !== 0) return false;
  return r.out
    .split('\0')
    .filter((rec) => rec.length > 0)
    .every((rec) => {
      if (rec.startsWith('1 .D ') || (top && rec === `? ${MARKER}`)) return true;
      // a submodule with files changed in it: no new commit, nothing untracked
      const sub = /^1 \.M S\.M\. (?:\S+ ){5}(.+)$/s.exec(rec);
      if (!sub) return false;
      const folder = join(workTree, sub[1]);
      const at = gitDirAt(folder);
      return at.kind === 'repo' && onlyTakenAway(git, at.gitDir, folder, false);
    });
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
  /** The `.gitignore` files deleted in a later pass, relative to `path` (absent in older marks). */
  last?: string[];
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

/**
 * What stands at a mark's path. Ours: nothing, a folder whose marker holds its token, or, with a
 * mark, an empty folder, which a plain rmdir removes without anything in it.
 */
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
  if (entriesOf(path).length === 0) return 'empty';
  return markerIn(path) === token ? 'marked' : 'other';
}

const notMarked = (folder: string) =>
  new WorkkitError(
    'FOLDER_NOT_MARKED',
    `${folder} is not provably the folder a cut-off \`work retire\` was deleting: it holds no ${MARKER} with that removal's token, so it is kept. Move it away or delete it yourself, then retire again to finish the removal`,
    { folder },
  );

/**
 * An error the removal met after the mark: a WorkkitError, or one without an errno (a test's
 * cut-off), as it is; else REMOVAL_FAILED, naming what could not be deleted. The folder is still
 * marked (or empty, when its rmdir failed), so a rerun finishes once that is fixed.
 */
function removalFailed(worktree: string, err: unknown): unknown {
  const e = err as NodeJS.ErrnoException;
  if (err instanceof WorkkitError || typeof e?.code !== 'string') return err;
  const path = e.path ?? worktree;
  return new WorkkitError(
    'REMOVAL_FAILED',
    `retiring ${worktree} stopped part way: ${path} could not be deleted (${e.code}); the folder is still marked as being retired, so once that is fixed a rerun finishes the removal`,
    { worktree, path, errno: e.code },
  );
}

/**
 * The first regular file below a marked folder, its marker aside, modified after the marker was
 * written (right after the mark, and on the folder's own file system). Only the mtime is compared:
 * folders' times change with the removal's own deletions, and a file's ctime changes whenever
 * another hard link to it is deleted, here or in another worktree (a file hard-linked from a store
 * other worktrees share, or between two folders of build output). So
 * a file moved or copied in with its old mtime is not seen. Before it deletes more, the rerun also
 * refuses a folder it cannot delete from, as the first walk does (`deletableIn`): one that holds
 * entries, and the folder's parent; and a mount point made since (`deviceOf`), whose files keep
 * their own times.
 */
function changedAfterMarker(
  folder: string,
  deviceOf: (path: string) => bigint,
): string | undefined {
  const marker = join(folder, MARKER);
  const since = statIn(folder, marker).mtimeNs;
  deletableIn(dirname(folder));
  const device = deviceOf(folder);
  const walk = (dir: string): string | undefined => {
    if (dir !== folder && deviceOf(dir) !== device)
      throw new WorkkitError(
        'MOUNT_POINT',
        `${dir} is a mount point inside ${folder} (another file system), mounted since a cut-off \`work retire\` marked the folder, and finishing the removal would delete what it holds there; unmount it, then retire again`,
        { worktree: folder, path: dir },
      );
    const entries = entriesOf(dir);
    if (entries.length > 0) deletableIn(dir);
    for (const d of entries) {
      const p = join(dir, d.name);
      if (d.isDirectory()) {
        const found = walk(p);
        if (found) return found;
      } else if (d.isFile() && p !== marker && statIn(dir, p).mtimeNs > since) return p;
    }
    return undefined;
  };
  return walk(folder);
}

/**
 * A marked folder a rerun is about to finish: refused when a file in it changed after the marker,
 * which `git status` may not see (an ignored file, one in a submodule folder whose `.git` the
 * cut-off took, or any after a prune). Retire writes nothing in the folder after the mark but the
 * marker.
 */
function unchangedSinceMarker(
  folder: string,
  deviceOf: (path: string) => bigint,
): 'live' | WorkkitError {
  const file = changedAfterMarker(folder, deviceOf);
  if (!file) return 'live';
  return new WorkkitError(
    'FOLDER_CHANGED',
    `${folder} holds ${file}, changed after a cut-off \`work retire\` marked the folder for deletion, so it is kept: git status cannot see every new file there. Move it away or delete it yourself, then retire again to finish the removal`,
    { folder, file },
  );
}

const TOKEN_FILE = 'workbrokr-retiring';
const marksDir = (common: string) => join(common, 'workbrokr', 'retiring');
/**
 * The token a registration holds: undefined only when it or its token file is not there. One it
 * cannot read for want of permission (EACCES, EPERM) is FOLDER_UNREADABLE, naming what is at
 * fault: the folder of registrations or the registration, which cannot be searched (git 2.54 and
 * 2.56.1 were seen to list such a registration nowhere, which would read as after a prune), or
 * else the token file, which cannot be read. Any other error is thrown as it is (INTERNAL, exit
 * 1), which stops the retire there.
 */
const readToken = (admin: string) => {
  const file = join(admin, TOKEN_FILE);
  try {
    return readFileSync(file, 'utf8').trim();
  } catch (err) {
    const code = (err as NodeJS.ErrnoException).code;
    if (code === 'ENOENT' || code === 'ENOTDIR') return undefined;
    if (code !== 'EACCES' && code !== 'EPERM') throw err;
    const searchable = (dir: string) => {
      try {
        accessSync(dir, constants.X_OK);
        return true;
      } catch {
        return false;
      }
    };
    const folder = [dirname(admin), admin].find((dir) => !searchable(dir));
    const why = `so workbrokr cannot tell whether the registration ${admin} still holds the mark of this removal`;
    if (folder)
      throw new WorkkitError(
        'FOLDER_UNREADABLE',
        `${folder} cannot be searched, ${why}; make it searchable, then retire again`,
        { path: folder },
      );
    throw new WorkkitError(
      'FOLDER_UNREADABLE',
      `${file} cannot be read, ${why}; make it readable, then retire again`,
      { path: file },
    );
  }
};

function allMarks(common: string): { file: string; mark: Mark }[] {
  const dir = marksDir(common);
  if (!existsSync(dir)) return [];
  const found: { file: string; mark: Mark }[] = [];
  for (const f of readdirSync(dir).filter((n) => n.endsWith('.json'))) {
    try {
      const mark = JSON.parse(readFileSync(join(dir, f), 'utf8')) as Mark;
      if (mark.version === 1) found.push({ file: join(dir, f), mark });
    } catch {
      // an unreadable mark is no mark: the full checks run
    }
  }
  return found;
}

const marksFor = (common: string, real: string) =>
  allMarks(common).filter(({ mark }) => canonical(mark.path) === real);

/**
 * Writes the mark's token into its registration, then the mark. First it drops every mark that
 * names the registration with the token it holds now, which is being replaced: one left at a moved
 * worktree's old path would read as a cut-off there once the registration is gone, and delete the
 * branch by its own decision. A mark of an earlier registration of the same name (pruned, its folder
 * half deleted) holds another token, and is kept for the rerun that finishes it.
 */
function writeMark(common: string, mark: Mark): string {
  const registration = join(common, 'worktrees', mark.name);
  const held = readToken(registration);
  if (held)
    for (const { file, mark: other } of allMarks(common))
      if (other.name === mark.name && other.token === held) rmSync(file, { force: true });
  writeFileSync(join(registration, TOKEN_FILE), `${mark.token}\n`);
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
  deviceOf: (path: string) => bigint;
}

/**
 * `live`: the removal to finish. `stale`: the mark is dropped and the full checks run. A refusal:
 * what stands at the path is not provably the removal's own, or holds new work; the mark is kept
 * for the rerun that finishes once the folder is moved.
 */
function judge(s: Scene, m: Mark): 'live' | 'stale' | WorkkitError {
  try {
    return judgeMark(s, m);
  } catch (err) {
    // a folder it cannot read, or delete from, or a mount point, is refused like a changed one,
    // its mark kept for the rerun that can
    if (
      err instanceof WorkkitError &&
      (err.code === 'FOLDER_UNREADABLE' ||
        err.code === 'FOLDER_UNWRITABLE' ||
        err.code === 'MOUNT_POINT')
    )
      return err;
    throw err;
  }
}

function judgeMark(s: Scene, m: Mark): 'live' | 'stale' | WorkkitError {
  const found = foundAt(m.path, m.token);
  if (!s.entry) {
    // a registration that still holds the token lives on at another path (`git worktree move`,
    // or `mv` and `git worktree repair`): the worktree moved away, and nothing here is the
    // removal's to finish. A cut-off leaves the path listed, and a prune takes the registration.
    // One without its `gitdir` (a hand edit, or a removal that stopped part way), which git 2.54
    // and 2.56.1 were seen to list nowhere, cannot show that it still names this path: stale too,
    // its branch kept, until `git worktree prune` removes it
    const registration = join(s.common, 'worktrees', m.name);
    if (readToken(registration) === m.token) return 'stale';
    // git no longer knows the path (`git worktree prune` ran): only the marked folder, without a
    // `.git` of its own, is finished, or an empty one, as the removal leaves between its marker
    // and the folder
    if (found === 'gone' || found === 'empty') return 'live';
    if (found !== 'marked') return notMarked(m.path);
    if (existsSync(join(m.path, '.git'))) return 'stale';
    // `git status` cannot run without the registration: a file's time is what is left to judge
    return unchangedSinceMarker(m.path, s.deviceOf);
  }
  const admin = join(s.common, 'worktrees', m.name);
  // a new worktree made at the path has a registration of another name, or without the token
  if (registrationOf(s.common, s.entry.real) !== m.name || readToken(admin) !== m.token)
    return 'stale';
  // the marker comes before any deletion: a full folder without it was never touched
  if (found === 'other' || s.entry.head !== m.head) return 'stale';
  // a root `.git` that is not the registration's (another repository's, moved in with its older
  // times, which the walk below would not see), judged by the full checks; a missing one is what a
  // cut-off leaves
  if (foreignGit(m.path, admin)) return 'stale';
  // an empty folder is what the removal leaves between its marker and the folder
  if (found === 'gone' || found === 'empty') return 'live';
  // a cut-off removal only takes files away; anything changed, added or untracked is new work
  if (!onlyTakenAway(s.git, admin, m.path, true)) return 'stale';
  // and what git status does not list is judged by its time
  return unchangedSinceMarker(m.path, s.deviceOf);
}

const isOpen = (e: Effort) => e.state === 'starting' || e.state === 'active';

/** Never deleted, whatever a worktree had checked out. */
const BASE_BRANCHES = ['main', 'master', 'develop', 'trunk'];

/**
 * Why `branch` is not the worktree's own to delete: a base branch, or checked out in another
 * worktree. Undefined when it is only the worktree's own.
 */
function baseBranch(
  s: Scene,
  branch: string,
  manifest: Manifest | undefined,
  self: string,
): string | undefined {
  if (BASE_BRANCHES.includes(branch)) return 'which is a base branch';
  const head = s.git.tryRun(['symbolic-ref', '-q', '--short', 'refs/remotes/origin/HEAD']);
  if (head.code === 0 && head.out.trim() === `origin/${branch}`)
    return "which is origin's default branch";
  if (manifest?.baseBranch === branch) return "which is the manifest's base branch";
  if (manifest?.protectedBranches.includes(branch)) return 'which the manifest protects';
  const other = s.entries.find((x) => x.real !== self && x.branch === branch);
  if (other) return `which is checked out in ${other.path}`;
  // a bare main repository is listed with no branch, though its HEAD names one
  const main = s.git.tryRun(['--git-dir', s.common, 'symbolic-ref', '-q', '--short', 'HEAD']);
  return main.code === 0 && main.out.trim() === branch
    ? "which is the main repository's HEAD branch"
    : undefined;
}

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
  // lstat's `dev`. No test reaches this default: only a real mount would show it, and a test may
  // not mount; the tests give their own (`deviceOf`)
  const deviceOf = o.deviceOf ?? ((p: string) => statIn(dirname(p), p).dev);
  const s: Scene = { git, common, entries, entry, deviceOf };

  let live: Mark | undefined;
  let liveFile = '';
  let refusal: WorkkitError | undefined;
  // a registration that holds a dropped mark's token without its `gitdir`, which git 2.54 and
  // 2.56.1 were seen to list nowhere
  let lostGitdir: Mark | undefined;
  for (const { file, mark } of marksFor(common, target)) {
    const verdict = live ? 'stale' : judge(s, mark);
    if (verdict === 'live') {
      live = mark;
      liveFile = file;
    } else if (verdict === 'stale') {
      const registration = join(common, 'worktrees', mark.name);
      if (
        !entry &&
        readToken(registration) === mark.token &&
        !existsSync(join(registration, 'gitdir'))
      )
        lostGitdir ??= mark;
      if (markerIn(mark.path) === mark.token) rmSync(join(mark.path, MARKER), { force: true });
      rmSync(file, { force: true });
    } else refusal ??= verdict; // its mark kept for the rerun that finishes once the folder is moved
  }
  if (!live && refusal) throw refusal;

  if (!live && !entry && lostGitdir) {
    const { branch } = lostGitdir;
    const registration = join(common, 'worktrees', lostGitdir.name);
    // the marker went with the mark: what a cut-off part way left of the folder is no one's now
    const left = existsSync(lostGitdir.path)
      ? `, so what is left of the folder at ${lostGitdir.path} is no longer marked: move it or delete it yourself`
      : '';
    const theBranch = lostGitdir.deleteBranch
      ? `the branch ${branch} is now yours to delete, as the mark would have (\`git branch -d ${branch}\`)`
      : `the branch ${branch} is kept, as the mark decided`;
    throw new WorkkitError(
      'WORKTREE_INVALID',
      `${o.path} is not listed by git: its registration ${registration} holds the mark of a cut-off \`work retire\` but has lost its \`gitdir\` file, so workbrokr cannot tell that it still names this path; run \`git worktree prune\` to remove the registration. The mark is dropped${left}; ${theBranch}`,
      { path: target, registration, branch },
    );
  }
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
    // a branch never deleted keeps its commits, as --keep-branch does
    const stays = e.branch ? baseBranch(s, e.branch, o.manifest, target) : undefined;
    const { name, last } = checks(s, e, Boolean(o.keepBranch) || stays !== undefined);
    const head = e.head as string;
    const branch = e.branch as string;
    const deleteBranch = !o.keepBranch && !stays && unheldCount(git, branch, head) === 0;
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
    mark = { version: 1, token, name, path: e.path, head, branch, deleteBranch, archived, last };
    markFile = writeMark(common, mark);
    // after the mark: a cut-off between the two leaves an untouched folder, checked in full again
    if (folder) writeFileSync(join(e.path, MARKER), `${token}\n`);
  }

  if (records.length > 0)
    Registry.open(home).removeEfforts((e) => !isOpen(e) && canonical(e.worktree) === target);

  const found = foundAt(mark.path, mark.token);
  const removeFolder = o.removeFolder ?? rmdirSync;
  const notEmpty = (err: unknown) => {
    const code = (err as NodeJS.ErrnoException).code;
    return code === 'ENOTEMPTY' || code === 'EEXIST';
  };
  if (found === 'marked') {
    const removeEntry =
      o.removeEntry ?? ((p: string) => rmSync(p, { recursive: true, force: true }));
    const last = mark.last ?? [];
    const marker = join(mark.path, MARKER);
    let markerTimes: Stats | undefined;
    try {
      // in passes, so a cut-off anywhere leaves what is ignored still ignored, and a rerun's
      // status sees only files taken away: everything but the marker and the ignore files...
      removeAllBut(mark.path, last, removeEntry);
      // ...then the ignore files, deepest first, as each ignores only what lies below it
      const depth = (f: string) => f.split(sep).length;
      for (const f of [...last].sort((a, b) => depth(b) - depth(a)))
        if (existsSync(join(mark.path, f))) removeEntry(join(mark.path, f));
      removeAllBut(mark.path, [], removeEntry); // the folders that held them
      // and the marker last: until the folder is empty it proves itself ours
      markerTimes = lstatSync(marker);
      rmSync(marker);
      removeFolder(mark.path);
    } catch (err) {
      if (!markerTimes || !notEmpty(err)) throw removalFailed(mark.path, err);
      // a file arrived after the last pass (a watcher, a dev server): the marker goes back as it
      // was, so a rerun still knows the folder and judges what arrived by its time
      writeFileSync(marker, `${mark.token}\n`);
      // never later than it was: a stat's Date is rounded to the millisecond, up as often as down,
      // and a file written in between would read as older than the marker
      const before = new Date(Math.floor(markerTimes.mtimeMs) - 1);
      utimesSync(marker, before, before);
      const file = entriesOf(mark.path).find((d) => d.name !== MARKER);
      const path = file ? join(mark.path, file.name) : mark.path;
      throw new WorkkitError(
        'FOLDER_CHANGED',
        `${mark.path} gained ${path} while its last files were being deleted, so it is kept, still marked: move that away or delete it yourself, then retire again to finish the removal`,
        { folder: mark.path, file: path },
      );
    }
  } else if (found === 'empty') {
    // a plain rmdir, which removes nothing inside: whatever arrived since is refused, not deleted
    try {
      removeFolder(mark.path);
    } catch (err) {
      if (notEmpty(err)) throw notMarked(mark.path);
      throw removalFailed(mark.path, err);
    }
  } else if (found !== 'gone') throw notMarked(mark.path); // taken since the checks: the mark stays
  const admin = join(common, 'worktrees', mark.name);
  if (readToken(admin) === mark.token) {
    // with the folder gone, git drops only the registration. git 2.54 and 2.56.1 were seen to find
    // what to remove by its path, removing with --force a folder made there whose `.git` names a
    // registration, or another registration naming the path when git reads it first (in the order
    // the file system lists `worktrees` in, hashed on APFS and ext4, not by path). So the guards
    // come first: the registration still names this path (its `gitdir` there and naming it), is
    // not locked, and nothing stands at the path again; each can change while the folder is
    // deleted, and the token moves with the registration. Those gits remove such a registration
    // themselves; one an older git keeps is removed by hand. git's documentation (git-worktree(1),
    // the release notes) does not say since which version, and this command needs 2.31 or later
    // (`rev-parse --path-format`). So no test reaches the removal by hand; its refusals are tested:
    // a lock, a repair, a lost `gitdir`, a folder made again and another registration removed,
    // each while the folder is deleted, with the retire after each, and a lock and a repair as git
    // starts, which git then refuses
    const kept = (why: string, then: string) =>
      new WorkkitError(
        'WORKTREE_INVALID',
        `${why}, so the registration ${admin}, which holds the mark of this removal, is kept with its branch; ${then}`,
        { worktree: mark.path, registration: admin },
      );
    const stands = () => {
      try {
        lstatSync(mark.path);
        return true;
      } catch {
        return false;
      }
    };
    // a retire after it, with the path still taken, drops the mark and judges what stands there
    const madeAgain = () =>
      kept(
        `something stands at ${mark.path} again, made while its folder was being deleted, which git could delete with the registration`,
        'move it away, then retire again to finish',
      );
    // before git, and again before the removal by hand when git refuses: a lock, a repair or a
    // lost `gitdir` may come while git starts, and is then what it refused
    const guard = () => {
      if (existsSync(join(admin, 'locked')))
        throw new WorkkitError(
          'WORKTREE_LOCKED',
          `${mark.path} was locked while its folder was being deleted: the folder is gone and its registration ${admin} is kept; \`git worktree unlock\` it, then retire again to finish`,
          { worktree: mark.path, registration: admin },
        );
      const names = folderOf(admin);
      // the mark is kept: after a prune, the retire after finishes as after any prune
      if (names === undefined)
        throw new WorkkitError(
          'WORKTREE_INVALID',
          `the registration ${admin} lost its \`gitdir\` file while the folder at ${mark.path} was being deleted, so workbrokr cannot tell that it still names that path, and keeps it, with the mark of this removal and the branch ${mark.branch}: run \`git worktree prune\` to remove it, then retire again to finish (a retire before the prune drops the mark, and leaves the branch to you)`,
          { worktree: mark.path, registration: admin, branch: mark.branch },
        );
      // a retire after it drops the mark: the path is no longer listed as this registration's
      if (names !== canonical(mark.path))
        throw new WorkkitError(
          'WORKTREE_INVALID',
          `the worktree now lives at ${names}: its registration ${admin} names that folder, no longer ${mark.path}, whose folder is gone, so the registration and the branch ${mark.branch} are kept; a retire again at ${mark.path} drops the mark of this removal`,
          { worktree: mark.path, registration: admin, moved: names },
        );
      if (stands()) throw madeAgain();
    };
    guard();
    const r = git.tryRun(['worktree', 'remove', '--force', mark.path]);
    if (r.code !== 0) {
      if (readToken(admin) === mark.token) {
        guard();
        rmSync(admin, { recursive: true, force: true });
      } else if (existsSync(admin))
        throw new WorkkitError(
          'WORKTREE_INVALID',
          `the registration ${admin} no longer holds the mark of this removal (git: ${r.err.trim().split('\n')[0]}), so it is kept, with the branch; the folder at ${mark.path} is gone; retire again to finish (see \`git worktree list\`)`,
          { worktree: mark.path, registration: admin },
        );
      // else something removed it meanwhile: nothing is left to remove
    } else if (stands()) {
      if (readToken(admin) === mark.token) throw madeAgain();
      // the folder came after git looked at the path, and git removed this registration
      throw new WorkkitError(
        'WORKTREE_INVALID',
        `git removed the registration ${admin}, but something stands at ${mark.path} again, made as git ran, which is not this removal's to delete: move it away, then retire again to finish`,
        { worktree: mark.path, registration: admin },
      );
    }
    // git found the path in another registration that names it too, and removed that one
    else if (readToken(admin) === mark.token)
      throw kept(
        `git removed another registration that also named ${mark.path} (see \`git worktree list\`)`,
        'retire again to finish',
      );
  }

  let keptBecause: string | undefined;
  let gitError: string | undefined;
  let branchDeleted = false;
  // an unborn branch (`worktree add --orphan`, listed with the zero id) has no ref to delete or
  // keep, unless a commit made it one since the checks
  const unborn =
    /^0+$/.test(mark.head) &&
    git.tryRun(['rev-parse', '--verify', '-q', `refs/heads/${mark.branch}`]).code !== 0;
  // judged again here, for a rerun of an older mark and a checkout made since
  const stays = unborn ? undefined : baseBranch(s, mark.branch, o.manifest, target);
  if (stays) keptBecause = stays;
  else if (!unborn && mark.deleteBranch && !o.keepBranch) {
    const tip = git.tryRun(['rev-parse', '--verify', '-q', `refs/heads/${mark.branch}`]);
    if (tip.code !== 0) branchDeleted = true;
    else if (tip.out.trim() !== mark.head || unheldCount(git, mark.branch, mark.head) > 0)
      keptBecause = 'which moved after the checks';
    else {
      const del = git.tryRun(['branch', '-q', '-D', mark.branch]);
      branchDeleted = del.code === 0;
      if (!branchDeleted) {
        gitError = del.err.trim().split('\n')[0];
        keptBecause = `which git would not delete: ${gitError}`;
      }
    }
  }
  rmSync(markFile, { force: true });

  const what = unborn
    ? `Removed the worktree ${mark.path}; its branch ${mark.branch} had no commit, so there was no branch to delete`
    : branchDeleted
      ? `Removed the worktree ${mark.path} and deleted its branch ${mark.branch}: every commit on it is on another branch, tag or remote-tracking branch`
      : `Removed the worktree ${mark.path} and kept its branch ${mark.branch}${keptBecause ? `, ${keptBecause}` : ''}`;
  return {
    removed: mark.path,
    branch: mark.branch,
    branchDeleted,
    archived: mark.archived,
    ...(keptBecause ? { keptBecause } : {}),
    ...(gitError !== undefined ? { gitError } : {}),
    message: `${what}${live ? '; this finished a removal that was cut off' : ''}.`,
  };
}

/**
 * Every refusal that keeps work; returns the registration's name, and the ignore files the removal
 * deletes in a later pass. `branchStays`: --keep-branch, or a branch never deleted, whose commits
 * are kept with it.
 */
/**
 * Refuses a worktree whose path, as git lists it, is not valid UTF-8: decided from the bytes of
 * the `gitdir` file git lists it from, in each registration that names it as read. Read as UTF-8,
 * such a path is one no folder has, which every later step would take for a gone folder: git
 * given that spelling would remove no worktree, and the registration would be removed by hand. A
 * path that really holds U+FFFD is valid UTF-8, and its gone folder is retired as any other.
 */
function utf8Listed(s: Scene, e: Listed): void {
  const dir = join(s.common, 'worktrees');
  if (!existsSync(dir)) return;
  for (const name of readdirSync(dir)) {
    const admin = join(dir, name);
    if (folderOf(admin) !== e.real) continue;
    const raw = readFileSync(join(admin, 'gitdir'));
    if (isUtf8(raw)) continue;
    // the first folder on the path whose name is not valid UTF-8, as read: a `/` byte is never
    // part of a longer UTF-8 sequence, so the path splits there whole
    let folder = e.path;
    for (let at = 0, start = 0; at <= raw.length; at++)
      if (at === raw.length || raw[at] === 0x2f) {
        if (!isUtf8(raw.subarray(start, at))) {
          folder = resolve(admin, raw.subarray(0, at).toString());
          break;
        }
        start = at + 1;
      }
    const branch = e.branch ? `; the branch ${e.branch} stays, for you to keep or delete` : '';
    throw new WorkkitError(
      'NAME_NOT_UTF8',
      `git lists the worktree at ${e.path}, but the folder ${folder} on its path has a name that is not valid UTF-8 (U+FFFD stands for its bytes), which workbrokr reads as UTF-8 and cannot look up, so it would take the worktree for one whose folder is gone. Rename that folder to a valid name, run \`git worktree repair <the worktree's new path>\`, then retire again; if the worktree's folder no longer exists, \`git worktree prune\` removes the registration ${admin}${branch}; or remove the worktree with git yourself (\`git worktree remove\`)`,
      { worktree: e.path, path: folder, registration: admin },
    );
  }
}

function checks(s: Scene, e: Listed, branchStays: boolean): { name: string; last: string[] } {
  // before anything else: read as UTF-8, such a path would be taken for a gone folder
  utf8Listed(s, e);
  // a worktree moved away and linked back: the marker would be written through the link and never
  // found at the path, and moving the link away would read as a finished removal
  if (lstatSync(e.path, { throwIfNoEntry: false })?.isSymbolicLink())
    throw new WorkkitError(
      'WORKTREE_INVALID',
      `git lists ${e.path}, which is a symbolic link to ${e.real}; run \`git worktree repair ${e.real}\` so git lists the folder itself, then retire that path`,
      { worktree: e.path, realPath: e.real },
    );
  // compared as the file system spells them: git keeps each path as it was typed
  const self = spelled(e.real);
  const nested = s.entries.find((x) => x.real !== e.real && within(self, spelled(x.real)));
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
      { worktree: e.path, registrations: join(s.common, 'worktrees') },
    );
  const admin = join(s.common, 'worktrees', name);
  // git status runs through the registration and never lists the root's `.git`, which the walk
  // exempts as the worktree's own: so it must be, or a repository made again at the path (a fresh
  // clone after the folder was deleted by hand) would be deleted with it
  const gitdir = foreignGit(e.path, admin);
  if (gitdir)
    throw new WorkkitError(
      'WORKTREE_INVALID',
      `${join(e.path, '.git')} is not the worktree's own: it names ${gitdir}, not its registration ${admin}, and would be deleted with the folder; move the folder away or remove it yourself, then \`git worktree prune\``,
      { worktree: e.path, gitdir },
    );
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
  // before `git status`, which fails on a submodule it cannot read; --keep-branch keeps none of it
  const own = submoduleChecks(s, e, admin);
  let last: string[] = [];
  if (existsSync(e.path)) {
    own.add(join(e.path, '.git'));
    const found = survey(e.path, own, s.deviceOf);
    nestedChecks(s, e, admin, own, found.repos);
    // a marker whose mark is gone is this tool's own leftover, never work
    const files = statusLines(s.git, admin, e.path).filter((l) => l !== `?? ${MARKER}`).length;
    if (files > 0)
      throw new WorkkitError(
        'DIRTY_WORKTREE',
        `${e.path} has uncommitted changes or untracked files; commit and push them, or delete them, before retiring it`,
        { worktree: e.path, files },
      );
    last = deletedLast(s, e, admin, own, found.ignoreFiles);
  }
  if (!branchStays) {
    const commits = unheldCount(s.git, e.branch, e.head);
    if (commits > 0)
      throw new WorkkitError(
        'UNPUSHED',
        `${e.branch} has ${commits} commit${commits === 1 ? '' : 's'} that no other branch, tag or remote-tracking branch holds; push them, or retire with --keep-branch`,
        { worktree: e.path, branch: e.branch, commits },
      );
  }
  // the worktree's own refs (refs/worktree/*) live in its registration and go with it, whatever
  // becomes of the branch; a commit the branch holds is kept with it, or held elsewhere when it goes
  const perWorktree = s.git.tryRun([
    '--git-dir',
    admin,
    'for-each-ref',
    '--format=%(refname) %(objectname)',
    'refs/worktree/',
  ]);
  if (perWorktree.code !== 0)
    throw new WorkkitError('GIT_FAILED', `git for-each-ref failed: ${perWorktree.err.trim()}`);
  const refs = perWorktree.out
    .split('\n')
    .filter((l) => l.length > 0)
    .map((l) => l.split(' '));
  if (refs.length > 0) {
    const r = s.git.tryRun([
      'rev-list',
      '--count',
      ...refs.map(([, oid]) => oid),
      '--not',
      '--branches',
      '--tags',
      '--remotes',
    ]);
    const n = Number(r.out.trim());
    if (r.code !== 0 || r.out.trim() === '' || !Number.isInteger(n))
      throw new WorkkitError('GIT_FAILED', `git rev-list failed: ${r.err.trim()}`);
    if (n > 0)
      throw new WorkkitError(
        'UNPUSHED',
        `${e.path} has ${n} commit${n === 1 ? '' : 's'} on its own refs (${refs.map(([ref]) => ref).join(', ')}) that no branch, tag or remote-tracking branch holds, and those refs go with its registration; put ${n === 1 ? 'it' : 'them'} on a branch (\`git branch <name> <ref>\`) first, --keep-branch or not`,
        { worktree: e.path, refs: refs.map(([ref]) => ref), commits: n },
      );
  }
  return { name, last };
}
