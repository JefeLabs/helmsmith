import { describe, expect, it } from 'vitest';
import type { InstanceInfo, Lease } from '../core/index.js';
import { reapLine } from './reap.js';

const dead = 2_147_483_646;
const lease = (instance?: Partial<InstanceInfo>): Lease => ({
  id: 'lease_1',
  project: 'shop',
  kind: 'slot',
  value: 2,
  owner: { session: 's1', pid: dead },
  effort: instance ? 'instance:x' : 'eff_1',
  created: '2026-01-01T00:00:00.000Z',
  touched: '2026-01-01T00:00:00.000Z',
  expires: '2026-01-01T02:00:00.000Z',
  ...(instance
    ? {
        instance: {
          name: 'x',
          root: '/path/to/meta',
          repos: {},
          stateDir: '/path/to/state',
          state: 'running',
          step: null,
          idleHours: 2,
          ...instance,
        },
      }
    : {}),
});

describe('work reap: one line per reaped lease', () => {
  it("an effort's lease and an idle instance say when they expired", () => {
    expect(reapLine(lease(), false)).toBe('reaped slot 2 (s1, expired 2026-01-01T02:00:00.000Z)');
    expect(reapLine(lease({}), true)).toBe(
      'would reap instance x on slot 2 (expired 2026-01-01T02:00:00.000Z)',
    );
  });

  it('a dead start says its command is gone, not a time it may not have reached', () => {
    const start = lease({
      state: 'starting',
      step: 'Starting api',
      stepBy: { pid: dead, started: 'gone' },
    });
    expect(reapLine(start, false)).toBe(
      'reaped instance x on slot 2 (the command starting it is gone)',
    );
  });
});
