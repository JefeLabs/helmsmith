//! The Settings view in the right dock: a scrollable accordion of encapsulated
//! per-section GPUI entities.

mod appearance;
pub mod kit;
pub mod radio_group;
mod theme_gallery;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dock::{BasePanel, Panel, PanelControl, PanelEvent};
use gpui_kit::component::{v_flex, Icon, IconName, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, AnyElement, App, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, Role,
    ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription,
    TestSupportExt as _, Window,
};

use crate::desktop_model::words::OPEN_SECRETS_LABEL;
use crate::registry::{SectionView, SettingsEntry};
use crate::shell_state::{AppearanceState, ChromeEvent, ChromeState, RightView, ShellServices};
use crate::view_models::SettingsSection;
use crate::views::pane_heading;
use crate::views::rail::RailEntry;

use radio_group::Paint;

/// The Settings pane's persisted panel name. Never change it once shipped.
pub const SETTINGS_PANEL: &str = "Settings";

pub use appearance::AppearanceSection;
pub use kit::{DefaultsCoordinator, WriteDefaults};

pub use appearance::{
    init, SelectNextOption, SelectPreviousOption, FONT_LABEL, FONT_OPTIONS_ID, OPTION_AS_META_ID,
    OPTION_AS_META_LABEL, RADIO_KEY_CONTEXT, SIDE_PANE_TEXT_ID, SIDE_PANE_TEXT_LABEL, SYSTEM_LINE,
    TERMINAL_LABEL, TEXT_SIZE_CAPTION_ID, TEXT_SIZE_ID, TEXT_SIZE_LABEL, TEXT_SIZE_VALUE_ID,
    THEME_LABEL, THEME_OPTIONS_ID, THEME_SYSTEM_LINE_ID,
};
pub use kit::UNAVAILABLE_LABEL;

pub use theme_gallery::{picture_half_id, picture_part_id, theme_card_id, PicturePart};

pub const SETTINGS_TITLE_ID: &str = "settings-title";
pub const SETTINGS_SCROLL_ID: &str = "settings-scroll";

pub fn section_id(section: SettingsSection) -> ElementId {
    ElementId::Name(format!("settings-section-{}", section.as_str()).into())
}

pub fn section_header_id(section: SettingsSection) -> ElementId {
    ElementId::Name(format!("settings-header-{}", section.as_str()).into())
}

pub struct SettingsPane {
    appearance_state: Entity<AppearanceState>,
    chrome: Entity<ChromeState>,
    focus: FocusHandle,
    scroll: ScrollHandle,
    secrets_header_focus: FocusHandle,
    sign_ins_header_focus: FocusHandle,
    /// The registered sections, top to bottom, each made once here.
    sections: Vec<(SettingsSection, SectionView)>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsPane {
    /// The pane of the sections `entries` make, in their order; `focus` is
    /// the pane's own focus, which the sections were registered with too.
    pub fn new(
        services: ShellServices,
        entries: &[SettingsEntry],
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let secrets_header_focus = cx.focus_handle();
        let sign_ins_header_focus = cx.focus_handle();
        let sections = entries
            .iter()
            .filter_map(|entry| {
                let Some(section) = SettingsSection::parse(entry.id) else {
                    tracing::warn!(
                        id = entry.id,
                        "a Settings section of no known id is left out"
                    );
                    return None;
                };
                Some((section, (entry.view)(window, cx)))
            })
            .collect();

        let subscriptions = vec![
            cx.observe(&services.appearance, |_, _, cx| cx.notify()),
            cx.observe(&services.chrome, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &services.chrome,
                window,
                |this, _, event: &ChromeEvent, window, cx| {
                    if let ChromeEvent::FocusSettings(section) = event {
                        this.focus_section(*section, window, cx);
                    }
                },
            ),
        ];

        Self {
            appearance_state: services.appearance,
            chrome: services.chrome,
            focus,
            scroll: ScrollHandle::new(),
            secrets_header_focus,
            sign_ins_header_focus,
            sections,
            _subscriptions: subscriptions,
        }
    }

    /// The registered section whose view is a `V`, if one is.
    pub fn section_view<V: 'static>(&self) -> Option<Entity<V>> {
        self.sections
            .iter()
            .find_map(|(_, section)| section.view.clone().downcast::<V>().ok())
    }

    /// Observes every section, each through the observer it was made with,
    /// to verify pure-render isolation.
    pub fn observe_child_sections(
        &self,
        on_notify: impl Fn() + Clone + 'static,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        self.sections
            .iter()
            .map(|(_, section)| section.observe(on_notify.clone(), cx))
            .collect()
    }

