//! The desktop app's web pages: the system's web view (WKWebView) in GPUI's
//! native view, so GPUI places it, hides it, gives it the keyboard and draws
//! its own menus and popovers above it; and the scheme its pages are loaded
//! from, `helmsmith://app`, which serves the built web pages and nothing else.
//!
//! The engine is macOS only, as the native view is; the scheme and the edits
//! a page is asked for are plain Rust.

pub mod boot;
pub mod bridge;
pub mod edit;
pub mod menu;
pub mod scheme;
pub mod tabs;

#[cfg(target_os = "macos")]
pub mod embed;
#[cfg(target_os = "macos")]
pub mod host;
