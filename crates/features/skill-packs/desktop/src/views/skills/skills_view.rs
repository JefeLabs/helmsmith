//! The Skills view's state and page: the catalogue of what each pack holds,
//! read when the view is made, on Try again, each time the list changes,
//! on a new connection and on a runtime switch; and the pack shown.
//!
//! Only the newest catalogue read's answer is taken. A catalogue answered
//! 404 is a daemon older than it: it is said, and not read again until a
//! new connection or another runtime.
//!
//! One skill's text is open at most. Its read is taken only while it is
//! still the one wanted: each read has a number, and an answer whose number
//! is not the open text's is dropped. The open text closes when the page
//! moves to another pack, and when a new catalogue no longer lists its
//! skill. The page's own focus is first; Tab goes to the skills' rows in
//! order, and a row keeps the keyboard while its text opens or closes.

use std::collections::HashMap;

use gpui_kit::component::v_flex;
use gpui_kit::{
    App, Context, FocusHandle, Focusable, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _,
    Window,
};
use helmsmith_desktop_model::workspace_vm::THIS_COMPUTER_IN_SENTENCE;
use helmsmith_protocol::agent::Agent;
use helmsmith_protocol::agent_files::FileText;
use helmsmith_protocol::intent::Intent;
use helmsmith_protocol::skill_packs::{SkillCatalog, SkillPackStatus};
use helmsmith_skill_packs_model::skills_vm::{
    pack_page, pack_read, skills_listing, CatalogRead, ListRead, PackRead,
};

use super::pack_page::page_parts;
use super::{SkillsPaint, SkillsViewReads, PAGE_BODY_ID, SKILLS_VIEW};
use crate::desktop_model::full_view_vm::Listing;
use crate::link::skill_packs::{is_older, is_skill_not_found};
use crate::link::{LinkError, SkillPackCommandsOf as _};
use crate::model::{Action, Connection};
use crate::shell_state::skill_packs::SkillPacksOf as _;
use crate::shell_state::{ShellDispatcher, ShellServices};
use crate::view_models::SettingsSection;

/// The Skills view: what it holds of the catalogue, and the pack shown.
pub struct SkillsView {
    services: ShellServices,
    reads: Option<SkillsViewReads>,
    focus: FocusHandle,
    catalog: CatalogRead,
    /// The newest catalogue read's number: an older read's answer is
    /// dropped.
    catalog_serial: u64,
    shown: Option<String>,
    /// The connection's count of connects, and the runtime shown, when the
    /// catalogue was last read for them.
    connects: u64,
    runtime: Option<String>,
    /// The skill whose text is open, on the page shown.
    open: Option<OpenText>,
    /// The last text read's number.
    text_serial: u64,
    /// Each shown skill's row's focus, by its name.
    rows: HashMap<String, FocusHandle>,
    _subscriptions: Vec<Subscription>,
}

/// A skill's open text: its pack and name, its read's number, and what the
/// read answered so far.
pub(super) struct OpenText {
    pub pack: String,
    pub skill: String,
    pub serial: u64,
    pub text: TextRead,
}

/// What a skill's text read answered so far.
pub(super) enum TextRead {
    Reading,
    Read(FileText),
    /// `404 skill_not_found`: no longer in the pack.
    Gone,
    Failed,
}

impl SkillsView {
    /// Makes the view and reads the catalogue.
    pub fn new(services: ShellServices, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        let reads = services.expect_part::<SkillsViewReads>();
        let mut subscriptions = vec![
            cx.observe(&services.skill_packs(), |view, _, cx| view.list_changed(cx)),
            cx.observe(&services.connection, |view, _, cx| {
                view.connection_changed(cx)
            }),
            cx.observe(&services.meta, |view, _, cx| view.connection_changed(cx)),
        ];
        if let Some(reads) = &reads {
            subscriptions.push(reads.agents.observe(cx, |_, cx| cx.notify()));
            subscriptions.push(reads.intents.observe(cx, |_, cx| cx.notify()));
        }
        let mut view = Self {
            focus: cx.focus_handle().tab_stop(true),
            reads,
            catalog: CatalogRead::Reading,
            catalog_serial: 0,
            shown: None,
            connects: services.connection.read(cx).connects(),
            runtime: None,
            open: None,
            text_serial: 0,
            rows: HashMap::new(),
            services,
            _subscriptions: subscriptions,
        };
        view.runtime = view.runtime_id(cx);
        view.read_catalog(cx);
        view
    }

    /// The shell's services the view was made with.
    pub fn services(&self) -> &ShellServices {
        &self.services
    }

    /// The page's focus.
    pub fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// The pack the page shows.
    pub fn shown(&self) -> Option<&str> {
        self.shown.as_deref()
    }

    /// What the view holds of the catalogue.
    pub fn catalog(&self) -> &CatalogRead {
        &self.catalog
    }

    /// Shows pack `pack` on the page.
    pub fn open_pack(&mut self, pack: &str, cx: &mut Context<Self>) {
        if self.shown.as_deref() != Some(pack) {
            self.shown = Some(pack.to_owned());
            self.open = None;
            self.rows.clear();
            cx.notify();
        }
    }

