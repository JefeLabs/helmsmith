/** The smallest manifest `validateManifest` accepts; tests spread over it. */
export const minimal = {
  project: 'demo',
  baseBranch: 'develop',
  ports: { services: { frontend: { base: 3000 }, backend: { base: 8443 } } },
  services: {
    backend: { start: 'echo start', stop: 'echo stop', health: 'true' },
    frontend: { start: 'echo start', stop: 'echo stop', health: 'true' },
  },
  scopes: { frontend: ['app-ui/app/{group}/{section}/**'], backend: ['svc/{module}/**'] },
  areas: { 'shop/cart': { module: 'cart' } },
};

/** A stack of two sibling repositories: `db` and `api` run in shop-api, `web` in shop-web. */
export const stackManifest = {
  project: 'shop',
  baseBranch: 'main',
  slots: { count: 4, reserved: [0] },
  ports: { services: { db: { base: 47400 }, api: { base: 47500 }, web: { base: 47600 } } },
  stack: {
    repos: { api: 'shop-api', web: 'shop-web' },
    secrets: [] as string[],
    browser: { open: 'web', allow: [] as string[] },
  },
  services: {
    db: { repo: 'api', start: 'true', stop: 'true', health: 'true' },
    api: { repo: 'api', start: 'true', stop: 'true', health: 'true' },
    web: { repo: 'web', start: 'true', stop: 'true', health: 'true' },
  },
  refresh: [] as { repo?: string; when?: string; always?: boolean; run?: string }[],
  scopes: { frontend: [] as string[], backend: [] as string[] },
  areas: {},
};
