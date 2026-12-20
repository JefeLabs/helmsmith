//! Headless checks of the color of each part of the window
//! (`helmsmith_theme::regions`): each part defaults to a token of the
//! theme, so a built-in theme looks the same until a part is changed; each
//! region and each token with a part reads its part; and the views that
//! paint a region read their colors through it.
//!
//! Kit names are imported one by one: with `test-support` on, a glob import
//! would bring in GPUI's `test` attribute and shadow the built-in `#[test]`.

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::ui::{open_shell_options, FakeAppearance};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{Entity, TestAppContext};
use helmsmith_desktop_app::app::model::ShellModel;
use helmsmith_desktop_app::app::shell::{Shell, ShellOptions};
use helmsmith_desktop_app::app::theme_adapter::{
    part_paint, region_colors, region_token_paint, region_token_part, srgb_to_hsla, Region,
};
use helmsmith_theme::color::Srgb;
use helmsmith_theme::native::NativeTheme;
use helmsmith_theme::regions::Part;
use helmsmith_theme::tokens::{Appearance, ThemeSet};

/// Each region's surface and text tokens before the parts of the window had
/// colors of their own, named literally.
const TODAY: [(Region, &str, &str); 8] = [
    (Region::Center, "center-pane", "center-pane-foreground"),
    (Region::LeftPane, "card", "card-foreground"),
    (Region::RightPane, "card", "card-foreground"),
    (Region::Settings, "card", "card-foreground"),
    (Region::TitleBar, "card-2", "card-2-foreground"),
    (Region::Rail, "card-2", "card-2-foreground"),
    (Region::TabStrip, "card-2", "card-2-foreground"),
    (Region::BottomBar, "card-2", "card-2-foreground"),
];

/// The surface and text part of each region that has parts (all but
/// Settings).
const REGION_PARTS: [(Region, Part, Part); 7] = [
    (Region::Center, Part::ChatBackground, Part::ChatText),
    (Region::LeftPane, Part::SidebarBackground, Part::SidebarText),
    (
        Region::RightPane,
        Part::SidebarBackground,
        Part::SidebarText,
    ),
    (
        Region::TitleBar,
        Part::TitleBarBackground,
        Part::TitleBarText,
    ),
    (Region::Rail, Part::RailBackground, Part::RailIcon),
    (Region::TabStrip, Part::FrameBackground, Part::FrameText),
    (
        Region::BottomBar,
        Part::TitleBarBackground,
        Part::TitleBarText,
    ),
];

/// The tokens a region may read through a part, and one that never does.
const TOKENS: [&str; 6] = [
    "muted-foreground",
    "border",
    "primary",
    "primary-foreground",
    "accent",
    "ring",
];

/// The part each of [`TOKENS`] reads in each region; `None` reads the token.
const TOKEN_PARTS: [(Region, [Option<Part>; 6]); 8] = [
    (Region::Center, OTHER_REGION),
    (Region::LeftPane, SIDE_PANE),
    (Region::RightPane, SIDE_PANE),
    (Region::Settings, OTHER_REGION),
    (Region::TitleBar, OTHER_REGION),
    (Region::Rail, OTHER_REGION),
    (
        Region::TabStrip,
        [
            Some(Part::FrameMutedText),
            Some(Part::FrameBorder),
            Some(Part::Accent),
            Some(Part::AccentText),
            None,
            None,
        ],
    ),
    (Region::BottomBar, OTHER_REGION),
];

/// A side pane's row of [`TOKEN_PARTS`].
const SIDE_PANE: [Option<Part>; 6] = [
    Some(Part::SidebarMutedText),
    Some(Part::FrameBorder),
    Some(Part::Accent),
    Some(Part::AccentText),
    Some(Part::SidebarSelectedRow),
    None,
];

/// The row of [`TOKEN_PARTS`] for every region but the side panes and the
/// tab strip: no part of its own for `muted-foreground` or `accent`.
const OTHER_REGION: [Option<Part>; 6] = [
    None,
    Some(Part::FrameBorder),
    Some(Part::Accent),
    Some(Part::AccentText),
    None,
    None,
];

