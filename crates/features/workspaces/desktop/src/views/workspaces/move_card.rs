//! The data folder's card: on the Workspaces page and as Settings' Data
//! folder section. It offers the move of the data folder from the folder the
//! app used before the rename, then, until Done, Go back and Done. What it
//! says and the order of the steps are the desktop model's
//! ([`crate::data_folder`]); this file draws them and runs them off the
//! window's thread. It is made only in an app given a data folder
//! ([`DataFolderMove`]), so never in a test's.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, App, AppContext as _, Context, Div, Entity, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, WeakEntity, Window,
};

use crate::data_folder::MoveSteps as _;
use crate::data_folder::{
    after_go_back, after_move, check, forget_old, go_back, move_my_data, offer_intro, settled_text,
    warnings, Checked, MoveState, Moved, CHECK_LABEL, DONE_LABEL, FORGOTTEN_TEXT, GO_BACK_LABEL,
    GO_BACK_WARNING, MOVED_INTRO, MOVE_LABEL, NOTHING_TEXT, QUIT_LABEL, RELEASED_QUIT, SHOW_LABEL,
    TITLE,
};
use crate::shell::{Quit, ShowSignIns};
use crate::shell_state::{AppearanceState, ChromeState, SignInsState};
use crate::sign_ins_vm::MOVE_SIGN_IN_LABEL;
use crate::theme_adapter::{region_paint, region_token_paint, Region};
use crate::view_models::SettingsSection;
use helmsmith_desktop::data_folder::{DaemonSteps, DataFolderMove};

/// Element id of the card.
pub const DATA_FOLDER_ID: &str = "data-folder";
/// Element id of Move my data.
pub const MOVE_ID: &str = "data-folder-move";
/// Element id of Check again.
pub const CHECK_AGAIN_ID: &str = "data-folder-check";
/// Element id of Go back.
pub const GO_BACK_ID: &str = "data-folder-go-back";
/// Element id of Done.
pub const DONE_ID: &str = "data-folder-done";
/// Element id of Show in Finder.
pub const SHOW_ID: &str = "data-folder-show";
/// Element id of Move this sign-in, shown after Done.
pub const MOVE_SIGN_IN_ID: &str = "data-folder-move-sign-in";
/// Element id of Quit.
pub const QUIT_ID: &str = "data-folder-quit";

/// What the card shows.
enum Stage {
    /// The move is offered: what the last check found, with the plan to
    /// press it with, while none runs.
    Offer {
        checked: Option<Result<Checked, String>>,
        checking: bool,
    },
    /// Move my data, Go back or Done runs.
    Running(&'static str),
    /// The app let go of its folder: what happened, and Quit.
    Released { lines: Vec<String>, text: String },
    /// Moved, until Done; why the last press failed.
    Moved {
        moved: Moved,
        failed: Option<String>,
    },
    /// Done was pressed: the old folder is no longer read for the data; it
    /// is kept, since other tools may use it, and still holds the kept
    /// sign-in folders and the backups.
    Forgotten,
    /// Nothing to offer.
    Nothing,
}

/// The data folder's card. It paints as Settings does
/// ([`Region::Settings`]), on the Workspaces page too.
pub struct DataFolderCard {
    stage: Stage,
    /// The open shell's appearance, whose native theme it paints with.
    appearance: Option<WeakEntity<AppearanceState>>,
    /// The open shell's sign-ins (Settings' section only): while one signs
    /// in from a folder kept in the old folder, Done's sentence stays.
    sign_ins: Option<Entity<SignInsState>>,
    /// Whether the card says its title: on the Workspaces page (made with no
    /// chrome), never in Settings, whose section header already says it.
    titled: bool,
    /// The open shell's chrome (Settings' section only): a change of stage
    /// scrolls Settings to the section while Settings is on screen.
    chrome: Option<WeakEntity<ChromeState>>,
}

/// What the card says while it reads the data folder.
const READING_TEXT: &str = "Reading the data folder…";

/// The Workspaces page's card, made in an app given a data folder while the
/// move or its Done is offered; `None` otherwise.
pub fn data_folder_card(cx: &mut App) -> Option<Entity<DataFolderCard>> {
    cx.try_global::<DataFolderMove>()?
        .offers()
        .then(|| cx.new(|cx| DataFolderCard::new(None, None, None, cx)))
}

/// Settings' Data folder section: the card, or, with nothing to offer,
/// what the shell's `sign_ins` say of a sign-in folder kept in the old
/// folder ([`settled_text`]). Each change of its stage scrolls the section
/// into view while Settings is on screen, through the shell's `chrome`.
/// Registered only in an app given a data folder.
pub fn data_folder_section(
    appearance: WeakEntity<AppearanceState>,
    sign_ins: Entity<SignInsState>,
    chrome: WeakEntity<ChromeState>,
    cx: &mut App,
) -> Entity<DataFolderCard> {
    cx.new(|cx| {
        cx.observe(&sign_ins, |_, _, cx| cx.notify()).detach();
        DataFolderCard::new(Some(appearance), Some(sign_ins), Some(chrome), cx)
    })
}

impl DataFolderCard {
    /// The card, which reads what it offers at once: from the disk alone
    /// ([`DataFolderMove::state`]), never from the root, so it can be made
    /// inside an update of the root (a shell is built in one).
    fn new(
        appearance: Option<WeakEntity<AppearanceState>>,
        sign_ins: Option<Entity<SignInsState>>,
        chrome: Option<WeakEntity<ChromeState>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut card = Self {
            stage: Stage::Running(READING_TEXT),
            appearance,
            sign_ins,
            titled: chrome.is_none(),
            chrome,
        };
        card.read_state(cx);
        card
    }

