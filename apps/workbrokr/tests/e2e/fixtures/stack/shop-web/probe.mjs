#!/usr/bin/env node
// The e2e stack's health check: `node probe.mjs <port>` exits 0 when GET /health answers 200.
// With FAIL_HEALTH=1 it prints the stack's secret and fails, as a careless check might.
const port = process.argv[2];
if (process.env.FAIL_HEALTH === '1') {
  process.stdout.write(`${process.env.PAYMENTS_TEST_KEY}\n`);
  process.exit(1);
}
try {
  const r = await fetch(`http://127.0.0.1:${port}/health`, { signal: AbortSignal.timeout(1500) });
  process.exit(r.status === 200 ? 0 : 1);
} catch {
  process.exit(1);
}
