//! The create screen: a text box, the repository the intent goes in, the
//! other repositories it also works in, and one row per kind
//! ([`KIND_CHOICES`]). Choosing a row, or pressing its ⌥ key while the focus
//! is on the screen, creates an intent of that kind from the text as typed;
//! the daemon then polishes it.
//!
//! The rows are disabled while the text is blank, while there is no
//! repository and while a command is in flight; the ⌥ keys then do nothing.
//! A key binding takes its key before the text box can type the key's
//! character (⌥B types "∫" on macOS), so the ⌥ keys never type into the box.
//!
//! The repository is the one picked in the menu (two or more repositories),
//! else the last one used, else the oldest ([`default_repo`]). A created
//! intent remembers its repository as the last used, clears the box and
//! opens its detail. A refused one keeps the text and shows the error line
//! under the rows. Close and Escape go back to the list; the text waits for
//! the next visit.
//!
//! Under the repository, `Also works in` lists the shown runtime's other
//! repositories with source control ([`super::repos`]). Its ticks are the
//! screen's own until the create, which sends those that still have a row;
//! a repository that becomes the intent's own, picked or not, leaves them,
//! and they are cleared with the box.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Escape, Textarea, TextareaState};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Icon, Sizable as _};
use gpui_kit::{
    div, rems, AnyElement, App, AppContext as _, Context, ElementId, Entity, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, KeyBinding, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, Window,
};
use helmsmith_protocol::ids::RepoId;
use helmsmith_protocol::intent::{CreateIntentRequest, Intent, IntentKind, SeedInput};
use helmsmith_protocol::references::{Reference, ReferenceKind, MAX_REFERENCES};

use super::{Busy, IntentsPane, Paint, Screen};
use crate::agent_rows_vm::{repo_choices, RepoChoiceVm};
use crate::intent_vm::{
    default_repo, document_kind_note, reference_kind_label, reference_line, reference_of,
    KindChoice, ReferenceDraft, KIND_CHOICES, REFERENCE_KINDS,
};
use crate::link::intents::IntentCommandsOf;
use crate::shell_state::agents::AgentsOf;
use crate::view_models::{SettingsSection, NEED_REPO_TEXT, NOT_CONNECTED_TEXT};
use crate::views::pane_heading;
use crate::working_copies_vm::{still_chosen, with_toggled};

gpui_kit::actions!(
    helmsmith_intents,
    [
        /// On the create screen: create the intent as a new feature.
        ChooseNewFeature,
        /// On the create screen: create the intent as an enhancement.
        ChooseEnhancement,
        /// On the create screen: create the intent as a bug.
        ChooseBug,
        /// On the create screen: create the intent as a refactor.
        ChooseRefactor,
        /// On the create screen: create the intent as maintenance.
        ChooseMaintenance,
        /// On the create screen: create the intent as a design.
        ChooseDesign,
        /// On the create screen: create the intent as a plan.
        ChoosePlan,
    ]
);

/// Key context of the create screen, for its ⌥ keys and Escape.
pub const CREATE_KEY_CONTEXT: &str = "IntentCreate";
/// Element id of the create screen.
pub const CREATE_SCREEN_ID: &str = "intent-create";
/// Element id of the create screen's heading.
pub const CREATE_TITLE_ID: &str = "intent-create-title";
/// Element id of the frame around the text box (the box itself is named
/// "Describe what you want").
pub const CREATE_INPUT_ID: &str = "intent-create-text";
/// Element id of the Close button.
pub const CREATE_CLOSE_ID: &str = "intent-create-close";
/// Element id of the repository line: a label, the repository menu's button
/// (two or more repositories), or the way to Settings (none).
pub const CREATE_REPO_ID: &str = "intent-create-repo";
/// Element ids of a kind row's parts, inside the row ([`kind_row_id`]).
pub const KIND_TITLE_ID: &str = "title";
pub const KIND_DESCRIPTION_ID: &str = "description";
pub const KIND_SHORTCUT_ID: &str = "shortcut";
/// Element id of the line under the Design and Plan rows that says why their start would
/// be refused here.
pub const KIND_NOTE_ID: &str = "note";
/// Element id of the create screen's References block.
pub const CREATE_REFERENCES_ID: &str = "intent-create-references";
/// Element id of the button that opens the Add reference row.
pub const CREATE_ADD_REFERENCE_ID: &str = "intent-create-add-reference";
/// Element ids of the Add reference row's parts.
pub const CREATE_REFERENCE_KIND_ID: &str = "intent-create-reference-kind";
pub const CREATE_REFERENCE_REPO_ID: &str = "intent-create-reference-repo";
pub const CREATE_REFERENCE_PATH_ID: &str = "intent-create-reference-path";
pub const CREATE_REFERENCE_ANCHOR_ID: &str = "intent-create-reference-anchor";
pub const CREATE_REFERENCE_ADD_ID: &str = "intent-create-reference-add";
pub const CREATE_REFERENCE_ERROR_ID: &str = "intent-create-reference-error";

