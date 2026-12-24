//! What the Skills view logs as a pack's page opens and a skill's text is
//! read: never the text, a pack's or a skill's name, or a description.
//! Headless (`#[gpui_kit::test]`), on fake skill packs commands whose
//! refusal quotes the pack and the skill.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log
//! line, one record of whether anyone wants it, shared by every thread, so a
//! line another test's thread made unwanted could be lost while this test
//! listens.

mod common;

use std::sync::{Arc, Mutex};

use common::skills::{open_with, show_skills, FakeSkills, Reply, SHOP};
use common::steps::{click, frame};
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::views::full_view_frame::ids::card_id;
use helmsmith_protocol::agent_files::FileText;
use helmsmith_skill_packs_desktop::views::skills::{skill_row_id, skill_text_id};
use helmsmith_skill_packs_desktop::SKILLS_VIEW;

/// Collects formatted `tracing` output.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Captured {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|e| e.into_inner())).into_owned()
    }
}

#[gpui_kit::test]
fn opening_a_pack_and_a_skill_logs_no_text_or_name(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _listening = tracing::subscriber::set_default(subscriber);

    let marker = "private-marker-of-the-text";
    let fake = FakeSkills::default();
    fake.set_text(
        SHOP,
        "checkout",
        Reply::Answer(FileText::Text {
            text: format!("# Checkout\n{marker}\n"),
            truncated: false,
        }),
    );
    // The refusal quotes the pack and the skill, as a daemon's might.
    fake.set_text(SHOP, "refunds", Reply::Status(500, "internal"));
    let shell = open_with(cx, fake, Vec::new());
    show_skills(cx, &shell);
    click(cx, shell.window, card_id(SKILLS_VIEW, SHOP));
    click(cx, shell.window, skill_row_id("checkout"));
    click(cx, shell.window, skill_row_id("refunds"));
    frame(cx, shell.window);
    assert!(common::steps::drawn(
        cx,
        shell.window,
        skill_text_id("refunds")
    ));

    let logged = captured.text();
    let failed: Vec<&str> = logged
        .lines()
        .filter(|line| line.contains("skill text read failed"))
        .collect();
    assert_eq!(failed.len(), 1, "the failed read is logged once: {logged}");
    assert!(
        failed.iter().all(|line| line.contains("500")),
        "with its kind: {failed:?}"
    );
    for private in [marker, SHOP, "checkout", "refunds", "Use when doing"] {
        assert!(
            !logged.contains(private),
            "no line holds {private:?}: {logged}"
        );
    }
}
