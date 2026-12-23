//! The Skill packs section, right after Agent defaults: the Workspace's
//! packs in order, each with what the runtime shown holds of it, and Add
//! pack… and Check for updates. Every change of the list goes through the
//! shell's `SkillPacksChosen`, which the app saves and pushes; the push's
//! answer may ask to fetch.

use futures::future::LocalBoxFuture;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::label::Label;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, ElementId, Entity, IntoElement, ParentElement as _,
    Render, Styled as _, Subscription, WeakEntity, Window,
};
use helmsmith_protocol::skill_packs::{
    default_choices, FetchAnswer, FetchSkillPacksRequest, PackRef, PackTag, PackTags,
    SkillPackChoice, SkillPackPin,
};

use super::radio_group::Paint;
use crate::link::{LinkError, SkillPackCommandsOf as _};
use crate::settings::{
    check_new_pack, elsewhere_lines, newer_tags, no_versions, rows, shared_runtime_line,
    shown_version, update_line, SkillPackRowVm, ALL_NEWEST, EVERY_RUNTIME, INTRO,
};
use crate::shell_state::skill_packs::{SkillPacksOf as _, SkillPacksState};
use crate::shell_state::{AppearanceState, ConnectionState, ShellServices, WorkspaceMeta};

pub const SKILL_PACKS_INTRO_ID: &str = "skill-packs-intro";
pub const SKILL_PACKS_EVERY_RUNTIME_ID: &str = "skill-packs-every-runtime";
pub const ADD_PACK_ID: &str = "skill-packs-add";
pub const ADD_ADDRESS_ID: &str = "skill-packs-add-address";
pub const ADD_NAME_ID: &str = "skill-packs-add-name";
pub const FIND_VERSIONS_ID: &str = "skill-packs-find-versions";
pub const ADD_CONFIRM_ID: &str = "skill-packs-add-confirm";
pub const ADD_ERROR_ID: &str = "skill-packs-add-error";
pub const CHECK_UPDATES_ID: &str = "skill-packs-check-updates";
pub const UPDATES_NONE_ID: &str = "skill-packs-updates-none";

/// The line about runtime not shown `n`: "skill-packs-elsewhere-<n>".
pub fn elsewhere_id(at: usize) -> ElementId {
    ElementId::Name(format!("skill-packs-elsewhere-{at}").into())
}
pub const ADD_PACK_LABEL: &str = "Add pack…";
pub const FIND_VERSIONS_LABEL: &str = "Find versions";
pub const ADD_LABEL: &str = "Add";
pub const CHECK_UPDATES_LABEL: &str = "Check for updates";
pub const FETCH_LABEL: &str = "Fetch";
pub const MOVE_UP_LABEL: &str = "Move up";
pub const MOVE_DOWN_LABEL: &str = "Move down";
pub const REMOVE_LABEL: &str = "Remove";

/// A row's part: "skill-pack-<n>-<part>", `n` its place from 0.
pub fn row_id(at: usize, part: &str) -> ElementId {
    ElementId::Name(format!("skill-pack-{at}-{part}").into())
}

/// Add pack's version `n`, newest first: "skill-packs-version-<n>".
pub fn version_id(at: usize) -> ElementId {
    ElementId::Name(format!("skill-packs-version-{at}").into())
}

/// Check for updates' line `n` and its Use button.
pub fn update_id(at: usize, part: &str) -> ElementId {
    ElementId::Name(format!("skill-packs-update-{at}-{part}").into())
}

/// Add pack's form.
struct AddForm {
    address: Entity<InputState>,
    name: Entity<InputState>,
    /// The versions found, newest first, and the one chosen.
    versions: Vec<PackTag>,
    chosen: usize,
    error: Option<String>,
    busy: bool,
}

/// A newer version Check for updates found for a pack of the list.
#[derive(Clone)]
struct Update {
    pack: String,
    tag: PackTag,
}

pub struct SkillPacksSection {
    appearance: Entity<AppearanceState>,
    state: Entity<SkillPacksState>,
    meta: Entity<WorkspaceMeta>,
    connection: Entity<ConnectionState>,
    add: Option<AddForm>,
    /// What the last Check for updates found; `None` before one.
    updates: Option<Vec<Update>>,
    checking: bool,
    _subscriptions: Vec<Subscription>,
}