#[test]
fn every_region_paints_todays_colours_in_both_themes() {
    let set = ThemeSet::embedded();
    for id in ["smith-dark", "smith-light"] {
        let native = set.native(id).unwrap().unwrap();
        for (region, surface, text) in TODAY {
            assert_eq!(
                region_colors(&native, region),
                Some((
                    srgb_to_hsla(native.colors[surface]),
                    srgb_to_hsla(native.colors[text])
                )),
                "{id} {region:?}"
            );
        }
    }
}

/// Gives each part of `native` a color of its own, none of them a token's,
/// and returns them.
fn distinct_parts(native: &mut NativeTheme) -> BTreeMap<Part, Srgb> {
    let given: BTreeMap<Part, Srgb> = Part::ALL
        .into_iter()
        .zip(1u8..)
        .map(|(part, n)| (part, Srgb { r: n, g: 1, b: 2 }))
        .collect();
    for (part, color) in &given {
        assert!(
            !native.colors.values().any(|token| token == color),
            "{}: {part:?}'s new color is a token's",
            native.id
        );
        native.regions.set(*part, *color);
    }
    given
}

#[test]
fn region_colors_follow_the_parts() {
    let set = ThemeSet::embedded();
    for id in ["smith-dark", "smith-light"] {
        let mut native = set.native(id).unwrap().unwrap();
        let given = distinct_parts(&mut native);
        for (region, surface, text) in REGION_PARTS {
            assert_eq!(
                region_colors(&native, region),
                Some((srgb_to_hsla(given[&surface]), srgb_to_hsla(given[&text]))),
                "{id} {region:?}"
            );
        }
        assert_eq!(
            region_colors(&native, Region::Settings),
            Some((
                srgb_to_hsla(native.colors["card"]),
                srgb_to_hsla(native.colors["card-foreground"])
            )),
            "{id}: Settings keeps the base's tokens"
        );
    }
}

#[test]
fn a_token_with_a_part_reads_the_part_in_its_region() {
    for (region, parts) in TOKEN_PARTS {
        for (token, part) in TOKENS.into_iter().zip(parts) {
            assert_eq!(region_token_part(region, token), part, "{region:?} {token}");
        }
    }
}

#[gpui_kit::test]
fn a_token_read_in_a_region_paints_its_part_or_else_the_token(cx: &mut TestAppContext) {
    cx.update(gpui_kit::init);
    let mut native = ThemeSet::embedded().native("smith-dark").unwrap().unwrap();
    let given = distinct_parts(&mut native);
    cx.update(|cx| {
        for (region, parts) in TOKEN_PARTS {
            for (token, part) in TOKENS.into_iter().zip(parts) {
                let expected = match part {
                    Some(part) => srgb_to_hsla(given[&part]),
                    None => srgb_to_hsla(native.colors[token]),
                };
                assert_eq!(
                    region_token_paint(Some(&native), region, token, cx),
                    expected,
                    "{region:?} {token}"
                );
            }
        }
        for part in Part::ALL {
            assert_eq!(
                part_paint(Some(&native), part, cx),
                srgb_to_hsla(given[&part]),
                "{part:?}"
            );
        }
        // Without a native theme (never in the app): the toolkit's
        // foreground, for a token with a part and one without.
        let foreground = cx.theme().foreground;
        assert_eq!(
            region_token_paint(None, Region::LeftPane, "muted-foreground", cx),
            foreground
        );
        assert_eq!(
            region_token_paint(None, Region::Center, "ring", cx),
            foreground
        );
        assert_eq!(part_paint(None, Part::Accent, cx), foreground);
    });
}

