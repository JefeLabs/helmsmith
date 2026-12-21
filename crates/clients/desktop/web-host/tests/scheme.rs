//! What `helmsmith://app` serves: the files under one folder, each with its
//! type and the document page's policy, and nothing outside it.

use std::fs;
use std::path::PathBuf;

use helmsmith_test_support::repo_root;
use helmsmith_web_host::scheme::{serve, DOCUMENT_CSP};
use tempfile::TempDir;

/// The files of the served folder.
const FILES: [&str; 10] = [
    "index.html",
    "document.html",
    "assets/app-1a2b.js",
    "assets/app-1a2b.css",
    "assets/editor.worker-3c4d.js",
    "icon.svg",
    "font.woff2",
    "codicon.ttf",
    "data.json",
    "LICENSE",
];

/// A served folder, `root`, with a file beside it that is never served.
struct Pages {
    _dir: TempDir,
    root: PathBuf,
}

fn pages() -> Pages {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no temporary folder: {e}"));
    let root = dir.path().join("root");
    fs::create_dir_all(root.join("assets")).unwrap_or_else(|e| panic!("no assets folder: {e}"));
    for file in FILES {
        fs::write(root.join(file), format!("the text of {file}"))
            .unwrap_or_else(|e| panic!("{file} was not written: {e}"));
    }
    fs::write(dir.path().join("secret.txt"), "outside")
        .unwrap_or_else(|e| panic!("the file outside was not written: {e}"));
    Pages { _dir: dir, root }
}

#[test]
fn pages_and_assets_are_served_with_their_types() {
    let pages = pages();
    for (url, file, content_type) in [
        ("helmsmith://app/", "index.html", "text/html; charset=utf-8"),
        (
            "helmsmith://app/index.html",
            "index.html",
            "text/html; charset=utf-8",
        ),
        (
            "helmsmith://app/document.html",
            "document.html",
            "text/html; charset=utf-8",
        ),
        (
            "helmsmith://app/assets/app-1a2b.js",
            "assets/app-1a2b.js",
            "text/javascript; charset=utf-8",
        ),
        (
            "helmsmith://app/assets/app-1a2b.css",
            "assets/app-1a2b.css",
            "text/css; charset=utf-8",
        ),
        ("helmsmith://app/icon.svg", "icon.svg", "image/svg+xml"),
        ("helmsmith://app/font.woff2", "font.woff2", "font/woff2"),
        ("helmsmith://app/codicon.ttf", "codicon.ttf", "font/ttf"),
        ("helmsmith://app/data.json", "data.json", "application/json"),
        (
            "helmsmith://app/LICENSE",
            "LICENSE",
            "application/octet-stream",
        ),
    ] {
        let served = serve(&pages.root, url);
        assert_eq!(
            (served.status, served.content_type()),
            (200, content_type),
            "{url}"
        );
        assert_eq!(
            served.body,
            fs::read(pages.root.join(file)).unwrap(),
            "{url}"
        );
    }
}

#[test]
fn every_answer_carries_the_document_csp() {
    let pages = pages();
    for url in [
        "helmsmith://app/document.html",
        "helmsmith://app/assets/editor.worker-3c4d.js",
        "helmsmith://app/assets/app-1a2b.js",
        "helmsmith://app/missing.js",
    ] {
        let served = serve(&pages.root, url);
        assert_eq!(served.headers[0].0, "Content-Type", "{url}");
        assert_eq!(
            &served.headers[1..],
            &[
                ("X-Content-Type-Options", "nosniff"),
                ("Cache-Control", "no-cache"),
                ("Content-Security-Policy", DOCUMENT_CSP),
            ],
            "{url}"
        );
    }
}

#[test]
fn a_missing_file_is_not_found() {
    let pages = pages();
    let served = serve(&pages.root, "helmsmith://app/missing.js");
    assert_eq!(
        (served.status, served.content_type(), served.body.as_slice()),
        (404, "text/plain; charset=utf-8", &b"Not found"[..])
    );
}

#[test]
fn a_folder_is_not_found() {
    let pages = pages();
    assert_eq!(serve(&pages.root, "helmsmith://app/assets").status, 404);
    assert_eq!(serve(&pages.root, "helmsmith://app/assets/").status, 404);
}

#[test]
fn a_path_out_of_the_root_is_not_found() {
    let pages = pages();
    for url in [
        "helmsmith://app/../secret.txt",
        "helmsmith://app/%2e%2e/secret.txt",
        "helmsmith://app/assets/..%2fsecret.txt",
        "helmsmith://app/assets\\..\\..\\secret.txt",
        "helmsmith://app//secret.txt",
        "helmsmith://app//index.html",
        "helmsmith://app/assets//app-1a2b.js",
        "helmsmith://evil/index.html",
        "helmsmith://app:1/index.html",
        "helmsmith://user@app/index.html",
        "http://app/index.html",
        "not a url",
    ] {
        assert_eq!(serve(&pages.root, url).status, 404, "{url}");
    }
}

#[cfg(unix)]
#[test]
fn a_link_out_of_the_root_is_not_found() {
    let pages = pages();
    std::os::unix::fs::symlink("../secret.txt", pages.root.join("link.txt")).unwrap();
    assert_eq!(serve(&pages.root, "helmsmith://app/link.txt").status, 404);
}

#[test]
fn the_header_is_the_page_s_policy() {
    let page = fs::read_to_string(repo_root().join("web/src/document/csp.ts")).unwrap();
    let line = format!("export const DOCUMENT_CSP = \"{DOCUMENT_CSP}\";");
    assert!(
        page.lines().any(|own| own == line),
        "the page's policy and the header are one"
    );
}
