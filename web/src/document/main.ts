// The document page: a read-only viewer of one file, or of one file's diff. It asks for nothing but its own
// document: it says it is ready, and the app pushes the document and the theme to it.
import "../styles.css";
import "monaco-editor/basic-languages/monaco.contribution.js";
import "monaco-editor/features/codicon/register.js"; // the font of the signs a diff marks its lines with
import * as monaco from "monaco-editor/editor/editor.api.js";
import EditorWorker from "monaco-editor/editor/editor.worker.js?worker";
import { documentView, editorColour, type DocumentContent, type DocumentView } from "./view";

type DocumentWindow = {
  MonacoEnvironment?: { getWorker(): Worker };
  __helmsmithApplyTheme?: (state: unknown) => void;
  __helmsmithOnEvent?: (event: { type?: unknown; data?: unknown } | null) => void;
  __SMITH_BRIDGE__?: { ready(): void };
};

const page = window as unknown as DocumentWindow;
page.MonacoEnvironment = { getWorker: () => new EditorWorker() };

const THEME = "helmsmith";
const FONT_SIZE = 13;

const notes = elementOf("notes");
const fileElement = elementOf("file");
const diffElement = elementOf("diff");

let fileEditor: monaco.editor.IStandaloneCodeEditor | undefined;
let diffEditor: monaco.editor.IStandaloneDiffEditor | undefined;

function elementOf(id: string): HTMLElement {
  const element = document.getElementById(id);
  if (!element) throw new Error(`the page has no #${id}`);
  return element;
}

function rootStyle(property: string): string {
  return getComputedStyle(document.documentElement).getPropertyValue(property);
}

function fontSize(): number {
  const scale = Number.parseFloat(rootStyle("--text-scale"));
  return FONT_SIZE * (Number.isFinite(scale) ? scale : 1);
}

function options() {
  return {
    readOnly: true,
    domReadOnly: true,
    automaticLayout: true,
    scrollBeyondLastLine: false,
    links: false,
    minimap: { enabled: true },
    fontSize: fontSize(),
  } satisfies monaco.editor.IEditorOptions;
}

/** Gives the editor the page's own colours, as the theme's bootstrap has just set them. */
function useTheme(): void {
  const background = editorColour(rootStyle("--center-pane-hex"));
  const foreground = editorColour(rootStyle("--center-pane-foreground-hex"));
  monaco.editor.defineTheme(THEME, {
    base: document.documentElement.style.colorScheme === "light" ? "vs" : "vs-dark",
    inherit: true,
    rules: [],
    colors: {
      ...(background && { "editor.background": background }),
      ...(foreground && { "editor.foreground": foreground }),
    },
  });
  monaco.editor.setTheme(THEME);
  fileEditor?.updateOptions({ fontSize: fontSize() });
  diffEditor?.updateOptions({ fontSize: fontSize() });
}

function show(view: DocumentView): void {
  // As text, never as markup: a sentence may come from the app.
  notes.replaceChildren(
    ...view.notes.map((note) => {
      const line = document.createElement("p");
      line.textContent = note;
      return line;
    }),
  );
  notes.hidden = view.notes.length === 0;
  fileElement.hidden = view.mode !== "file";
  diffElement.hidden = view.mode !== "diff";
  if (view.mode === "file") showFile(view.text, view.language);
  else dropFile();
  if (view.mode === "diff") showDiff(view.original, view.modified, view.language);
  else dropDiff();
}

/** The same document read again keeps the place the person scrolled to. */
function showFile(text: string, language: string): void {
  fileEditor ??= monaco.editor.create(fileElement, { ...options(), model: null });
  const place = fileEditor.saveViewState();
  const old = fileEditor.getModel();
  fileEditor.setModel(monaco.editor.createModel(text, language));
  old?.dispose();
  if (place) fileEditor.restoreViewState(place);
}

function dropFile(): void {
  fileEditor?.getModel()?.dispose();
  fileEditor?.dispose();
  fileEditor = undefined;
}

function showDiff(original: string, modified: string, language: string): void {
  diffEditor ??= monaco.editor.createDiffEditor(diffElement, {
    ...options(),
    originalEditable: false,
    renderSideBySide: true,
    useInlineViewWhenSpaceIsLimited: false,
  });
  const place = diffEditor.saveViewState();
  const old = diffEditor.getModel();
  diffEditor.setModel({
    original: monaco.editor.createModel(original, language),
    modified: monaco.editor.createModel(modified, language),
  });
  old?.original.dispose();
  old?.modified.dispose();
  if (place) diffEditor.restoreViewState(place);
}

function dropDiff(): void {
  const old = diffEditor?.getModel();
  diffEditor?.dispose();
  diffEditor = undefined;
  old?.original.dispose();
  old?.modified.dispose();
}

const applyTheme = page.__helmsmithApplyTheme;
page.__helmsmithApplyTheme = (state) => {
  applyTheme?.(state);
  useTheme();
};
useTheme();

page.__helmsmithOnEvent = (event) => {
  if (event?.type !== "document") return;
  show(documentView(event.data as DocumentContent, monaco.languages.getLanguages()));
};
page.__SMITH_BRIDGE__?.ready();
