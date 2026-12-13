import { resolve } from 'node:path';
import chalk from 'chalk';
import type { Command } from 'commander';
import { Git, homeDir, loadManifest, type Manifest, WorkkitError } from '../core/index.js';
import { buildCtx } from '../lib/context.js';
import { retireArea } from '../lib/effort.js';
import { retireWorktree } from '../lib/retire-worktree.js';
import { fail, printJson } from './_shared/output.js';

/** The repository's manifest, or none: `--worktree` works in a repository without one. */
async function manifestIfAny(repoRoot: string): Promise<Manifest | undefined> {
  try {
    return await loadManifest(repoRoot);
  } catch (err) {
    if (err instanceof WorkkitError && err.code === 'MANIFEST_NOT_FOUND') return undefined;
    throw err;
  }
}

interface RetireOptions {
  area?: string;
  worktree?: string;
  keepBranch?: boolean;
  projectRoot?: string;
  json?: boolean;
}

export function registerRetire(program: Command): void {
  program
    .command('retire')
    .description(
      "Archive and remove an area's worktree (--area) or any linked worktree of this repository (--worktree), and the local branches other refs hold (the only destructive verb)",
    )
    .option('--area <area>', 'the area to retire')
    .option(
      '--worktree <path>',
      'a linked worktree of the repository the command stands in, with or without a manifest',
    )
    .option(
      '--keep-branch',
      'with --worktree: remove the folder and keep its branch, whatever it holds',
    )
    .option('--project-root <dir>', 'repository root (default: the main checkout of the cwd)')
    .option('--json', 'print the result as JSON')
    .action(async (o: RetireOptions) => {
      try {
        if (o.area && o.worktree)
          throw new WorkkitError('USAGE', 'give --area or --worktree, not both');
        if (!o.area && !o.worktree)
          throw new WorkkitError('USAGE', 'give --area <area> or --worktree <path>');
        if (o.keepBranch && !o.worktree)
          throw new WorkkitError('USAGE', '--keep-branch goes with --worktree');
        if (o.worktree) {
          const cwd = o.projectRoot ? resolve(o.projectRoot) : process.cwd();
          const r = await retireWorktree({
            cwd,
            path: o.worktree,
            keepBranch: Boolean(o.keepBranch),
            manifest: await manifestIfAny(new Git(cwd).mainRoot()),
            home: homeDir(),
          });
          if (o.json) printJson(r);
          else console.log(r.message);
          return;
        }
        const area = o.area as string;
        const ctx = await buildCtx({ projectRoot: o.projectRoot, quiet: Boolean(o.json) });
        const r = await retireArea(ctx, { area });
        if (o.json) printJson(r);
        else {
          console.log(`${chalk.bold(area)} retired: removed ${r.removed}`);
          for (const a of r.archived) console.log(`  archived ${a}`);
          for (const b of r.branchesDeleted) console.log(`  deleted local branch ${b}`);
          for (const b of r.branchesKept)
            console.log(chalk.yellow(`  kept ${b}: not fully on origin`));
        }
      } catch (err) {
        fail(err, Boolean(o.json));
      }
    });
}
