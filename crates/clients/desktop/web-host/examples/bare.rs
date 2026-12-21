//! The bare proof window: the web view the app's documents use, with
//! everything GPUI draws over it, and nothing else of the app. A person runs
//! it and looks; no test does.
//!
//! - `cargo run -p helmsmith-web-host --example bare`: two pages in a dock,
//!   beneath GPUI's content.
//! - `… -- --document`: the built document page in the first tab, with a
//!   made-up file and diff. Run `npm run build` in `web/` first.
//! - `… -- --above`: the first page as wry leaves it, above GPUI's content,
//!   hidden while something is open over it.

#[cfg(not(target_os = "macos"))]
fn main() {
    println!("This proof runs on macOS only.");
}

#[cfg(target_os = "macos")]
#[path = "bare/document.rs"]
mod document;
#[cfg(target_os = "macos")]
#[path = "bare/page.rs"]
mod page;
#[cfg(target_os = "macos")]
#[path = "bare/window.rs"]
mod window;

#[cfg(target_os = "macos")]
gpui_kit::actions!(bare, [Quit, CloseWindow]);

#[cfg(target_os = "macos")]
fn main() {
    let mut mode = window::Mode::Pages;
    for argument in std::env::args().skip(1) {
        mode = match argument.as_str() {
            "--document" => window::Mode::Document,
            "--above" => window::Mode::Above,
            other => {
                eprintln!("unknown argument {other}: there are --document and --above");
                std::process::exit(2);
            }
        };
    }
    window::run(mode);
}
