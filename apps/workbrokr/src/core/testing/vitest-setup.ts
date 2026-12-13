import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { afterAll } from 'vitest';

// Loaded before every test file, unit and e2e. Every git call of a test run, the product's own
// included, reads no global or system config: a developer's ~/.gitconfig (a global excludes file
// that ignores `vendor/`, say) would change what the tests judge.
process.env.GIT_CONFIG_GLOBAL = '/dev/null';
process.env.GIT_CONFIG_NOSYSTEM = '1';
// Nor the default global ignore and attributes files, which git reads from $XDG_CONFIG_HOME/git,
// else ~/.config/git, whatever any config names (gitignore(5), gitattributes(5)): an empty folder.
const emptyConfigHome = mkdtempSync(join(tmpdir(), 'wk-xdg-'));
process.env.XDG_CONFIG_HOME = emptyConfigHome;
afterAll(() => rmSync(emptyConfigHome, { recursive: true, force: true }));