    /// Scrolls `section` to the top and, for Secrets and Sign-ins, focuses
    /// its header. Source repositories focuses its own path field.
    fn focus_section(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        tracing::debug!(?section, "focusing a settings section");
        if let Some(ix) = self.sections.iter().position(|(held, _)| *held == section) {
            self.scroll.scroll_to_top_of_item(ix);
        }
        if section == SettingsSection::Secrets {
            self.secrets_header_focus.focus(window, cx);
        }
        if section == SettingsSection::SignIns {
            self.sign_ins_header_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn toggle_section(&mut self, section: SettingsSection, cx: &mut Context<Self>) {
        self.chrome.update(cx, |chrome, cx| {
            let expanded = chrome.settings_section_expanded(section);
            chrome.set_settings_section_expanded(section, !expanded, cx);
        });
    }

    fn section(
        &self,
        section: SettingsSection,
        content: AnyElement,
        paint: &Paint,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let expanded = self.chrome.read(cx).settings_section_expanded(section);
        let title = section.title();
        v_flex()
            .id(section_id(section))
            .role(Role::Group)
            .test_support()
            .aria_label(title)
            .flex_none()
            .w_full()
            .border_b_1()
            .border_color(paint.border)
            .child(
                Button::new(section_header_id(section))
                    .ghost()
                    .small()
                    .w_full()
                    .justify_start()
                    .icon(
                        Icon::new(if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        })
                        .text_color(paint.muted_foreground),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(paint.foreground)
                            .child(title),
                    )
                    .accessibility_label(title)
                    .aria_expanded(expanded)
                    .when(section == SettingsSection::Secrets, |header| {
                        header.track_focus(&self.secrets_header_focus)
                    })
                    .when(section == SettingsSection::SignIns, |header| {
                        header.track_focus(&self.sign_ins_header_focus)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_section(section, cx))),
            )
            .when(expanded, |this| {
                this.child(div().w_full().px_3().pt_1().pb_3().child(content))
            })
    }
}

impl BasePanel for SettingsPane {
    fn panel_name(&self) -> &'static str {
        SETTINGS_PANEL
    }

    fn visible(&self, cx: &App) -> bool {
        self.chrome.read(cx).right_view(cx) == RightView::Entry(RailEntry::Settings)
    }

    fn closable(&self, _: &App) -> bool {
        false
    }

    fn zoomable(&self, _: &App) -> bool {
        false
    }
}

impl Panel for SettingsPane {
    fn tab_name(&self, _: &App) -> Option<SharedString> {
        Some("Settings".into())
    }

    fn title(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        "Settings"
    }

    fn zoom_control(&self, _: &App) -> Option<PanelControl> {
        None
    }

    fn inner_padding(&self, _: &App) -> bool {
        false
    }

    fn title_bar(&self, _: &App) -> bool {
        false
    }
}

impl EventEmitter<PanelEvent> for SettingsPane {}

impl Focusable for SettingsPane {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SettingsPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let paint = Paint::new(self.appearance_state.read(cx).native_theme(), cx);
        let sections: Vec<_> = self
            .sections
            .iter()
            .map(|(section, view)| {
                self.section(*section, view.view.clone().into_any_element(), &paint, cx)
            })
            .collect();
        v_flex()
            .id(SETTINGS_PANEL)
            .test_support()
            .track_focus(&self.focus)
            .size_full()
            .bg(paint.surface)
            .text_color(paint.foreground)
            .child(
                pane_heading(SETTINGS_TITLE_ID, "Settings", paint.foreground)
                    .flex_none()
                    .px_3()
                    .pt_3()
                    .pb_2(),
            )
            .child(
                v_flex()
                    .id(SETTINGS_SCROLL_ID)
                    .test_support()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(sections),
            )
    }
}

/// "Open Settings, Secrets", a small outline button named by its label, at
/// element id `id`.
pub fn open_secrets_button(id: &'static str, chrome: &Entity<ChromeState>) -> Button {
    let chrome = chrome.downgrade();
    Button::new(id)
        .label(OPEN_SECRETS_LABEL)
        .outline()
        .small()
        .on_click(move |_, _, cx| {
            tracing::debug!(from = %id, "opening Settings, Secrets");
            let _ = chrome.update(cx, |chrome, cx| {
                chrome.request_settings_focus(SettingsSection::Secrets, cx)
            });
        })
}
