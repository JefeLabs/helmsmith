import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { DOCUMENT_CSP } from "./src/document/csp.ts";
import { designerAliases, designerBuild, designerPackage } from "./scripts/designer.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const designDir = path.resolve(here, "../design");

const bootstrapFile = path.join(designDir, "generated/theme-bootstrap.js");
const DOCUMENT_PAGE = "document.html";
const FLOW_PAGE = "flow.html";
/** The pages held to the document's policy, which load the theme bootstrap as a file. */
const FILE_BOOTSTRAP_PAGES = [DOCUMENT_PAGE, FLOW_PAGE];

// The chat page (`index.html`): inlines the generated theme bootstrap as the first <script> in <head> so the
// theme is applied before any stylesheet paints. In the built page the head is ordered: charset, CSP meta (with
// the bootstrap's sha256), bootstrap, rest.
const CSP = (hash: string) =>
  [
    "default-src 'none'",
    `script-src 'self' 'sha256-${hash}'`,
    "style-src 'self'",
    "style-src-attr 'unsafe-inline'",
    "img-src 'self' data:",
    "font-src 'self'",
    "connect-src 'none'",
    "base-uri 'none'",
    "form-action 'none'",
  ].join("; ");

// Writes the policy right after <meta charset>, before anything it governs, then `rest`.
function insertPolicy(html: string, policy: string, rest = ""): string {
  const charset = /<meta charset="[^"]*"\s*\/?>/i.exec(html);
  if (!charset) throw new Error("the page must contain <meta charset>");
  const insert = `\n    <meta http-equiv="Content-Security-Policy" content="${policy}" />${rest}`;
  const at = charset.index + charset[0].length;
  return html.slice(0, at) + insert + html.slice(at);
}

function themeBootstrap(): Plugin {
  return {
    name: "helmsmith-theme-bootstrap",
    transformIndexHtml: {
      order: "post",
      handler(html, ctx) {
        // The document page loads the bootstrap as a file, so its policy needs no hash.
        if (FILE_BOOTSTRAP_PAGES.includes(path.basename(ctx.filename))) {
          return ctx.server ? html : insertPolicy(html, DOCUMENT_CSP);
        }
        const children = readFileSync(bootstrapFile, "utf8").replace(/<\/script/gi, "<\\/script");
        if (ctx.server) return [{ tag: "script", children, injectTo: "head-prepend" }];
        const hash = createHash("sha256").update(children, "utf8").digest("base64");
        return insertPolicy(html, CSP(hash), `\n    <script>${children}</script>`);
      },
    },
  };
}

// The files the document and flow pages need beside what Vite bundles: the theme bootstrap, which they load
// before their first paint, the editor's licence, and the licences of what flow-designer bundles.
function documentFiles(): Plugin {
  return {
    name: "helmsmith-document-files",
    configureServer(server) {
      server.middlewares.use("/theme-bootstrap.js", (_request, response) => {
        response.setHeader("Content-Type", "text/javascript; charset=utf-8");
        response.end(readFileSync(bootstrapFile));
      });
    },
    generateBundle() {
      const emit = (fileName: string, from: string) =>
        this.emitFile({ type: "asset", fileName, source: readFileSync(from) });
      emit("theme-bootstrap.js", bootstrapFile);
      emit("monaco-editor-LICENSE.txt", path.join(here, "node_modules/monaco-editor/LICENSE"));
      const licence = (name: string) =>
        `${name}\n\n${readFileSync(path.join(designerPackage, "node_modules", name, "LICENSE"), "utf8")}`;
      this.emitFile({
        type: "asset",
        fileName: "flow-designer-LICENSES.txt",
        source: ["@xyflow/react", "@dagrejs/dagre"].map(licence).join("\n\n"),
      });
    },
  };
}

/** The one Google Fonts request in flow-designer's stylesheet: the page uses the theme's fonts, and asks
 *  nothing of the network. A stylesheet that no longer has exactly one fails the build. */
const FONTS_IMPORT = /@import\s*(?:url\(\s*)?(["'])https:\/\/fonts\.googleapis\.com\/.*?\1\s*\)?\s*;/g;

function noFontRequest(): Plugin {
  const sheet = path.join(designerBuild(), "styles.css");
  return {
    name: "helmsmith-no-font-request",
    enforce: "pre",
    transform(code, id) {
      if (path.resolve(id.split("?")[0] ?? "") !== sheet) return null;
      const found = code.match(FONTS_IMPORT) ?? [];
      if (found.length !== 1) {
        throw new Error(`flow-designer's stylesheet holds ${found.length} font requests, not one`);
      }
      return { code: code.replace(FONTS_IMPORT, ""), map: null };
    },
  };
}

export default defineConfig({
  plugins: [noFontRequest(), themeBootstrap(), documentFiles(), react(), tailwindcss()],
  resolve: {
    alias: [{ find: "@", replacement: path.resolve(here, "src") }, ...designerAliases()],
    dedupe: ["react", "react-dom"],
  },
  build: {
    rollupOptions: { input: { index: "index.html", document: DOCUMENT_PAGE, flow: FLOW_PAGE } },
  },
  worker: { format: "es" },
  server: { fs: { allow: [here, designDir, designerPackage, path.resolve(here, "../platform/harness/flow-spec")] } },
});
