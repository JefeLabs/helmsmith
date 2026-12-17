import type { Command } from 'commander';
import { describeStack, parseReposArg } from '../lib/stack.js';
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
}
