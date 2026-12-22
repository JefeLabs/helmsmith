//! The bare proof window: the web view the app's documents use, with
//! everything GPUI draws over it, and nothing else of the app. A person runs
//! it and looks; no test does.
//!
//! - `cargo run -p helmsmith-web-host --example bare`: two pages in a dock,
//!   beneath GPUI's content.
//! - `… -- --document`: the built document page in the first tab, with a
//!   made-up file and diff. Run `npm run build` in `web/` first.
//! - `… -- --flow`: the built flow page in the first tab, opened with a
//!   made-up flow and given its events by the column's buttons; the column
//!   lists each message's kind and size. Build flow-designer's library and
//!   run `npm run build` in `web/` first.
//! - `… -- --above`: the first page as wry leaves it, above GPUI's content,
//!   hidden while something is open over it.
//! - `… --release … -- --live 5000`: the throughput test, at that many
//!   updates a second (1000, 5000 or 20000). `--only page` or `--only native`
//!   after it runs one side alone. Run `npm run build:live` in `web/` first.

#[cfg(not(target_os = "macos"))]
fn main() {
    println!("This proof runs on macOS only.");
}

#[cfg(target_os = "macos")]
#[path = "bare/document.rs"]
mod document;
#[cfg(target_os = "macos")]
#[path = "bare/flow.rs"]
mod flow;
#[cfg(target_os = "macos")]
#[path = "bare/live.rs"]
mod live;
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
    use live::Sides;
    use window::Mode;

    let given: Vec<String> = std::env::args().skip(1).collect();
    let given: Vec<&str> = given.iter().map(String::as_str).collect();
    match given.as_slice() {
        [] => window::run(Mode::Pages),
        ["--document"] => window::run(Mode::Document),
        ["--flow"] => window::run(Mode::Flow),
        ["--above"] => window::run(Mode::Above),
        ["--live", rate] => live::run(rate_of(rate), Sides::Both),
        ["--live", rate, "--only", "page"] => live::run(rate_of(rate), Sides::Web),
        ["--live", rate, "--only", "native"] => live::run(rate_of(rate), Sides::Native),
        _ => usage(),
    }
}

/// The updates a second the throughput test runs at.
#[cfg(target_os = "macos")]
fn rate_of(given: &str) -> usize {
    match given {
        "1000" => 1_000,
        "5000" => 5_000,
        "20000" => 20_000,
        _ => usage(),
    }
}

#[cfg(target_os = "macos")]
fn usage() -> ! {
    eprintln!(
        "give nothing, --document, --flow, --above, or --live 1000|5000|20000 [--only page|native]"
    );
    std::process::exit(2);
}