const TITLE: &str = "New intent";
const INPUT_LABEL: &str = "Describe what you want";
const INPUT_PLACEHOLDER: &str = "Describe what you want…";
/// The text box grows from this many lines to this many, then scrolls.
const INPUT_MIN_ROWS: usize = 3;
const INPUT_MAX_ROWS: usize = 12;
const CLOSE_LABEL: &str = "Close";
/// The repository menu's label.
const REPO_MENU_LABEL: &str = "New intent in";
/// The repository menu's widest, in rems.
const REPO_MENU_MAX_WIDTH: f32 = 26.;
const REFERENCES_LABEL: &str = "References";
const ADD_REFERENCE_LABEL: &str = "Add reference…";
const TOO_MANY_REFERENCES: &str = "At most 32 references.";
const REFERENCE_PATH_LABEL: &str = "Path";
const REFERENCE_PATH_PLACEHOLDER: &str = "docs/design.md";
const REFERENCE_ANCHOR_LABEL: &str = "Anchor";
const REFERENCE_ANCHOR_PLACEHOLDER: &str = "section, optional";
const REFERENCE_ADD_LABEL: &str = "Add";
const REMOVE_REFERENCE_LABEL: &str = "Remove reference";

/// Element id of `kind`'s row.
pub fn kind_row_id(kind: IntentKind) -> ElementId {
    ElementId::Name(format!("intent-kind-{}", kind.wire_name()).into())
}

/// Element id of the create screen's `n`th Reference (from 0).
pub fn create_reference_line_id(n: usize) -> ElementId {
    ElementId::Name(format!("intent-create-reference-{n}").into())
}

/// Element id of the remove button of the create screen's `n`th Reference.
pub fn create_reference_remove_id(n: usize) -> ElementId {
    ElementId::Name(format!("intent-create-reference-remove-{n}").into())
}

/// Element id of `kind`'s entry in the Add reference row's kind menu.
pub fn create_reference_kind_item_id(kind: ReferenceKind) -> ElementId {
    ElementId::Name(format!("intent-create-reference-kind-{kind:?}").into())
}

/// Element id of `repo`'s entry in the Add reference row's repository menu.
pub fn create_reference_repo_item_id(repo: RepoId) -> ElementId {
    ElementId::Name(format!("intent-create-reference-repo-{repo}").into())
}

/// The References the next intent is sent with, and the Add reference row: its
/// choices when open, its boxes, and why its last Add was refused.
pub(super) struct ReferenceForm {
    pub(super) references: Vec<Reference>,
    pub(super) row: Option<ReferenceRow>,
    pub(super) path: Entity<InputState>,
    pub(super) anchor: Entity<InputState>,
    pub(super) error: Option<String>,
}

impl ReferenceForm {
    pub(super) fn new(window: &mut Window, cx: &mut App) -> Self {
        Self {
            references: Vec::new(),
            row: None,
            path: cx.new(|cx| InputState::new(window, cx).placeholder(REFERENCE_PATH_PLACEHOLDER)),
            anchor: cx
                .new(|cx| InputState::new(window, cx).placeholder(REFERENCE_ANCHOR_PLACEHOLDER)),
            error: None,
        }
    }

