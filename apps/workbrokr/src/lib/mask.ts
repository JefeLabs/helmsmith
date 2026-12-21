import { WorkkitError } from '../core/index.js';

/** What a secret's value is replaced by in everything workbrokr prints or writes itself. */
export const MASK = '[secret]';
/** A value shorter than this many bytes (UTF-8) is not masked: it would mask ordinary words. */
export const MIN_MASKED_LENGTH = 8;

export interface Masker {
  /** `s` with every masked value replaced by MASK. */
  text(s: string): string;
  /** `value` with every string in it masked, through arrays and plain objects; anything else as it is. */
  deep<T>(value: T): T;
  /** A WorkkitError with the same code and its message and details masked; any other error, a masked Error. */
  error(err: unknown): unknown;
}

const isPlainObject = (v: unknown): v is Record<string, unknown> => {
  if (typeof v !== 'object' || v === null) return false;
  const proto = Object.getPrototypeOf(v);
  return proto === Object.prototype || proto === null;
};

/**
 * The values of `names` in `env` of 8 bytes or more (and each such line of a multi-line value),
 * longest first. Each line also without its surrounding whitespace, and each of its words, as a
 * command's output is often trimmed or cut at a space before workbrokr sees it.
 */
function maskedValues(names: string[], env: NodeJS.ProcessEnv): string[] {
  const values = new Set<string>();
  for (const name of names) {
    const value = Object.hasOwn(env, name) ? env[name] : undefined;
    if (!value) continue;
    const lines = value.split(/\r\n|\r|\n/);
    const pieces = [value, value.trim(), ...lines.flatMap((l) => [l, l.trim(), ...l.split(/\s+/)])];
    for (const piece of pieces)
      if (Buffer.byteLength(piece, 'utf8') >= MIN_MASKED_LENGTH) values.add(piece);
  }
  return [...values].sort((a, b) => b.length - a.length);
}

/** Every place a value occurs in `s`, overlaps included, merged where they overlap: [start, end). */
function matchRanges(s: string, values: string[]): [number, number][] {
  const ranges: [number, number][] = [];
  for (const value of values)
    for (let at = s.indexOf(value); at !== -1; at = s.indexOf(value, at + 1))
      ranges.push([at, at + value.length]);
  ranges.sort((a, b) => a[0] - b[0]);
  const merged: [number, number][] = [];
  for (const [start, end] of ranges) {
    const last = merged.at(-1);
    if (last && start < last[1]) last[1] = Math.max(last[1], end);
    else merged.push([start, end]);
  }
  return merged;
}

const passThrough: Masker = {
  text: (s) => s,
  deep: (value) => value,
  error: (err) => err,
};

/**
 * A masker for the declared secrets `names` as `env` holds them. Every place any value occurs, as
 * literal text, is found first and the union of those places is replaced, one MASK per run, so two
 * values that overlap leave nothing of either. With no value to mask, everything passes through
 * unchanged.
 */
export function secretMasker(names: string[], env: NodeJS.ProcessEnv): Masker {
  const values = maskedValues(names, env);
  if (values.length === 0) return passThrough;
  const text = (s: string): string => {
    let out = '';
    let from = 0;
    for (const [start, end] of matchRanges(s, values)) {
      out += s.slice(from, start) + MASK;
      from = end;
    }
    return out + s.slice(from);
  };
  const deep = <T>(value: T): T => {
    if (typeof value === 'string') return text(value) as T;
    if (Array.isArray(value)) return value.map((v) => deep(v)) as T;
    if (isPlainObject(value))
      return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, deep(v)])) as T;
    return value;
  };
  // a fresh error: the original's stack begins with its unmasked message
  const error = (err: unknown): unknown => {
    if (err instanceof WorkkitError)
      return new WorkkitError(
        err.code,
        text(err.message),
        err.details === undefined ? undefined : deep(err.details),
      );
    return new Error(text(err instanceof Error ? err.message : String(err)));
  };
  return { text, deep, error };
}
