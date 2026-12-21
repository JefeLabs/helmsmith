//! `install_vm` is pure: its code, read here beside it, names no window,
//! runtime, clock, environment, file or log.

/// The module is pure: no window, no runtime, no clock read, no
/// environment, no file of its own, and nothing logged. Its code (not its
/// comments) names none of them.
#[test]
fn the_module_is_pure_and_logs_nothing() {
    let source = include_str!("../src/install_vm.rs");
    let code: String = source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    // When this was written its code was 627 lines: an emptied module would
    // pass every word below.
    assert!(
        code.lines().count() > 300,
        "install_vm's code is {} lines, not more than 300",
        code.lines().count()
    );
    for word in [
        "gpui",
        "tokio",
        "Instant::now",
        "SystemTime",
        "std::env",
        "env::var",
        "std::fs",
        "File::",
        "tracing",
        "log::",
        "println!",
        "eprintln!",
        "dbg!",
        "thread::",
    ] {
        assert!(!code.contains(word), "install_vm's code names {word}");
    }
}