/// The files under `src` drawn in no region, each with its reason: they may
/// read the toolkit's colors and the tokens directly. Every other file under
/// `src/views`, and `shell.rs`, reads its colors through its region's
/// mapping.
const OUTSIDE_REGIONS: &[(&str, &str)] = &[
    (
        "views/action_start.rs",
        "the action form, a dialog, and a start's notices",
    ),
    ("views/question.rs", "a question before an action, a dialog"),
    ("views/run_sheet.rs", "the approval sheet"),
    ("views/monitor_sheet.rs", "the monitor's sheet"),
    (
        "views/operation_sheet.rs",
        "the editor of a prompt-based operation, a dialog",
    ),
    (
        "views/record_sheet.rs",
        "the sheet of an agent's sandbox records, a dialog",
    ),
    (
        "views/call_sheet.rs",
        "the call sheet of a prompt-based operation, a dialog, and its notices",
    ),
    (
        "views/on_alert_sheet.rs",
        "the sheet of what a monitor runs when it alerts, a dialog",
    ),
    ("views/fields_sheet.rs", "the fields sheet"),
    (
        "views/input_form.rs",
        "the typed inputs, drawn inside the action form, the sheets and the pull request's form",
    ),
    (
        "views/pull_request_form.rs",
        "the pull request's form, a dialog",
    ),
    ("views/action_runs_watch.rs", "the runs' notices"),
    ("views/operations_watch.rs", "the automatic runs' notices"),
    ("views/agents/close.rs", "Close agent's questions, dialogs"),
    ("views/workspaces/remove.rs", "Remove…'s question, a dialog"),
    (
        "views/workspaces/sign_ins_popover.rs",
        "the Workspace card's sign-ins, a popover",
    ),
    (
        "views/workspaces/mod.rs",
        "the start page, drawn over the shell, in no region",
    ),
    ("views/workspaces/form.rs", "the start page's forms"),
    (
        "views/workspaces/check.rs",
        "a machine's check, on the start page",
    ),
    (
        "views/workspaces/steps.rs",
        "a daemon's steps, on the start page",
    ),
    (
        "views/workspaces/daemon_log.rs",
        "a daemon's log, on the start page",
    ),
];

