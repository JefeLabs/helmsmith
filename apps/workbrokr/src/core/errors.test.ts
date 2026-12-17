import { describe, expect, it } from 'vitest';
import { exitCodeFor, toErrorBody, WorkkitError } from './errors.js';

describe('WorkkitError', () => {
  it('maps refusals to exit 2 and faults to exit 1', () => {
    expect(exitCodeFor('SCOPE_CONFLICT')).toBe(2);
    expect(exitCodeFor('PROTECTED_BRANCH')).toBe(2);
    expect(exitCodeFor('GIT_FAILED')).toBe(1);
    expect(exitCodeFor('INTERNAL')).toBe(1);
  });
  it.each([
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
  ] as const)('exits 2 for retire --worktree’s refusal %s', (code) => {
    expect(exitCodeFor(code)).toBe(2);
  });
  it.each(['REPO_MISSING', 'SECRET_MISSING', 'INSTANCE_NOT_FOUND'] as const)(
    'exits 2 for the stack refusal %s',
    (code) => {
      expect(exitCodeFor(code)).toBe(2);
    },
  );
  it("exits 1 for an effort start whose purge of an instance's leftovers failed, SLOT_PURGE_FAILED", () => {
    expect(exitCodeFor('SLOT_PURGE_FAILED')).toBe(1);
  });
  it('exits 1 for a removal that failed part way, REMOVAL_FAILED: no rule said no', () => {
    expect(exitCodeFor('REMOVAL_FAILED')).toBe(1);
  });
  it('exits 1 for a malformed call, USAGE', () => {
    expect(exitCodeFor('USAGE')).toBe(1);
  });
  it('serialises with code, message and details; unknown errors become INTERNAL', () => {
    const e = new WorkkitError('EFFORT_OPEN', 'an effort is open', { owner: 's1' });
    expect(toErrorBody(e)).toEqual({
      code: 'EFFORT_OPEN',
      message: 'an effort is open',
      details: { owner: 's1' },
    });
    expect(toErrorBody(new Error('boom'))).toEqual({ code: 'INTERNAL', message: 'boom' });
  });
});
