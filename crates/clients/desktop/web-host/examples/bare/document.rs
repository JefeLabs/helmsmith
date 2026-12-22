//! The document page's side of the bare window: the theme it is given, and
//! made-up documents to push to it.

use gpui_kit::{Hsla, Rgba};
use helmsmith_theme::color::Srgb;
use helmsmith_theme::state::{AppearanceSettings, ThemeController, ThemeState};
use helmsmith_theme::tokens::{Appearance, ThemeSet};
use serde_json::{json, Value};

/// What the page posts when it can take a document: the one message it
/// sends.
pub const READY: &str = r#"{"kind":"ready"}"#;

/// The default theme in one appearance: what the page is told, and the
/// color of the center, where the page sits.
pub struct PageTheme {
    pub appearance: Appearance,
    state: ThemeState,
    pub background: Hsla,
}

impl PageTheme {
    pub fn new(appearance: Appearance) -> Self {
        let set = ThemeSet::embedded();
        let state =
            ThemeController::new(set.clone(), AppearanceSettings::default(), appearance).state();
        let center = set
            .theme(&state.theme)
            .and_then(|theme| theme.colors.get("center-pane"))
            .and_then(|color| color.to_srgb().ok());
        Self {
            appearance,
            state,
            background: center.map_or_else(gpui_kit::transparent_black, hsla),
        }
    }

    pub fn other(&self) -> Self {
        Self::new(match self.appearance {
            Appearance::Dark => Appearance::Light,
            Appearance::Light => Appearance::Dark,
        })
    }

    fn json(&self) -> Value {
        json!({
            "theme": self.state.theme,
            "appearance": self.state.appearance,
            "text_scale": self.state.text_scale,
            "font": self.state.font,
        })
    }

    /// Runs before the page's own scripts: its first theme, and the bridge it
    /// says it is ready through.
    pub fn init_script(&self) -> String {
        format!(
            "window.__SMITH_THEME__ = {};\n\
             window.__SMITH_BRIDGE__ = {{ ready() {{ window.ipc.postMessage('{READY}') }} }};",
            self.json()
        )
    }

    /// Gives a page already loaded this theme.
    pub fn script(&self) -> String {
        format!("window.__helmsmithApplyTheme({});", self.json())
    }
}

fn hsla(color: Srgb) -> Hsla {
    let part = |value: u8| f32::from(value) / 255.0;
    Rgba {
        r: part(color.r),
        g: part(color.g),
        b: part(color.b),
        a: 1.0,
    }
    .into()
}

fn event_script(content: Value) -> String {
    let event = json!({ "type": "document", "data": content });
    format!("window.__helmsmithOnEvent({event});")
}

fn text_of(text: &str) -> Value {
    json!({ "kind": "text", "text": text, "truncated": false })
}

/// Pushes a made-up file.
pub fn file_script() -> String {
    event_script(json!({ "state": "file", "name": "login.rs", "text": text_of(&login_rs()) }))
}

/// Pushes a made-up change of the same file: a line changed, some added and
/// some taken away.
pub fn diff_script() -> String {
    let original = login_rs();
    let modified = original
        .replace("const TRIES: u32 = 3;", "const TRIES: u32 = 5;")
        .replace(
            "    /// Step 7 of the sign-in.\n",
            "    /// Step 7 of the sign-in, which now says what it did.\n    #[must_use]\n",
        )
        .replace("        self.seen += 12;\n", "");
    event_script(json!({
        "state": "diff",
        "name": "login.rs",
        "original": text_of(&original),
        "modified": text_of(&modified),
    }))
}

/// About two hundred lines of made-up Rust.
fn login_rs() -> String {
    let mut text = String::from(
        "//! Signs a person in. Made up, to look at.\n\nuse std::collections::HashMap;\n\n\
         /// How many times a person may try.\nconst TRIES: u32 = 3;\n\n\
         #[derive(Debug, Default)]\npub struct Login {\n    names: HashMap<String, u32>,\n    \
         seen: u32,\n}\n\nimpl Login {\n",
    );
    for step in 1..=20 {
        text.push_str(&format!(
            "    /// Step {step} of the sign-in.\n    pub fn step_{step}(&mut self, name: &str) \
             -> Option<u32> {{\n        let tries = self.names.entry(name.to_owned()).or_insert(0);\n        \
             *tries += 1;\n        self.seen += {step};\n        \
             (*tries <= TRIES).then_some(self.seen) // \"{step}\" of 20\n    }}\n\n"
        ));
    }
    text.push_str("}\n");
    text
}
