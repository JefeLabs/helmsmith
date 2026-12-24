//! What the shell is given its features through. Each feature registers what
//! it adds: its rail entries, its Settings sections, the panes it opens, what
//! it puts in another feature's named slots, the daemon events it follows,
//! its lines in the runtime's info area and, for one feature, the start page.
//! The shell draws what is registered, in the order it was registered, and
//! names no feature itself.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::num::NonZeroU32;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::dock::{panel_handle, BasePanelView, DockArea, Panel, PanelId};
use gpui_kit::{
    AnyElement, AnyEntity, AnyView, App, AppContext as _, Context, Entity, EntityId, FocusHandle,
    Render, SharedString, Subscription, Window,
};
use helmsmith_protocol::agent_files::DocumentRef;
use helmsmith_protocol::event::Event;
use helmsmith_protocol::ids::{AgentId, AlertId, IntentId, TerminalId};
use helmsmith_protocol::plugin::RecordRef;
use helmsmith_protocol::terminal::TerminalKind;
use helmsmith_theme::native::NativeTheme;

use crate::desktop_model::rail::AlertMark;
use crate::link::LinkError;
use crate::model::{Action, DocumentId};
use crate::notifier::Notifier;
use crate::shell_state::{FullViewAt, Given, ShellServices};
use crate::views::rail::{AgentToolButton, RailTool};
pub use crate::views::tab_layout::{SavedTerminal, TabKindInfo, TerminalTabsInfo};

pub use crate::desktop_model::full_view_vm::{CardStatus, ItemCard, Listing};
pub use crate::desktop_model::runtime_info::{
    given_lines, GivenLines, RuntimeInfoLineVm, RuntimeInfoPart,
};
pub use crate::desktop_model::shell_model::{FeatureAction, FeatureId, FeatureMessage};

/// A pane a feature opens, by the name it registers it under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PaneId(pub &'static str);

/// A feature's watch (an entity that reads the daemon in the background),
/// by the name it registers it under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WatchId(pub &'static str);

/// A named place in a feature's view that a higher feature fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SlotId(pub &'static str);

/// An open alert's buttons in the alerts view, after its Mute, in the same
/// row that wraps.
pub const ALERT_ACTIONS: SlotId = SlotId("alert_actions");
/// An open alert's lines in the alerts view, under its facts and over the
/// line that says it is muted.
pub const ALERT_LINES: SlotId = SlotId("alert_lines");
/// A monitor's buttons in the alerts view, after its `Turn on` or `Turn off`.
pub const MONITOR_ACTIONS: SlotId = SlotId("monitor_actions");
/// A monitor's lines in the alerts view, under its notes and over its
/// buttons.
pub const MONITOR_LINES: SlotId = SlotId("monitor_lines");
/// A record pane's rows under its plugin actions' row, for the record shown.
pub const RECORD_PANE_ACTIONS: SlotId = SlotId("record_pane_actions");
/// A record pane's "Clone to …".
pub const RECORD_PANE_CLONE: SlotId = SlotId("record_pane_clone");
/// The end of a tool view's toolbar, for the view's resource.
pub const TOOL_ACTIONS: SlotId = SlotId("tool_actions");
/// A tool view's actions on its filter.
pub const TOOL_FILTER_ACTIONS: SlotId = SlotId("tool_filter_actions");
/// The intents pane's actions on an intent.
pub const INTENT_PANE_ACTIONS: SlotId = SlotId("intent_pane_actions");
/// The intent card in the agent's tools panel.
pub const AGENT_TOOLS_INTENT: SlotId = SlotId("agent_tools_intent");

/// What a rail entry carries over its icon while its feature has something
/// to say: a dot in the theme token `token` (for example `status-warn`), and
/// the label that replaces the entry's own while given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RailBadge {
    pub token: &'static str,
    pub label: Option<String>,
}

/// One button of the rail: its feature, its icon, its tooltip and accessible
/// name, its badge as the feature's state has it each time the rail is
/// drawn, and the pane it opens.
pub struct RailEntry {
    pub feature: FeatureId,
    pub icon: IconName,
    pub label: &'static str,
    pub badge: Option<BadgeSource>,
    pub opens: PaneId,
}

/// Reads a rail entry's badge from its feature's state, when the rail is
/// drawn.
pub type BadgeSource = Box<dyn Fn(&App) -> Option<RailBadge>>;

/// A view a feature gives the shell that takes everything right of the left
/// pane while it is open: the tabs, the right dock, the bottom pane and the
/// rail are not drawn under it. The left pane draws its button, between the
/// Workspace card and the agents, with the element id `full-view-{id}`.
pub struct FullView {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: IconName,
    /// The mark on its button, as its feature's state has it each time the
    /// left pane is drawn.
    pub mark: Option<MarkSource>,
    /// Makes the view, at its first opening; it is kept for the shell's life.
    pub view: FullViewFactory,
}

/// What a full view's button carries while its feature has something to
/// say: a pill with `count` (or `99+` above 99), or a dot with none, in the
/// theme token `token`; `words` join the button's accessible name and the
/// compact strip's tooltip. There is no pill of 0: a feature with nothing to
/// say answers no mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewMark {
    pub count: Option<NonZeroU32>,
    pub token: &'static str,
    pub words: SharedString,
}

/// Reads a full view's mark from its feature's state, when the left pane is
/// drawn.
pub type MarkSource = Rc<dyn Fn(&App) -> Option<ViewMark>>;

/// A made full view: what it draws, and the focus it takes when it opens.
/// With `cards`, the shell draws it in a frame that opens on the view's
/// cards, and `view` is the page a card opens; without, `view` is drawn as
/// it is.
pub struct FullViewPane {
    pub view: AnyView,
    pub focus: FocusHandle,
    pub cards: Option<FullViewCards>,
}

/// A full view's cards: the words the frame says of its items, and the
/// items themselves.
pub struct FullViewCards {
    pub copy: CardsCopy,
    pub items: Rc<dyn FullViewItems>,
}

/// The words a full view's frame says of its items: what one is called
/// (`flow`, in "Find a flow"), the add card's label, and the sentence shown
/// with no items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CardsCopy {
    pub noun: &'static str,
    pub add_label: &'static str,
    pub explainer: &'static str,
}