    /// The focus of skill `name`'s row on the page shown.
    pub(super) fn row_focus(&self, name: &str) -> Option<&FocusHandle> {
        self.rows.get(name)
    }

    /// Opens skill `name`'s text under its row, closing any other; closes
    /// it when it is open. The row keeps the keyboard.
    pub(super) fn toggle_skill(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.rows.get(name) {
            focus.focus(window, cx);
        }
        let Some(pack) = self.shown.clone() else {
            return;
        };
        if self
            .open
            .as_ref()
            .is_some_and(|open| open.pack == pack && open.skill == name)
        {
            self.open = None;
            cx.notify();
            return;
        }
        let Some(read) = self
            .services
            .connection
            .read(cx)
            .skill_pack_commands()
            .map(|commands| commands.skill_text(pack.clone(), name.to_owned()))
        else {
            return;
        };
        self.text_serial += 1;
        let serial = self.text_serial;
        self.open = Some(OpenText {
            pack,
            skill: name.to_owned(),
            serial,
            text: TextRead::Reading,
        });
        cx.spawn(async move |view, cx| {
            let answer = read.await;
            let _ = view.update(cx, |view, cx| view.text_answered(serial, answer, cx));
        })
        .detach();
        cx.notify();
    }

    /// A text read's answer, taken only while its read is the open one's.
    fn text_answered(
        &mut self,
        serial: u64,
        answer: Result<FileText, LinkError>,
        cx: &mut Context<Self>,
    ) {
        let Some(open) = self.open.as_mut().filter(|open| open.serial == serial) else {
            return;
        };
        open.text = match answer {
            Ok(text) => TextRead::Read(text),
            Err(LinkError::Client(e)) if is_skill_not_found(&e) => TextRead::Gone,
            Err(e) => {
                tracing::info!(view = SKILLS_VIEW, kind = %e.logged(), "skill text read failed");
                TextRead::Failed
            }
        };
        cx.notify();
    }

    /// Closes the open text when the catalogue no longer lists its skill
    /// in its pack.
    fn close_unlisted(&mut self) {
        let CatalogRead::Read(catalog) = &self.catalog else {
            return;
        };
        let listed = self.open.as_ref().is_some_and(|open| {
            catalog.packs.iter().any(|entry| {
                entry.pack == open.pack && entry.skills.iter().any(|skill| skill.name == open.skill)
            })
        });
        if !listed {
            self.open = None;
        }
    }

