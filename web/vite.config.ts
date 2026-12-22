import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import tailwindcss from "@tailwindcss/vite";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { DOCUMENT_CSP } from "./src/document/csp.ts";

const here = path.dirname(fileURLToPath(import.meta.url));
const designDir = path.resolve(here, "../design");

const bootstrapFile = path.join(designDir, "generated/theme-bootstrap.js");
const DOCUMENT_PAGE = "document.html";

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
        if (path.basename(ctx.filename) === DOCUMENT_PAGE) {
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

// The files the document page needs beside what Vite bundles: the theme bootstrap, which it loads before its
// first paint, and the editor's licence.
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
    },
  };
}

export default defineConfig({
  plugins: [themeBootstrap(), documentFiles(), react(), tailwindcss()],
  resolve: { alias: { "@": path.resolve(here, "src") } },
  build: { rollupOptions: { input: { index: "index.html", document: DOCUMENT_PAGE } } },
  worker: { format: "es" },
  server: { fs: { allow: [here, designDir] } },
});
