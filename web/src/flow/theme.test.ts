import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, test } from "vitest";
import { designerBuild } from "../../scripts/designer.mjs";

const css = readFileSync(path.join(__dirname, "flow.css"), "utf8");

/** Every `--flow-*` property set in the designer's `.flow-designer` rule. */
function rootTokens(sheet: string): string[] {
  const rule = /\.flow-designer\{([^}]*)\}/.exec(sheet)?.[1] ?? "";
  return [...new Set([...rule.matchAll(/(--flow-[a-z-]+):/g)].map((m) => m[1] as string))];
}

describe("the flow page's theme", () => {
  test("every colour token of the designer is set from the theme", () => {
    const tokens = rootTokens(readFileSync(path.join(designerBuild(), "styles.css"), "utf8"));
    expect(tokens.length).toBeGreaterThan(30);
    for (const token of tokens) expect(css).toContain(`${token}:`);
  });

  test("the zoom buttons, the grid and the fonts are the theme's", () => {
    for (const property of [
      "--xy-controls-button-background-color:",
      "--xy-controls-button-color:",
      "--xy-controls-button-border-color:",
    ]) {
      expect(css).toContain(property);
    }
    expect(css).toMatch(/\.react-flow__background-pattern\.lines\s*\{\s*stroke:/);
    expect(css).toMatch(/\.react-flow__edge-text\s*\{\s*font-family: var\(--font-mono\) !important/);
    expect(css).toMatch(/html\s*\{\s*font-size: 16px;/);
  });

  test("its colours are the theme's variables, never literals", () => {
    expect(css).not.toMatch(/#[0-9a-fA-F]{3,8}\b/);
    expect(css).not.toMatch(/\b(rgb|rgba|hsl|hsla|oklch|oklab|lab|lch)\(\s*[-+.\d]/);
  });
});
