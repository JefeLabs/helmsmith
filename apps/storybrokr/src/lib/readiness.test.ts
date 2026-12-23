import { createServer, type Server } from 'node:http';
import type { Socket } from 'node:net';
import { afterEach, describe, expect, it } from 'vitest';
import { LogBuffer } from './logbuffer.js';
import { fetchStories, parseIndex, waitForReady } from './readiness.js';

const INDEX = {
  v: 5,
  entries: {
    'core-atoms-button--primary': {
      id: 'core-atoms-button--primary',
      type: 'story',
      title: 'Core/Atoms/Button',
      name: 'Primary',
      importPath: './src/Button.stories.tsx',
    },
    'core-atoms-button--docs': {
      id: 'core-atoms-button--docs',
      type: 'docs',
      title: 'Core/Atoms/Button',
      name: 'Docs',
      importPath: './src/Button.stories.tsx',
    },
  },
};

// Every server listens on port 0: the system picks a free port, so a run never collides
// with another run of this file (or anything else) holding a fixed one.
function listenOnFreePort(s: Server): Promise<number> {
  return new Promise((res, rej) => {
    s.once('error', rej);
    s.listen(0, '127.0.0.1', () => {
      const addr = s.address();
      if (addr === null || typeof addr === 'string') {
        rej(new Error('the test server has no TCP port'));
        return;
      }
      res(addr.port);
    });
  });
}

async function serveIndex(ready: () => boolean): Promise<{ server: Server; port: number }> {
  const server = createServer((req, r) => {
    if (req.url === '/index.json' && ready()) {
      r.writeHead(200, { 'content-type': 'application/json' });
      r.end(JSON.stringify(INDEX));
    } else {
      r.writeHead(503);
      r.end();
    }
  });
  const port = await listenOnFreePort(server);
  return { server, port };
}

const never = new Promise<number | null>(() => {});

describe('readiness', () => {
  const servers: Server[] = [];
  afterEach(async () => {
    await Promise.all(servers.map((s) => new Promise((r) => s.close(r))));
    servers.length = 0;
  });

  it('parseIndex keeps stories only and builds both URLs', () => {
    expect(parseIndex(INDEX, 6100)).toEqual([
      {
        id: 'core-atoms-button--primary',
        title: 'Core/Atoms/Button',
        name: 'Primary',
        importPath: './src/Button.stories.tsx',
        url: 'http://127.0.0.1:6100/?path=/story/core-atoms-button--primary',
        iframeUrl: 'http://127.0.0.1:6100/iframe.html?id=core-atoms-button--primary&viewMode=story',
      },
    ]);
  });

  it('resolves once the index answers and the banner has printed, in either order', async () => {
    let ready = false;
    const { server, port } = await serveIndex(() => ready);
    servers.push(server);
    const log = new LogBuffer();
    const p = waitForReady({ port, log, exited: never, timeoutMs: 5000, pollMs: 20 });
    log.push(`│   - Local:   http://localhost:${port}/   │\n`);
    ready = true;
    const stories = await p;
    expect(stories).toHaveLength(1);
  });

  it('rejects BOOT_FAILED with a log tail when the process exits first', async () => {
    const log = new LogBuffer();
    log.push('Error: boom\n');
    const exited = Promise.resolve(1);
    await expect(
      waitForReady({ port: 6182, log, exited, timeoutMs: 5000, pollMs: 20 }),
    ).rejects.toMatchObject({
      code: 'BOOT_FAILED',
      logTail: ['Error: boom'],
    });
  });

  it('rejects BOOT_TIMEOUT when nothing becomes ready in time', async () => {
    const log = new LogBuffer();
    await expect(
      waitForReady({ port: 6183, log, exited: never, timeoutMs: 150, pollMs: 20 }),
    ).rejects.toMatchObject({
      code: 'BOOT_TIMEOUT',
    });
  });

  it('rejects BOOT_FAILED for a failure line logged before waitForReady was called', async () => {
    const log = new LogBuffer();
    log.push('SB_CORE-SERVER_0002: port 6184 is in use\n');
    await expect(
      waitForReady({ port: 6184, log, exited: never, timeoutMs: 5000, pollMs: 20 }),
    ).rejects.toMatchObject({
      code: 'BOOT_FAILED',
      logTail: ['SB_CORE-SERVER_0002: port 6184 is in use'],
    });
  });

  it('fetchStories times out instead of hanging when the server never responds', async () => {
    const sockets = new Set<Socket>();
    const server = createServer((_req, _res) => {
      // Deliberately never call res.end() to simulate a hung connection.
    });
    server.on('connection', (s) => sockets.add(s));
    const port = await listenOnFreePort(server);
    try {
      const start = Date.now();
      const stories = await fetchStories(port, 100);
      expect(stories).toBeNull();
      expect(Date.now() - start).toBeLessThan(1000);
    } finally {
      for (const s of sockets) s.destroy();
      await new Promise((r) => server.close(r));
    }
  });

  it('does not treat a broad "Error: Failed to" line as fatal', async () => {
    const { server, port } = await serveIndex(() => true);
    servers.push(server);
    const log = new LogBuffer();
    log.push('Error: Failed to fetch dynamically imported module ./Broken.stories.tsx\n');
    log.push(`│   - Local:   http://localhost:${port}/   │\n`);
    const stories = await waitForReady({
      port,
      log,
      exited: never,
      timeoutMs: 5000,
      pollMs: 20,
    });
    expect(stories).toHaveLength(1);
  });
});
