// The document page's policy: its own files, and no network. The page's meta tag carries it, and the desktop
// app sends the same text as a header with every file, so the editor worker is held to it too. One line, as
// `check-build.mjs` and the app's own test read it.
export const DOCUMENT_CSP = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; worker-src 'self'; connect-src 'none'; base-uri 'none'; form-action 'none'";
