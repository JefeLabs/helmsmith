import { realpathSync, statSync } from 'node:fs';
import { dirname, isAbsolute, join } from 'node:path';
import { Git, loadManifest, type Manifest, serviceModes, WorkkitError } from '../core/index.js';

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
