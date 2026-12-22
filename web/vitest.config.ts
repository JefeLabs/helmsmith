import path from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";
import { designerAliases } from "./scripts/designer.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  resolve: {
    alias: [{ find: "@", replacement: path.resolve(here, "src") }, ...designerAliases()],
    dedupe: ["react", "react-dom"],
  },
  test: {
    environment: "jsdom",
    include: ["{src,live}/**/*.test.{ts,tsx}"],
    // flow-designer's library build is transformed, not loaded by node, so its React is the page's own
    // (`dedupe`), never a second copy found beside the package.
    server: { deps: { inline: [/flow-designer\/dist-lib\//] } },
  },
});
