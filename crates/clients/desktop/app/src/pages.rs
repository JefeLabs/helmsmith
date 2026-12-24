//! The document tabs' pages: where the built pages are, and, on macOS, the app's
//! [`CenterPages`] over the web engine.

use std::path::{Path, PathBuf};

/// The page a folder of built pages must hold to be one.
const DOCUMENT_PAGE: &str = "document.html";

/// Where the built pages are: `<executable>/../Resources/web` in a bundle; in a debug build
/// outside one, the repository's `web/dist`; `None` when the folder holds no `document.html`.
pub fn web_root(exe: &Path, debug: bool, repository_dist: &Path) -> Option<PathBuf> {
    let holds_pages = |folder: &Path| folder.join(DOCUMENT_PAGE).is_file();
    let bundled = exe
        .parent()
        .and_then(Path::parent)
        .map(|contents| contents.join("Resources").join("web"));
    if let Some(bundled) = bundled.filter(|folder| holds_pages(folder)) {
        return Some(bundled);
    }
    (debug && holds_pages(repository_dist)).then(|| repository_dist.to_path_buf())
}

#[cfg(target_os = "macos")]
pub use web::WebPages;

#[cfg(target_os = "macos")]
mod web {
    use gpui_kit::{App, Hsla, Window};
    use helmsmith_center_host::TabKind;
    use helmsmith_desktop::pages::{CenterPages, PageListener, PageView, PAGES_UNAVAILABLE};
    use helmsmith_desktop::shell::{
        CloseActiveTab, NextItem, NextTab, PreviousItem, PreviousTab, Quit, ToggleAgentsPane,
        ToggleLeftMenu,
    };
    use helmsmith_web_host::host::{CenterContent, WebHost};

    /// The app's pages: each document tab's page, and each page a feature opens, from the web
    /// engine. A page is drawn with its element, which hands it the Edit menu's Undo and Redo,
    /// so neither is reserved on its view.
    pub struct WebPages(pub WebHost);

    impl CenterPages for WebPages {
        fn page(
            &self,
            kind: &TabKind,
            background: Hsla,
            window: &mut Window,
            cx: &mut App,
        ) -> PageView {
            // Pages built from now on start in the center's colour too.
            self.0.set_background(background);
            match self.0.page(kind, window, cx) {
                Some(CenterContent::Page(page)) => {
                    // The app's own keys go to the app while a page has the keyboard.
                    if let Some(view) = page.native_view() {
                        view.reserve_action::<Quit>();
                        view.reserve_action::<CloseActiveTab>();
                        view.reserve_action::<NextTab>();
                        view.reserve_action::<PreviousTab>();
                        view.reserve_action::<ToggleAgentsPane>();
                        view.reserve_action::<ToggleLeftMenu>();
                        // A feature's page (a flow's): ⌘S saves it, and ⌘] and ⌘[
                        // step to the next and previous item of its full view. Such a
                        // page holds no text editor of its own; one that did would
                        // lose its indent keys here.
                        if matches!(kind, TabKind::Feature { .. }) {
                            view.reserve_action::<helmsmith_flows_desktop::SaveFlow>();
                            view.reserve_action::<NextItem>();
                            view.reserve_action::<PreviousItem>();
                        }
                    }
                    page.set_background(background, cx);
                    PageView::Shown(page.element())
                }
                Some(CenterContent::Failed(text)) => PageView::Unavailable(text.into()),
                None => PageView::Unavailable(PAGES_UNAVAILABLE.into()),
            }
        }

        fn listen(&self, kind: &TabKind, listener: PageListener) {
            self.0.listen(kind, listener);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes `folder` a folder of built pages.
    fn pages_in(folder: &Path) {
        std::fs::create_dir_all(folder).unwrap_or_else(|e| panic!("a folder: {e}"));
        std::fs::write(folder.join(DOCUMENT_PAGE), "<html></html>")
            .unwrap_or_else(|e| panic!("a page: {e}"));
    }

    #[test]
    fn web_root_is_the_bundle_s_then_the_repository_s_in_debug_only() {
        let tmp = tempfile::tempdir().unwrap_or_else(|e| panic!("a scratch folder: {e}"));
        let contents = tmp.path().join("Helmsmith.app/Contents");
        let exe = contents.join("MacOS/helmsmith");
        let bundled = contents.join("Resources/web");
        let dist = tmp.path().join("web/dist");

        assert_eq!(web_root(&exe, false, &dist), None, "nothing anywhere");
        pages_in(&dist);
        assert_eq!(web_root(&exe, true, &dist), Some(dist.clone()));
        assert_eq!(web_root(&exe, false, &dist), None, "a release build never");

        std::fs::create_dir_all(&bundled).unwrap_or_else(|e| panic!("a folder: {e}"));
        assert_eq!(
            web_root(&exe, false, &dist),
            None,
            "a bundle folder with no document.html is passed over"
        );
        assert_eq!(web_root(&exe, true, &dist), Some(dist.clone()));

        pages_in(&bundled);
        assert_eq!(web_root(&exe, false, &dist), Some(bundled.clone()));
        assert_eq!(web_root(&exe, true, &dist), Some(bundled));
    }
}
