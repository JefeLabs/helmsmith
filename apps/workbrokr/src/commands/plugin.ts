import type { Command } from 'commander';
import { homeDir, readRegistry } from '../core/index.js';
import { SYNC_RESOURCES, SYNC_RESOURCES_TEXT, syncPage } from '../lib/plugin-sync.js';
import { fail } from './_shared/output.js';

/**
 * `work plugin sync <resource> [--cursor <cursor>]`: one page of what the registry holds, as JSON
 * on stdout and nothing else. It needs no project, takes no lock, writes nothing and starts or
 * stops nothing, so a caller can run it from any folder.
 */
export function registerPlugin(program: Command): void {
  const plugin = program
    .command('plugin')
    .description('What workbrokr holds, for a tool that lists it (a command plugin)');
  plugin
    .command('sync')
    .description(
      `One page of JSON of every ${SYNC_RESOURCES_TEXT} in the registry; give the page's next_cursor back for the next one`,
    )
    .argument('<resource>', SYNC_RESOURCES.join(' | '))
    .option('--cursor <cursor>', "the previous page's next_cursor (none: the first page)")
    .action((resource: string, o: { cursor?: string }) => {
      try {
        const page = syncPage(readRegistry(homeDir()), resource, o.cursor);
        // No process.exit here: a page of several MiB written to a pipe must drain first.
        process.stdout.write(`${JSON.stringify(page)}\n`);
      } catch (err) {
        fail(err, true);
      }
    });
}
