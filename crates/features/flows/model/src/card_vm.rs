//! The Flows view's cards: one per flow of the runtime the Workspace shows,
//! and per draft of a flow never saved, each with its steps, its lamp and
//! where it is kept; and the lines said over them.

use std::collections::BTreeMap;

use helmsmith_desktop_model::full_view_vm::{CardStatus, ItemCard, Listing};
use helmsmith_protocol::flow::FlowList;

use crate::keep::Draft;
use crate::list_vm::{flow_steps, flows_vm, FlowRow, Lamp, UNSAVED_CHANGES};

/// What the Flows view says with no flows.
pub const FLOWS_EXPLAINER: &str =
    "A flow sets out the steps agents take, in order, such as implement and then review.";
/// Over the cards, until the kept files and the list are read.
pub const READING: &str = "Reading the flows…";
/// Over the cards, when the list could not be read.
pub const LIST_FAILED: &str = "Could not read the flows.";

/// What joins the listed steps in a card's steps line. They are in the
/// file's order, not the order they run in, so nothing says they follow
/// one another.
pub const STEPS_JOIN: &str = " · ";

/// The card's line of a flow's steps: `1 step: a`, or `n steps: a · b`,
/// with ` · …` when it has more than are listed; none with none listed.
pub fn steps_line(steps: &[String], count: u32) -> Option<String> {
    if steps.is_empty() {
        return None;
    }
    let count = usize::try_from(count)
        .unwrap_or(usize::MAX)
        .max(steps.len());
    let noun = if count == 1 { "step" } else { "steps" };
    let more = if count > steps.len() {
        format!("{STEPS_JOIN}…")
    } else {
        String::new()
    };
    Some(format!("{count} {noun}: {}{more}", steps.join(STEPS_JOIN)))
}

/// The card of `row`: its id as its name; its lamp as its status (a deletion
/// and a draft never saved in the muted token); its steps, its
/// description's first line and where it is kept, with `Unsaved changes`
/// when this computer keeps edits of it. A deletion is drawn muted.
pub fn flow_card(row: &FlowRow) -> ItemCard {
    let token = match row.lamp {
        Lamp::RunsHere => "status-ok",
        Lamp::CannotRun(_) => "status-warn",
        Lamp::NotValid(_) => "status-error",
        Lamp::Deleted | Lamp::NotSaved => "muted-foreground",
    };
    let mut lines: Vec<String> = steps_line(&row.steps, row.step_count)
        .into_iter()
        .chain(row.description.clone())
        .collect();
    if row.lamp != Lamp::NotSaved {
        lines.push(if row.unsaved {
            format!("{} · {UNSAVED_CHANGES}", row.place)
        } else {
            row.place.clone()
        });
    }
    ItemCard {
        id: row.id.clone(),
        name: row.id.clone(),
        status: Some(CardStatus {
            text: row.lamp.text(),
            token,
        }),
        lines,
        opens: row.can_open,
        muted: row.lamp == Lamp::Deleted,
        pinned: false,
    }
}

/// Before the list is read, a draft's card: its id, its own steps and
/// `Unsaved changes`; it opens.
fn draft_card(id: &str, draft: &Draft) -> ItemCard {
    let (steps, count) = flow_steps(&draft.flow);
    ItemCard {
        id: id.to_owned(),
        name: id.to_owned(),
        status: None,
        lines: steps_line(&steps, count)
            .into_iter()
            .chain([UNSAVED_CHANGES.to_owned()])
            .collect(),
        opens: true,
        muted: false,
        pinned: false,
    }
}

/// The Flows view's listing: `list` once read, the `drafts` this computer
/// keeps once loaded, and whether the last read failed. Its notes: the read
/// that failed, or reading until both are in; then the list's own lines.
/// Before the list, the drafts are listed by id.
pub fn flows_listing(
    list: Option<&FlowList>,
    drafts: Option<&BTreeMap<String, Draft>>,
    failed: bool,
) -> Listing {
    let read = list.is_some() && drafts.is_some();
    let mut notes = Vec::new();
    if failed {
        notes.push(LIST_FAILED.to_owned());
    } else if !read {
        notes.push(READING.to_owned());
    }
    let empty = BTreeMap::new();
    let items = match list {
        Some(list) => {
            let vm = flows_vm(list, drafts.unwrap_or(&empty));
            notes.extend(vm.lines);
            vm.rows.iter().map(flow_card).collect()
        }
        None => drafts
            .unwrap_or(&empty)
            .iter()
            .map(|(id, draft)| draft_card(id, draft))
            .collect(),
    };
    Listing {
        items,
        notes,
        read,
        failed,
    }
}