/// What a card's press (or the add card's) did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenAnswer {
    /// No page shows for it (a sheet opened, or the item has none); the
    /// cards stay.
    NoPage,
    /// Its page shows; the frame gives the page the keyboard.
    Page,
    /// Its page shows, and the feature already put the keyboard in it.
    PageFocused,
}

/// A view a full view draws in its grid's place on its cards, and the focus
/// it takes there.
pub struct FullViewLanding {
    pub view: AnyView,
    pub focus: FocusHandle,
}

/// What a full view with cards gives its frame: its items, the one its page
/// shows, and what opening, adding and reading again do. The frame asks
/// each time it draws, and draws again when `watch`'s `changed` is called.
pub trait FullViewItems {
    /// The items' cards and the lines over them.
    fn listing(&self, cx: &App) -> Listing;
    /// The id of the item the page shows, if any.
    fn shown(&self, cx: &App) -> Option<String>;
    /// The page's title, for the header's switcher; none when the page shows
    /// nothing, and the frame then goes back to the cards.
    fn page_title(&self, cx: &App) -> Option<String>;
    /// The cards' heading; none for the view's name.
    fn heading(&self, _cx: &App) -> Option<String> {
        None
    }
    /// Opens the item `id`, from its card, the switcher, the slim list or a
    /// step to the next or the previous.
    fn open(&self, id: &str, window: &mut Window, cx: &mut App) -> OpenAnswer;
    /// The add card's press.
    fn add(&self, window: &mut Window, cx: &mut App) -> OpenAnswer;
    /// Whether the add card is on.
    fn can_add(&self, cx: &App) -> bool;
    /// Try again, after a failed read.
    fn try_again(&self, cx: &mut App);
    /// Calls `changed` each time what the other calls answer may have
    /// changed, for as long as the subscriptions are kept.
    fn watch(&self, changed: Rc<dyn Fn(&mut App)>, cx: &mut App) -> Vec<Subscription>;
    /// Whether the page may step to the next or the previous item now. While
    /// it answers false the frame takes no step, so the View menu's items
    /// are off (a form being filled in, which a step would hide).
    fn steps(&self, _cx: &App) -> bool {
        true
    }
    /// A view drawn in the grid's place on the cards; none for the grid.
    fn landing(&self, _cx: &App) -> Option<FullViewLanding> {
        None
    }
    /// What the view draws on its cards over the grid (or the landing),
    /// under the notes: a question, a notice, a line about the view.
    fn above_cards(&self, _window: &mut Window, _cx: &mut App) -> Option<AnyElement> {
        None
    }
    /// What the view draws at the header's end, on its cards (`at` is
    /// [`FullViewAt::Cards`]) or on its page.
    fn header_end(
        &self,
        _at: FullViewAt,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Option<AnyElement> {
        None
    }
}

/// Makes a full view.
pub type FullViewFactory = Box<dyn Fn(&mut Window, &mut App) -> FullViewPane>;

/// One section of Settings: its id (the name `app-state.json` keeps for it),
/// its title and its view.
pub struct SettingsEntry {
    pub id: &'static str,
    pub title: &'static str,
    pub view: SectionFactory,
}

/// Makes a feature's view.
pub type PaneFactory = Box<dyn Fn(&mut Window, &mut App) -> AnyView>;

/// Makes a Settings section's view.
pub type SectionFactory = Box<dyn Fn(&mut Window, &mut App) -> SectionView>;

/// A Settings section's view, and a way to be told each time it draws
/// again, which the view's type would otherwise be needed for.
pub struct SectionView {
    pub view: AnyView,
    observe: Rc<Observer>,
}

/// Calls the function it is given each time one view is notified.
type Observer = dyn Fn(Box<dyn Fn()>, &mut App) -> Subscription;

impl SectionView {
    /// The section `entity`.
    pub fn new<V: Render>(entity: Entity<V>) -> Self {
        let observed = entity.clone();
        Self {
            view: entity.into(),
            observe: Rc::new(move |on_notify, cx| cx.observe(&observed, move |_, _| on_notify())),
        }
    }

    /// Calls `on_notify` each time the section is notified, for as long as
    /// the returned subscription is kept.
    pub fn observe(&self, on_notify: impl Fn() + 'static, cx: &mut App) -> Subscription {
        (self.observe)(Box::new(on_notify), cx)
    }
}

/// A view covering the whole window, over the shell: what it draws, the
/// focus it holds while open, and what it lets go of as it closes.
pub struct Overlay {
    pub view: AnyView,
    pub focus: FocusHandle,
    pub release: ShutDownHook,
}

/// Makes an [`Overlay`], when the shell opens it.
pub type MakeOverlay = Box<dyn FnOnce(&mut Window, &mut App) -> Overlay>;

/// What a feature asks of the shell it is registered with.
pub enum ShellRequest {
    /// The rail's click on the entry that opens the pane: shown, or closed
    /// when it is on screen.
    Select(PaneId),
    /// Show the pane, never closing it.
    Show(PaneId),
    /// Cover the window with the overlay made then, in place of one open.
    OpenOverlay(MakeOverlay),
    /// Close the overlay and show the pane, the focus remembered from before
    /// the overlay kept.
    CloseOverlayTo(PaneId),
}

/// Hands a [`ShellRequest`] to the shell, while it exists.
pub type ShellHandle = Rc<dyn Fn(ShellRequest, &mut Window, &mut App)>;

/// What the shell gives the features besides its services: the Settings
/// pane's own focus, which the Secrets section gives back the focus to, and
/// what the alerts' watch posts a notification through.
pub struct ShellParts {
    pub focus: FocusHandle,
    pub notifier: Option<Rc<dyn Notifier>>,
    /// What the features ask of the shell through.
    pub shell: ShellHandle,
    /// What the shell was given for its features (the feedback draft's
    /// store, capturer and hops among it).
    pub given: Given,
}

/// What a feature draws in place of a rail entry's plain button, and a way
/// to be told each time it is notified; it keeps `subscriptions` alive.
pub struct OwnButton {
    pub view: AnyView,
    observe: Rc<Observer>,
    _subscriptions: Vec<Subscription>,
}

impl OwnButton {
    /// The button `entity`, keeping `subscriptions` for as long as it is.
    pub fn new<V: Render>(entity: Entity<V>, subscriptions: Vec<Subscription>) -> Self {
        let observed = entity.clone();
        Self {
            view: entity.into(),
            observe: Rc::new(move |on_notify, cx| cx.observe(&observed, move |_, _| on_notify())),
            _subscriptions: subscriptions,
        }
    }