/// Reads past the mapping in a file that also paints a region: the file, the
/// read, how many times the file holds it, and why it is no region's color.
const READS_OUTSIDE_REGIONS: &[(&str, &str, usize, &str)] = &[
    (
        "views/agents/mod.rs",
        "cx.theme().popover_foreground",
        3,
        "the agent's hover card and the pane's notices, popovers, and the dragged row's chip under \
         the pointer, drawn over the window as the hover card is, in popover colours",
    ),
    (
        "views/agents/mod.rs",
        "cx.theme().popover",
        1,
        "the dragged row's chip under the pointer, drawn over the window as the hover card is, in \
         popover colours",
    ),
    (
        "views/agents/mod.rs",
        "cx.theme().muted_foreground",
        1,
        "the agent's hover card, a popover",
    ),
    (
        "views/agents/mod.rs",
        "cx.theme().border",
        2,
        "the hover card's divider, a popover, and the dragged row's chip under the pointer, drawn \
         over the window as the hover card is, in popover colours",
    ),
    (
        "views/agents/new_agent.rs",
        "cx.theme().muted_foreground",
        1,
        "the New agent picker and New agent's program menu, both menus",
    ),
    (
        "views/workspaces/card.rs",
        "cx.theme().muted_foreground",
        1,
        "the Runtime selector's menu and the runtime's popover, a menu and a popover",
    ),
    (
        "views/tab_strip.rs",
        "cx.theme().tokens",
        1,
        "the drop indicator over any group: the toolkit's drop-target colour, as its own docks draw \
         it, which follows the Accent: the toolkit's drop target is primary at 20%",
    ),
    (
        "views/feedback/mod.rs",
        "cx.theme().popover_foreground",
        1,
        "the pane's question, a dialog",
    ),
    (
        "views/feedback/mod.rs",
        "cx.theme().muted_foreground",
        1,
        "the pane's question, a dialog",
    ),
    (
        "views/feedback/submit.rs",
        "cx.theme().muted_foreground",
        1,
        "the repository menu",
    ),
    (
        "views/intents/create.rs",
        "cx.theme().muted_foreground",
        1,
        "the repository menu",
    ),
    (
        "views/feedback/idea_actions.rs",
        "cx.theme().link",
        1,
        "the pull request's link, in the toolkit's link color, which follows the Accent",
    ),
    (
        "views/record_pane/actions.rs",
        "cx.theme().popover_foreground",
        1,
        "the pane's notices",
    ),
    (
        "views/record_clone.rs",
        "cx.theme().popover_foreground",
        1,
        "the clone's dialog",
    ),
    (
        "views/record_clone.rs",
        "cx.theme().muted_foreground",
        1,
        "the clone's dialog",
    ),
    (
        "views/record_clone.rs",
        "token_paint(",
        1,
        "the clone's dialog",
    ),
    (
        "views/settings/isolation.rs",
        "cx.theme().popover_foreground",
        1,
        "Build image's question, a dialog",
    ),
    (
        "views/settings/isolation.rs",
        "cx.theme().muted_foreground",
        1,
        "Build image's question, a dialog",
    ),
    (
        "views/settings/agent_programs.rs",
        "cx.theme().popover_foreground",
        1,
        "Install…'s question, a dialog",
    ),
    (
        "views/settings/agent_programs.rs",
        "cx.theme().muted_foreground",
        1,
        "Install…'s question, a dialog",
    ),
    (
        "views/settings/repositories.rs",
        "cx.theme().popover_foreground",
        1,
        "Turn off's question, a dialog",
    ),
    (
        "views/settings/repositories.rs",
        "cx.theme().muted_foreground",
        1,
        "Turn off's question, a dialog",
    ),
    (
        "views/settings/repositories.rs",
        "cx.theme().secondary_foreground",
        1,
        "the meta repository's tag, the toolkit's secondary tag, which draws its own fill",
    ),
    (
        "views/sign_ins.rs",
        "token_paint(",
        1,
        "the sign-ins' rows, drawn in Settings and in the card's popover alike, \
         read tokens that have no part in either",
    ),
    (
        "views/center.rs",
        "cx.theme().popover_foreground",
        1,
        "the chat's notices",
    ),
    (
        "views/rail.rs",
        "cx.theme()",
        1,
        "the dividers around the agent's tools are the toolkit's border, which reads Frame border",
    ),
    (
        "views/agent_bar.rs",
        "cx.theme().border",
        2,
        "the bar above the chat draws its lines and muted text in the toolkit's own colors",
    ),
    (
        "views/agent_bar.rs",
        "cx.theme().muted_foreground",
        2,
        "the bar above the chat draws its lines and muted text in the toolkit's own colors",
    ),
    (
        "views/banner.rs",
        "cx.theme()",
        1,
        "the connection banner above the chat draws in the toolkit's own colors",
    ),
];

/// The toolkit theme's fields that are no color.
const NOT_COLORS: [&str; 6] = [
    "radius",
    "radius_lg",
    "font_family",
    "font_size",
    "mono_font_family",
    "mono_font_size",
];

/// A source file's text before its unit tests, which paint nothing.
fn product_code(text: &str) -> &str {
    text.split("#[cfg(test)]\nmod tests").next().unwrap_or(text)
}

/// Each read of a color past the regions' mapping in `text`, with how many
/// times it appears: a bare `token_paint(`, `token_color(`, `part_color(`, a
/// color field of the toolkit's theme (`cx.theme().border`), and the theme
/// bound whole (`cx.theme()`), whose fields are then read by name. Comment
/// lines are no reads.
fn reads_past_the_mapping(text: &str) -> BTreeMap<String, usize> {
    let code: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    let text = code.join("\n");
    let mut reads = BTreeMap::new();
    let bare_token_paint =
        text.matches("token_paint(").count() - text.matches("region_token_paint(").count();
    for (read, count) in [
        ("token_paint(", bare_token_paint),
        ("token_color(", text.matches("token_color(").count()),
        ("part_color(", text.matches("part_color(").count()),
    ] {
        if count > 0 {
            reads.insert(read.to_owned(), count);
        }
    }
    for (at, _) in text.match_indices("cx.theme()") {
        let rest = text[at + "cx.theme()".len()..].trim_start();
        let field: String = rest
            .strip_prefix('.')
            .unwrap_or_default()
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if NOT_COLORS.contains(&field.as_str()) {
            continue;
        }
        let read = if field.is_empty() {
            "cx.theme()".to_owned()
        } else {
            format!("cx.theme().{field}")
        };
        *reads.entry(read).or_default() += 1;
    }
    reads
}

