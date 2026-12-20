//! The detail's `In {name}` line, and the `Also works in` list the detail and the create screen
//! draw: the other repositories of the shown runtime with source control that the intent's agent
//! also works in, a box each. META's row is ticked and fixed while the runtime's new agents get
//! working copies and the intent does not name it ([`also_works_in_rows`]).

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::label::Label;
use gpui_kit::component::{v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Context, ElementId, IntoElement, ParentElement as _, Styled as _, Window,
};
use helmsmith_protocol::feedback::effective_meta_repo;
use helmsmith_protocol::ids::RepoId;

use super::{IntentsPane, Paint};
use crate::shell_state::agents::AgentsOf;
use crate::shell_state::intents::IntentsOf;
use crate::working_copies_vm::{
    also_works_in_rows, new_agents_get_a_set, AlsoWorksInRow, ALSO_WORKS_IN,
};

/// The detail's `In {name}` line.
pub const DETAIL_REPO_ID: &str = "intent-detail-repo";
/// The list's label.
pub const ALSO_WORKS_IN_ID: &str = "intent-also-works-in";

/// A row's box: the one name `intent-also-works-in-item-{id}`, `{id}` the repository's id.
pub fn also_works_in_item_id(repo: RepoId) -> ElementId {
    ElementId::Name(format!("intent-also-works-in-item-{repo}").into())
}

impl IntentsPane {
    /// The rows for an intent in `primary` with `chosen`, from the shown runtime's repositories; META
    /// fixed while the runtime's new agents get a set and `chosen` does not name it.
    pub(super) fn also_works_in_rows_for(
        &self,
        primary: RepoId,
        chosen: &[RepoId],
        cx: &App,
    ) -> Vec<AlsoWorksInRow> {
        let agents = self.services.agents().read(cx);
        let repos = agents.repos();
        let intents = self.services.intents().read(cx);
        let meta = effective_meta_repo(
            intents.feedback_settings().and_then(|s| s.meta_repo_id),
            repos,
        );
        let fixed = meta.filter(|_| new_agents_get_a_set(agents.agent_defaults()));
        also_works_in_rows(primary, chosen, repos, fixed)
    }

    /// The label and a box per row; `None` without rows. `tick` runs on a click of an enabled box.
    pub(super) fn also_works_in(
        &self,
        rows: Vec<AlsoWorksInRow>,
        enabled: bool,
        tick: fn(&mut IntentsPane, RepoId, &mut Window, &mut Context<IntentsPane>),
        paint: &Paint,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if rows.is_empty() {
            return None;
        }
        let muted = paint.muted_foreground;
        let boxes = rows.into_iter().map(|row| {
            let disabled = !enabled || row.fixed;
            let tone = if disabled { muted } else { paint.foreground };
            let repo = row.repo;
            Checkbox::new(also_works_in_item_id(repo))
                .small()
                .checked(row.ticked)
                .disabled(disabled)
                .text_color(tone)
                .accessibility_label(row.label.clone())
                .child(Label::new(row.label).text_color(tone))
                .when(!disabled, |this| {
                    this.on_click(
                        cx.listener(move |this, _: &bool, window, cx| tick(this, repo, window, cx)),
                    )
                })
        });
        Some(
            v_flex()
                .w_full()
                .gap_1()
                .child(
                    Label::new(ALSO_WORKS_IN)
                        .id(ALSO_WORKS_IN_ID)
                        .text_xs()
                        .text_color(muted),
                )
                .children(boxes)
                .into_any_element(),
        )
    }
}