    /// Forgets the References and closes the row, as when the text is sent. The boxes
    /// keep what was typed in them.
    pub(super) fn clear(&mut self) {
        self.references.clear();
        self.row = None;
        self.error = None;
    }
}

/// Element id of `repo`'s entry in the repository menu.
pub fn create_repo_item_id(repo: RepoId) -> ElementId {
    ElementId::Name(format!("intent-create-repo-{repo}").into())
}

/// The create screen's keys, in [`CREATE_KEY_CONTEXT`] only: each kind's ⌥
/// key ([`KindChoice::key`]) and Escape. The text box handles Escape itself
/// and passes it on; on any other control of the screen Escape comes from
/// here.
pub(super) fn key_bindings() -> Vec<KeyBinding> {
    let context = Some(CREATE_KEY_CONTEXT);
    KIND_CHOICES
        .iter()
        .filter_map(|choice| {
            let key = choice.key;
            Some(match choice.kind {
                IntentKind::NewFeature => KeyBinding::new(key, ChooseNewFeature, context),
                IntentKind::Enhancement => KeyBinding::new(key, ChooseEnhancement, context),
                IntentKind::Bug => KeyBinding::new(key, ChooseBug, context),
                IntentKind::Refactor => KeyBinding::new(key, ChooseRefactor, context),
                IntentKind::Maintenance => KeyBinding::new(key, ChooseMaintenance, context),
                IntentKind::Design => KeyBinding::new(key, ChooseDesign, context),
                IntentKind::Plan => KeyBinding::new(key, ChoosePlan, context),
                // Not offered.
                IntentKind::Task => return None,
            })
        })
        .chain([KeyBinding::new("escape", Escape, context)])
        .collect()
}

/// The text box; Enter adds a line.
pub(super) fn new_text_box(window: &mut Window, cx: &mut App) -> Entity<TextareaState> {
    cx.new(|cx| {
        TextareaState::new(window, cx)
            .auto_grow(INPUT_MIN_ROWS, INPUT_MAX_ROWS)
            .placeholder(INPUT_PLACEHOLDER)
    })
}

/// What the repository line shows.
enum RepoLine {
    /// No repository yet: the way to Settings.
    Missing,
    /// One: its name.
    One(String),
    /// Several: the chosen one's name, and a menu of all.
    Several {
        chosen: String,
        choices: Vec<RepoChoiceVm>,
    },
}

impl IntentsPane {
    /// The repository a create goes in: the one picked in the menu while it
    /// exists, else the last used while it exists, else the oldest.
    fn create_repo(&self, cx: &App) -> Option<RepoId> {
        let agents_state = self.services.agents().read(cx);
        let repos = agents_state.repos();
        self.picked_repo
            .filter(|id| repos.iter().any(|repo| repo.id == *id))
            .or_else(|| default_repo(repos, agents_state.last_repo_id()))
    }

    fn repo_line(&self, cx: &App) -> RepoLine {
        let Some(chosen) = self.create_repo(cx) else {
            return RepoLine::Missing;
        };
        let repos = self.services.agents().read(cx).repos();
        let order: Vec<RepoId> = repos.iter().map(|repo| repo.id).collect();
        let choices = repo_choices(repos, &order, chosen);
        let title = choices
            .iter()
            .find(|choice| choice.preselected)
            .map(|choice| choice.title.clone())
            .unwrap_or_default();
        if choices.len() > 1 {
            RepoLine::Several {
                chosen: title,
                choices,
            }
        } else {
            RepoLine::One(title)
        }
    }

    /// The intent goes in `repo`, which then leaves the other repositories
    /// ticked ([`Self::untick_create_repo`]).
    fn pick_repo(&mut self, repo: RepoId, cx: &mut Context<Self>) {
        tracing::debug!(%repo, "new intent in");
        self.picked_repo = Some(repo);
        cx.notify();
    }

