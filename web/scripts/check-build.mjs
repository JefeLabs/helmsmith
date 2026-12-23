import { existsSync, readFileSync, readdirSync } from "node:fs";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";

const html = readFileSync("dist/index.html", "utf8");
const head = html.slice(html.indexOf("<head"), html.indexOf("</head>"));
const firstScript = head.indexOf("<script");
assert.ok(firstScript >= 0, "no script in head");
const charsetAt = head.indexOf("<meta charset");
const cspAt = head.indexOf('http-equiv="Content-Security-Policy"');
assert.ok(charsetAt >= 0 && charsetAt < 1024, "charset must be within the first 1024 bytes");
assert.ok(cspAt > charsetAt, "CSP meta must follow charset");
assert.ok(cspAt < firstScript, "CSP meta must precede the first script");
const boot = /<script>([\s\S]*?)<\/script>/.exec(head.slice(firstScript));
assert.ok(boot && head.slice(firstScript).startsWith("<script>"), "first script must be the attribute-less bootstrap");
assert.ok(boot[1].includes("__helmsmithApplyTheme"), "bootstrap not inlined");
const hash = createHash("sha256").update(boot[1], "utf8").digest("base64");
const csp = /http-equiv="Content-Security-Policy" content="([^"]*)"/.exec(head)[1];
assert.ok(csp.includes(`'sha256-${hash}'`), "CSP hash must equal sha256 of the bootstrap");
assert.ok(csp.startsWith("default-src 'none'"), "CSP default-src");
assert.ok(csp.includes("connect-src 'none'"), "CSP must enforce connect-src 'none'");
assert.ok(!/connect-src[^;]*(127\.0\.0\.1:\*|localhost:\*)/.test(csp), "CSP must not allow wildcard loopback ports");
assert.ok(!/unsafe-inline|unsafe-eval/.test(csp.replace("style-src-attr 'unsafe-inline'", "")), "CSP too loose");
const firstSheet = head.search(/<link[^>]*stylesheet|<style/);
assert.ok(firstSheet < 0 || firstScript < firstSheet, "bootstrap must precede first <link>/<style>");

const cssFiles = readdirSync("dist/assets").filter((f) => f.endsWith(".css"));
assert.ok(cssFiles.length > 0, "no built css");
const css = cssFiles.map((f) => readFileSync(`dist/assets/${f}`, "utf8")).join("\n");
assert.ok(css.includes("--color-background"), "css lacks --color-background");
assert.ok(css.includes("--color-card-2"), "css lacks --color-card-2");
assert.ok(css.includes("--color-center-pane"), "css lacks --color-center-pane");
assert.ok(!/\.bg-center-pane\s*\{[^}]*background-position/.test(css), ".bg-center-pane must not be a background-position rule");
assert.ok(
  /\.bg-center-pane\s*\{[^}]*background-color\s*:\s*var\(--(?:color-)?center-pane\)/.test(css),
  "css lacks the bg-center-pane background-color utility",
);
assert.ok(/\[data-theme=["']?smith-dark["']?\]/.test(css), "css lacks smith-dark rule");

// The chat page's own JavaScript: what `dist/index.html` names. The document page's editor has code of its own
// that these words appear in.
const chatScripts = [
  ...html.matchAll(/<script[^>]*\ssrc="([^"]+)"/g),
  ...html.matchAll(/<link[^>]*\srel="modulepreload"[^>]*\shref="([^"]+)"/g),
].map((m) => m[1]);
assert.ok(chatScripts.length > 0, "index.html names no script");
const js = chatScripts.map((src) => readFileSync(`dist${src}`, "utf8")).join("\n");
assert.ok(!js.includes("smith-dev-query-fallback"), "dev query-param fallback leaked into production build");
assert.ok(!js.includes("URLSearchParams"), "URLSearchParams in production build");
assert.ok(!js.includes("location.search"), "location.search in production build");
assert.ok(!js.includes('"daemon"'), "dev query key leaked into production build");

// The document and flow pages: charset, the document's policy, then the theme bootstrap as a file, all before
// anything else loads, and no inline script.
const policyLine = /^export const DOCUMENT_CSP = "([^"]*)";$/m.exec(readFileSync("src/document/csp.ts", "utf8"));
assert.ok(policyLine, "src/document/csp.ts must hold the policy on one line");
const documentCsp = policyLine[1];
const cspOf = (page) => /http-equiv="Content-Security-Policy" content="([^"]*)"/.exec(page)?.[1];
assert.notEqual(csp, documentCsp, "index.html must not carry the document's CSP");
for (const policy of [csp, documentCsp]) assert.ok(!policy.includes("unsafe-eval"), "CSP allows eval");

function checkFilePage(name) {
  const page = readFileSync(`dist/${name}`, "utf8");
  assert.equal(cspOf(page), documentCsp, `${name} must carry the document's CSP`);
  const order = [
    page.indexOf("<meta charset"),
    page.indexOf('http-equiv="Content-Security-Policy"'),
    page.search(/<script\s+src="\/theme-bootstrap\.js"\s*><\/script>/),
    page.search(/<script[^>]*type="module"|<link|<style/),
  ];
  assert.ok(
    order.every((at, i) => at > (i === 0 ? -1 : order[i - 1])),
    `${name} must hold charset, CSP, the theme bootstrap (a plain script), then the rest`,
  );
  assert.ok(order[0] < 1024, `${name}'s charset must be within the first 1024 bytes`);
  for (const [tag] of page.matchAll(/<script[^>]*>/g)) {
    assert.ok(/\ssrc="/.test(tag), `${name} must hold no inline script`);
  }
}
checkFilePage("document.html");
checkFilePage("flow.html");

// The flow page asks nothing of the network: no font request in any stylesheet or page.
for (const file of [
  ...readdirSync("dist").filter((f) => f.endsWith(".html")),
  ...readdirSync("dist/assets").filter((f) => f.endsWith(".css")).map((f) => `assets/${f}`),
]) {
  assert.ok(!readFileSync(`dist/${file}`, "utf8").includes("fonts.googleapis.com"), `${file} requests a font`);
}
for (const file of ["theme-bootstrap.js", "monaco-editor-LICENSE.txt", "flow-designer-LICENSES.txt"]) {
  assert.ok(existsSync(`dist/${file}`), `no dist/${file}`);
}
assert.ok(
  readdirSync("dist/assets").some((f) => /^editor\.worker-.*\.js$/.test(f)),
  "no editor worker built",
);
console.log("build output OK");
