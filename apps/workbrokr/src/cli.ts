import { createCli } from '@helmsmith/cli-kit';
import { CommanderError } from 'commander';
import { fail, wantsJson } from './commands/_shared/output.js';
import { registerAudit } from './commands/audit.js';
import { registerEnv } from './commands/env.js';
import { registerFinish } from './commands/finish.js';
import { registerHook } from './commands/hook.js';
import { registerInit } from './commands/init.js';
import { registerMcp } from './commands/mcp.js';
import { registerPlugin } from './commands/plugin.js';
import { registerPr } from './commands/pr.js';
import { registerPromote } from './commands/promote.js';
import { registerReap } from './commands/reap.js';
import { registerReset } from './commands/reset.js';
import { registerRetire } from './commands/retire.js';
import { registerStack } from './commands/stack.js';
import { registerStart } from './commands/start.js';
import { registerStatus } from './commands/status.js';
import { WorkkitError } from './core/index.js';
import { VERSION } from './version.js';

const { program } = createCli({
  name: 'work',
  version: VERSION,
  description:
    'Area-based work: start, promote, status, pr, reset, finish, reap, retire, audit, stack.',
});

// Decided from argv before commander parses, so a usage error under --json prints its document
// too. Set before any registerX(): commander copies these settings onto each subcommand as
// `.command()` makes it.
const json = wantsJson(process.argv.slice(2));
if (json) {
  program.exitOverride();
  program.configureOutput({ outputError: () => {} });
}

registerInit(program);
registerStart(program);
registerPromote(program);
registerStatus(program);
registerEnv(program);
registerPr(program);
registerFinish(program);
registerReap(program);
registerReset(program);
registerRetire(program);
registerAudit(program);
registerHook(program);
registerMcp(program);
registerPlugin(program);
registerStack(program);

program.parseAsync(process.argv).catch((err: unknown) => {
  if (err instanceof CommanderError) {
    if (err.exitCode === 0) process.exit(0); // --help, --version
    fail(
      new WorkkitError('USAGE', err.message.replace(/^error: /, ''), { commander: err.code }),
      true,
    );
  }
  if (json) fail(err, true);
  console.error(err instanceof Error ? err.message : String(err));
  process.exit(1);
});