    /// Takes the repository a create goes in out of the other repositories
    /// ticked, so one that was the intent's own for a while comes back
    /// unticked. Called as the create screen is drawn, the one place every
    /// change of the repository passes: it also changes with the last used
    /// one, which New agent, feedback and a create write with no notice the
    /// pane hears. A change undone before any draw was never seen.
    pub(super) fn untick_create_repo(&mut self, cx: &App) {
        if let Some(repo) = self.create_repo(cx) {
            self.picked_more.retain(|id| *id != repo);
        }
    }

    /// `Also works in` for the repository a create goes in, with the
    /// repositories ticked; changed while no command is in flight. `None`
    /// without a repository, or without a row.
    fn create_also_works_in(&self, paint: &Paint, cx: &Context<Self>) -> Option<AnyElement> {
        let primary = self.create_repo(cx)?;
        let rows = self.also_works_in_rows_for(primary, &self.picked_more, cx);
        self.also_works_in(rows, self.busy().is_none(), Self::tick_new_repo, paint, cx)
    }

    /// A tick of `repo`'s box: adds it to the repositories ticked, at the
    /// end, or takes it out, less the ids no row holds ([`with_toggled`]).
    /// Nothing is sent until the create.
    fn tick_new_repo(&mut self, repo: RepoId, _: &mut Window, cx: &mut Context<Self>) {
        let Some(primary) = self.create_repo(cx) else {
            return;
        };
        let rows = self.also_works_in_rows_for(primary, &self.picked_more, cx);
        self.picked_more = with_toggled(&self.picked_more, &rows, repo);
        tracing::debug!(
            count = self.picked_more.len(),
            "a new intent's other repositories"
        );
        cx.notify();
    }

    /// Creates an intent of `kind` from the text as typed, in the chosen
    /// repository, with the other repositories ticked that still have a row.
    /// Does nothing while the text is blank, without a repository, or while
    /// a command is in flight: the rows are disabled then, and the ⌥ keys
    /// come here too.
    fn choose_kind(&mut self, kind: IntentKind, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text_box.read(cx).value().to_string();
        let repo = self.create_repo(cx);
        let Some(repo) = repo.filter(|_| !text.trim().is_empty() && self.busy().is_none()) else {
            tracing::debug!(?kind, "no intent to create yet");
            return;
        };
        let rows = self.also_works_in_rows_for(repo, &self.picked_more, cx);
        let more_repo_ids = still_chosen(&self.picked_more, &rows);
        let more = more_repo_ids.len();
        let request = CreateIntentRequest {
            repo_id: Some(repo),
            kind: Some(kind),
            seed: SeedInput::Text(text.clone()),
            more_repo_ids,
            references: self.new_references.references.clone(),
        };
        let Some(command) = self
            .services
            .connection
            .read(cx)
            .intent_commands()
            .map(|commands| commands.create_intent(request))
        else {
            self.error = Some(NOT_CONNECTED_TEXT.to_owned());
            cx.notify();
            return;
        };
        tracing::debug!(?kind, %repo, more, "creating an intent");
        self.creating_kind = Some(kind);
        self.run(
            Busy::Create,
            command,
            move |this, intent, window, cx| this.created(repo, &text, intent, window, cx),
            window,
            cx,
        );
    }

    /// The create of `sent` in `repo` succeeded. The repository becomes the
    /// last used. The box (and the repositories picked and ticked) is
    /// cleared only while it still holds the text sent: text typed since
    /// then is kept for the next intent. The detail opens only while the
    /// create screen is on screen: a user who left it is not pulled away.
    fn created(
        &mut self,
        repo: RepoId,
        sent: &str,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.services
            .agents()
            .update(cx, |agents, _| agents.set_last_repo_id(repo));
        if self.text_box.read(cx).value() == sent {
            self.picked_repo = None;
            self.picked_more.clear();
            self.new_references.clear();
            // Unlike `set_value`, `clean` leaves the focus where it is.
            self.text_box
                .update(cx, |text_box, cx| text_box.clean(window, cx));
        }
        if self.screen == Screen::Create {
            self.open_screen(Screen::Detail(intent.id), window, cx);
        } else {
            tracing::debug!(
                intent = %intent.id,
                screen = ?self.screen,
                "created after the create screen was left"
            );
            cx.notify();
        }
    }