impl SkillPacksSection {
    pub fn new(services: &ShellServices, _: &mut Window, cx: &mut Context<Self>) -> Self {
        let state = services.skill_packs();
        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&state, |_, _, cx| cx.notify()),
            cx.observe(&services.meta, |_, _, cx| cx.notify()),
            cx.observe(&services.connection, |_, _, cx| cx.notify()),
        ];
        Self {
            appearance: services.appearance.clone(),
            state,
            meta: services.meta.clone(),
            connection: services.connection.clone(),
            add: None,
            updates: None,
            checking: false,
            _subscriptions: subscriptions,
        }
    }

    /// The Workspace's list: the person's, else the defaults.
    fn list(&self, cx: &Context<Self>) -> Vec<SkillPackChoice> {
        self.meta
            .read(cx)
            .workspace()
            .map_or_else(default_choices, |workspace| workspace.skill_packs())
    }

    /// Hands `list` to the app, which keeps, saves and pushes it. The
    /// defaults go as `None`, so the Workspace keeps no list of its own.
    fn choose(&mut self, list: Vec<SkillPackChoice>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(hook) = self.connection.read(cx).skill_packs_chosen() else {
            return;
        };
        let packs = (list != default_choices()).then_some(list);
        hook(packs, window, cx);
        cx.notify();
    }

    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Vec<SkillPackChoice>),
    ) {
        let mut list = self.list(cx);
        change(&mut list);
        self.choose(list, window, cx);
    }

    /// Fetch on a row: the answer Fetch for that pack's pin alone.
    fn fetch(&mut self, at: usize, cx: &mut Context<Self>) {
        let Some(choice) = self.list(cx).into_iter().nth(at) else {
            return;
        };
        let req = FetchSkillPacksRequest {
            answer: FetchAnswer::Fetch,
            packs: vec![PackRef {
                pack: choice.pin.pack,
                address: choice.pin.address,
                commit: choice.pin.commit,
            }],
        };
        let Some(command) = self
            .connection
            .read(cx)
            .skill_pack_commands()
            .map(|commands| commands.answer_skill_packs(req))
        else {
            return;
        };
        cx.spawn(async move |_, _| {
            if let Err(e) = command.await {
                tracing::info!("a pack's Fetch was not sent: {}", e.logged());
            }
        })
        .detach();
    }

    fn open_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = cx.new(|cx| InputState::new(window, cx).placeholder("https://…"));
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Plugin name"));
        self.add = Some(AddForm {
            address,
            name,
            versions: Vec::new(),
            chosen: 0,
            error: None,
            busy: false,
        });
        cx.notify();
    }

    /// Find versions: checks the address and name, then reads the tags.
    fn find_versions(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.list(cx);
        let Some(form) = &mut self.add else {
            return;
        };
        let (address, name) = (
            form.address.read(cx).value().trim().to_owned(),
            form.name.read(cx).value().trim().to_owned(),
        );
        if let Err(sentence) = check_new_pack(&list, &address, &name) {
            form.error = Some(sentence);
            cx.notify();
            return;
        }
        let Some(command) = self
            .connection
            .read(cx)
            .skill_pack_commands()
            .map(|commands| commands.skill_pack_tags(address.clone()))
        else {
            return;
        };
        form.busy = true;
        form.error = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let found = command.await;
            let _ = this.update(cx, |this, cx| this.versions_found(&address, found, cx));
        })
        .detach();
    }

    fn versions_found(
        &mut self,
        address: &str,
        found: Result<PackTags, LinkError>,
        cx: &mut Context<Self>,
    ) {
        let Some(form) = &mut self.add else {
            return;
        };
        form.busy = false;
        match found {
            Ok(tags) if tags.tags.is_empty() => form.error = Some(no_versions(address)),
            Ok(tags) => {
                form.versions = tags.tags;
                form.chosen = 0;
            }
            Err(e) => form.error = Some(refusal(&e)),
        }
        cx.notify();
    }

    /// Add: the pack at the version chosen, on, at the end of the list.
    fn add_pack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.add else {
            return;
        };
        let Some(tag) = form.versions.get(form.chosen).cloned() else {
            return;
        };
        let choice = SkillPackChoice {
            pin: SkillPackPin {
                pack: form.name.read(cx).value().trim().to_owned(),
                address: form.address.read(cx).value().trim().to_owned(),
                version: shown_version(&tag.tag).to_owned(),
                commit: tag.commit,
            },
            on: true,
        };
        self.add = None;
        self.edit(window, cx, |list| list.push(choice));
    }

    /// Check for updates: each pack's tags, one address at a time.
    fn check_updates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = self.list(cx);
        let Some(commands) = self.connection.read(cx).skill_pack_commands() else {
            return;
        };
        let reads: Vec<(
            SkillPackChoice,
            LocalBoxFuture<'static, Result<PackTags, LinkError>>,
        )> = list
            .into_iter()
            .map(|choice| {
                let read = commands.skill_pack_tags(choice.pin.address.clone());
                (choice, read)
            })
            .collect();
        self.checking = true;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let mut updates = Vec::new();
            for (choice, read) in reads {
                match read.await {
                    Ok(tags) => {
                        if let Some(tag) = newer_tags(&choice.pin.version, &tags.tags)
                            .into_iter()
                            .next()
                        {
                            updates.push(Update {
                                pack: choice.pin.pack,
                                tag,
                            });
                        }
                    }
                    Err(e) => tracing::info!("a pack's tags were not read: {}", e.logged()),
                }
            }
            let _ = this.update(cx, |this, cx| {
                this.checking = false;
                this.updates = Some(updates);
                cx.notify();
            });
        })
        .detach();
    }

    /// Use <version>: the pack's pin moves to that tag.
    fn use_update(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(update) = self.updates.as_ref().and_then(|all| all.get(at)).cloned() else {
            return;
        };
        if let Some(updates) = &mut self.updates {
            updates.remove(at);
        }
        self.edit(window, cx, |list| {
            if let Some(choice) = list
                .iter_mut()
                .find(|choice| choice.pin.pack == update.pack)
            {
                choice.pin.version = shown_version(&update.tag.tag).to_owned();
                choice.pin.commit = update.tag.commit.clone();
            }
        });
    }

    fn render_rows(&self, paint: &Paint, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let list = self.list(cx);
        let runtime = self.meta.read(cx).runtime_name().to_owned();
        let state = self.state.read(cx);
        let shown = rows(&list, &runtime, state.packs(), state.older());
        let weak = cx.weak_entity();
        shown
            .into_iter()
            .enumerate()
            .map(|(at, row)| render_row(at, row, paint, &weak))
            .collect()
    }

    fn render_add(&self, paint: &Paint, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let Some(form) = &self.add else {
            return Button::new(ADD_PACK_ID)
                .label(ADD_PACK_LABEL)
                .small()
                .outline()
                .on_click(move |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| this.open_add(window, cx));
                })
                .into_any_element();
        };
        let (find, add) = (weak.clone(), weak.clone());
        v_flex()
            .w_full()
            .gap_1p5()
            .child(Input::new(&form.address).id(ADD_ADDRESS_ID).small())
            .child(Input::new(&form.name).id(ADD_NAME_ID).small())
            .child(
                Button::new(FIND_VERSIONS_ID)
                    .label(FIND_VERSIONS_LABEL)
                    .small()
                    .outline()
                    .disabled(form.busy)
                    .on_click(move |_, window, cx| {
                        let _ = find.update(cx, |this, cx| this.find_versions(window, cx));
                    }),
            )
            .when(!form.versions.is_empty(), |this| {
                this.child(
                    h_flex()
                        .gap_1()
                        .children(form.versions.iter().enumerate().map(|(at, tag)| {
                            let choose = weak.clone();
                            let chosen = at == form.chosen;
                            Button::new(version_id(at))
                                .label(shown_version(&tag.tag).to_owned())
                                .xsmall()
                                .when(chosen, |this| this.primary())
                                .when(!chosen, |this| this.ghost())
                                .on_click(move |_, _, cx| {
                                    let _ = choose.update(cx, |this, cx| {
                                        if let Some(form) = &mut this.add {
                                            form.chosen = at;
                                        }
                                        cx.notify();
                                    });
                                })
                        })),
                )
                .child(
                    Button::new(ADD_CONFIRM_ID)
                        .label(ADD_LABEL)
                        .small()
                        .primary()
                        .on_click(move |_, window, cx| {
                            let _ = add.update(cx, |this, cx| this.add_pack(window, cx));
                        }),
                )
            })
            .when_some(form.error.clone(), |this, error| {
                this.child(
                    Label::new(error)
                        .id(ADD_ERROR_ID)
                        .text_xs()
                        .text_color(paint.muted_foreground()),
                )
            })
            .into_any_element()
    }

    fn render_updates(&self, paint: &Paint, cx: &mut Context<Self>) -> AnyElement {
        let weak = cx.weak_entity();
        let check = weak.clone();
        v_flex()
            .w_full()
            .gap_1()
            .child(
                Button::new(CHECK_UPDATES_ID)
                    .label(CHECK_UPDATES_LABEL)
                    .small()
                    .outline()
                    .disabled(self.checking)
                    .on_click(move |_, window, cx| {
                        let _ = check.update(cx, |this, cx| this.check_updates(window, cx));
                    }),
            )
            .when_some(self.updates.clone(), |this, updates| {
                if updates.is_empty() {
                    return this.child(
                        Label::new(ALL_NEWEST)
                            .id(UPDATES_NONE_ID)
                            .text_xs()
                            .text_color(paint.muted_foreground()),
                    );
                }
                this.children(updates.into_iter().enumerate().map(|(at, update)| {
                    let use_it = weak.clone();
                    h_flex()
                        .gap_2()
                        .child(
                            Label::new(update_line(&update.pack, &update.tag))
                                .id(update_id(at, "line"))
                                .text_xs(),
                        )
                        .child(
                            Button::new(update_id(at, "use"))
                                .label(format!("Use {}", shown_version(&update.tag.tag)))
                                .xsmall()
                                .outline()
                                .on_click(move |_, window, cx| {
                                    let _ = use_it
                                        .update(cx, |this, cx| this.use_update(at, window, cx));
                                }),
                        )
                }))
            })
            .into_any_element()
    }
}