/// The tokens a region's surface and text were before the parts of the
/// window: no view names them.
const REGION_TOKENS: [&str; 6] = [
    "\"card\"",
    "\"card-foreground\"",
    "\"card-2\"",
    "\"card-2-foreground\"",
    "\"center-pane\"",
    "\"center-pane-foreground\"",
];

/// Every `.rs` file under `dir`, at any depth.
fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("read {}: {e}", dir.display()));
    let mut files = Vec::new();
    for entry in entries {
        let path = entry
            .unwrap_or_else(|e| panic!("an entry of {}: {e}", dir.display()))
            .path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    files
}

/// The `src` folders whose views are read: the shell's (with `shell.rs`),
/// and each feature's desktop crate's, found by listing
/// `crates/features`, so a crate added or moved later is read too.
fn view_roots() -> Vec<PathBuf> {
    let root = helmsmith_test_support::repo_root();
    let mut roots = vec![root.join("crates/clients/desktop/shell/src")];
    let features = root.join("crates/features");
    let mut desktops: Vec<PathBuf> = std::fs::read_dir(&features)
        .unwrap_or_else(|e| panic!("read {}: {e}", features.display()))
        .map(|entry| {
            entry
                .unwrap_or_else(|e| panic!("an entry of {}: {e}", features.display()))
                .path()
                .join("desktop/src")
        })
        .filter(|src| src.is_dir())
        .collect();
    desktops.sort();
    assert!(
        desktops.len() >= 13,
        "{} features' desktop crates were found, fewer than 13",
        desktops.len()
    );
    roots.extend(desktops);
    roots
}

#[test]
fn views_read_colours_through_their_region() {
    // The shell's views and the features', each named from its own `src`.
    let roots = view_roots();
    let mut files: Vec<(&PathBuf, PathBuf)> = Vec::new();
    for src in &roots {
        files.extend(
            rust_files(&src.join("views"))
                .into_iter()
                .map(|path| (src, path)),
        );
    }
    files.push((&roots[0], roots[0].join("shell.rs")));
    // When this was written it read 110 files.
    println!("the region guard reads {} files", files.len());
    assert!(files.len() > 100, "the views are found: {}", files.len());
    let mut found = Vec::new();
    let mut outside = Vec::new();
    for (src, path) in &files {
        let text = std::fs::read_to_string(path).unwrap();
        let text = product_code(&text);
        let file = path.strip_prefix(src).unwrap().to_string_lossy();
        for token in REGION_TOKENS {
            assert!(!text.contains(token), "{file} names {token}");
        }
        if OUTSIDE_REGIONS.iter().any(|(name, _)| *name == file) {
            outside.push(file.into_owned());
            continue;
        }
        for (read, count) in reads_past_the_mapping(text) {
            let allowed = READS_OUTSIDE_REGIONS
                .iter()
                .find(|(name, allowed, _, _)| *name == file && *allowed == read)
                .map_or(0, |(_, _, times, _)| *times);
            if count != allowed {
                found.push(format!("{file}: {read} {count} times, {allowed} allowed"));
            }
        }
    }
    assert!(
        found.is_empty(),
        "reads past the regions' mapping:\n{}",
        found.join("\n")
    );
    let named: Vec<&str> = OUTSIDE_REGIONS.iter().map(|(name, _)| *name).collect();
    assert_eq!(outside.len(), named.len(), "every file named is found");
    for (file, read, times, _) in READS_OUTSIDE_REGIONS {
        let path = roots
            .iter()
            .map(|src| src.join(file))
            .find(|path| path.is_file())
            .unwrap_or_else(|| panic!("{file} is found"));
        let text = std::fs::read_to_string(path).unwrap();
        let count = reads_past_the_mapping(product_code(&text))
            .get(*read)
            .copied();
        assert_eq!(count, Some(*times), "{file}: {read}");
    }
}