    pub(super) fn create_screen(&self, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        let blank = self.text_box.read(cx).value().trim().is_empty();
        let repo_line = self.repo_line(cx);
        let enabled = !blank && !matches!(repo_line, RepoLine::Missing) && self.busy().is_none();
        let creating = self
            .creating_kind
            .filter(|_| self.busy() == Some(Busy::Create));
        v_flex()
            .id(CREATE_SCREEN_ID)
            .test_support()
            .key_context(CREATE_KEY_CONTEXT)
            .on_action(cx.listener(|this, _: &ChooseNewFeature, window, cx| {
                this.choose_kind(IntentKind::NewFeature, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChooseEnhancement, window, cx| {
                this.choose_kind(IntentKind::Enhancement, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChooseBug, window, cx| {
                this.choose_kind(IntentKind::Bug, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChooseRefactor, window, cx| {
                this.choose_kind(IntentKind::Refactor, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChooseMaintenance, window, cx| {
                this.choose_kind(IntentKind::Maintenance, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChooseDesign, window, cx| {
                this.choose_kind(IntentKind::Design, window, cx)
            }))
            .on_action(cx.listener(|this, _: &ChoosePlan, window, cx| {
                this.choose_kind(IntentKind::Plan, window, cx)
            }))
            .on_action(cx.listener(|this, _: &Escape, window, cx| {
                this.open_screen(Screen::List, window, cx)
            }))
            .size_full()
            .child(self.create_header(paint, cx))
            .child(
                v_flex()
                    .id("intent-create-body")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .child(
                        v_flex()
                            .w_full()
                            .px_3()
                            .pb_2()
                            .gap_2()
                            .child(
                                div().id(CREATE_INPUT_ID).test_support().w_full().child(
                                    Textarea::new(&self.text_box)
                                        .aria_label(INPUT_LABEL)
                                        .small(),
                                ),
                            )
                            // A row, so a button keeps its own width.
                            .child(
                                h_flex()
                                    .w_full()
                                    .min_w_0()
                                    .child(self.repo_line_element(repo_line, paint, cx)),
                            )
                            .children(self.create_also_works_in(paint, cx))
                            .child(self.create_references_block(paint, cx))
                            .child(
                                v_flex()
                                    .w_full()
                                    .gap_1p5()
                                    .children(KIND_CHOICES.iter().map(|choice| {
                                        let loading = creating == Some(choice.kind);
                                        let note = self.kind_note(choice.kind, cx);
                                        self.kind_row(*choice, (enabled, loading), note, paint, cx)
                                    })),
                            ),
                    )
                    .children(self.error_line(paint)),
            )
    }

    fn create_header(&self, paint: &Paint, cx: &Context<Self>) -> impl IntoElement {
        h_flex()
            .flex_none()
            .w_full()
            .items_center()
            .justify_between()
            .gap_2()
            .pl_3()
            .pr_1()
            .py_2()
            .child(
                pane_heading(CREATE_TITLE_ID, TITLE, paint.foreground)
                    .min_w_0()
                    .truncate(),
            )
            .child(
                Button::new(CREATE_CLOSE_ID)
                    .icon(Icon::new(IconName::X).text_color(paint.foreground))
                    .ghost()
                    .small()
                    .tooltip(CLOSE_LABEL)
                    .accessibility_label(CLOSE_LABEL)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_screen(Screen::List, window, cx)
                    })),
            )
    }

    /// "In <repository>": a muted label, or with two or more repositories
    /// a small button opening the repository menu; without a repository, a
    /// button to Settings → Source repositories.
    fn repo_line_element(&self, line: RepoLine, paint: &Paint, cx: &Context<Self>) -> AnyElement {
        let muted = paint.muted_foreground;
        match line {
            RepoLine::Missing => Button::new(CREATE_REPO_ID)
                .label(NEED_REPO_TEXT)
                .ghost()
                .xsmall()
                .text_color(muted)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.services.chrome.update(cx, |chrome, cx| {
                        chrome.request_settings_focus(SettingsSection::Repositories, cx)
                    });
                }))
                .into_any_element(),
            RepoLine::One(title) => Label::new(format!("In {title}"))
                .id(CREATE_REPO_ID)
                .min_w_0()
                .text_xs()
                .text_color(muted)
                .truncate()
                .into_any_element(),
            RepoLine::Several { chosen, choices } => {
                let pane = cx.entity().downgrade();
                crate::views::overlay::dropdown_menu(
                    Button::new(CREATE_REPO_ID)
                        .label(format!("In {chosen}"))
                        .ghost()
                        .xsmall()
                        .dropdown_caret(true)
                        .text_color(muted),
                    move |menu, window, cx| repo_menu(menu, &choices, &pane, window, cx),
                )
                .into_any_element()
            }
        }
    }

    /// One kind: its title over its description, and its shortcut. A button
    /// named "<title>, <description>".
    fn kind_row(
        &self,
        choice: KindChoice,
        (enabled, loading): (bool, bool),
        note: Option<&'static str>,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let kind = choice.kind;
        let muted = paint.muted_foreground;
        Button::new(kind_row_id(kind))
            .outline()
            .w_full()
            .h_auto()
            .py_1p5()
            .accessibility_label(format!("{}, {}", choice.title, choice.description))
            .disabled(!enabled)
            .loading(loading)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                Label::new(choice.title)
                                    .id(KIND_TITLE_ID)
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if enabled { paint.foreground } else { muted })
                                    .truncate(),
                            )
                            .child(
                                Label::new(choice.description)
                                    .id(KIND_DESCRIPTION_ID)
                                    .text_xs()
                                    .text_color(muted)
                                    .truncate(),
                            )
                            .children(note.map(|note| {
                                Label::new(note)
                                    .id(KIND_NOTE_ID)
                                    .text_xs()
                                    .text_color(muted)
                            })),
                    )
                    .child(
                        Label::new(choice.shortcut)
                            .id(KIND_SHORTCUT_ID)
                            .flex_none()
                            .text_xs()
                            .text_color(muted),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.choose_kind(kind, window, cx)))
    }
}