    /// What the card says with nothing to offer: Done's sentence while a
    /// sign-in still signs in from a folder kept in the old folder, else
    /// that the data is in Helmsmith's folder.
    pub fn settled(&self, cx: &App) -> &'static str {
        let overview = self
            .sign_ins
            .as_ref()
            .and_then(|sign_ins| sign_ins.read(cx).sign_ins().cloned());
        settled_text(
            overview
                .iter()
                .flat_map(|overview| &overview.sign_ins)
                .map(|row| row.agents.as_ref().and_then(|agents| agents.kept)),
        )
    }

    /// The appearance it paints with: the open shell's.
    pub fn set_appearance(
        &mut self,
        appearance: WeakEntity<AppearanceState>,
        cx: &mut Context<Self>,
    ) {
        self.appearance = Some(appearance);
        cx.notify();
    }

    /// Reads what the card offers from the disk, and checks the move when
    /// it is offered: at the card's start, and on a moved folder's Check
    /// again.
    fn read_state(&mut self, cx: &mut Context<Self>) {
        let state = cx
            .try_global::<DataFolderMove>()
            .map_or(MoveState::Nothing, DataFolderMove::state);
        self.stage = match state {
            MoveState::Offer => Stage::Offer {
                checked: None,
                checking: false,
            },
            MoveState::Moved(moved) => Stage::Moved {
                moved,
                failed: None,
            },
            MoveState::Nothing => Stage::Nothing,
        };
        if matches!(self.stage, Stage::Offer { .. }) {
            self.check(cx);
        }
        cx.notify();
    }

    /// The card's stage changed after a press, or when its work ended: it
    /// is drawn again and, in Settings, while Settings is the pane on
    /// screen, the section is scrolled into view (the pane's other sections
    /// change too once the app lets go of its folder, and the card's new
    /// text would be out of sight). Work can take minutes and the person
    /// may have gone elsewhere: Settings is never brought back, nor the
    /// keyboard focus taken. On the Workspaces page it is only drawn again.
    fn stage_changed(&mut self, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(chrome) = self.chrome.as_ref().and_then(WeakEntity::upgrade) {
            chrome.update(cx, |chrome, cx| {
                chrome.keep_settings_section_in_view(SettingsSection::DataFolder, cx);
            });
        }
    }

