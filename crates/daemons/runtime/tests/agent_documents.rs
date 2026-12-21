//! One file of an agent's folder (`GET /v1/agents/{id}/file`): read as text or said to be
//! binary, never through a link, and each value of the agent's environment in it masked
//! before it is cut at 1 MiB. The world it runs in is `common::agent_files`.
mod common;

use std::os::unix::fs::symlink;

use common::agent_files::{file, refusal, write_bytes, FixedEnv, World};
use helmsmith_protocol::agent_files::{FileText, MAX_FILE_TEXT};
use helmsmith_protocol::ids::AgentId;
use serde_json::{json, Value};

/// A made-up value of the agent's environment, 64 bytes, whose first four bytes appear in no
/// other test file.
const V: &str = "Zq9!made-up-value-for-the-file-route-tests-0123456789abcdefghijk";

/// The answer's text and whether it was cut, failing on anything else.
fn text_of_answer(answer: (u16, Value)) -> (String, bool) {
    assert_eq!(answer.0, 200, "{}", answer.1);
    match serde_json::from_value::<FileText>(answer.1) {
        Ok(FileText::Text { text, truncated }) => (text, truncated),
        other => panic!("not a text: {other:?}"),
    }
}

/// A world whose agents' environment holds `TOKEN=V`, an agent in its folder `work`, and
/// the folder.
async fn world() -> (World, std::sync::Arc<FixedEnv>, AgentId, std::path::PathBuf) {
    let env = FixedEnv::new(vec![("TOKEN", V.to_owned())]);
    let w = World::with_env(env.clone()).await;
    let dir = w.folder("work");
    let agent = w.agent(&dir, false).await;
    (w, env, agent.id, dir)
}

#[test]
fn the_value_is_64_bytes() {
    assert_eq!(V.len(), 64);
}

#[tokio::test]
async fn a_file_is_read_as_text() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "src/login.rs", b"fn main() {}\n");
    assert_eq!(
        w.get(&file(id, "src/login.rs")).await,
        (
            200,
            json!({"kind": "text", "text": "fn main() {}\n", "truncated": false})
        )
    );
}

#[tokio::test]
async fn a_long_file_is_cut_at_a_character_boundary() {
    let (w, _, id, dir) = world().await;
    // `é` is two bytes, and the cut falls between them.
    write_bytes(
        &dir,
        "long.txt",
        format!("{}é", "a".repeat(MAX_FILE_TEXT - 1)).as_bytes(),
    );
    let (text, truncated) = text_of_answer(w.get(&file(id, "long.txt")).await);
    assert_eq!((text.len(), truncated), (MAX_FILE_TEXT - 1, true));
}

#[tokio::test]
async fn a_binary_file_says_its_size() {
    let (w, _, id, dir) = world().await;
    let mut bytes = b"abc\0".to_vec();
    bytes.resize(2048, b'x');
    write_bytes(&dir, "a.bin", &bytes);
    assert_eq!(
        w.get(&file(id, "a.bin")).await,
        (200, json!({"kind": "binary", "size": 2048}))
    );
}

#[tokio::test]
async fn a_path_out_of_the_folder_is_refused() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "src/a.rs", b"");
    write_bytes(&dir, ".git/config", b"");
    for path in [
        "",
        "/etc/hosts",
        "%2Fetc%2Fhosts",
        "../x",
        "src/../x",
        "./src",
        "src//a.rs",
        "a%5Cb",
        "a%00b",
        ".git/config",
        "src/.GIT/x",
        "missing.rs",
    ] {
        assert_eq!(
            refusal(w.get(&file(id, path)).await),
            (400, "invalid_path".into()),
            "{path}"
        );
    }
    // `path` once, and only once.
    let twice = format!("{}&path=src/a.rs", file(id, "src/a.rs"));
    assert_eq!(refusal(w.get(&twice).await).0, 400);
    let none = format!("/v1/agents/{id}/file");
    assert_eq!(refusal(w.get(&none).await), (400, "invalid_path".into()));
}

