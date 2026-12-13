import {
  type SpawnSyncOptionsWithStringEncoding,
  type SpawnSyncReturns,
  spawnSync,
} from 'node:child_process';

/**
 * The one way workbrokr starts a process and waits for it (git, the refresh, health and stop
 * commands, `ps`, storybrokr, pritty): spawnSync, its output read in full as UTF-8. spawnSync's
 * default `maxBuffer` of 1 MiB kills a process that prints more and reports it as an error, which
 * callers read as a failed command or a missing tool. A test keeps every other source from
 * importing a synchronous child_process call.
 */
export function runProcess(
  command: string,
  args: string[],
  options: Omit<SpawnSyncOptionsWithStringEncoding, 'encoding' | 'maxBuffer'> = {},
): SpawnSyncReturns<string> {
  return spawnSync(command, args, {
    ...options,
    encoding: 'utf8',
    maxBuffer: Number.POSITIVE_INFINITY,
  });
}