/// The product code of the view file `file` under `src/views/chat`, its
/// comment lines left out.
fn chat_view_code(file: &str) -> String {
    view_code(&format!("chat/{file}"))
}

/// The product code of the view file `file` under `src/views`, its comment
/// lines left out.
fn view_code(file: &str) -> String {
    let path = helmsmith_test_support::repo_root()
        .join("crates/features/agents/desktop/src/views")
        .join(file);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    product_code(&text)
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The calls chained on what is built at `at` in `code`: up to the `,` or
/// `;` that ends the chain, or the bracket that closes around it.
fn chain_at(code: &str, at: usize) -> &str {
    let mut depth = 0usize;
    for (i, c) in code[at..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => return &code[at..at + i],
            ')' | ']' | '}' => depth -= 1,
            ',' | ';' if depth == 0 => return &code[at..at + i],
            _ => {}
        }
    }
    &code[at..]
}

/// Whether `chain` makes the call `call` itself, and not only inside a
/// closure or another call's arguments (a `.when(…)` branch).
fn chain_calls(chain: &str, call: &str) -> bool {
    let mut depth = 0usize;
    chain.char_indices().any(|(i, c)| {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth == 0 && chain[i..].starts_with(call)
    })
}

/// A kit `Label` paints the toolkit's own foreground unless it is given a
/// colour, while the replies beside a notice take the center's chat text. A
/// headless test cannot read a label's colour, so the source is read: the
/// notice's sentence is given a colour on every branch, a marked one the
/// center region's text, which the chat's rows are given.
#[test]
fn a_notice_s_sentence_is_given_the_chat_s_text() {
    let transcript = chat_view_code("transcript.rs");
    let sentences: Vec<&str> = transcript
        .match_indices("Label::new(")
        .map(|(at, _)| chain_at(&transcript, at))
        .filter(|chain| chain.contains("notice_text_id"))
        .collect();
    let [sentence] = sentences.as_slice() else {
        panic!("one label draws a notice's sentence: {sentences:?}");
    };
    assert!(
        chain_calls(sentence, ".text_color("),
        "the sentence is given a colour on every branch: {sentence}"
    );
    assert!(
        sentence.contains("self.chat_text"),
        "a marked sentence takes the chat's text: {sentence}"
    );
    let view = chat_view_code("mod.rs");
    assert!(
        view.contains("let (surface, chat_text) = region_paint(native, Region::Center, cx);"),
        "the chat's text is the center region's"
    );
    assert!(
        view.lines().any(|line| line.trim() == "chat_text,"),
        "the chat's paint keeps it"
    );
    assert!(
        view.contains("chat_text: paint.chat_text,"),
        "the chat's rows are given it"
    );
}

/// A compact marker's initial sits on the pane's surface, inside the agent's
/// colored outline, so it takes the pane's text. A headless test cannot read
/// a label's colour, so the source is read: the one label that draws the
/// initial is given the left pane's text on every branch.
#[test]
fn a_compact_marker_s_initial_is_drawn_in_the_pane_s_text() {
    let agents = view_code("agents/mod.rs");
    let initials: Vec<&str> = agents
        .match_indices("Label::new(row.initial")
        .map(|(at, _)| chain_at(&agents, at))
        .collect();
    let [initial] = initials.as_slice() else {
        panic!("one label draws a marker's initial: {initials:?}");
    };
    assert!(
        chain_calls(initial, ".text_color(paint.foreground)"),
        "the initial takes the pane's text: {initial}"
    );
    assert!(
        agents.contains(
            "let (surface, foreground) = region_paint(native.as_deref(), Region::LeftPane, cx);"
        ),
        "the pane's text is the left pane region's"
    );
}

/// The chat's labels drawn in the center's text, as the replies are, each by
/// its file and the element id it carries.
const CHAT_TEXT_LABELS: [(&str, &str); 3] = [
    ("transcript.rs", "notice_text_id"),
    ("transcript.rs", "CHAT_EMPTY_FIRST_ID"),
    ("header.rs", "CHAT_TITLE_ID"),
];