    /// Calls `on_notify` each time the button is notified, for as long as
    /// the returned subscription is kept.
    pub fn observe(&self, on_notify: impl Fn() + 'static, cx: &mut App) -> Subscription {
        (self.observe)(Box::new(on_notify), cx)
    }
}

/// Makes a rail entry's own button.
pub type OwnButtonFactory = Box<dyn Fn(&mut Window, &mut App) -> OwnButton>;

/// Lets go of what a feature keeps in a window the shell leaves while it
/// stays open.
pub type ShutDownHook = Box<dyn Fn(&mut Window, &mut App)>;

/// A pane a dock shows: its panel, and a way to be told each time its view
/// is notified, which its type would otherwise be needed for.
#[derive(Clone)]
pub struct DockPane {
    pub panel: Arc<dyn BasePanelView>,
    observe: Rc<Observer>,
}

impl DockPane {
    /// The pane of the panel `entity`.
    pub fn new<P: Panel>(entity: Entity<P>) -> Self {
        let observed = entity.clone();
        Self {
            panel: panel_handle(entity),
            observe: Rc::new(move |on_notify, cx| cx.observe(&observed, move |_, _| on_notify())),
        }
    }

    /// Calls `on_notify` each time the pane's view is notified, for as long
    /// as the returned subscription is kept.
    pub fn observe(&self, on_notify: impl Fn() + 'static, cx: &mut App) -> Subscription {
        (self.observe)(Box::new(on_notify), cx)
    }
}

/// Makes a pane a dock shows.
pub type DockPaneFactory = Box<dyn Fn(&mut Window, &mut App) -> DockPane>;

/// An agent's tab in the center's tabs' area: its panel, the id the area
/// knows it by, and what is done with it as it closes.
pub struct TabPane {
    pub panel: Arc<dyn BasePanelView>,
    pub id: PanelId,
    pub closing: Box<dyn Fn(&mut App)>,
    /// Takes the panel out of the area it is in.
    pub remove: RemoveTab,
}

/// Takes a tab's panel out of the area it is in.
pub type RemoveTab = Box<dyn Fn(&Entity<DockArea>, &mut Window, &mut App)>;

/// Makes the tab of the agent it is given.
pub type MakeTab = Box<dyn Fn(AgentId, &mut Window, &mut App) -> TabPane>;

/// Tells the tabs the agent each group shows.
pub type ShownTabs = Box<dyn Fn(Vec<AgentId>, &mut App)>;

impl TabPane {
    /// The tab of the panel `entity`, which `closing` is called for as it
    /// closes.
    pub fn new<P: Panel>(entity: Entity<P>, closing: Box<dyn Fn(&mut App)>) -> Self {
        let removed = entity.clone();
        Self {
            id: PanelId::from(entity.entity_id()),
            panel: panel_handle(entity),
            closing,
            remove: Box::new(move |area, window, cx| {
                area.update(cx, |area, cx| {
                    area.remove_panel(removed.clone(), window, cx)
                });
            }),
        }
    }
}

/// What makes the center's tabs, made once with the tabs' area: an agent's
/// tab, and the telling of the agents each group shows.
pub struct CenterTabs {
    pub make: MakeTab,
    pub shown: ShownTabs,
}

/// Makes the center's [`CenterTabs`], with the tabs' area.
pub type CenterTabsFactory = Box<dyn Fn(&mut App) -> CenterTabs>;

/// Makes the tab of document `DocumentId` of an agent, showing the `DocumentRef`.
pub type MakeDocumentTab =
    Box<dyn Fn(AgentId, DocumentId, DocumentRef, &mut Window, &mut App) -> TabPane>;

/// Where the maker of document tabs is kept: the tabs' area reads it as it opens one, so a
/// feature may register it after the center is made.
pub type DocumentTabs = Rc<RefCell<Option<MakeDocumentTab>>>;

/// Makes an agent's terminal tab number `u8` running the [`TerminalKind`]: a new terminal with
/// `None`, else the terminal a saved tab names.
pub type MakeTerminalTab =
    Box<dyn Fn(AgentId, u8, Option<TerminalId>, TerminalKind, &mut Window, &mut App) -> TabPane>;

/// Where the terminal tabs a feature registered are kept, with what the tabs' area knows of
/// them: the tabs' area reads it as it opens or brings back one, so a feature may register it
/// after the center is made.
pub type TerminalTabs = Rc<RefCell<Option<(TerminalTabsInfo, MakeTerminalTab)>>>;

/// Makes a feature's watch, or gives the one already made.
pub type WatchFactory = Box<dyn Fn(&mut App) -> AnyEntity>;

/// Tells what a watch has to tell of the plugins' news, each time the
/// plugins change.
pub type NewsHook = Box<dyn Fn(&mut Window, &mut App)>;

/// What the shell calls when a bottom view asks to be closed.
pub type CloseBottom = Rc<dyn Fn(&mut Window, &mut App)>;

/// Subscribes the shell's [`CloseBottom`] to a bottom view's asking to be
/// closed, for as long as the returned subscription is kept.
pub type OnClose = Box<dyn Fn(CloseBottom, &mut Window, &mut App) -> Subscription>;

/// A view the bottom pane shows in a tool's place: the view, the focus it
/// takes, and its asking to be closed.
pub struct BottomView {
    pub view: AnyView,
    pub focus: FocusHandle,
    pub on_close: OnClose,
}

/// A plugin tool's view in the bottom pane: the view, the focus it takes,
/// its asking to be closed, and whether it still shows its tool as the
/// plugins list it (a view that does not is dropped).
pub struct ToolPane {
    pub view: AnyView,
    pub focus: FocusHandle,
    pub on_close: OnClose,
    pub shows_its_tool: Box<dyn Fn(&App) -> bool>,
}

/// Makes the bottom pane's view of the tool of the id it is given.
pub type ToolPaneFactory = Rc<dyn Fn(&str, &mut Window, &mut App) -> ToolPane>;

/// Shows the tool of the id it is given in the right dock's tool pane,
/// making its view the first time.
pub type ShowRightTool = Box<dyn Fn(&str, &mut Window, &mut App)>;

/// The right dock's tool pane's view of the tool of the id it is given, if
/// it keeps one.
pub type RightToolView = Box<dyn Fn(&str, &App) -> Option<AnyView>>;

/// Makes a view the bottom pane shows; `None` when what it shows is
/// missing (a mistake the shell reports).
pub type BottomViewFactory = Box<dyn Fn(&mut Window, &mut App) -> Option<BottomView>>;

/// Opens the intent of the id it is given in the pane that shows intents,
/// once that pane is on screen.
pub type OpenIntent = Box<dyn Fn(IntentId, &mut Window, &mut App)>;

/// The rail's buttons of the active agent's tools, in their order, drawn
/// with the native theme when there is one.
pub type AgentToolButtons = Box<dyn Fn(Option<&NativeTheme>, &App) -> Vec<AgentToolButton>>;

/// What the open alerts put on the rail's plugin tools, by tool id.
pub type RailMarks = Box<dyn Fn(&App) -> HashMap<String, AlertMark>>;

/// Where a plugin tool's view opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolPlace {
    /// The bottom pane, under the center and the right pane.
    Bottom,
    /// The right dock, in place of the rail's built-in panes.
    Right,
}