/// One pack's row: its box and title, Move up, Move down and Remove, and
/// the runtime's line with Fetch when it offers one.
fn render_row(
    at: usize,
    row: SkillPackRowVm,
    paint: &Paint,
    weak: &WeakEntity<SkillPacksSection>,
) -> AnyElement {
    let (toggle, up, down, remove, fetch) = (
        weak.clone(),
        weak.clone(),
        weak.clone(),
        weak.clone(),
        weak.clone(),
    );
    v_flex()
        .w_full()
        .gap_1()
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .child(
                    Checkbox::new(row_id(at, "on"))
                        .small()
                        .checked(row.on)
                        .accessibility_label(row.title.clone())
                        .child(Label::new(row.title.clone()).id(row_id(at, "title")))
                        .on_click(move |_, window, cx| {
                            let _ = toggle.update(cx, |this, cx| {
                                this.edit(window, cx, |list| {
                                    if let Some(choice) = list.get_mut(at) {
                                        choice.on = !choice.on;
                                    }
                                });
                            });
                        }),
                )
                .child(
                    Button::new(row_id(at, "up"))
                        .label(MOVE_UP_LABEL)
                        .xsmall()
                        .ghost()
                        .disabled(!row.can_move_up)
                        .on_click(move |_, window, cx| {
                            let _ = up.update(cx, |this, cx| {
                                this.edit(window, cx, |list| list.swap(at - 1, at));
                            });
                        }),
                )
                .child(
                    Button::new(row_id(at, "down"))
                        .label(MOVE_DOWN_LABEL)
                        .xsmall()
                        .ghost()
                        .disabled(!row.can_move_down)
                        .on_click(move |_, window, cx| {
                            let _ = down.update(cx, |this, cx| {
                                this.edit(window, cx, |list| list.swap(at, at + 1));
                            });
                        }),
                )
                .when(row.removable, |this| {
                    this.child(
                        Button::new(row_id(at, "remove"))
                            .label(REMOVE_LABEL)
                            .xsmall()
                            .ghost()
                            .on_click(move |_, window, cx| {
                                let _ = remove.update(cx, |this, cx| {
                                    this.edit(window, cx, |list| {
                                        list.remove(at);
                                    });
                                });
                            }),
                    )
                }),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    Label::new(row.runtime_line)
                        .id(row_id(at, "line"))
                        .text_xs()
                        .text_color(paint.muted_foreground()),
                )
                .when(row.offers_fetch, |this| {
                    this.child(
                        Button::new(row_id(at, "fetch"))
                            .label(FETCH_LABEL)
                            .xsmall()
                            .outline()
                            .on_click(move |_, _, cx| {
                                let _ = fetch.update(cx, |this, cx| this.fetch(at, cx));
                            }),
                    )
                }),
        )
        .into_any_element()
}

