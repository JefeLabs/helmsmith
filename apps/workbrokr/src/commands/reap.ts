import chalk from 'chalk';
import type { Command } from 'commander';
import type { Lease } from '../core/index.js';
import { buildCtx } from '../lib/context.js';
import { reapLeases } from '../lib/effort.js';
import { stepGone } from '../lib/instances.js';
import { fail, printJson } from './_shared/output.js';

export function registerReap(program: Command): void {
  program
    .command('reap')
    .description(
      'Expire idle leases: stop only what they started, release them, park their efforts; then stop the instances past their idle time (their data stays)',
    )
    .option('--dry-run', 'list what would be reaped without touching anything')
    .option('--project-root <dir>', 'repository root (default: the main checkout of the cwd)')
    .option('--json', 'print the result as JSON')
    .action(async (o: { dryRun?: boolean; projectRoot?: string; json?: boolean }) => {
      try {
        const ctx = await buildCtx({ projectRoot: o.projectRoot, quiet: Boolean(o.json) });
        const r = await reapLeases(ctx, { dryRun: o.dryRun });
        if (o.json) printJson(r);
        else if (r.reaped.length === 0) console.log(chalk.gray('nothing to reap'));
        else for (const l of r.reaped) console.log(reapLine(l, Boolean(o.dryRun)));
      } catch (err) {
        fail(err, Boolean(o.json));
      }
    });
}

/** `work reap`'s line for a lease it reaped, or would. A dead start had not reached its expiry. */
export function reapLine(l: Lease, dryRun: boolean): string {
  const verb = dryRun ? 'would reap' : 'reaped';
  if (!l.instance) return `${verb} ${l.kind} ${l.value} (${l.owner.session}, expired ${l.expires})`;
  const why =
    l.instance.state === 'starting' && stepGone(l)
      ? 'the command starting it is gone'
      : `expired ${l.expires}`;
  return `${verb} instance ${l.instance.name} on slot ${l.value} (${why})`;
}