/// The rail's plugin tools, in their order: each with its alert mark from
/// `marks` (by tool id), and whether its pane is on screen (its id is in
/// `shown`).
pub type RailTools = Box<dyn Fn(&HashMap<String, AlertMark>, &[String], &App) -> Vec<RailTool>>;

/// Where the listed plugin tool `id` opens; `None` while it is not listed.
pub type ToolPlacement = Box<dyn Fn(&str, &App) -> Option<ToolPlace>>;

/// What a feature watches of its own state for one of the shell's views
/// (`V`): the subscriptions, made with the view, each telling the view what
/// to do. The view names no feature's state.
pub type ViewWatch<V> =
    Box<dyn Fn(&ShellServices, &mut Window, &mut Context<V>) -> Vec<Subscription>>;

/// The plugins' tools as the shell's rail and panes see them.
pub struct PluginTools {
    pub rail: RailTools,
    pub placement: ToolPlacement,
}

/// What a feature puts in a slot for the place [`SlotContext`] describes:
/// elements drawn side by side with what the slot's view draws there, in
/// their order; none when it has nothing to add.
pub type SlotFiller = Box<dyn Fn(&SlotContext, &mut Window, &mut App) -> Vec<AnyElement>>;

/// Every slot's fillers, in registration order.
pub type SlotFillers = HashMap<SlotId, Vec<Rc<SlotFiller>>>;

/// The slots' fillers as the shell installs them in its services, for the
/// views that offer slots to draw: none until [`Slots::install`].
///
/// It holds them weakly: the shell owns them. A filler holds the services
/// it draws from, and the services hold this, so holding them strongly here
/// would keep a closed shell's states alive.
#[derive(Clone, Default)]
pub struct Slots {
    installed: Rc<RefCell<Option<Weak<SlotFillers>>>>,
}

impl Slots {
    /// Installs `fillers`, what the features registered, which the caller
    /// keeps for as long as the slots are drawn.
    pub fn install(&self, fillers: &Rc<SlotFillers>) {
        *self.installed.borrow_mut() = Some(Rc::downgrade(fillers));
    }

    /// What the fillers of `slot` put there for `context`, in registration
    /// order. Before the shell installs the slots it is a mistake, logged
    /// as an error (and a failure in a debug build), and draws nothing; once
    /// the shell that owns them is gone, it draws nothing.
    pub fn render(
        &self,
        slot: SlotId,
        context: &SlotContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        let installed = self.installed.borrow().clone();
        let Some(installed) = installed else {
            tracing::error!(
                slot = slot.0,
                "a slot was drawn before the shell installed the slots"
            );
            debug_assert!(
                false,
                "a slot was drawn before the shell installed the slots"
            );
            return Vec::new();
        };
        let Some(fillers) = installed.upgrade() else {
            tracing::debug!(slot = slot.0, "a slot was drawn after its shell was gone");
            return Vec::new();
        };
        fill(
            fillers.get(&slot).map(Vec::as_slice).unwrap_or_default(),
            context,
            window,
            cx,
        )
    }
}

/// What `fillers` put in their slot for `context`, concatenated in their
/// order: the one way a slot is drawn, by [`Slots::render`] and
/// [`Registry::render_slot`].
fn fill(
    fillers: &[Rc<SlotFiller>],
    context: &SlotContext,
    window: &mut Window,
    cx: &mut App,
) -> Vec<AnyElement> {
    fillers
        .iter()
        .flat_map(|filler| filler(context, window, cx))
        .collect()
}

/// A feature that follows the daemon's events: `apply` is handed each event
/// the shell takes, in the order they came, and takes in those of its kinds
/// without telling anyone (whether its state changed); `notify` tells those
/// who watch its state, the entity `owner`, once at the end of a batch that
/// changed it.
pub struct EventSubscriber {
    pub owner: EntityId,
    pub apply: EventApply,
    pub notify: Box<dyn Fn(&mut App)>,
}

/// Takes in one of the daemon's events; whether its feature's state changed.
pub type EventApply = Box<dyn Fn(&Event, &mut App) -> bool>;

/// One batch of the daemon's events handed to the subscribers: each event
/// goes to every subscriber in registration order, and each subscriber
/// whose state changed is told once, at [`EventBatch::finish`].
pub struct EventBatch<'a> {
    subscribers: &'a [Rc<EventSubscriber>],
    changed: Vec<bool>,
}

impl<'a> EventBatch<'a> {
    /// A batch for `subscribers`, nothing handed yet.
    pub fn new(subscribers: &'a [Rc<EventSubscriber>]) -> Self {
        Self {
            subscribers,
            changed: vec![false; subscribers.len()],
        }
    }

    /// Hands `event` to every subscriber, in registration order.
    pub fn apply(&mut self, event: &Event, cx: &mut App) {
        for (subscriber, changed) in self.subscribers.iter().zip(&mut self.changed) {
            *changed |= (subscriber.apply)(event, cx);
        }
    }

