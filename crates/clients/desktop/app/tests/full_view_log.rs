//! What a full view's frame logs as its cards, a page, the switcher's search
//! and next and previous are used: the view's id, kinds and counts, never an
//! item's id or name, a card's line or the search's text. Headless
//! (`#[gpui_kit::test]`), with the stand-in "Lists" view.
//!
//! A test binary of its own, with one test: `tracing` keeps, for each log line, one record of
//! whether anyone wants it, shared by every thread, so a line another test's thread made
//! unwanted could be lost while this test listens.

mod common;

use std::sync::{Arc, Mutex};

use common::full_view_lists::*;
use common::steps::{click, frame, with_window};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::TestAppContext;
use helmsmith_desktop_app::app::desktop_model::full_view_vm::ItemCard;
use helmsmith_desktop_app::app::views::full_view_frame::ids::{card_id, crumb_id, switcher_id};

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

const PRIVATE_ID: &str = "payroll-reconciliation";
const PRIVATE_NAME: &str = "Quarterly payroll reconciliation";
const PRIVATE_LINE: &str = "owed to the confidential vendor";
const SEARCH: &str = "payroll";

/// The stand-in's items with one private item between two others.
fn items() -> Vec<ItemCard> {
    let mut private = item(PRIVATE_ID, true);
    private.name = PRIVATE_NAME.to_owned();
    private.lines = vec![PRIVATE_LINE.to_owned()];
    vec![item("alpha", true), private, item("gamma", true)]
}

#[gpui_kit::test]
fn the_frame_logs_none_of_an_item(cx: &mut TestAppContext) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || writer.clone())
        .finish();
    let _listening = tracing::subscriber::set_default(subscriber);

    let shell = open(cx, items(), (1200., 800.));
    open_view(cx, &shell);
    click(cx, shell.window, card_id(LISTS, PRIVATE_ID));
    assert_eq!(
        stand(|stand| stand.shown.clone()).as_deref(),
        Some(PRIVATE_ID)
    );
    click(cx, shell.window, switcher_id(LISTS));
    with_window(cx, shell.window, |window, cx| window.input(SEARCH, cx));
    frame(cx, shell.window);
    press(cx, shell.window, "enter");
    press(cx, shell.window, "cmd-]");
    press(cx, shell.window, "cmd-[");
    click(cx, shell.window, crumb_id(LISTS));
    change(cx, shell.window, |stand| {
        stand.items.retain(|item| item.id != PRIVATE_ID);
    });

    let text = captured.text();
    assert!(
        text.contains("full view"),
        "the frame's lines were heard: {text}"
    );
    for private in [PRIVATE_ID, PRIVATE_NAME, PRIVATE_LINE, SEARCH, "Quarterly"] {
        assert!(!text.contains(private), "the log holds {private:?}: {text}");
    }
}