/// Every kit `Label` in the chat's views is given a colour of its own on
/// every branch, so none paints the toolkit's own foreground; those on the
/// center's surface in its text take the center's chat text (read from the
/// source, as a label's colour cannot be read headless).
#[test]
fn every_label_in_the_chat_is_given_its_region_s_colour() {
    let chat =
        helmsmith_test_support::repo_root().join("crates/features/agents/desktop/src/views/chat");
    let mut bare = Vec::new();
    let files = rust_files(&chat);
    // When this was written the chat's views were four files.
    assert!(
        files.len() >= 4,
        "the chat's views are found: {}",
        files.len()
    );
    for path in files {
        let Ok(file) = path.strip_prefix(&chat) else {
            panic!("{} is under the chat's views", path.display());
        };
        let file = file.to_string_lossy();
        let code = chat_view_code(&file);
        for (at, _) in code.match_indices("Label::new(") {
            let chain = chain_at(&code, at);
            if !chain_calls(chain, ".text_color(") {
                let chain: Vec<&str> = chain.split_whitespace().collect();
                bare.push(format!("{file}: {}", chain.join(" ")));
            }
        }
    }
    assert!(
        bare.is_empty(),
        "labels painting the toolkit's own foreground:\n{}",
        bare.join("\n")
    );
    for (file, id) in CHAT_TEXT_LABELS {
        let code = chat_view_code(file);
        let chains: Vec<&str> = code
            .match_indices("Label::new(")
            .map(|(at, _)| chain_at(&code, at))
            .filter(|chain| chain.contains(id))
            .collect();
        assert!(
            matches!(chains.as_slice(), [chain] if chain.contains("chat_text")),
            "{file}: the label {id} takes the chat's text: {chains:?}"
        );
    }
    let view = chat_view_code("mod.rs");
    assert!(
        view.contains("transcript::empty(agent, paint.chat_text, paint.muted_foreground)"),
        "the empty chat is given the chat's text"
    );
}

/// The toolkit's selected ghost button (`secondary_active`), as 8-bit sRGB.
fn toolkit_tile(cx: &mut TestAppContext) -> (bool, Srgb) {
    cx.update(|cx| {
        let theme = cx.theme();
        let rgb = theme.secondary_active.to_rgb();
        let channel = |v: f32| (v * 255.0).round() as u8;
        (
            theme.mode.is_dark(),
            Srgb {
                r: channel(rgb.r),
                g: channel(rgb.g),
                b: channel(rgb.b),
            },
        )
    })
}

/// The applied native theme's appearance and its rail tile part.
fn applied_tile(cx: &mut TestAppContext, shell: &Entity<Shell>) -> (Appearance, Option<Srgb>) {
    shell.read_with(cx, |shell, cx| {
        let Some(native) = shell.state().read(cx).native_theme() else {
            panic!("the shell has a native theme");
        };
        (
            native.appearance,
            native.regions.get(Part::RailSelectedTile),
        )
    })
}

#[gpui_kit::test]
fn the_rail_tile_part_is_the_toolkits_selected_tile(cx: &mut TestAppContext) {
    let os = FakeAppearance::new(Appearance::Dark);
    let (_window, shell) = open_shell_options(
        cx,
        ShellOptions {
            model: ShellModel::new(),
            system_appearance: Some(os.clone()),
            ..Default::default()
        },
        (1200., 800.),
    );
    cx.run_until_parked();
    let (dark_mode, dark_tile) = toolkit_tile(cx);
    assert_eq!(
        applied_tile(cx, &shell),
        (Appearance::Dark, Some(dark_tile))
    );
    assert!(dark_mode, "System starts from the dark OS");

    cx.update(|cx| os.set(Appearance::Light, cx));
    cx.run_until_parked();
    let (light_mode, light_tile) = toolkit_tile(cx);
    assert_eq!(
        applied_tile(cx, &shell),
        (Appearance::Light, Some(light_tile))
    );
    assert!(!light_mode, "System follows the OS to light");
    assert_ne!(dark_tile, light_tile);
}
