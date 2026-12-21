//! Undo and Redo from the app's Edit menu (or its keys) while a page has the keyboard: the
//! page is asked, and it decides. A text field keeps its own text history; a page with a
//! history of its own takes the command for anything else.

use std::cell::RefCell;
use std::fs;
use std::process::Command;
use std::rc::Rc;

use gpui_kit::component::input::{Redo, Undo};
use gpui_kit::{
    div, Context, FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    Styled as _, TestAppContext, Window,
};
use helmsmith_test_support::node::node_program;
use helmsmith_web_host::edit::{edit_script, take_edits, Edit, EDIT_SCRIPT};

/// A page's place: the edits it was asked for, and an element inside it with the keyboard.
struct Place {
    inside: FocusHandle,
    asked: Rc<RefCell<Vec<Edit>>>,
}

impl Render for Place {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let asked = self.asked.clone();
        let page = div().size_full().track_focus(&self.inside);
        take_edits(
            div().size_full(),
            Rc::new(move |edit| asked.borrow_mut().push(edit)),
        )
        .child(page)
    }
}

#[gpui_kit::test]
fn the_menu_s_undo_and_redo_reach_the_page_that_has_the_keyboard(cx: &mut TestAppContext) {
    let asked = Rc::new(RefCell::new(Vec::new()));
    let kept = asked.clone();
    let window = cx.add_window(|_, cx| Place {
        inside: cx.focus_handle(),
        asked: kept,
    });
    window
        .update(cx, |place, window, cx| {
            let inside = place.inside.clone();
            // Elsewhere, the page's place takes nothing, and the menu says so.
            assert!(!window.is_action_available(&Undo, cx));
            inside.focus(window, cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |_, window, cx| {
            assert!(window.is_action_available(&Undo, cx));
            assert!(window.is_action_available(&Redo, cx));
            window.dispatch_action(Box::new(Undo), cx);
            window.dispatch_action(Box::new(Redo), cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(*asked.borrow(), [Edit::Undo, Edit::Redo]);
}

#[test]
fn a_page_is_asked_by_name() {
    assert_eq!(
        edit_script(Edit::Undo),
        "if(window.__helmsmithEdit){window.__helmsmithEdit(\"undo\");}"
    );
    assert_eq!(
        edit_script(Edit::Redo),
        "if(window.__helmsmithEdit){window.__helmsmithEdit(\"redo\");}"
    );
}

/// What a page does with each of `asked`, as node runs the edit script in it: the text
/// commands the browser ran, and what the page's own history took.
const PAGE: &str = r#"
const fs = require("fs");
globalThis.window = new EventTarget();
const commands = [];
globalThis.document = { execCommand: (command) => (commands.push(command), true) };
new Function(fs.readFileSync(process.argv[1], "utf8"))();
const ask = (edit) => new Function(edit)();
const [inField, outside] = JSON.parse(process.argv[2]);
// A page with nothing of its own: every command is the text's.
for (const edit of inField) ask(edit);
const plain = [...commands];
commands.length = 0;
// A page with one text field and one history of its own.
let focusInField = true;
const history = [];
window.addEventListener("helmsmith-edit", (event) => {
  if (!focusInField) {
    event.preventDefault();
    history.push(event.detail);
  }
});
for (const edit of inField) ask(edit);
focusInField = false;
for (const edit of outside) ask(edit);
process.stdout.write(JSON.stringify({ plain, commands, history }));
"#;

#[test]
fn a_page_with_a_history_of_its_own_takes_what_its_text_field_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("edit.js");
    fs::write(&script, EDIT_SCRIPT).unwrap();
    let both = [edit_script(Edit::Undo), edit_script(Edit::Redo)];
    let asked = serde_json::json!([both, both]).to_string();
    let out = Command::new(node_program())
        .arg("-e")
        .arg(PAGE)
        .arg(&script)
        .arg(asked)
        .output()
        .unwrap_or_else(|e| panic!("node could not be run: {e}"));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let seen: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        seen,
        serde_json::json!({
            "plain": ["undo", "redo"],
            "commands": ["undo", "redo"],
            "history": ["undo", "redo"],
        })
    );
}