    /// Marks the subscriber whose state is the entity `owner` as changed by
    /// something other than an event, so that it is told once, in its place,
    /// at [`EventBatch::finish`]; `false` when no subscriber's state is
    /// `owner`.
    pub fn mark(&mut self, owner: EntityId) -> bool {
        let mut marked = false;
        for (subscriber, changed) in self.subscribers.iter().zip(&mut self.changed) {
            if subscriber.owner == owner {
                *changed = true;
                marked = true;
            }
        }
        marked
    }

    /// Tells each subscriber whose state changed, in registration order;
    /// whether any changed.
    pub fn finish(self, cx: &mut App) -> bool {
        let mut any = false;
        for (subscriber, changed) in self.subscribers.iter().zip(self.changed) {
            if changed {
                (subscriber.notify)(cx);
                any = true;
            }
        }
        any
    }
}

/// A feature whose state the shell's own actions change (a snapshot, a
/// list loaded, an overview read): `owns` says whether an action is the
/// feature's; `take` takes in one that is, without telling anyone, and says
/// whether the feature's state changed; `notify` tells those who watch that
/// state, the entity `owner`, once at the end of a batch that changed it,
/// unless an event subscriber of the same owner is told in its place.
pub struct ActionTaker {
    pub owner: EntityId,
    pub owns: fn(&Action) -> bool,
    pub take: ActionTake,
    pub notify: Box<dyn Fn(&mut App)>,
}

/// Takes in one of the feature's own actions; whether its state changed.
pub type ActionTake = Box<dyn Fn(Action, &mut App) -> bool>;

/// What a feature does around each batch of the shell's actions, besides
/// taking in its own:
/// - `before` sees each action before any state takes it (an event once the
///   shell has found it new), in the order they came;
/// - `settle` is called once the batch is applied, before any state is
///   told, and says what it changed of the state `owner`, which is then told
///   in its subscriber's place;
/// - `after` is called once every state the batch changed was told.
pub struct BatchHook {
    pub owner: EntityId,
    pub before: SeeAction,
    pub settle: Box<dyn Fn(&mut App) -> Settled>,
    pub after: Box<dyn Fn(&mut App)>,
}

/// Sees one of a batch's actions before any state takes it.
pub type SeeAction = Box<dyn Fn(&Action, &mut App)>;

/// What a batch's settling changed: whether the hook's state changed, and
/// whether the record the right dock shows was let go of.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Settled {
    pub changed: bool,
    pub record_let_go: bool,
}

/// The subscribers the shell hands the daemon's events to, and the takers
/// of its own actions: none until the shell installs the registered ones.
#[derive(Default)]
pub struct EventRoutes {
    subscribers: RefCell<Option<Vec<Rc<EventSubscriber>>>>,
    takers: RefCell<Vec<Rc<ActionTaker>>>,
    hooks: RefCell<Vec<Rc<BatchHook>>>,
}

impl EventRoutes {
    /// Installs `subscribers`, in place of any installed before.
    pub fn install(&self, subscribers: Vec<Rc<EventSubscriber>>) {
        *self.subscribers.borrow_mut() = Some(subscribers);
    }

    /// Installs `takers`, in place of any installed before.
    pub fn install_takers(&self, takers: Vec<Rc<ActionTaker>>) {
        *self.takers.borrow_mut() = takers;
    }

    /// The installed takers of the shell's own actions, in registration
    /// order.
    pub fn takers(&self) -> Vec<Rc<ActionTaker>> {
        self.takers.borrow().clone()
    }

    /// Installs `hooks`, in place of any installed before.
    pub fn install_hooks(&self, hooks: Vec<Rc<BatchHook>>) {
        *self.hooks.borrow_mut() = hooks;
    }

    /// The installed batch hooks, in registration order.
    pub fn hooks(&self) -> Vec<Rc<BatchHook>> {
        self.hooks.borrow().clone()
    }

    /// The installed subscribers, in registration order; `None` before
    /// [`EventRoutes::install`].
    pub fn subscribers(&self) -> Option<Vec<Rc<EventSubscriber>>> {
        self.subscribers.borrow().clone()
    }
}

/// Applies one of its feature's actions to the feature's state; whether
/// anything the feature draws changed.
pub type ActionRoute = Box<dyn Fn(FeatureAction, &mut App) -> bool>;

/// An [`ActionRoute`], shared by the registry and the shell's routes.
type SharedRoute = Rc<dyn Fn(FeatureAction, &mut App) -> bool>;

/// Each feature's route, by the feature's id.
pub type ActionRoutes = HashMap<FeatureId, SharedRoute>;

/// The routes the shell hands the features' actions to. The shell's
/// dispatcher holds whole every batch that comes before it installs them
/// ([`ShellDispatcher::install_routes`](crate::shell_state::ShellDispatcher::install_routes)),
/// so an action is only ever routed once they are installed.
#[derive(Default)]
pub struct FeatureRoutes {
    routes: RefCell<Option<ActionRoutes>>,
}

impl FeatureRoutes {
    /// Hands `action` to its feature's route; whether the feature's state
    /// changed. An action of a feature with no route, or one routed before
    /// [`FeatureRoutes::install`], is logged as an error and changes nothing:
    /// no feature of the app sends one, and the dispatcher routes none early.
    pub fn route(&self, action: FeatureAction, cx: &mut App) -> bool {
        let route = match &*self.routes.borrow() {
            Some(routes) => routes.get(&action.feature).cloned(),
            None => {
                tracing::error!(
                    feature = action.feature.0,
                    "a feature's action routed before the routes are installed"
                );
                return false;
            }
        };
        match route {
            Some(route) => route(action, cx),
            None => {
                tracing::error!(
                    feature = action.feature.0,
                    "no route for a feature's action"
                );
                false
            }
        }
    }

    /// Installs `routes`, in place of any installed before.
    pub fn install(&self, routes: ActionRoutes) {
        *self.routes.borrow_mut() = Some(routes);
    }
}

/// Where a slot is drawn: the record, alert, monitor, intent, agent or
/// resource the view that offers it shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SlotContext {
    pub record: Option<RecordRef>,
    pub alert: Option<AlertId>,
    /// A monitor's id.
    pub monitor: Option<String>,
    pub intent: Option<IntentId>,
    pub agent: Option<AgentId>,
    /// A tool view's plugin id and resource.
    pub resource: Option<(String, String)>,
    /// The view's own start waits: what a slot draws there is off.
    pub busy: bool,
}

