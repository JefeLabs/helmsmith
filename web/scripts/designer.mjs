// Where the flow page finds flow-designer: the package's own library build in this repository,
// `platform/harness/flow-designer/dist-lib`, never `node_modules`. `web/` is outside the pnpm workspace, and
// the published package lacks what the page needs until its next release.
import { existsSync, readdirSync, statSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, "../..");

/** The package's folder. */
export const designerPackage = path.join(root, "platform/harness/flow-designer");
/** flow-spec's source, which the page's types and the designer's validator are. */
export const flowSpecSource = path.join(root, "platform/harness/flow-spec/src");

const HOW = "Build the flow designer first: pnpm --filter @helmsmith/flow-designer run build:lib";

/** The newest change time of any file under `folder`. */
function newest(folder) {
  let latest = 0;
  for (const entry of readdirSync(folder, { withFileTypes: true })) {
    const at = path.join(folder, entry.name);
    latest = Math.max(latest, entry.isDirectory() ? newest(at) : statSync(at).mtimeMs);
  }
  return latest;
}

/**
 * The absolute `dist-lib` folder of flow-designer's library build. Throws, saying how to build it, when it
 * is missing or older than any file of the package's `src/` or of flow-spec's `src/`.
 */
export function designerBuild() {
  const dist = path.join(designerPackage, "dist-lib");
  const files = ["flow-designer.js", "styles.css", "types/lib.d.ts"].map((file) => path.join(dist, file));
  if (!files.every((file) => existsSync(file))) throw new Error(HOW);
  const built = Math.min(...files.map((file) => statSync(file).mtimeMs));
  const sources = Math.max(newest(path.join(designerPackage, "src")), newest(flowSpecSource));
  if (built < sources) throw new Error(`${HOW} (the build is older than its sources)`);
  return dist;
}

/**
 * The aliases both Vite configs give the page: the library build, its stylesheet, and flow-spec's source; and
 * React, always `web/`'s own. The library build imports React from where it lies, beside the package, where
 * another copy is installed; two copies of React cannot share one page.
 */
export function designerAliases() {
  const dist = designerBuild();
  const react = path.join(here, "../node_modules");
  return [
    { find: /^react-dom(\/.*)?$/, replacement: `${path.join(react, "react-dom")}$1` },
    { find: /^react(\/.*)?$/, replacement: `${path.join(react, "react")}$1` },
    { find: /^@helmsmith\/flow-designer\/styles\.css$/, replacement: path.join(dist, "styles.css") },
    { find: /^@helmsmith\/flow-designer$/, replacement: path.join(dist, "flow-designer.js") },
    { find: /^@helmsmith\/flow-spec$/, replacement: path.join(flowSpecSource, "index.ts") },
  ];
}
