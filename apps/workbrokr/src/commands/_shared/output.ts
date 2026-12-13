import chalk from 'chalk';
import { exitCodeFor, toErrorBody } from '../../core/index.js';

export function printJson(value: unknown): void {
  console.log(JSON.stringify(value, null, 2));
}

/** True when `--json` is among the CLI args, before any `--` terminator. */
export function wantsJson(argv: readonly string[]): boolean {
  for (const arg of argv) {
    if (arg === '--') return false;
    if (arg === '--json') return true;
  }
  return false;
}

/**
 * Print a failure the way every surface agrees on, then exit 2 (refused) or 1 (broken). With
 * `--json` the `{ code, message, details }` body is stdout's one document, so a caller reads one
 * stream, and stderr keeps it as its line too.
 */
export function fail(err: unknown, json: boolean): never {
  const body = toErrorBody(err);
  if (json) {
    const line = JSON.stringify(body);
    process.stdout.write(`${line}\n`);
    console.error(line);
  } else {
    console.error(chalk.red(`${body.code}: ${body.message}`));
    if (body.details) console.error(chalk.gray(`  ${JSON.stringify(body.details)}`));
  }
  process.exit(exitCodeFor(body.code));
}

export function warn(line: string): void {
  console.error(chalk.yellow(`! ${line}`));
}