/// Another feature's state, as a view that shows it is given it: what the
/// view reads ([`Read::get`]), and a way to be told when it may have changed
/// ([`Read::observe`], [`Read::observe_in`]), without the view naming the
/// state that holds it.
pub struct Read<T: ?Sized + 'static> {
    read: Rc<Reader<T>>,
    changes: Entity<Changes>,
}

/// Reads one thing of a state, borrowed from the app.
type Reader<T> = dyn for<'a> Fn(&'a App) -> Option<&'a T>;

/// Notified each time the state a [`Read`] reads is.
struct Changes {
    _source: Subscription,
}

impl<T: ?Sized + 'static> Clone for Read<T> {
    fn clone(&self) -> Self {
        Self {
            read: Rc::clone(&self.read),
            changes: self.changes.clone(),
        }
    }
}

/// `read` as a reader of the state `source` holds.
fn reader<S: 'static, T: ?Sized + 'static>(
    source: Entity<S>,
    read: impl for<'a> Fn(&'a S) -> Option<&'a T> + 'static,
) -> impl for<'a> Fn(&'a App) -> Option<&'a T> + 'static {
    move |cx| read(source.read(cx))
}

impl<T: ?Sized + 'static> Read<T> {
    /// Reads what `read` gives of the state `source` holds.
    pub fn new<S: 'static>(
        source: &Entity<S>,
        read: impl for<'a> Fn(&'a S) -> Option<&'a T> + 'static,
        cx: &mut App,
    ) -> Self {
        let changes = cx.new(|cx| Changes {
            _source: cx.observe(source, |_, _, cx| cx.notify()),
        });
        Self {
            read: Rc::new(reader(source.clone(), read)),
            changes,
        }
    }

    /// What it reads now; `None` while the state holds none.
    pub fn get<'a>(&self, cx: &'a App) -> Option<&'a T> {
        (self.read)(cx)
    }

    /// Calls `on_change` each time the state it reads is notified, for as
    /// long as the returned subscription is kept.
    pub fn observe<V: 'static>(
        &self,
        cx: &mut Context<V>,
        mut on_change: impl FnMut(&mut V, &mut Context<V>) + 'static,
    ) -> Subscription {
        cx.observe(&self.changes, move |view, _, cx| on_change(view, cx))
    }

    /// [`Read::observe`], with the view's window.
    pub fn observe_in<V: 'static>(
        &self,
        window: &mut Window,
        cx: &mut Context<V>,
        mut on_change: impl FnMut(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Subscription {
        cx.observe_in(&self.changes, window, move |view, _, window, cx| {
            on_change(view, window, cx)
        })
    }
}

/// Another feature's command, as a view that sends it is given it: what
/// [`Call::send`] answers is the command's answer, made at the send from the
/// commands the shell holds then, or `None` while it holds none (no link,
/// no commands given), so a view sends it as it would its own feature's.
pub struct Call<A, T> {
    send: Rc<CallSend<A, T>>,
}

/// Makes one call's answer, or none.
type CallSend<A, T> = dyn Fn(A, &App) -> Option<CallAnswer<T>>;

/// The answer to a [`Call`].
pub type CallAnswer<T> = futures::future::LocalBoxFuture<'static, Result<T, LinkError>>;

impl<A, T> Clone for Call<A, T> {
    fn clone(&self) -> Self {
        Self {
            send: Rc::clone(&self.send),
        }
    }
}

impl<A, T> Call<A, T> {
    /// The call `send` makes: from what it is sent with and the app, the
    /// command's answer, or `None` while there is no command to send.
    pub fn new(send: impl Fn(A, &App) -> Option<CallAnswer<T>> + 'static) -> Self {
        Self {
            send: Rc::new(send),
        }
    }

    /// Sends the command with `with`: its answer, or `None` while there is
    /// no command to send.
    pub fn send(&self, with: A, cx: &App) -> Option<CallAnswer<T>> {
        (self.send)(with, cx)
    }
}

/// Everything the features registered, each kind in registration order.
#[derive(Default)]
pub struct Registry {
    rail: Vec<RailEntry>,
    settings: Vec<SettingsEntry>,
    panes: Vec<(PaneId, PaneFactory)>,
    dock_panes: Vec<(PaneId, DockPaneFactory)>,
    bottom_views: Vec<(PaneId, BottomViewFactory)>,
    watches: Vec<(WatchId, WatchFactory)>,
    news: Vec<(WatchId, NewsHook)>,
    bottom_tool: Option<ToolPaneFactory>,
    own_buttons: Vec<(PaneId, OwnButtonFactory)>,
    shut_down: Vec<ShutDownHook>,
    center_tabs: Option<(TabKindInfo, CenterTabsFactory)>,
    document_tabs: DocumentTabs,
    terminal_tabs: TerminalTabs,
    right_tool: Option<ShowRightTool>,
    right_tool_view: Option<RightToolView>,
    open_intent: Option<OpenIntent>,
    agent_tool_buttons: Option<AgentToolButtons>,
    rail_marks: Option<RailMarks>,
    plugin_tools: Option<PluginTools>,
    /// Each view type's watches (`ViewWatch<V>`, by `V`'s type), in
    /// registration order.
    view_watches: HashMap<TypeId, Vec<Box<dyn Any>>>,
    slots: SlotFillers,
    events: Vec<Rc<EventSubscriber>>,
    takers: Vec<Rc<ActionTaker>>,
    hooks: Vec<Rc<BatchHook>>,
    actions: ActionRoutes,
    runtime_info: Vec<RuntimeInfoPart>,
    start_page: Option<PaneFactory>,
    full_views: Vec<FullView>,
}

impl Registry {
    /// Adds `entry` below the rail's entries so far.
    pub fn rail(&mut self, entry: RailEntry) {
        self.rail.push(entry);
    }

    /// Adds `entry` below Settings' sections so far.
    pub fn settings_section(&mut self, entry: SettingsEntry) {
        self.settings.push(entry);
    }

    /// Registers the pane `id`, made by `view`.
    pub fn pane(&mut self, id: PaneId, view: PaneFactory) {
        self.panes.push((id, view));
    }

    /// Registers the dock pane `id`, made by `pane`.
    pub fn dock_pane(&mut self, id: PaneId, pane: DockPaneFactory) {
        self.dock_panes.push((id, pane));
    }

