//! What a document page may say to the app: that it is ready, and that it took the pointer or
//! the keyboard; nothing else.

use helmsmith_web_host::bridge::PageMessage;

#[test]
fn only_ready_and_activated_are_read_from_the_page() {
    assert_eq!(
        PageMessage::parse(r#"{"kind":"ready"}"#),
        Some(PageMessage::Ready)
    );
    assert_eq!(
        PageMessage::parse(r#"{"kind":"activated"}"#),
        Some(PageMessage::Activated)
    );
    let padded = format!(r#"{{"kind":"ready","pad":"{}"}}"#, "x".repeat(4096));
    for message in [
        r#"{"kind":"request"}"#,
        r#"{"kind":"open_external","href":"https://example.com"}"#,
        r#"{"kind":"menu","x":1,"y":2}"#,
        "{}",
        "not json",
        padded.as_str(),
    ] {
        assert_eq!(PageMessage::parse(message), None, "{message}");
    }
}
