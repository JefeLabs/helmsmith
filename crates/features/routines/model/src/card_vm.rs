//! The Routines view's cards: one per routine of the shown runtime, by
//! label, each with its schedule, its next run and its last result; and the
//! lines said over them.

use helmsmith_desktop_model::full_view_vm::{CardStatus, ItemCard, Listing};
use helmsmith_desktop_model::words::NOT_CONNECTED_TEXT;

use crate::list_vm::{
    RoutineRowVm, CHANGED_OUTSIDE_TEXT, NEWER_TEXT, READING_TEXT, READ_FAILED_TEXT,
};
use crate::routines::RoutinesModel;

/// What the Routines view says with no routines.
pub const ROUTINES_EXPLAINER: &str =
    "A routine runs a prompt by itself, on a schedule or when you run it.";
/// A card's last line, for a routine never run.
pub const NOT_RUN_YET_TEXT: &str = "Not run yet";

/// A card's last line: "Last run: {state}".
pub fn last_run_text(state: &str) -> String {
    format!("Last run: {state}")
}

/// The card of `row`: its label as its name; the runs that need the person
/// as its status, else that a newer Helmsmith made it, else that it changed
/// outside the app; its schedule, its next run, and its last run's state
/// ([`NOT_RUN_YET_TEXT`] for none). Every card opens; greyed while not
/// connected.
pub fn routine_card(row: &RoutineRowVm) -> ItemCard {
    let status = match &row.needs_you {
        Some(text) => Some(CardStatus {
            text: text.clone(),
            token: "status-warn",
        }),
        None if row.newer => Some(CardStatus {
            text: NEWER_TEXT.to_owned(),
            token: "status-info",
        }),
        None if row.changed_outside => Some(CardStatus {
            text: CHANGED_OUTSIDE_TEXT.to_owned(),
            token: "status-info",
        }),
        None => None,
    };
    let last = row
        .last_run
        .as_deref()
        .map_or_else(|| NOT_RUN_YET_TEXT.to_owned(), last_run_text);
    ItemCard {
        id: row.id.to_string(),
        name: row.label.clone(),
        status,
        lines: std::iter::once(row.schedule.clone())
            .chain(row.next.clone())
            .chain([last])
            .collect(),
        opens: true,
        muted: row.greyed,
        pinned: false,
    }
}

/// The Routines view's listing: `rows`' cards, and over them that the
/// runtime is not connected, that the routines are being read, or that the
/// first read failed.
pub fn routines_listing(model: &RoutinesModel, rows: &[RoutineRowVm], connected: bool) -> Listing {
    let read = model.routines().is_some();
    let failed = !read && model.failure().is_some();
    let mut notes = Vec::new();
    if !connected {
        notes.push(NOT_CONNECTED_TEXT.to_owned());
    }
    if failed {
        notes.push(READ_FAILED_TEXT.to_owned());
    } else if !read {
        notes.push(READING_TEXT.to_owned());
    }
    Listing {
        items: rows.iter().map(routine_card).collect(),
        notes,
        read,
        failed,
    }
}