    /// Check again: what holds the move, run off the window's thread.
    fn check(&mut self, cx: &mut Context<Self>) {
        let Some(moves) = cx.try_global::<DataFolderMove>() else {
            return;
        };
        let (plan, steps) = (moves.plan_to_move(), moves.steps(cx));
        if let Stage::Offer { checking, .. } = &mut self.stage {
            *checking = true;
        }
        cx.notify();
        cx.spawn(async move |card, cx| {
            let found = check(&steps, &plan).await;
            let _ = card.update(cx, |card, cx| {
                if let Stage::Offer { checked, checking } = &mut card.stage {
                    *checked = Some(found);
                    *checking = false;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Move my data, with the plan the last check answered: the app lets
    /// go of its folder, the daemons stop, the move runs; then only Quit is
    /// offered.
    fn move_data(&mut self, cx: &mut Context<Self>) {
        let (
            Some(moves),
            Stage::Offer {
                checked: Some(Ok(checked)),
                ..
            },
        ) = (cx.try_global::<DataFolderMove>(), &self.stage)
        else {
            return;
        };
        let (plan, steps) = (checked.plan.clone(), moves.steps(cx));
        if self.let_go_of(&steps, cx) {
            return;
        }
        tracing::info!("moving the data folder");
        self.stage = Stage::Running("Stopping the daemons and moving your data…");
        self.stage_changed(cx);
        cx.spawn(async move |card, cx| {
            let moved = move_my_data(&steps, &plan).await;
            if moved.is_err() {
                tracing::warn!("the move of the data folder did not finish");
            }
            let (lines, text) = after_move(moved);
            let _ = card.update(cx, |card, cx| {
                card.stage = Stage::Released {
                    lines,
                    text: text.to_owned(),
                };
                card.stage_changed(cx);
            });
        })
        .detach();
    }

    /// Go back to the old folder: the new one is set aside, never deleted.
    fn go_back(&mut self, cx: &mut Context<Self>) {
        let (Some(moves), Stage::Moved { moved, .. }) =
            (cx.try_global::<DataFolderMove>(), &self.stage)
        else {
            return;
        };
        let (moved, steps) = (moved.clone(), moves.steps(cx));
        if self.let_go_of(&steps, cx) {
            return;
        }
        tracing::info!("going back to the old data folder");
        self.stage = Stage::Running("Stopping the daemons and setting the new folder aside…");
        self.stage_changed(cx);
        cx.spawn(async move |card, cx| {
            let went = go_back(&steps, &moved).await;
            if went.is_err() {
                tracing::warn!("going back to the old data folder did not finish");
            }
            let (lines, text) = after_go_back(went);
            let _ = card.update(cx, |card, cx| {
                card.stage = Stage::Released {
                    lines,
                    text: text.to_owned(),
                };
                card.stage_changed(cx);
            });
        })
        .detach();
    }

    /// Done: the old folder is no longer read for the data; it stays on
    /// disk, for other tools that may use it, with the kept sign-in folders
    /// and the backups.
    fn done(&mut self, cx: &mut Context<Self>) {
        let (Some(moves), Stage::Moved { moved, .. }) =
            (cx.try_global::<DataFolderMove>(), &self.stage)
        else {
            return;
        };
        let (kept, plan, steps) = (moved.clone(), moved.plan.clone(), moves.steps(cx));
        if self.let_go_of(&steps, cx) {
            return;
        }
        self.stage = Stage::Running("Forgetting the old folder…");
        self.stage_changed(cx);
        cx.spawn(async move |card, cx| {
            let done = forget_old(&steps, &plan).await;
            let _ = card.update(cx, |card, cx| {
                card.stage = match done {
                    Ok(()) => Stage::Forgotten,
                    Err(why) => Stage::Moved {
                        moved: kept,
                        failed: Some(why),
                    },
                };
                card.stage_changed(cx);
            });
        })
        .detach();
    }

    /// Whether the app already let go of its data folder (the other card
    /// was pressed): then this card says so, offers only Quit, and its
    /// press runs nothing.
    fn let_go_of(&mut self, steps: &DaemonSteps, cx: &mut Context<Self>) -> bool {
        if !steps.released() {
            return false;
        }
        self.stage = Stage::Released {
            lines: Vec::new(),
            text: RELEASED_QUIT.to_owned(),
        };
        self.stage_changed(cx);
        true
    }

    /// The old folder, in the Finder.
    fn show_old(cx: &mut App) {
        if let Some(moves) = cx.try_global::<DataFolderMove>() {
            let old = moves.folder.old_home();
            cx.reveal_path(&old);
        }
    }
}

/// A line of the card's text.
fn line(text: impl Into<SharedString>, color: Hsla) -> Label {
    Label::new(text).text_sm().text_color(color)
}

/// A row of the card's buttons: it wraps within the card's width, so a
/// button never runs out of a narrow pane.
fn button_row() -> Div {
    h_flex().gap_2().flex_wrap()
}

/// The card's colors.
#[derive(Clone, Copy)]
struct Paint {
    foreground: Hsla,
    muted: Hsla,
    danger: Hsla,
}

// A press asks its action of the window it came in
// (`Window::dispatch_action`), never of the app: `App::dispatch_action`
// updates the active window, which a click is already updating, so the
// action was lost.

/// Show in Finder, on the old folder.
fn show_button() -> Button {
    Button::new(SHOW_ID)
        .label(SHOW_LABEL)
        .outline()
        .small()
        .on_click(|_, _, cx| DataFolderCard::show_old(cx))
}

impl DataFolderCard {
    /// Done's sentence, with Move this sign-in and Show in Finder.
    fn forgotten_parts(paint: Paint) -> (Div, Div) {
        (
            v_flex()
                .gap_2()
                .child(line(FORGOTTEN_TEXT, paint.foreground)),
            button_row()
                .child(
                    Button::new(MOVE_SIGN_IN_ID)
                        .label(MOVE_SIGN_IN_LABEL)
                        .outline()
                        .small()
                        .on_click(|_, window, cx| {
                            window.dispatch_action(Box::new(ShowSignIns), cx);
                        }),
                )
                .child(show_button()),
        )
    }

    /// The offer: what macOS asks again, what holds the move, Move my data
    /// and Check again.
    fn offer_parts(
        checked: Option<&Result<Checked, String>>,
        checking: bool,
        paint: Paint,
        cx: &Context<Self>,
    ) -> (Div, Div) {
        let mut body = v_flex()
            .gap_2()
            .child(line(offer_intro(), paint.foreground));
        for warning in warnings() {
            body = body.child(line(warning, paint.muted));
        }
        let holds = match checked {
            Some(Ok(checked)) => {
                for each in checked.lines() {
                    body = body.child(line(each, paint.foreground));
                }
                checked.holds()
            }
            Some(Err(why)) => {
                body = body.child(line(why.clone(), paint.danger));
                true
            }
            None => true,
        };
        let buttons = button_row()
            .child(
                Button::new(MOVE_ID)
                    .label(MOVE_LABEL)
                    .primary()
                    .small()
                    .disabled(holds || checking)
                    .on_click(cx.listener(|card, _, _, cx| card.move_data(cx))),
            )
            .child(
                Button::new(CHECK_AGAIN_ID)
                    .label(CHECK_LABEL)
                    .outline()
                    .small()
                    .disabled(checking)
                    .on_click(cx.listener(|card, _, _, cx| card.check(cx))),
            );
        (body, buttons)
    }

    /// A moved folder until Done: Done, Go back and Show in Finder.
    fn moved_parts(
        moved: &Moved,
        failed: Option<&String>,
        paint: Paint,
        cx: &Context<Self>,
    ) -> (Div, Div) {
        let body = v_flex()
            .gap_2()
            .child(line(MOVED_INTRO, paint.foreground))
            .child(line(GO_BACK_WARNING, paint.muted))
            .children(moved.done_waits().map(|waits| line(waits, paint.muted)))
            .children(failed.map(|why| line(why.clone(), paint.danger)));
        let buttons = button_row()
            .child(
                Button::new(DONE_ID)
                    .label(DONE_LABEL)
                    .primary()
                    .small()
                    .disabled(!moved.done_offered())
                    .on_click(cx.listener(|card, _, _, cx| card.done(cx))),
            )
            .child(
                Button::new(GO_BACK_ID)
                    .label(GO_BACK_LABEL)
                    .outline()
                    .small()
                    .on_click(cx.listener(|card, _, _, cx| card.go_back(cx))),
            )
            .child(
                Button::new(CHECK_AGAIN_ID)
                    .label(CHECK_LABEL)
                    .outline()
                    .small()
                    .on_click(cx.listener(|card, _, _, cx| card.read_state(cx))),
            )
            .child(show_button());
        (body, buttons)
    }

    /// What the card holds now, and its buttons.
    fn parts(&self, paint: Paint, cx: &Context<Self>) -> (Div, Div) {
        let (body, buttons) = (v_flex().gap_2(), button_row());
        match &self.stage {
            Stage::Offer { checked, checking } => {
                Self::offer_parts(checked.as_ref(), *checking, paint, cx)
            }
            Stage::Running(text) => (body.child(line(*text, paint.muted)), buttons),
            Stage::Released { lines, text } => (
                body.children(
                    lines
                        .iter()
                        .map(|each| line(each.clone(), paint.foreground)),
                )
                .child(line(text.clone(), paint.foreground)),
                buttons.child(
                    Button::new(QUIT_ID)
                        .label(QUIT_LABEL)
                        .primary()
                        .small()
                        .on_click(|_, window, cx| window.dispatch_action(Box::new(Quit), cx)),
                ),
            ),
            Stage::Moved { moved, failed } => Self::moved_parts(moved, failed.as_ref(), paint, cx),
            Stage::Forgotten => Self::forgotten_parts(paint),
            Stage::Nothing if self.settled(cx) == FORGOTTEN_TEXT => Self::forgotten_parts(paint),
            Stage::Nothing => (body.child(line(NOTHING_TEXT, paint.muted)), buttons),
        }
    }
}

impl Render for DataFolderCard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let appearance = self.appearance.as_ref().and_then(WeakEntity::upgrade);
        let native = appearance
            .as_ref()
            .and_then(|appearance| appearance.read(cx).native_theme());
        let (_, foreground) = region_paint(native, Region::Settings, cx);
        let token = |name: &str| region_token_paint(native, Region::Settings, name, cx);
        let paint = Paint {
            foreground,
            muted: token("muted-foreground"),
            danger: token("destructive"),
        };
        let border = token("border");
        let (body, buttons) = self.parts(paint, cx);
        div()
            .id(DATA_FOLDER_ID)
            .role(Role::Group)
            .test_support()
            .aria_label(TITLE)
            .w_full()
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(border)
            .child(
                v_flex()
                    .gap_2()
                    .when(self.titled, |card| {
                        card.child(Label::new(TITLE).text_color(paint.foreground))
                    })
                    .child(body)
                    .child(buttons),
            )
    }
}
