//! Undo and Redo while a page has the keyboard. The app's Edit menu, and the keys it shows,
//! give GPUI's input actions; a page takes none of them by itself, so the element that holds
//! the page takes them, and asks the page. The page decides: [`EDIT_SCRIPT`] gives each one to
//! the page's own history, when it has one and takes it, and otherwise to the text with the
//! keyboard. Nothing waits for the page's answer.

use std::rc::Rc;

use gpui_kit::component::input::{Redo, Undo};
use gpui_kit::{Div, InteractiveElement as _};

/// What a page is asked: by the Edit menu, or by the page's right-click menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edit {
    Undo,
    Redo,
    Copy,
    SelectAll,
}

/// Run in every page before its own scripts: `window.__helmsmithEdit(command)`.
pub const EDIT_SCRIPT: &str = include_str!("edit.js");

/// Asks a page for `edit`. A page without [`EDIT_SCRIPT`] is asked nothing.
pub fn edit_script(edit: Edit) -> String {
    let command = match edit {
        Edit::Undo => "undo",
        Edit::Redo => "redo",
        Edit::Copy => "copy",
        Edit::SelectAll => "selectAll",
    };
    format!("if(window.__helmsmithEdit){{window.__helmsmithEdit(\"{command}\");}}")
}

/// `element`, taking Undo and Redo for what is inside it: each goes to `ask`.
pub fn take_edits(element: Div, ask: Rc<dyn Fn(Edit)>) -> Div {
    let redo = ask.clone();
    element
        .on_action(move |_: &Undo, _, _| ask(Edit::Undo))
        .on_action(move |_: &Redo, _, _| redo(Edit::Redo))
}
