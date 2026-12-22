// Builds the throughput page alone, into `live/dist`: it is a measure, and never part of the app's pages.
import path from "node:path";
import { fileURLToPath } from "node:url";
import { defineConfig } from "vite";

const here = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig({
  root: here,
  build: { outDir: "dist", emptyOutDir: true, rollupOptions: { input: path.join(here, "live.html") } },
});
