//! The word check of the host code: no file of it names a provider, since a
//! provider's work lives in its plugin. The daemon's and the app's
//! `no_provider_names` tests each pass their own side's files.

use std::path::Path;

use crate::repo_root;

/// Checks that none of `files` (paths from the repository's folder) names a
/// provider: no word, split on what is not a letter or a digit and in lower
/// case, is `gh` or `glab` or holds `github`, `gitlab`, `bitbucket` or
/// `gitea`.
///
/// # Panics
///
/// If a file cannot be read, is empty (an emptied file would pass every word
/// check), or names a provider.
pub fn no_provider_named_in(files: &[&str]) {
    let root = repo_root();
    for file in files {
        let text =
            std::fs::read_to_string(root.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(words_of_file(file, &text), Vec::<String>::new(), "{file}");
    }
}

/// The lines of `files` (paths from the repository's folder), together, for
/// a guard over named files: it never passes on less than it was written
/// for.
///
/// # Panics
///
/// If a file is not there, or the total is not more than `floor`.
pub fn lines_over(files: &[&str], floor: usize) -> usize {
    lines_over_in(repo_root(), files, floor)
}

/// [`lines_over`] with `files` read from `root`: the one reader of a guard's
/// line floor, which its own tests point at a scratch folder.
///
/// # Panics
///
/// If a file is not there, or the total is not more than `floor`.
pub fn lines_over_in(root: &Path, files: &[&str], floor: usize) -> usize {
    let mut lines = 0;
    for file in files {
        let text = std::fs::read_to_string(root.join(file))
            .unwrap_or_else(|e| panic!("{file} is not there to be read: {e}"));
        lines += text.lines().count();
    }
    assert!(
        lines > floor,
        "the named files hold {lines} lines, not more than {floor}"
    );
    lines
}

/// The words of `text` that name a provider.
fn provider_words(text: &str) -> Vec<String> {
    const NAMES: [&str; 4] = ["github", "gitlab", "bitbucket", "gitea"];
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w == "gh" || w == "glab" || NAMES.iter().any(|n| w.contains(n)))
        .collect()
}

/// The provider words of one file's `text`; a file with nothing in it is a
/// failure.
fn words_of_file(file: &str, text: &str) -> Vec<String> {
    assert!(!text.trim().is_empty(), "{file} is empty");
    provider_words(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_check_finds_what_it_must() {
        assert_eq!(provider_words("runs gh pr create"), ["gh"]);
        assert_eq!(
            provider_words("GitHub.com and api.github.com"),
            ["github", "github"]
        );
        assert_eq!(provider_words("glab mr create"), ["glab"]);
        assert_eq!(
            provider_words("GitLab and Bitbucket"),
            ["gitlab", "bitbucket"]
        );
        assert_eq!(provider_words("a gitea host"), ["gitea"]);
        assert!(provider_words("through enough high ghost").is_empty());
    }

    #[test]
    #[should_panic(expected = "a.rs is empty")]
    fn an_empty_file_fails_the_check() {
        words_of_file("a.rs", " \n\t\n");
    }
}
