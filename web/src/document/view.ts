// What the document page shows for the content the app pushes to it. Pure: the editor is `main.ts`'s.

export type FileText =
  | { kind: "text"; text: string; truncated: boolean }
  | { kind: "binary"; size: number };

export type DiffSide = FileText | { kind: "absent" };

export type DocumentContent =
  | { state: "file"; name: string; text: FileText }
  | { state: "diff"; name: string; original: DiffSide; modified: DiffSide }
  | { state: "failed"; message: string };

/** A language of the editor, as it registers them. */
export type Language = { id: string; extensions?: string[]; filenames?: string[] };

export type DocumentView =
  | { mode: "file"; language: string; text: string; notes: string[] }
  | { mode: "diff"; language: string; original: string; modified: string; notes: string[] }
  | { mode: "message"; notes: string[] };

export const CUT_NOTE = "This file is longer than 1 MiB; only its start is shown.";

export function documentView(content: DocumentContent, languages: Language[]): DocumentView {
  if (content.state === "failed") return { mode: "message", notes: [content.message] };
  const sides = content.state === "file" ? [content.text] : [content.original, content.modified];
  const notes = notesOf(sides);
  if (sides.some((side) => side.kind === "binary")) return { mode: "message", notes };
  const language = languageOf(content.name, languages);
  if (content.state === "file") return { mode: "file", language, text: textOf(content.text), notes };
  return {
    mode: "diff",
    language,
    original: textOf(content.original),
    modified: textOf(content.modified),
    notes,
  };
}

/** What is said of the sides, each sentence once: a side that is not text, or, when all are, one that was cut. */
function notesOf(sides: DiffSide[]): string[] {
  const binary = sides.flatMap((side) =>
    side.kind === "binary" ? [`This file is not text (${sizeWords(side.size)}).`] : [],
  );
  if (binary.length > 0) return [...new Set(binary)];
  return sides.some((side) => side.kind === "text" && side.truncated) ? [CUT_NOTE] : [];
}

function textOf(side: DiffSide): string {
  return side.kind === "text" ? side.text : "";
}

/** The language of a file by its whole name, else by its longest known extension, else plain text. */
export function languageOf(name: string, languages: Language[]): string {
  const lower = name.toLowerCase();
  const named = languages.find((language) =>
    language.filenames?.some((filename) => filename.toLowerCase() === lower),
  );
  if (named) return named.id;
  let best = { id: "plaintext", length: 0 };
  for (const { id, extensions = [] } of languages) {
    for (const extension of extensions) {
      if (extension.length > best.length && lower.endsWith(extension.toLowerCase())) {
        best = { id, length: extension.length };
      }
    }
  }
  return best.id;
}

export function sizeWords(bytes: number): string {
  if (bytes < 1024) return bytes === 1 ? "1 byte" : `${bytes} bytes`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
}

/** A custom property's value as the editor takes a colour, `#rrggbb` in lower case; null for anything else. */
export function editorColour(value: string): string | null {
  const colour = value.trim().toLowerCase();
  return /^#[0-9a-f]{6}$/.test(colour) ? colour : null;
}
