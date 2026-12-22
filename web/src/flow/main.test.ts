import { afterEach, expect, test, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
});

test("the page draws its own right-click menu, so the app's is not asked for", async () => {
  document.body.innerHTML = '<div id="root" class="flow-page"></div>';
  vi.stubGlobal("__SMITH_BRIDGE__", { ready: vi.fn(), send: vi.fn() });
  await import("./main");
  expect((window as unknown as { __helmsmithOwnMenu?: boolean }).__helmsmithOwnMenu).toBe(true);
});
