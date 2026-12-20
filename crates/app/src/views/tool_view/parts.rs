//! What other features add to every tool view ([`ToolViewParts`]), each at
//! a point the view names: buttons after the plugin's actions in the
//! toolbar ([`ToolViewPart::toolbar`]), after those the buttons that act on
//! the table's filter ([`ToolViewPart::filter_actions`]), buttons after the
//! plugin's actions in the selection bar ([`ToolViewPart::selection`]), and
//! whether the view's records are offered marks ([`ToolViewPart::follow`]).
//!
//! The plugins provide the store as one of the shell's parts; a feature adds
//! its part when it registers. Each view makes its own of each part, with
//! the view's services and for its own table, so views shown at once keep
//! their own (their focus handles, what they last knew). The store keeps
//! only the makers, which hold nothing of a shell, so the shell's parts
//! store never keeps the shell's services alive through it. A part reads the
//! table through the view's handle when it draws and again at a press, so a
//! press acts on what is there.

use std::cell::RefCell;

use gpui_kit::component::table::TableState;
use gpui_kit::{AnyElement, App, Entity, Window};

use crate::shell_state::ShellServices;
use crate::views::tool_table::ToolTable;

/// A tool view's table, as a part reads it.
pub type ToolTableHandle = Entity<TableState<ToolTable>>;

/// What a feature adds to one tool view: made by the view, for its table,
/// when the view is made ([`MakeToolViewPart`]).
pub trait ToolViewPart {
    /// Follows what the view follows (it is made; the plugins' state or the
    /// connection changed): keeps what it draws, made outside `render`, and
    /// says whether the view's records are offered marks for it.
    fn follow(&mut self, _table: &ToolTableHandle, _cx: &mut App) -> bool {
        false
    }

    /// Buttons after the plugin's actions in the toolbar, each off while
    /// `busy` (a start of the view's waits).
    fn toolbar(
        &self,
        _table: &ToolTableHandle,
        _busy: bool,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<AnyElement> {
        Vec::new()
    }

    /// Buttons after the toolbar's parts, which act on the table's filter.
    fn filter_actions(
        &self,
        _table: &ToolTableHandle,
        _busy: bool,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<AnyElement> {
        Vec::new()
    }

    /// Buttons after the plugin's actions in the selection bar, drawn for
    /// the records `marked` (ids, in the table's order), each off while
    /// `busy`.
    fn selection(
        &self,
        _table: &ToolTableHandle,
        _marked: &[String],
        _busy: bool,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Vec<AnyElement> {
        Vec::new()
    }
}

/// Makes a view's own of a part, with the view's services and for its
/// table.
pub type MakeToolViewPart =
    Box<dyn Fn(&ShellServices, &ToolTableHandle, &mut App) -> Box<dyn ToolViewPart>>;

/// What the features add to every tool view, in the order they added it:
/// the plugins provide it ([`crate::shell_state::plugins::provide`]), and a
/// feature adds its part when it registers.
#[derive(Default)]
pub struct ToolViewParts {
    parts: RefCell<Vec<MakeToolViewPart>>,
}

impl ToolViewParts {
    /// Adds a part, after those added before.
    pub fn add(&self, make: MakeToolViewPart) {
        self.parts.borrow_mut().push(make);
    }

    /// A view's own of each part, with the view's `services` and for its
    /// table `table`, in the order they were added.
    pub fn make(
        &self,
        services: &ShellServices,
        table: &ToolTableHandle,
        cx: &mut App,
    ) -> Vec<Box<dyn ToolViewPart>> {
        self.parts
            .borrow()
            .iter()
            .map(|make| make(services, table, cx))
            .collect()
    }
}
