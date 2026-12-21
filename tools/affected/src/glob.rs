//! The config's path patterns: `*` stands for any part of one name, `**` for
//! any number of folders (none included), and anything else for itself.

use std::path::Path;

/// Whether `path` (from the repository's root) matches `pattern`. A path
/// that is not UTF-8 matches nothing, so it is never ignored.
pub(crate) fn matches(pattern: &str, path: &Path) -> bool {
    let parts: Vec<&str> = pattern.split('/').collect();
    let Some(names) = path
        .components()
        .map(|component| component.as_os_str().to_str())
        .collect::<Option<Vec<&str>>>()
    else {
        return false;
    };
    parts_match(&parts, &names)
}

fn parts_match(parts: &[&str], names: &[&str]) -> bool {
    match parts.split_first() {
        None => names.is_empty(),
        Some((&"**", rest)) => (0..=names.len()).any(|skip| parts_match(rest, &names[skip..])),
        Some((part, rest)) => names
            .split_first()
            .is_some_and(|(name, names)| name_matches(part, name) && parts_match(rest, names)),
    }
}

fn name_matches(pattern: &str, name: &str) -> bool {
    let Some((head, tail)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(rest) = name.strip_prefix(head) else {
        return false;
    };
    rest.char_indices()
        .map(|(at, _)| at)
        .chain([rest.len()])
        .any(|at| name_matches(tail, &rest[at..]))
}

#[cfg(test)]
mod tests {
    use super::matches;
    use std::path::Path;

    #[test]
    fn stars_match_within_a_name_and_double_stars_across_folders() {
        let cases = [
            ("docs/*.md", "docs/plugins.md", true),
            ("docs/*.md", "docs/superpowers/a.md", false),
            ("**/*.md", "README.md", true),
            ("**/*.md", "docs/superpowers/plans/a.md", true),
            ("**/*.md", "docs/a.mdx", false),
            ("design/tokens/**", "design/tokens/themes/dark.json", true),
            ("design/tokens/**", "design/tokens", true),
            ("design/tokens/**", "design/generated/a.css", false),
            ("plugins/*/plugin.toml", "plugins/github/plugin.toml", true),
            (
                "plugins/*/plugin.toml",
                "plugins/github/x/plugin.toml",
                false,
            ),
            ("plugins/**/*.svg", "plugins/github/icons/a.svg", true),
            ("crates/a.rs", "crates/a.rs", true),
            ("crates/a.rs", "crates/b.rs", false),
            ("a*b*c", "aXbYc", true),
            ("a*b*c", "aXbY", false),
        ];
        for (pattern, path, expected) in cases {
            assert_eq!(
                matches(pattern, Path::new(path)),
                expected,
                "{pattern} on {path}"
            );
        }
    }
}