#[tokio::test]
async fn a_link_is_never_followed() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "src/login.rs", b"x");
    write_bytes(&w.root, "secret.txt", b"outside");
    let link = |to: &str, at: &str| {
        symlink(to, dir.join(at)).unwrap_or_else(|e| panic!("no link: {e}"));
    };
    link("src/login.rs", "in.txt");
    link("../secret.txt", "out.txt");
    link("src", "linked");
    for path in ["in.txt", "out.txt", "linked/login.rs"] {
        assert_eq!(
            refusal(w.get(&file(id, path)).await),
            (400, "invalid_path".into()),
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_folder_is_refused() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "src/a.rs", b"");
    assert_eq!(
        refusal(w.get(&file(id, "src")).await),
        (400, "invalid_path".into())
    );
}

#[tokio::test]
async fn a_secret_in_a_file_is_masked() {
    let (w, _, id, dir) = world().await;
    write_bytes(&dir, "env.txt", format!("key = {V}\n").as_bytes());
    let (text, _) = text_of_answer(w.get(&file(id, "env.txt")).await);
    assert_eq!(text, "key = [TOKEN]\n");
}

#[tokio::test]
async fn a_secret_across_the_cut_is_masked() {
    // V starts 3 bytes before the cut and the file ends with it: read whole, masked, then cut
    // inside its mark. Cut first, its first 3 bytes would show.
    let (w, _, id, dir) = world().await;
    let start = "a".repeat(MAX_FILE_TEXT - 3);
    write_bytes(&dir, "cut.txt", format!("{start}{V}").as_bytes());
    let (text, truncated) = text_of_answer(w.get(&file(id, "cut.txt")).await);
    assert!(truncated);
    // Compared by its length and its end: a 1 MiB text is no message to read.
    assert_eq!(text.len(), MAX_FILE_TEXT);
    assert_eq!(&text[MAX_FILE_TEXT - 6..], "aaa[TO");
}

#[tokio::test]
async fn a_secret_at_the_read_s_end_never_shows() {
    // Each mark is 57 bytes shorter than V, so the masked read is far under 1 MiB, and its
    // last line is a part of V the read's end cut.
    let (w, _, id, dir) = world().await;
    let line = format!("{V}\n");
    let many = line.repeat(MAX_FILE_TEXT / line.len() + 10);
    write_bytes(&dir, "many.txt", many.as_bytes());
    let (text, truncated) = text_of_answer(w.get(&file(id, "many.txt")).await);
    assert!(truncated);
    assert!(!text.contains(&V[..4]), "the start of a value showed");
    assert!(text.starts_with("[TOKEN]\n[TOKEN]\n"));
}

#[tokio::test]
async fn a_refused_or_binary_read_resolves_nothing() {
    let (w, env, id, dir) = world().await;
    write_bytes(&dir, "a.bin", b"abc\0");
    assert_eq!(w.get(&file(id, "../x")).await.0, 400);
    assert_eq!(w.get(&file(id, "missing.rs")).await.0, 400);
    assert_eq!(
        w.get(&file(id, "a.bin")).await,
        (200, json!({"kind": "binary", "size": 4}))
    );
    assert_eq!(env.reads(), 0);
}

#[tokio::test]
async fn the_environment_is_resolved_once_for_reads() {
    let (w, env, id, dir) = world().await;
    write_bytes(&dir, "src/login.rs", b"fn main() {}\n");
    for _ in 0..2 {
        assert_eq!(w.get(&file(id, "src/login.rs")).await.0, 200);
    }
    assert_eq!(env.reads(), 1);
}

#[tokio::test]
async fn a_closed_or_unknown_agent_is_refused() {
    let (w, _, id, _) = world().await;
    assert_eq!(
        refusal(w.get(&file(AgentId::new(), "a.rs")).await),
        (404, "agent_not_found".into())
    );
    let (status, _) = w.api.post(&format!("/v1/agents/{id}/close"), "").await;
    assert_eq!(status, 204);
    assert_eq!(
        refusal(w.get(&file(id, "a.rs")).await),
        (409, "agent_closed".into())
    );
}
