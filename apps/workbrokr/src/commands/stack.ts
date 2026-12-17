import type { Command } from 'commander';
import { buildCtx } from '../lib/context.js';
import {
  describeStack,
  parseReposArg,
  stackDown,
  stackReap,
  stackRestart,
  stackStatus,
  stackTouch,
  stackUp,
} from '../lib/stack.js';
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
  stack
    .command('status')
    .description(
      "The project's instances, or one: state, step, slot, ports; each running one's services are probed once. Not activity: it does not touch",
    )
    .option('--instance <name>', 'one instance only')
    .option('--no-probe', 'do not probe the services')
    .option('--json', 'print as JSON')
    .action(async (o: { instance?: string; probe: boolean; json?: boolean }) => {
      try {
        const ctx = await buildCtx({ cwd: process.cwd(), quiet: Boolean(o.json) });
        const r = await stackStatus(ctx, { instance: o.instance, probe: o.probe });
        if (o.json) {
          printJson(r);
          return;
        }
        console.log(r.message);
        for (const v of r.instances) {
          console.log(v.message);
          for (const s of v.services)
            console.log(`  ${s.name}  ${s.port ?? '-'}  ${healthWord(s.healthy)}  ${s.folder}`);
        }
      } catch (err) {
        fail(err, Boolean(o.json));
      }
    });
  stack
    .command('touch')
    .description("Move an instance's idle stop to its idle hours from now")
    .requiredOption('--instance <name>', 'the instance name')
    .option('--json', 'print as JSON')
    .action(async (o: { instance: string; json?: boolean }) => {
      try {
        const ctx = await buildCtx({ cwd: process.cwd(), quiet: Boolean(o.json) });
        const v = await stackTouch(ctx, { instance: o.instance });
        if (o.json) printJson(v);
        else console.log(v.message);
      } catch (err) {
        fail(err, Boolean(o.json));
      }
    });
  stack
    .command('restart')
    .description(
      "Restart a running instance's services, or one of them: stop, refresh their repositories, start. The secrets the stack declares must be in this command's environment, as for up",
    )
    .requiredOption('--instance <name>', 'the instance name')
    .option('--service <name>', 'one service of the stack only')
    .option('--json', 'print as JSON')
    .action(async (o: { instance: string; service?: string; json?: boolean }) => {
      try {
        const ctx = await buildCtx({ cwd: process.cwd(), quiet: Boolean(o.json) });
        const v = await stackRestart(ctx, { instance: o.instance, service: o.service });
        if (o.json) printJson(v);
        else console.log(v.message);
      } catch (err) {
        fail(err, Boolean(o.json));
      }
    });
  stack
    .command('down')
    .description(
      'Stop an instance and free its slot; with --purge, also remove the data its services keep for the slot. An instance that is not running is no error',
    )
    .requiredOption('--instance <name>', 'the instance name')
    .option('--purge', "run each service's purge for the slot (its Compose volumes, for example)")
    .option('--json', 'print as JSON')
    .action(async (o: { instance: string; purge?: boolean; json?: boolean }) => {
      try {
        const ctx = await buildCtx({ cwd: process.cwd(), quiet: Boolean(o.json) });
        const d = await stackDown(ctx, { instance: o.instance, purge: Boolean(o.purge) });
        if (o.json) {
          printJson(d);
          return;
        }
        console.log(d.message);
        if (d.purgeSkipped) console.log(`Its data was not removed: ${d.purgeSkipped}.`);
      } catch (err) {
        fail(err, Boolean(o.json));
      }
    });
  stack
    .command('reap')
    .description(
      "Stop the project's instances past their idle time, and starts whose command is gone, and free their slots; their data stays for the slot's next holder to purge. Never an effort",
    )
    .option('--dry-run', 'list what would be stopped without touching anything')
    .option('--json', 'print as JSON')
    .action(async (o: { dryRun?: boolean; json?: boolean }) => {
      try {
        const ctx = await buildCtx({ cwd: process.cwd(), quiet: Boolean(o.json) });
        const r = await stackReap(ctx, { dryRun: Boolean(o.dryRun) });
        if (o.json) {
          printJson(r);
          return;
        }
        console.log(r.message);
        for (const x of r.reaped)
          console.log(`  ${x.instance}  slot ${x.slot}  ${x.reason}  expired ${x.expiredAt}`);
      } catch (err) {
        fail(err, Boolean(o.json));
      }
    });
}

const healthWord = (healthy: boolean | null) =>
  healthy === null ? 'not probed' : healthy ? 'healthy' : 'not healthy';
