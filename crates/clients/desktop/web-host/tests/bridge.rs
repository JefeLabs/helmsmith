//! What each page may say to the app, by the kind of tab it is for: a document's page, that it
//! is ready and that it took the pointer or the keyboard; a flow page, those and its own five
//! messages; a chat, nothing.

use helmsmith_center_host::{FeaturePage, TabKind};
use helmsmith_protocol::agent_files::DocumentRef;
use helmsmith_protocol::flow_page::{FlowPageMessage, MAX_FLOW_MESSAGE};
use helmsmith_web_host::bridge::PageMessage;

fn document() -> TabKind {
    TabKind::Document {
        agent_id: "agent-1".into(),
        document: DocumentRef::File {
            path: "src/a.rs".into(),
        },
    }
}

fn flow() -> TabKind {
    TabKind::Feature {
        page: FeaturePage::Flow,
        key: "6d1f0d4e-27a4-4f3c-9c1e-0b8f1f8b2c11".into(),
    }
}

/// A flow message whose whole text is exactly `bytes` long.
fn flow_message_of(bytes: usize) -> String {
    let head = r#"{"kind":"typing","round":1,"text":""#;
    let tail = r#""}"#;
    format!(
        "{head}{}{tail}",
        "x".repeat(bytes - head.len() - tail.len())
    )
}

#[test]
fn only_ready_and_activated_are_read_from_a_document_page() {
    let kind = document();
    assert_eq!(
        PageMessage::parse(&kind, r#"{"kind":"ready"}"#),
        Some(PageMessage::Ready)
    );
    assert_eq!(
        PageMessage::parse(&kind, r#"{"kind":"activated"}"#),
        Some(PageMessage::Activated)
    );
    let padded = format!(r#"{{"kind":"ready","pad":"{}"}}"#, "x".repeat(4096));
    for message in [
        r#"{"kind":"request"}"#,
        r#"{"kind":"open_external","href":"https://example.com"}"#,
        r#"{"kind":"menu","x":1,"y":2}"#,
        r#"{"kind":"typing","round":1,"text":null}"#,
        "{}",
        "not json",
        padded.as_str(),
    ] {
        assert_eq!(PageMessage::parse(&kind, message), None, "{message}");
    }
}

#[test]
fn each_page_says_only_its_own_messages() {
    let typing = r#"{"kind":"typing","round":1,"text":null}"#;
    assert_eq!(PageMessage::parse(&document(), typing), None);
    assert_eq!(
        PageMessage::parse(&flow(), typing),
        Some(PageMessage::Flow(FlowPageMessage::Typing {
            round: 1,
            text: None
        }))
    );
    assert_eq!(
        PageMessage::parse(&flow(), r#"{"kind":"ready"}"#),
        Some(PageMessage::Ready)
    );
    let chat = TabKind::Chat {
        agent_id: "agent-1".into(),
    };
    assert_eq!(PageMessage::parse(&chat, r#"{"kind":"ready"}"#), None);

    let largest = flow_message_of(MAX_FLOW_MESSAGE);
    assert!(PageMessage::parse(&flow(), &largest).is_some());
    let over = flow_message_of(MAX_FLOW_MESSAGE + 1);
    assert_eq!(PageMessage::parse(&flow(), &over), None);

    for message in [
        r#"{"kind":"request"}"#,
        r#"{"kind":"typing","round":1,"text":null,"extra":1}"#,
        r#"{"kind":"layout","round":1,"layout":{"a":{"x":1e999,"y":0}}}"#,
    ] {
        assert_eq!(PageMessage::parse(&flow(), message), None, "{message}");
    }
}

#[test]
fn a_flow_message_prints_no_flow() {
    let message = PageMessage::parse(
        &flow(),
        r#"{"kind":"flow","round":2,"flow":{"id":"private-flow-name","nodes":[],"edges":[]},"ask":null,"unapplied":false}"#,
    );
    let printed = format!("{message:?}");
    assert!(
        printed.contains("Flow") && !printed.contains("private-flow-name"),
        "{printed}"
    );
}
