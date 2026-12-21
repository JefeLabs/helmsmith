//! `helmsmith://app`: the files of one folder, the built web pages.

use std::fs;
use std::path::{Path, PathBuf};

use url::Url;

/// The scheme the pages are loaded from.
pub const SCHEME: &str = "helmsmith";

/// The one host of the scheme.
pub const HOST: &str = "app";

/// What the document page may load and reach: its own files, and nothing on
/// any network. Every answer carries it as a header, the editor worker's
/// script too, since a worker takes its policy from its own answer and not
/// from the page's meta tag. Only styles may be inline: the editor writes
/// its own `<style>` elements.
pub const DOCUMENT_CSP: &str = "default-src 'none'; script-src 'self'; \
style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; worker-src 'self'; \
connect-src 'none'; base-uri 'none'; form-action 'none'";

/// One answer of the scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    /// The HTTP status: 200, or 404 for anything that is not served.
    pub status: u16,
    /// The headers, the content's type first.
    pub headers: Vec<(&'static str, &'static str)>,
    /// The file's bytes.
    pub body: Vec<u8>,
}

impl Served {
    fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: vec![
                ("Content-Type", content_type),
                ("X-Content-Type-Options", "nosniff"),
                ("Cache-Control", "no-cache"),
                ("Content-Security-Policy", DOCUMENT_CSP),
            ],
            body,
        }
    }

    /// The answer's `Content-Type`.
    pub fn content_type(&self) -> &'static str {
        self.headers
            .first()
            .map_or("application/octet-stream", |(_, value)| value)
    }
}

/// Answers `url` with a file under `web_root`: the page at `/` is
/// `index.html`. Anything else (another scheme or host, a path that leaves
/// the folder, by its segments or through a link, a folder, a missing file)
/// is the same 404, which says nothing of what was asked.
pub fn serve(web_root: &Path, url: &str) -> Served {
    let found = file_of(web_root, url).and_then(|file| {
        let body = fs::read(&file).ok()?;
        Some(Served::new(200, content_type_of(&file), body))
    });
    found.unwrap_or_else(|| Served::new(404, "text/plain; charset=utf-8", b"Not found".to_vec()))
}

/// The file `url` names under `web_root`, when it is one.
fn file_of(web_root: &Path, url: &str) -> Option<PathBuf> {
    let url = Url::parse(url).ok()?;
    let ours = url.scheme() == SCHEME
        && url.host_str() == Some(HOST)
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none();
    if !ours {
        return None;
    }
    let path = url.path();
    let path = path.strip_prefix('/').unwrap_or(path);
    let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
    let name = if name.is_empty() { "index.html" } else { name };
    let mut file = web_root.to_path_buf();
    let folders = (!folders.is_empty()).then(|| folders.split('/'));
    for segment in folders.into_iter().flatten().chain([name]) {
        if !plain_segment(segment) {
            return None;
        }
        file.push(segment);
    }
    let root = web_root.canonicalize().ok()?;
    let file = file.canonicalize().ok()?;
    (file.starts_with(&root) && file.is_file()).then_some(file)
}

/// Whether `segment` is a plain name: none of the ways to write another
/// folder, nor an escape, which no file of the pages needs.
fn plain_segment(segment: &str) -> bool {
    !matches!(segment, "" | "." | "..") && !segment.contains(['%', '\\'])
}

/// The type a file is served as, by its extension.
fn content_type_of(file: &Path) -> &'static str {
    match file.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}