    /// The factory of the dock pane `id`, if one is registered.
    pub fn dock_pane_view(&self, id: PaneId) -> Option<&DockPaneFactory> {
        self.dock_panes
            .iter()
            .find(|(pane, _)| *pane == id)
            .map(|(_, pane)| pane)
    }

    /// Registers the bottom view `id`, made by `view`.
    pub fn bottom_view(&mut self, id: PaneId, view: BottomViewFactory) {
        self.bottom_views.push((id, view));
    }

    /// The factory of the bottom view `id`, if one is registered.
    pub fn bottom_view_of(&self, id: PaneId) -> Option<&BottomViewFactory> {
        self.bottom_views
            .iter()
            .find(|(view, _)| *view == id)
            .map(|(_, view)| view)
    }

    /// Registers the watch `id`, made (or given) by `make` when the shell
    /// makes its watches, after those registered before it.
    pub fn watch(&mut self, id: WatchId, make: WatchFactory) {
        self.watches.push((id, make));
    }

    /// The watches' ids, in the order they are made.
    pub fn watch_ids(&self) -> Vec<WatchId> {
        self.watches.iter().map(|(id, _)| *id).collect()
    }

    /// Makes the watches, in registration order.
    pub fn make_watches(&self, cx: &mut App) -> Vec<(WatchId, AnyEntity)> {
        self.watches
            .iter()
            .map(|(id, make)| (*id, make(cx)))
            .collect()
    }

    /// Adds `news` after the news hooks so far: the watch `id`'s telling of
    /// the plugins' news.
    pub fn on_news(&mut self, id: WatchId, news: NewsHook) {
        self.news.push((id, news));
    }

    /// The ids of the watches told the plugins' news, in the order they are
    /// told.
    pub fn news_ids(&self) -> Vec<WatchId> {
        self.news.iter().map(|(id, _)| *id).collect()
    }

    /// Tells each watch the plugins' news, in registration order.
    pub fn tell_news(&self, window: &mut Window, cx: &mut App) {
        for (_, news) in &self.news {
            news(window, cx);
        }
    }

    /// Makes `button` what is drawn in place of the plain rail button of the
    /// entry that opens the pane `id`.
    pub fn own_button(&mut self, id: PaneId, button: OwnButtonFactory) {
        self.own_buttons.push((id, button));
    }

    /// Makes the rail entries' own buttons, in registration order.
    pub fn make_own_buttons(&self, window: &mut Window, cx: &mut App) -> Vec<(PaneId, OwnButton)> {
        self.own_buttons
            .iter()
            .map(|(id, make)| (*id, make(window, cx)))
            .collect()
    }

    /// Adds `hook` after those called when the shell leaves a window that
    /// stays open.
    pub fn on_shut_down(&mut self, hook: ShutDownHook) {
        self.shut_down.push(hook);
    }

    /// Calls the shut-down hooks, in registration order.
    pub fn shut_down(&self, window: &mut Window, cx: &mut App) {
        for hook in &self.shut_down {
            hook(window, cx);
        }
    }

    /// Makes `kind` the tab the center's tabs' area saves and brings back,
    /// and `make` what makes those tabs.
    pub fn center_tabs(&mut self, kind: TabKindInfo, make: CenterTabsFactory) {
        self.center_tabs = Some((kind, make));
    }

    /// The center's kind of tab and what makes its tabs, once registered.
    pub fn center_tabs_of(&self) -> Option<(TabKindInfo, &CenterTabsFactory)> {
        self.center_tabs.as_ref().map(|(kind, make)| (*kind, make))
    }

    /// Makes `make` what makes the center's document tabs.
    pub fn document_tabs(&mut self, make: MakeDocumentTab) {
        *self.document_tabs.borrow_mut() = Some(make);
    }

    /// Where the maker of document tabs is kept, registered or not.
    pub fn document_tabs_of(&self) -> DocumentTabs {
        Rc::clone(&self.document_tabs)
    }

    /// Makes `make` what makes the center's terminal tabs, saved as `info` says.
    pub fn terminal_tabs(&mut self, info: TerminalTabsInfo, make: MakeTerminalTab) {
        *self.terminal_tabs.borrow_mut() = Some((info, make));
    }

    /// Where the terminal tabs are kept, registered or not.
    pub fn terminal_tabs_of(&self) -> TerminalTabs {
        Rc::clone(&self.terminal_tabs)
    }

    /// Makes `make` what makes the bottom pane's view of a tool.
    pub fn on_bottom_tool(&mut self, make: ToolPaneFactory) {
        self.bottom_tool = Some(make);
    }

    /// What makes the bottom pane's view of a tool, once registered.
    pub fn bottom_tool(&self) -> Option<ToolPaneFactory> {
        self.bottom_tool.clone()
    }

    /// Makes `show` what shows a tool in the right dock's tool pane, and
    /// `view` what gives that pane's view of a tool.
    pub fn on_right_tool(&mut self, show: ShowRightTool, view: RightToolView) {
        self.right_tool = Some(show);
        self.right_tool_view = Some(view);
    }

    /// What shows a tool in the right dock's tool pane, once registered.
    pub fn right_tool(&self) -> Option<&ShowRightTool> {
        self.right_tool.as_ref()
    }

    /// What gives the right dock's tool pane's view of a tool, once
    /// registered.
    pub fn right_tool_view(&self) -> Option<&RightToolView> {
        self.right_tool_view.as_ref()
    }

    /// Makes `open` what opens an intent in the pane that shows intents.
    pub fn on_open_intent(&mut self, open: OpenIntent) {
        self.open_intent = Some(open);
    }

    /// What opens an intent in the pane that shows intents, once registered.
    pub fn open_intent(&self) -> Option<&OpenIntent> {
        self.open_intent.as_ref()
    }

    /// Makes `buttons` what gives the rail's buttons of the active agent's
    /// tools.
    pub fn on_agent_tool_buttons(&mut self, buttons: AgentToolButtons) {
        self.agent_tool_buttons = Some(buttons);
    }

    /// What gives the rail's buttons of the active agent's tools, once
    /// registered.
    pub fn agent_tool_buttons(&self) -> Option<&AgentToolButtons> {
        self.agent_tool_buttons.as_ref()
    }

    /// Makes `marks` what gives the open alerts' marks on the rail's plugin
    /// tools.
    pub fn on_rail_marks(&mut self, marks: RailMarks) {
        self.rail_marks = Some(marks);
    }