    /// Try again: the list first, if it never came; else the catalogue.
    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        if self.services.skill_packs().read(cx).unknown() {
            self.read_list(cx);
        } else {
            self.read_catalog(cx);
        }
    }

    /// Opens Settings at its Skill packs section, which leaves the view.
    pub fn add(&mut self, cx: &mut Context<Self>) {
        self.services.chrome.update(cx, |chrome, cx| {
            chrome.request_settings_focus(SettingsSection::SkillPacks, cx);
        });
    }

    /// Whether a pack can be added: connected to a daemon that has skill
    /// packs.
    pub fn can_add(&self, cx: &App) -> bool {
        self.connected(cx) && !self.services.skill_packs().read(cx).older()
    }

    /// The cards and the notes over them.
    pub fn listing(&self, cx: &App) -> Listing {
        let state = self.services.skill_packs().read(cx);
        let list = match (state.packs(), state.unknown()) {
            (Some(list), _) => ListRead::Read(list),
            (None, true) => ListRead::Failed,
            (None, false) => ListRead::Reading,
        };
        skills_listing(list, &self.catalog, self.connected(cx), state.older())
    }

    /// The list's status of pack `pack`, while the list holds it.
    pub fn status<'a>(&self, pack: &str, cx: &'a App) -> Option<&'a SkillPackStatus> {
        self.services
            .skill_packs()
            .read(cx)
            .packs()?
            .packs
            .iter()
            .find(|status| status.choice.pin.pack == pack)
    }

    /// Whether the list holds a pack.
    pub fn has_packs(&self, cx: &App) -> bool {
        self.services
            .skill_packs()
            .read(cx)
            .packs()
            .is_some_and(|list| !list.packs.is_empty())
    }

    /// The shown runtime's name in a sentence, as the fetch question says
    /// it.
    pub fn runtime_name(&self, cx: &App) -> String {
        let name = self.services.meta.read(cx).runtime_name();
        if name.is_empty() {
            THIS_COMPUTER_IN_SENTENCE.to_owned()
        } else {
            name.to_owned()
        }
    }

    /// The open agents and the intents, as the app holds them now.
    pub fn agents_and_intents<'a>(&self, cx: &'a App) -> (Vec<&'a Agent>, Vec<&'a Intent>) {
        let Some(reads) = &self.reads else {
            return (Vec::new(), Vec::new());
        };
        let agents = reads.agents.get(cx).unwrap_or_default().iter().collect();
        let intents = reads.intents.get(cx).unwrap_or_default().iter().collect();
        (agents, intents)
    }

    fn connected(&self, cx: &App) -> bool {
        self.services.connection.read(cx).connection() == Connection::Connected
    }

    fn runtime_id(&self, cx: &App) -> Option<String> {
        self.services
            .meta
            .read(cx)
            .shown_runtime()
            .map(|runtime| runtime.id.to_string())
    }

    /// The list changed: the catalogue is read again, unless the daemon
    /// has none.
    fn list_changed(&mut self, cx: &mut Context<Self>) {
        if self.catalog != CatalogRead::Older {
            self.read_catalog(cx);
        }
        cx.notify();
    }

    /// The connection or the runtime shown changed: a new connection or
    /// another runtime reads the catalogue again, an older daemon's too.
    fn connection_changed(&mut self, cx: &mut Context<Self>) {
        let connects = self.services.connection.read(cx).connects();
        let runtime = self.runtime_id(cx);
        if connects != self.connects || runtime != self.runtime {
            self.connects = connects;
            self.runtime = runtime;
            self.read_catalog(cx);
        }
        cx.notify();
    }

    /// Reads the catalogue; its answer is taken only if no newer read was
    /// asked since. What was read stays shown meanwhile.
    fn read_catalog(&mut self, cx: &mut Context<Self>) {
        let Some(read) = self
            .services
            .connection
            .read(cx)
            .skill_pack_commands()
            .map(|commands| commands.skill_catalog())
        else {
            return;
        };
        self.catalog_serial += 1;
        let serial = self.catalog_serial;
        if !matches!(self.catalog, CatalogRead::Read(_)) {
            self.catalog = CatalogRead::Reading;
        }
        cx.spawn(async move |view, cx| {
            let answer = read.await;
            let _ = view.update(cx, |view, cx| view.catalog_answered(serial, answer, cx));
        })
        .detach();
        cx.notify();
    }

    fn catalog_answered(
        &mut self,
        serial: u64,
        answer: Result<SkillCatalog, LinkError>,
        cx: &mut Context<Self>,
    ) {
        if serial != self.catalog_serial {
            return;
        }
        self.catalog = match answer {
            Ok(catalog) => CatalogRead::Read(catalog),
            Err(LinkError::Client(e)) if is_older(&e) => CatalogRead::Older,
            Err(e) => {
                tracing::info!(view = SKILLS_VIEW, kind = %e.logged(), "skill catalogue read failed");
                CatalogRead::Failed
            }
        };
        self.close_unlisted();
        cx.notify();
    }

    /// Reads the list again; its answer is the shell's.
    fn read_list(&mut self, cx: &mut Context<Self>) {
        let Some(read) = self
            .services
            .connection
            .read(cx)
            .skill_pack_commands()
            .map(|commands| commands.refresh_skill_packs())
        else {
            return;
        };
        let services = self.services.clone();
        cx.spawn(async move |_, cx| {
            let answer = read.await;
            cx.update(|cx| {
                let action = match answer {
                    Ok(list) => Action::SkillPacksLoaded(list),
                    Err(LinkError::Client(e)) if is_older(&e) => Action::SkillPacksOlder,
                    Err(e) => {
                        tracing::info!(view = SKILLS_VIEW, kind = %e.logged(), "skill packs read failed");
                        return;
                    }
                };
                ShellDispatcher::dispatch(&services, action, cx);
            });
        })
        .detach();
    }
}

impl Render for SkillsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = SkillsPaint::of(&self.services, cx);
        let parts = self.page(paint, cx);
        v_flex()
            .id(PAGE_BODY_ID)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .p_4()
            .gap_3()
            .bg(paint.background)
            .text_color(paint.foreground)
            .children(parts)
    }
}

impl SkillsView {
    /// The page of the pack shown, its rows' focus kept for its skills.
    fn page(&mut self, paint: SkillsPaint, cx: &mut Context<Self>) -> Vec<gpui_kit::AnyElement> {
        let Some(shown) = self.shown.clone() else {
            return Vec::new();
        };
        let Some(status) = self.status(&shown, cx).cloned() else {
            return Vec::new();
        };
        let runtime = self.runtime_name(cx);
        let vm = {
            let (agents, intents) = self.agents_and_intents(cx);
            let read = pack_read(&status, &self.catalog);
            pack_page(&status, read, &runtime, &agents, &intents)
        };
        if !matches!(pack_read(&status, &self.catalog), PackRead::Read(_)) {
            self.open = None;
        }
        self.rows
            .retain(|name, _| vm.skills.iter().any(|row| &row.name == name));
        for row in &vm.skills {
            if !self.rows.contains_key(&row.name) {
                let focus = cx.focus_handle().tab_stop(true);
                self.rows.insert(row.name.clone(), focus);
            }
        }
        let open = self.open.take();
        let parts = page_parts(&vm, open.as_ref(), self, paint, cx);
        self.open = open;
        parts
    }
}

impl Focusable for SkillsView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