/// A refusal's sentence: the daemon's own for a refusal it gave, else that
/// the runtime could not be asked.
fn refusal(e: &LinkError) -> String {
    match e {
        LinkError::Client(helmsmith_client::ClientError::Api { message, .. }) => message.clone(),
        _ => "The runtime could not be asked.".to_owned(),
    }
}

impl Render for SkillPacksSection {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance.read(cx).native_theme(), cx);
        let rows = self.render_rows(&paint, cx);
        let add = self.render_add(&paint, cx);
        let updates = self.render_updates(&paint, cx);
        let elsewhere = self.connection.read(cx).skill_packs_elsewhere(cx);
        let mut lines = elsewhere_lines(&elsewhere.outcomes);
        lines.extend(
            elsewhere
                .shared
                .iter()
                .map(|(runtime, other)| shared_runtime_line(runtime, other)),
        );
        v_flex()
            .w_full()
            .gap_3()
            .child(
                Label::new(INTRO)
                    .id(SKILL_PACKS_INTRO_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
            .child(
                Label::new(EVERY_RUNTIME)
                    .id(SKILL_PACKS_EVERY_RUNTIME_ID)
                    .text_xs()
                    .text_color(paint.muted_foreground()),
            )
            .children(rows)
            .children(lines.into_iter().enumerate().map(|(at, line)| {
                Label::new(line)
                    .id(elsewhere_id(at))
                    .text_xs()
                    .text_color(paint.muted_foreground())
            }))
            .child(add)
            .child(updates)
    }
}
