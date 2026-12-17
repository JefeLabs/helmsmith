import type { Command } from 'commander';
import { buildCtx } from '../lib/context.js';
import { describeStack, parseReposArg, stackUp } from '../lib/stack.js';
import { fail, printJson } from './_shared/output.js';

/**
 * `work stack <verb>`: a stack is the repository the caller stands in plus the sibling repositories
 * its manifest names. Every verb reads the manifest from the main checkout of the current folder.
 */
export function registerStack(program: Command): void {
  const stack = program
    .command('stack')
    .description('A stack: this repository plus the sibling repositories its manifest names');
  stack
    .command('describe')
    .description(
      'What the stack needs (repositories, services, secrets, browser), read from the main checkout; writes nothing',
    )
    .option(
      '--repos <json>',
      'a JSON object of key to absolute folder, overriding where a repository is looked for',
    )
    .option('--json', 'print as JSON')
    .action(async (o: { repos?: string; json?: boolean }) => {
      try {
        const repos = o.repos === undefined ? undefined : parseReposArg(o.repos);
        const d = await describeStack({ cwd: process.cwd(), repos });
        if (o.json) {
          printJson(d);
          return;
        }
        console.log(d.message);
        for (const r of d.repositories)
          console.log(`${r.key}  ${r.name}  ${r.folder}  ${r.present ? 'present' : 'absent'}`);
      } catch (err) {
        fail(err, Boolean(o.json));
      }
    });
  stack
    .command('up')
    .description(
      "Start one instance of the stack on a leased slot, from the folders it is handed; its state is kept outside them. The secrets the stack declares must be in this command's environment; their values of 8 bytes or more are masked as [secret] in all it prints",
    )
    .requiredOption(
      '--instance <name>',
      'the instance name: letters, digits, ".", "_", "-", at most 64',
    )
    .option(
      '--repos <json>',
      'a JSON object of key to absolute folder, overriding where a repository is looked for',
    )
    .option(
      '--state-dir <dir>',
      'an absolute folder outside every repository for the env file, .slot and logs (default: under the registry home)',
    )
    .option(
      '--idle-hours <h>',
      'hours without a touch before the instance expires, more than 0 and at most 168 (default: the manifest slot hours)',
    )
    .option('--json', 'print as JSON')
    .action(
      async (o: {
        instance: string;
        repos?: string;
        stateDir?: string;
        idleHours?: string;
        json?: boolean;
      }) => {
        try {
          const repos = o.repos === undefined ? undefined : parseReposArg(o.repos);
          const ctx = await buildCtx({ cwd: process.cwd(), quiet: Boolean(o.json) });
          const v = await stackUp(ctx, {
            cwd: process.cwd(),
            instance: o.instance,
            repos,
            stateDir: o.stateDir,
            idleHours: o.idleHours === undefined ? undefined : Number(o.idleHours),
          });
          if (o.json) {
            printJson(v);
            return;
          }
          console.log(v.message);
          for (const s of v.services) console.log(`${s.name}  ${s.port ?? '-'}  ${s.folder}`);
        } catch (err) {
          fail(err, Boolean(o.json));
        }
      },
    );
}
