// e2e fixture: a stack over three repositories. shop-api runs a db and an api, shop-web a web, each
// a tiny HTTP service; the stack declares one secret, which its refresh entry writes to a proof file.
export default {
  project: 'shop-e2e',
  baseBranch: 'main',
  slots: { count: 4, reserved: [0] },
  ports: { services: { db: { base: 47700 }, api: { base: 47800 }, web: { base: 47900 } } },
  stack: {
    repos: { api: 'shop-api', web: 'shop-web' },
    secrets: ['PAYMENTS_TEST_KEY'],
    browser: { open: 'web', allow: [] },
  },
  services: {
    db: {
      repo: 'api',
      start: 'node http.mjs --port $PORT_DB --name db',
      stop: 'true',
      health: 'node probe.mjs $PORT_DB',
      healthTimeoutMs: 20000,
      purge: 'echo "$COMPOSE_PROJECT_NAME" >> "$PROOF_DIR/purged"',
    },
    api: {
      repo: 'api',
      start: 'node http.mjs --port $PORT_API --name api',
      stop: 'true',
      health: 'node probe.mjs $PORT_API',
      healthTimeoutMs: 20000,
    },
    web: {
      repo: 'web',
      start: 'node http.mjs --port $PORT_WEB --name web',
      stop: 'true',
      health: 'node probe.mjs $PORT_WEB',
      healthTimeoutMs: 20000,
    },
  },
  refresh: [{ repo: 'api', always: true, run: 'node env-echo.mjs' }],
  scopes: { frontend: [], backend: [] },
  areas: {},
};