    /// What gives the rail's plugin tools their alert marks, once registered.
    pub fn rail_marks(&self) -> Option<&RailMarks> {
        self.rail_marks.as_ref()
    }

    /// Makes `tools` what gives the rail's plugin tools and where each
    /// opens.
    pub fn on_plugin_tools(&mut self, tools: PluginTools) {
        self.plugin_tools = Some(tools);
    }

    /// What gives the rail's plugin tools and where each opens, once
    /// registered. Without it the rail has no plugin tools, and none opens.
    pub fn plugin_tools(&self) -> Option<&PluginTools> {
        self.plugin_tools.as_ref()
    }

    /// Adds `watch` after the watches of the view type `V` so far.
    pub fn on_view_watch<V: 'static>(&mut self, watch: ViewWatch<V>) {
        self.view_watches
            .entry(TypeId::of::<V>())
            .or_default()
            .push(Box::new(watch));
    }

    /// The subscriptions of every watch of the view type `V`, made for the
    /// view `cx` is of, in registration order.
    pub fn view_watch<V: 'static>(
        &self,
        services: &ShellServices,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Vec<Subscription> {
        let mut subscriptions = Vec::new();
        for watch in self
            .view_watches
            .get(&TypeId::of::<V>())
            .into_iter()
            .flatten()
        {
            if let Some(watch) = watch.downcast_ref::<ViewWatch<V>>() {
                subscriptions.extend(watch(services, window, cx));
            }
        }
        subscriptions
    }

    /// Adds `filler` after the fillers of `slot` so far.
    pub fn fill_slot(&mut self, slot: SlotId, filler: SlotFiller) {
        self.slots.entry(slot).or_default().push(Rc::new(filler));
    }

    /// Every slot's fillers, for [`Slots::install`].
    pub fn slot_fillers(&self) -> SlotFillers {
        self.slots.clone()
    }

    /// Adds `subscriber` after those the daemon's events are handed to so
    /// far.
    pub fn on_event(&mut self, subscriber: EventSubscriber) {
        self.events.push(Rc::new(subscriber));
    }

    /// Registers `taker` as a taker of the shell's own actions, after those
    /// registered before.
    pub fn on_shell_actions(&mut self, taker: ActionTaker) {
        self.takers.push(Rc::new(taker));
    }

    /// Registers `hook` around each batch of the shell's actions, after
    /// those registered before.
    pub fn on_batch(&mut self, hook: BatchHook) {
        self.hooks.push(Rc::new(hook));
    }

    /// Makes `route` the one the actions of `feature` are handed to. Each
    /// feature registers one route: a second is a mistake, logged as an
    /// error (and a failure in a debug build), and replaces the first.
    pub fn on_action(&mut self, feature: FeatureId, route: ActionRoute) {
        let replaced = self.actions.insert(feature, Rc::from(route)).is_some();
        if replaced {
            tracing::error!(
                feature = feature.0,
                "a feature's action route registered twice"
            );
        }
        debug_assert!(!replaced, "a feature's action route registered twice");
    }

    /// The routes registered so far, for [`FeatureRoutes::install`].
    pub fn action_routes(&self) -> ActionRoutes {
        self.actions.clone()
    }

    /// Adds `part` after the runtime info area's parts so far.
    pub fn runtime_info(&mut self, part: RuntimeInfoPart) {
        self.runtime_info.push(part);
    }

    /// Adds `view` after the full views so far: its button is drawn after
    /// theirs.
    pub fn full_view(&mut self, view: FullView) {
        self.full_views.push(view);
    }

    /// The full views, in registration order.
    pub fn full_views(&self) -> &[FullView] {
        &self.full_views
    }

    /// Makes `view` the start page.
    pub fn start_page(&mut self, view: PaneFactory) {
        self.start_page = Some(view);
    }

    /// The rail's entries, top to bottom.
    pub fn rail_entries(&self) -> &[RailEntry] {
        &self.rail
    }

    /// Settings' sections, top to bottom.
    pub fn settings_entries(&self) -> &[SettingsEntry] {
        &self.settings
    }

    /// The fillers of `slot`, in registration order: none when no feature
    /// fills it.
    pub fn slot(&self, slot: SlotId) -> &[Rc<SlotFiller>] {
        self.slots.get(&slot).map_or(&[], Vec::as_slice)
    }

    /// What the fillers of `slot` put there for `context`, in registration
    /// order: nothing when no feature fills it or none has anything to add.
    pub fn render_slot(
        &self,
        slot: SlotId,
        context: &SlotContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Vec<AnyElement> {
        fill(self.slot(slot), context, window, cx)
    }

    /// The view the pane `id` is made by, if one is registered.
    pub fn pane_view(&self, id: PaneId) -> Option<&PaneFactory> {
        self.panes
            .iter()
            .find(|(pane, _)| *pane == id)
            .map(|(_, view)| view)
    }

    /// Makes the pane `id`, which the shell needs. One no feature registered
    /// is a mistake: logged as an error, and a failure in a debug build.
    pub fn make_pane(&self, id: PaneId, window: &mut Window, cx: &mut App) -> Option<AnyView> {
        let made = self.pane_view(id).map(|make| make(window, cx));
        if made.is_none() {
            tracing::error!(pane = id.0, "no pane registered");
            debug_assert!(false, "no pane registered: {}", id.0);
        }
        made
    }

    /// The subscribers to the daemon's events, in registration order, for
    /// [`EventBatch::new`] and [`EventRoutes::install`].
    pub fn event_subscribers(&self) -> &[Rc<EventSubscriber>] {
        &self.events
    }

    /// The takers of the shell's own actions, in registration order.
    pub fn action_takers(&self) -> &[Rc<ActionTaker>] {
        &self.takers
    }

    /// The batch hooks, in registration order.
    pub fn batch_hooks(&self) -> &[Rc<BatchHook>] {
        &self.hooks
    }

    /// The runtime info area's parts, in registration order; their lines are
    /// put together by [`given_lines`].
    pub fn runtime_info_parts(&self) -> &[RuntimeInfoPart] {
        &self.runtime_info
    }

    /// The start page's view, once registered.
    pub fn start_page_view(&self) -> Option<&PaneFactory> {
        self.start_page.as_ref()
    }
}