/// The Add reference row's choices: its kind and its repository (none: the create's own).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ReferenceRow {
    pub(super) kind: ReferenceKind,
    pub(super) repo: Option<RepoId>,
}

impl IntentsPane {
    /// Why a design or plan made now could not start here, for `kind`'s row: none for a
    /// work kind.
    fn kind_note(&self, kind: IntentKind, cx: &App) -> Option<&'static str> {
        if !kind.is_document() {
            return None;
        }
        let agents = self.services.agents().read(cx);
        let plain = self
            .create_repo(cx)
            .and_then(|id| agents.repos().iter().find(|repo| repo.id == id))
            .is_some_and(|repo| repo.is_plain());
        document_kind_note(agents.agent_defaults(), plain)
    }

    /// The References the next intent is sent with, each with its remove button, then Add
    /// reference… (disabled at the most an intent holds) or the open Add reference row.
    fn create_references_block(&self, paint: &Paint, cx: &Context<Self>) -> AnyElement {
        let muted = paint.muted_foreground;
        let repos = self.services.agents().read(cx).repos().to_vec();
        let idle = self.busy().is_none();
        let lines = self
            .new_references
            .references
            .iter()
            .enumerate()
            .map(|(n, reference)| {
                h_flex()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(
                        Label::new(reference_line(reference, &repos))
                            .id(create_reference_line_id(n))
                            .min_w_0()
                            .text_xs()
                            .truncate(),
                    )
                    .child(
                        Button::new(create_reference_remove_id(n))
                            .icon(Icon::new(IconName::X).text_color(muted))
                            .ghost()
                            .xsmall()
                            .disabled(!idle)
                            .tooltip(REMOVE_REFERENCE_LABEL)
                            .accessibility_label(REMOVE_REFERENCE_LABEL)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if n < this.new_references.references.len() {
                                    this.new_references.references.remove(n);
                                    cx.notify();
                                }
                            })),
                    )
            });
        let full = self.new_references.references.len() >= MAX_REFERENCES;
        let tail = match self.new_references.row {
            Some(row) if !full => self.reference_row_element(row, &repos, paint, cx),
            _ => v_flex()
                .gap_0p5()
                .child(
                    Button::new(CREATE_ADD_REFERENCE_ID)
                        .label(ADD_REFERENCE_LABEL)
                        .ghost()
                        .xsmall()
                        .text_color(muted)
                        .disabled(full || !idle)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.new_references.row = Some(ReferenceRow {
                                kind: ReferenceKind::Design,
                                repo: None,
                            });
                            this.new_references.error = None;
                            this.new_references
                                .path
                                .update(cx, |path, cx| path.focus(window, cx));
                            cx.notify();
                        })),
                )
                .children(full.then(|| Label::new(TOO_MANY_REFERENCES).text_xs().text_color(muted)))
                .into_any_element(),
        };
        v_flex()
            .id(CREATE_REFERENCES_ID)
            .w_full()
            .gap_1()
            .child(Label::new(REFERENCES_LABEL).text_xs().text_color(muted))
            .children(lines)
            .child(tail)
            .into_any_element()
    }

    /// The open Add reference row: its kind and repository menus, its Path and Anchor
    /// boxes, Add, and why the last Add was refused.
    fn reference_row_element(
        &self,
        row: ReferenceRow,
        repos: &[helmsmith_protocol::agent::Repo],
        paint: &Paint,
        cx: &Context<Self>,
    ) -> AnyElement {
        let muted = paint.muted_foreground;
        let pane = cx.entity().downgrade();
        let chosen_repo = row.repo.or_else(|| self.create_repo(cx));
        let repo_title = chosen_repo
            .and_then(|id| repos.iter().find(|repo| repo.id == id))
            .and_then(|repo| repo.path.file_name())
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
        let kind_menu = reference_kind_menu(row.kind, pane.clone(), muted);
        let repo_choices: Vec<(RepoId, String)> = repos
            .iter()
            .map(|repo| {
                let title = repo
                    .path
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
                (repo.id, title)
            })
            .collect();
        let repo_menu = crate::views::overlay::dropdown_menu(
            Button::new(CREATE_REFERENCE_REPO_ID)
                .label(format!("In {repo_title}"))
                .ghost()
                .xsmall()
                .dropdown_caret(true)
                .text_color(muted),
            move |mut menu, _, _| {
                for (id, title) in &repo_choices {
                    let (id, pane) = (*id, pane.clone());
                    menu = menu.item(
                        named_item(create_reference_repo_item_id(id), title.clone().into())
                            .checked(Some(id) == chosen_repo)
                            .on_click(move |_, _, cx| {
                                let _ = pane.update(cx, |pane, cx| {
                                    if let Some(row) = pane.new_references.row.as_mut() {
                                        row.repo = Some(id);
                                    }
                                    cx.notify();
                                });
                            }),
                    );
                }
                menu
            },
        );
        v_flex()
            .w_full()
            .gap_1()
            .child(h_flex().gap_1().child(kind_menu).child(repo_menu))
            .child(
                Input::new(&self.new_references.path)
                    .id(CREATE_REFERENCE_PATH_ID)
                    .aria_label(REFERENCE_PATH_LABEL)
                    .small(),
            )
            .child(
                Input::new(&self.new_references.anchor)
                    .id(CREATE_REFERENCE_ANCHOR_ID)
                    .aria_label(REFERENCE_ANCHOR_LABEL)
                    .small(),
            )
            .child(
                h_flex().child(
                    Button::new(CREATE_REFERENCE_ADD_ID)
                        .label(REFERENCE_ADD_LABEL)
                        .outline()
                        .xsmall()
                        .on_click(
                            cx.listener(|this, _, window, cx| this.add_reference(window, cx)),
                        ),
                ),
            )
            .children(self.new_references.error.clone().map(|error| {
                Label::new(error)
                    .id(CREATE_REFERENCE_ERROR_ID)
                    .text_xs()
                    .text_color(paint.token("status-error", cx))
            }))
            .into_any_element()
    }

    /// Adds the row's Reference to the next intent's, or says why not under the row.
    fn add_reference(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.new_references.row else {
            return;
        };
        let draft = ReferenceDraft {
            kind: row.kind,
            repo: row.repo.or_else(|| self.create_repo(cx)),
            path: self.new_references.path.read(cx).value().to_string(),
            anchor: self.new_references.anchor.read(cx).value().to_string(),
        };
        match reference_of(&draft) {
            Ok(reference) => {
                tracing::debug!(
                    count = self.new_references.references.len() + 1,
                    "a reference added"
                );
                self.new_references.references.push(reference);
                self.new_references.error = None;
                self.new_references
                    .path
                    .update(cx, |path, cx| path.set_value("", window, cx));
                self.new_references
                    .anchor
                    .update(cx, |anchor, cx| anchor.set_value("", window, cx));
            }
            Err(why) => self.new_references.error = Some(why.to_owned()),
        }
        cx.notify();
    }
}

