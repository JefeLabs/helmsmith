// Loaded before every test file, unit and e2e. Every git call of a test run, the product's own
// included, reads no global or system config: a developer's ~/.gitconfig (a global excludes file
// that ignores `vendor/`, say) would change what the tests judge.
process.env.GIT_CONFIG_GLOBAL = '/dev/null';
process.env.GIT_CONFIG_NOSYSTEM = '1';
