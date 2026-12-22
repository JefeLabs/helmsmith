import { expect, test } from "vitest";
import contents from "./fixtures/contents.json";
import {
  CUT_NOTE,
  documentView,
  editorColour,
  languageOf,
  sizeWords,
  type DocumentContent,
  type Language,
} from "./view";

const LANGS: Language[] = [
  { id: "plaintext", extensions: [".txt"] },
  { id: "rust", extensions: [".rs"] },
  { id: "typescript", extensions: [".ts", ".tsx"] },
  { id: "dockerfile", extensions: [".dockerfile"], filenames: ["Dockerfile"] },
];

const FAILED = "Could not read the agent's files. Press ↻ to try again.";

test("a file shows its text in its language", () => {
  const view = documentView(
    {
      state: "file",
      name: "login.rs",
      text: { kind: "text", text: "fn main() {}", truncated: false },
    },
    LANGS,
  );
  expect(view).toEqual({ mode: "file", language: "rust", text: "fn main() {}", notes: [] });
});

test("a cut file says so", () => {
  expect(
    documentView(
      { state: "file", name: "a.ts", text: { kind: "text", text: "x", truncated: true } },
      LANGS,
    ),
  ).toEqual({ mode: "file", language: "typescript", text: "x", notes: [CUT_NOTE] });
});

test("a binary file shows its sentence and no editor", () => {
  expect(
    documentView({ state: "file", name: "a.png", text: { kind: "binary", size: 2048 } }, LANGS),
  ).toEqual({ mode: "message", notes: ["This file is not text (2.0 KiB)."] });
});

test("an added file's diff has an empty original, a deleted file's an empty modified", () => {
  const text = { kind: "text", text: "a\n", truncated: false } as const;
  expect(
    documentView(
      { state: "diff", name: "a.rs", original: { kind: "absent" }, modified: text },
      LANGS,
    ),
  ).toEqual({ mode: "diff", language: "rust", original: "", modified: "a\n", notes: [] });
  expect(
    documentView(
      { state: "diff", name: "a.rs", original: text, modified: { kind: "absent" } },
      LANGS,
    ),
  ).toEqual({ mode: "diff", language: "rust", original: "a\n", modified: "", notes: [] });
});

test("a diff with a binary side shows the binary sentence", () => {
  expect(
    documentView(
      {
        state: "diff",
        name: "a.png",
        original: { kind: "absent" },
        modified: { kind: "binary", size: 12 },
      },
      LANGS,
    ),
  ).toEqual({ mode: "message", notes: ["This file is not text (12 bytes)."] });
});

test("a diff with two binary sides says each size, and one sentence when they are the same", () => {
  const diff = (original: number, modified: number) =>
    documentView(
      {
        state: "diff",
        name: "a.png",
        original: { kind: "binary", size: original },
        modified: { kind: "binary", size: modified },
      },
      LANGS,
    );
  expect(diff(12, 2048)).toEqual({
    mode: "message",
    notes: ["This file is not text (12 bytes).", "This file is not text (2.0 KiB)."],
  });
  expect(diff(12, 12)).toEqual({ mode: "message", notes: ["This file is not text (12 bytes)."] });
});

test("a cut side says so once", () => {
  const cut = { kind: "text", text: "x", truncated: true } as const;
  expect(
    documentView({ state: "diff", name: "a.rs", original: cut, modified: cut }, LANGS).notes,
  ).toEqual([CUT_NOTE]);
});

test("a failed read shows its message", () => {
  expect(documentView({ state: "failed", message: FAILED }, LANGS)).toEqual({
    mode: "message",
    notes: [FAILED],
  });
});

test("sizes are words", () => {
  expect([1, 12, 1023, 2048, 3 * 1048576].map(sizeWords)).toEqual([
    "1 byte",
    "12 bytes",
    "1023 bytes",
    "2.0 KiB",
    "3.0 MiB",
  ]);
  expect([0, 1024, 1048576].map(sizeWords)).toEqual(["0 bytes", "1.0 KiB", "1.0 MiB"]);
});

test("a name with no known extension is plain text", () => {
  expect([languageOf("NOTES", LANGS), languageOf("Dockerfile", LANGS)]).toEqual([
    "plaintext",
    "dockerfile",
  ]);
});

test("an extension is read in any case, and the longest one wins", () => {
  const languages: Language[] = [
    { id: "html", extensions: [".html"] },
    { id: "template", extensions: [".tpl.html"] },
  ];
  expect([languageOf("LOGIN.RS", LANGS), languageOf("a.tpl.html", languages)]).toEqual([
    "rust",
    "template",
  ]);
});

test("the theme's hex colours are Monaco's, anything else is not", () => {
  expect(
    [
      " #1B2C3D", // theme-lint: allow
      "#123456", // theme-lint: allow
      "oklch(0.22 0.012 260)", // theme-lint: allow
      "rgb(1, 2, 3)", // theme-lint: allow
      "#12345",
      "",
    ].map(editorColour),
  ).toEqual([
    "#1b2c3d", // theme-lint: allow
    "#123456", // theme-lint: allow
    null,
    null,
    null,
    null,
  ]);
});

test("the host's contents are read as the page expects", () => {
  for (const { content, expected } of contents) {
    expect(documentView(content as DocumentContent, LANGS)).toEqual(expected);
  }
});