/// The Add reference row's kind menu, `chosen` checked.
fn reference_kind_menu(
    chosen: ReferenceKind,
    pane: WeakEntity<IntentsPane>,
    muted: Hsla,
) -> impl IntoElement {
    crate::views::overlay::dropdown_menu(
        Button::new(CREATE_REFERENCE_KIND_ID)
            .label(reference_kind_label(chosen))
            .ghost()
            .xsmall()
            .dropdown_caret(true)
            .text_color(muted),
        move |mut menu, _, _| {
            for (kind, label) in REFERENCE_KINDS {
                let pane = pane.clone();
                menu = menu.item(
                    named_item(create_reference_kind_item_id(kind), label.into())
                        .checked(kind == chosen)
                        .on_click(move |_, _, cx| {
                            let _ = pane.update(cx, |pane, cx| {
                                if let Some(row) = pane.new_references.row.as_mut() {
                                    row.kind = kind;
                                }
                                cx.notify();
                            });
                        }),
                );
            }
            menu
        },
    )
}

/// A menu entry that is one line of `text`, on a node of its own with the id `id` (an
/// element item's own node has no name), named by its text.
fn named_item(id: ElementId, text: SharedString) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| {
        div()
            .id(id.clone())
            .role(Role::Group)
            .test_support()
            .aria_label(text.clone())
            .text_sm()
            .child(text.clone())
    })
}

