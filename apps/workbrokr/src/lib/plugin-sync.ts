import { createHash } from 'node:crypto';
import { readFileSync, realpathSync, statSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import {
  type Effort,
  type InstanceInfo,
  type Lease,
  type RegistryFile,
  WorkkitError,
} from '../core/index.js';

/**
 * `work plugin sync <resource> [--cursor <cursor>]`: what the registry holds, as one page of a
 * command plugin's listing (SmithAgents' `SyncPage`), for any caller that lists what workbrokr
 * holds page by page. Reading only: the caller passes the registry it read, and the only other
 * reads are each effort's worktree `.git` file and its registration's `commondir`, to list a
 * project root only for that root's own worktrees (no git is run).
 *
 * - A page lists the records in id order (UTF-16 code units, as `<` compares strings). It ends
 *   at 500 records or about 4 MiB, whichever comes first; the last page is `done` and
 *   `snapshot_complete`, with no cursor, so the next listing starts over.
 * - A cursor is `<resource>:<the last id on its page>`, and the next page lists the ids after
 *   it, so a record that comes or goes between pages never makes another one repeat or go
 *   missing. A cursor that is not of this form, another resource's included, is no cursor: the
 *   first page. Only a cursor no listing could print (empty, beginning with `-`, holding a NUL or
 *   a line break, over 4 KiB) is refused.
 * - Every value is cut or left out so the page never breaks the contract's limits: a title of at
 *   most 512 characters, at most 50 tags of at most 128 characters, a link only when it is a
 *   plain http(s) address, a time only when it is RFC 3339. A record whose id could not be a
 *   cursor, or whose fields are over 64 KiB, is not listed; a repeated id is listed once.
 * - `version` is a digest of everything listed for the record, so it changes whenever the
 *   record does, also when a change in the registry did not touch its activity time.
 */

export const SYNC_RESOURCES = ['effort', 'lease', 'instance'] as const;
export type SyncResource = (typeof SYNC_RESOURCES)[number];
/** The resources as a sentence names them: "effort, lease and instance". */
export const SYNC_RESOURCES_TEXT = `${SYNC_RESOURCES.slice(0, -1).join(', ')} and ${SYNC_RESOURCES.at(-1)}`;

export interface SyncItem {
  id: string;
  title: string;
  url: string | null;
  updated_at: string | null;
  version: string;
  fields: Record<string, unknown>;
}

export interface SyncPage {
  upserts: SyncItem[];
  deletes: string[];
  next_cursor: string | null;
  done: boolean;
  snapshot_complete: boolean;
}

export interface PageLimits {
  maxItems: number;
  maxBytes: number;
}

/** 500 records is the contract's own limit; 4 MiB keeps a page under the 5 MiB a caller reads. */
export const PAGE_LIMITS: PageLimits = { maxItems: 500, maxBytes: 4 * 1024 * 1024 };

const MAX_TITLE_CHARS = 512;
const MAX_TAGS = 50;
const MAX_TAG_CHARS = 128;
const MAX_TEXT_BYTES = 4096; // an id, a cursor, a url, a ref
const MAX_FIELDS_BYTES = 64 * 1024;

type Draft = Omit<SyncItem, 'version'>;

const bytes = (s: string) => Buffer.byteLength(s, 'utf8');
/**
 * A lone UTF-16 surrogate becomes U+FFFD: JSON.stringify writes one as `\udXXX`, which a strict
 * reader (serde_json) refuses, and one would refuse the whole page. The method is Node 20's: an
 * older Node a caller may run this on lists the value as it is rather than failing every page.
 * (The lib this package compiles against predates the method's typing.)
 */
const wellFormed = (s: string): string => {
  const w = s as unknown as { toWellFormed?: () => string };
  return typeof w.toWellFormed === 'function' ? w.toWellFormed() : s;
};
const text = (v: unknown): string | undefined =>
  typeof v === 'string' ? wellFormed(v) : undefined;
const cut = (s: string, max: number) => {
  const chars = [...s];
  return chars.length > max ? chars.slice(0, max).join('') : s;
};
const tags = (values: string[]) =>
  values.slice(0, MAX_TAGS).map((t) => cut(wellFormed(t), MAX_TAG_CHARS));
const entriesOf = (o: unknown): [string, unknown][] =>
  o !== null && typeof o === 'object' && !Array.isArray(o) ? Object.entries(o) : [];
/** The entries that have a value, in order: a field with none is left out. */
const present = (entries: [string, unknown][]): Record<string, unknown> =>
  Object.fromEntries(entries.filter(([, v]) => v !== undefined));

const RFC3339 = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(\.\d+)?(Z|[+-](\d{2}):(\d{2}))$/;

/**
 * `v` when it is an RFC 3339 time that exists: `Date.parse` alone takes 2026-02-30 and 24:00,
 * which a strict reader refuses (and one refused time would refuse the whole page). A leap
 * second is left out too.
 */
function time(v: unknown): string | undefined {
  const m = typeof v === 'string' ? RFC3339.exec(v) : null;
  if (!m) return undefined;
  const [y, mo, d, h, mi, s] = m.slice(1, 7).map(Number);
  const days = new Date(Date.UTC(y, mo, 0)).getUTCDate(); // the last day of month `mo`
  const offsetOk = m[8] === 'Z' || (Number(m[9]) <= 23 && Number(m[10]) <= 59);
  const ok = mo >= 1 && mo <= 12 && d >= 1 && d <= days && h <= 23 && mi <= 59 && s <= 59;
  return ok && offsetOk ? (v as string) : undefined;
}

/** A host, or a bracketed IPv6 address, with an optional port of 0 to 65535. */
function plainHostPort(hostport: string): boolean {
  const portOk = (p: string | undefined) =>
    p === undefined || p === '' || (/^\d+$/.test(p) && Number(p) <= 65_535);
  if (hostport.startsWith('[')) {
    const close = hostport.indexOf(']');
    if (close < 0) return false;
    const ip = hostport.slice(1, close);
    const rest = hostport.slice(close + 1);
    return (
      /^[0-9a-fA-F:.]+$/.test(ip) &&
      (rest === '' || (rest.startsWith(':') && portOk(rest.slice(1))))
    );
  }
  const colon = hostport.indexOf(':');
  const host = colon < 0 ? hostport : hostport.slice(0, colon);
  return host !== '' && portOk(colon < 0 ? undefined : hostport.slice(colon + 1));
}

/** `raw` when it is an absolute http(s) URL with a host, written plainly, at most 4 KiB. */
function webUrl(raw: unknown): string | undefined {
  if (
    typeof raw !== 'string' ||
    bytes(raw) > MAX_TEXT_BYTES ||
    /[\s\p{Cc}]/u.test(raw) ||
    wellFormed(raw) !== raw
  ) {
    return undefined;
  }
  const m = /^https?:\/\/([^/?#]*)/i.exec(raw);
  if (!m) return undefined;
  const authority = m[1];
  return plainHostPort(authority.slice(authority.lastIndexOf('@') + 1)) ? raw : undefined;
}

/** NUL and the line breaks a caller refuses in a cursor: LF, CR, NEL, LS and PS. */
const BREAKS = new Set(
  [0x00, 0x0a, 0x0d, 0x85, 0x2028, 0x2029].map((c) => String.fromCodePoint(c)),
);

/** Why `cursor` could never have been printed by a listing, or undefined when it could. */
function unusable(cursor: string): string | undefined {
  if (cursor === '') return 'empty';
  if (cursor.startsWith('-')) return 'it begins with "-"';
  if ([...cursor].some((c) => BREAKS.has(c))) return 'it holds a NUL or a line break';
  if (bytes(cursor) > MAX_TEXT_BYTES) return 'it is over 4 KiB';
  return undefined;
}

const cursorFor = (resource: SyncResource, id: string) => `${resource}:${id}`;

/** The id a cursor of this resource names, or undefined for a cursor it does not know. */
function afterId(resource: SyncResource, cursor: string | undefined): string | undefined {
  const prefix = `${resource}:`;
  if (cursor === undefined || !cursor.startsWith(prefix) || cursor === prefix) return undefined;
  return cursor.slice(prefix.length);
}

/** Whether `root` is the main checkout of the repository `worktree` belongs to. */
export type OwnCheckout = (root: string, worktree: string) => boolean;

/**
 * The main checkout of the repository `worktree` belongs to, by plain reads (no git is run): a
 * linked worktree's `.git` file names its registration, `<common>/worktrees/<name>`, whose
 * `commondir` names the common git folder, `<main checkout>/.git`. A `.git` folder makes the
 * worktree a main checkout itself. Undefined when any of it does not read.
 */
function mainCheckoutOf(worktree: string): string | undefined {
  try {
    const dotGit = join(worktree, '.git');
    if (statSync(dotGit).isDirectory()) return realpathSync(worktree);
    const m = /^gitdir: (.+)$/m.exec(readFileSync(dotGit, 'utf8'));
    if (!m) return undefined;
    // either path may be relative (`worktree.useRelativePaths`)
    const registration = resolve(worktree, m[1].trim());
    const commondir = readFileSync(join(registration, 'commondir'), 'utf8').trim();
    const common = realpathSync(resolve(registration, commondir));
    return basename(common) === '.git' ? dirname(common) : undefined;
  } catch {
    return undefined;
  }
}

/**
 * The registry keys a project's root by the project's name, so a second checkout of the same
 * project shares the first's entry: an effort's root is listed only when it is the main checkout
 * of the effort's own worktree, compared as real paths. Otherwise a caller's actions would run in
 * another checkout; with no root they are refused instead.
 */
export const isOwnCheckout: OwnCheckout = (root, worktree) => {
  const main = mainCheckoutOf(worktree);
  if (main === undefined) return false;
  try {
    return realpathSync(root) === main;
  } catch {
    return false;
  }
};

function effortDraft(
  e: Effort,
  projects: RegistryFile['projects'],
  ownCheckout: OwnCheckout,
): Draft {
  const area = text(e.area) ?? '';
  const task = text(e.task) || undefined; // an empty task is no task
  const pullRequest = webUrl(e.pr?.url);
  const worktree = text(e.worktree);
  const held = Object.hasOwn(projects, e.project) ? text(projects[e.project]?.root) : undefined;
  const root =
    held !== undefined && worktree !== undefined && ownCheckout(held, worktree) ? held : undefined;
  return {
    id: text(e.id) as string,
    title: task ? `${area} (${task})` : area,
    url: pullRequest ?? null,
    updated_at: time(e.lastActivity) ?? null,
    fields: present([
      ['project', text(e.project)],
      ['area', text(e.area)],
      ['task', task],
      ['branch_type', text(e.type)],
      ['mode', text(e.mode)],
      ['state', text(e.state)],
      ['branch', text(e.branch)],
      ['worktree', worktree],
      ['project_root', root],
      ['pull_request', pullRequest],
      ['started_at', time(e.started)],
    ]),
  };
}

/** A lease's value (a slot number, an instance id or a name) as text. */
const valueText = (v: unknown): string | undefined =>
  typeof v === 'number' && Number.isFinite(v) ? String(v) : text(v);

const INSTANCE_STATES: readonly unknown[] = ['starting', 'running', 'stopping'];

/** An instance, listed from the slot lease it holds: `<project>/<name>`, which is unique. */
function instanceDraft(l: Lease): Draft {
  const i: Partial<InstanceInfo> = l.instance ?? {};
  const project = text(l.project);
  const name = text(i.name);
  const slot = valueText(l.value);
  const idleHours =
    typeof i.idleHours === 'number' && Number.isFinite(i.idleHours)
      ? String(i.idleHours)
      : undefined;
  return {
    // an empty id is not listed
    id: project !== undefined && name !== undefined ? `${project}/${name}` : '',
    title: slot === undefined ? (name ?? '') : `${name} (slot ${slot})`,
    url: null,
    updated_at: time(l.touched) ?? null,
    fields: present([
      ['project', project],
      ['instance', name],
      ['state', INSTANCE_STATES.includes(i.state) ? i.state : undefined],
      ['step', text(i.step)],
      ['slot', slot],
      ['ports', tags(entriesOf(l.ports).map(([service, port]) => `${service}=${String(port)}`))],
      // the services it holds a pid for
      ['services', tags(entriesOf(l.pids).map(([service]) => service))],
      ['root', text(i.root)],
      ['state_dir', text(i.stateDir)],
      ['idle_hours', idleHours],
      ['started_at', time(l.created)],
      ['expires_at', time(l.expires)],
      ['touched_at', time(l.touched)],
    ]),
  };
}

function leaseDraft(l: Lease): Draft {
  const kind = text(l.kind);
  const value = valueText(l.value);
  // an instance's lease holds `instance:<name>` there, which names no effort
  const effort = l.instance ? undefined : text(l.effort);
  return {
    id: text(l.id) as string,
    title: [kind, value].filter((part) => part !== undefined).join(' '),
    url: null,
    updated_at: time(l.touched) ?? null,
    fields: present([
      ['effort', effort && bytes(effort) <= MAX_TEXT_BYTES ? effort : undefined],
      ['kind', kind],
      ['value', value],
      ['ports', tags(entriesOf(l.ports).map(([name, port]) => `${name}=${String(port)}`))],
      // the services this lease started: the only ones it holds a pid for
      ['services', tags(entriesOf(l.pids).map(([name]) => name))],
      ['expires_at', time(l.expires)],
      ['touched_at', time(l.touched)],
    ]),
  };
}

/** The record as listed, or undefined when it cannot be: its id is no cursor, or it is too big. */
function itemOf(resource: SyncResource, d: Draft): SyncItem | undefined {
  if (typeof d.id !== 'string' || d.id === '' || unusable(cursorFor(resource, d.id))) return;
  if (bytes(JSON.stringify(d.fields)) > MAX_FIELDS_BYTES) return;
  const title = cut(d.title, MAX_TITLE_CHARS);
  const version = createHash('sha256')
    .update(JSON.stringify([title, d.url, d.updated_at, d.fields]))
    .digest('hex');
  return { id: d.id, title, url: d.url, updated_at: d.updated_at, version, fields: d.fields };
}

const isResource = (r: string): r is SyncResource =>
  (SYNC_RESOURCES as readonly string[]).includes(r);

/** One page of `resource`'s listing after `cursor` (none: the first page). */
export function syncPage(
  r: RegistryFile,
  resource: string,
  cursor?: string,
  limits: PageLimits = PAGE_LIMITS,
  ownCheckout: OwnCheckout = isOwnCheckout,
): SyncPage {
  if (!isResource(resource)) {
    throw new WorkkitError(
      'RESOURCE_UNKNOWN',
      `work plugin sync lists ${SYNC_RESOURCES_TEXT}; "${resource}" is none of them`,
      { resource, resources: [...SYNC_RESOURCES] },
    );
  }
  const why = cursor === undefined ? undefined : unusable(cursor);
  if (why) {
    throw new WorkkitError(
      'CURSOR_INVALID',
      `this cursor could not have been printed by work plugin sync (${why}): give back the next_cursor of a page, or leave --cursor out for the first page`,
      { reason: why },
    );
  }

  const drafts =
    resource === 'effort'
      ? r.efforts.map((e) => effortDraft(e, r.projects, ownCheckout))
      : resource === 'lease'
        ? r.leases.map(leaseDraft)
        : r.leases.filter((l) => l.instance).map(instanceDraft);
  const seen = new Set<string>();
  const items: SyncItem[] = [];
  for (const d of drafts) {
    if (seen.has(d.id)) continue;
    const item = itemOf(resource, d);
    if (!item) continue;
    seen.add(item.id);
    items.push(item);
  }
  items.sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));

  const after = afterId(resource, cursor);
  const rest = after === undefined ? items : items.filter((i) => i.id > after);
  const upserts: SyncItem[] = [];
  let size = 0;
  for (const item of rest) {
    const itemBytes = bytes(JSON.stringify(item)) + 1;
    const full =
      upserts.length >= Math.max(1, limits.maxItems) ||
      (upserts.length > 0 && size + itemBytes > limits.maxBytes);
    if (full) break;
    upserts.push(item);
    size += itemBytes;
  }
  const done = upserts.length === rest.length;
  const last = upserts.at(-1);
  return {
    upserts,
    deletes: [],
    next_cursor: done || !last ? null : cursorFor(resource, last.id),
    done,
    snapshot_complete: done,
  };
}