/// The repository menu: one entry per repository, its folder's name over
/// its full path, the chosen one checked.
fn repo_menu(
    mut menu: PopupMenu,
    choices: &[RepoChoiceVm],
    pane: &WeakEntity<IntentsPane>,
    window: &Window,
    cx: &App,
) -> PopupMenu {
    let muted = cx.theme().muted_foreground;
    // The menu takes its width in pixels; it follows the text size.
    let max_width = rems(REPO_MENU_MAX_WIDTH).to_pixels(window.rem_size());
    menu = menu.label(REPO_MENU_LABEL).max_w(max_width);
    for choice in choices {
        let (title, path, repo) = (choice.title.clone(), choice.path.clone(), choice.id);
        let pane = pane.clone();
        menu = menu.item(
            // gpui-component gives an element item's menu-item node no name
            // (`PopupMenuItem::a11y_label` is `None` for it), so the entry
            // carries its own named node; its two lines are plain text, so a
            // screen reader does not read them a second time.
            PopupMenuItem::element(move |_, _| {
                v_flex()
                    .id(create_repo_item_id(repo))
                    .role(Role::Group)
                    .test_support()
                    .aria_label(format!("{title}, {path}"))
                    .min_w_0()
                    .py_0p5()
                    .child(div().text_sm().child(title.clone()))
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .truncate()
                            .child(path.clone()),
                    )
            })
            .checked(choice.preselected)
            .on_click(move |_, _, cx| {
                let _ = pane.update(cx, |pane, cx| pane.pick_repo(repo, cx));
            }),
        );
    }
    menu
}
