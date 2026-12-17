//! Claude Code deny rules of another working copy, as a turn is given them: which rules have
//! a permission rule's form, which rules a settings file's text holds, and how a rule written
//! for one copy reads from another folder. Pure: no store, no disk.

use std::path::Path;

/// The most rules a turn is given, the longest rule kept (in characters, checked as its file
/// writes it and again once `rewrite_rule` has made it absolute), and the most bytes
/// of all the rules kept together (the settings file stays small whatever a branch holds).
pub const DENY_RULES_MAX: usize = 1_000;
pub const DENY_RULE_MAX_CHARS: usize = 1_024;
pub const DENY_TOTAL_MAX_BYTES: usize = 128 * 1024;

/// Whether `rule` has a permission rule's form: `Tool` or `Tool(spec)`. `Tool` is
/// `[A-Za-z_][A-Za-z0-9_]*`, or `mcp__` followed by letters, digits, `_` and `-`; `spec`'s
/// round brackets balance (never closing one that was not opened); no newline or other
/// control character; at most `DENY_RULE_MAX_CHARS` characters in all. What Claude Code does
/// with a rule of another form in a `--settings` file is not recorded, so none is given it.
#[must_use]
pub fn well_formed(rule: &str) -> bool {
    if rule.chars().count() > DENY_RULE_MAX_CHARS || rule.chars().any(char::is_control) {
        return false;
    }
    match rule.find('(') {
        None => tool_name(rule),
        Some(at) => tool_name(&rule[..at]) && one_bracket(&rule[at..]),
    }
}

/// Whether `tool` is a tool's name: `[A-Za-z_][A-Za-z0-9_]*`, or `mcp__` and then one or
/// more letters, digits, `_` and `-`.
fn tool_name(tool: &str) -> bool {
    if let Some(rest) = tool.strip_prefix("mcp__") {
        return !rest.is_empty()
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    }
    let mut chars = tool.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `spec`, which begins with `(`, is one bracketed whole: the bracket it opens is
/// closed by its last character, and every bracket between balances.
fn one_bracket(spec: &str) -> bool {
    let mut depth = 0usize;
    for (at, c) in spec.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                let Some(less) = depth.checked_sub(1) else {
                    return false;
                };
                depth = less;
                if depth == 0 {
                    return at + 1 == spec.len();
                }
            }
            _ => {}
        }
    }
    false
}

/// Why a settings file gave no rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyUnread {
    NotJson,
    NotRules,
}

/// `permissions.deny` of a settings file's text: every string of it, in order; none when the
/// key is missing. `NotJson` for text that is not a JSON object; `NotRules` when `deny` is not
/// an array.
///
/// # Errors
/// [`DenyUnread`], as said above.
pub fn deny_rules_of(text: &str) -> Result<Vec<String>, DenyUnread> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|_| DenyUnread::NotJson)?;
    let settings = value.as_object().ok_or(DenyUnread::NotJson)?;
    let Some(permissions) = settings.get("permissions") else {
        return Ok(Vec::new());
    };
    let permissions = permissions.as_object().ok_or(DenyUnread::NotRules)?;
    let Some(deny) = permissions.get("deny") else {
        return Ok(Vec::new());
    };
    let deny = deny.as_array().ok_or(DenyUnread::NotRules)?;
    Ok(deny
        .iter()
        .filter_map(|rule| rule.as_str().map(str::to_owned))
        .collect())
}

/// The tools whose rule names a path.
const PATH_TOOLS: [&str; 5] = ["Read", "Edit", "Write", "MultiEdit", "NotebookEdit"];

/// The characters a copy's folder may not hold for its path rules to be written: each means
/// something in a rule's pattern or its brackets.
const PATTERN_CHARS: [char; 9] = ['*', '?', '[', ']', '{', '}', '\\', '(', ')'];

/// The tool and the path of a path rule (`Read(path)` and the like); `None` for any other.
fn path_rule(rule: &str) -> Option<(&str, &str)> {
    let (tool, rest) = rule.split_once('(')?;
    let path = rest.strip_suffix(')')?;
    PATH_TOOLS.contains(&tool).then_some((tool, path))
}

/// `rule`, from a copy whose canonical folder is `copy`, as it must read from another folder
/// (the path forms of Claude Code's permissions guide): a path rule's `/path`, `./path` or bare `path` made
/// `//<copy>/path`, a bare `path` also given as `//<copy>/**/path`; `//` and `~/` paths and
/// every other rule unchanged. Empty for a path rule that cannot be written for `copy` (its
/// path is not text, or holds `*`, `?`, `[`, `]`, `{`, `}`, `\`, `(` or `)`).
///
/// In a copy's own settings Claude Code anchors `/path` at the project's folder and `./path`
/// at the working folder, both the copy; a bare pattern matches at any depth below its anchor,
/// so its second form only adds refusals.
#[must_use]
pub fn rewrite_rule(rule: &str, copy: &Path) -> Vec<String> {
    let Some((tool, path)) = path_rule(rule) else {
        return vec![rule.to_owned()];
    };
    if path.starts_with("//") || path.starts_with("~/") {
        return vec![rule.to_owned()];
    }
    let Some(copy) = copy.to_str().filter(|copy| !copy.contains(PATTERN_CHARS)) else {
        return Vec::new();
    };
    let copy = copy.trim_matches('/');
    let anchored = |path: &str| format!("{tool}(//{copy}/{path})");
    let anchored_already = path.strip_prefix("./").or_else(|| path.strip_prefix('/'));
    match anchored_already {
        Some(path) => vec![anchored(path)],
        None if path.starts_with("**/") => vec![anchored(path)],
        None => vec![anchored(path), anchored(&format!("**/{path}"))],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_from_the_settings_folder_is_made_absolute_to_its_copy() {
        let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
        assert_eq!(
            rewrite_rule("Edit(/src/**)", copy),
            ["Edit(//h/worktrees/intent-x/worktree/shop-api/src/**)"]
        );
        assert_eq!(
            rewrite_rule("Read(/.env)", copy),
            ["Read(//h/worktrees/intent-x/worktree/shop-api/.env)"]
        );
    }

    #[test]
    fn a_rule_from_the_current_folder_is_made_absolute_to_its_copy() {
        let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
        assert_eq!(
            rewrite_rule("Read(./secret.txt)", copy),
            ["Read(//h/worktrees/intent-x/worktree/shop-api/secret.txt)"]
        );
        assert_eq!(
            rewrite_rule("NotebookEdit(./nb/**)", copy),
            ["NotebookEdit(//h/worktrees/intent-x/worktree/shop-api/nb/**)"]
        );
        assert_eq!(
            rewrite_rule("Edit(./migrations/**)", copy),
            ["Edit(//h/worktrees/intent-x/worktree/shop-api/migrations/**)"]
        );
    }

    #[test]
    fn a_bare_path_is_made_absolute_to_its_copy_and_kept_at_any_depth() {
        let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
        assert_eq!(
            rewrite_rule("Read(config/keys.json)", copy),
            [
                "Read(//h/worktrees/intent-x/worktree/shop-api/config/keys.json)",
                "Read(//h/worktrees/intent-x/worktree/shop-api/**/config/keys.json)",
            ]
        );
        assert_eq!(
            rewrite_rule("Read(*.env)", copy),
            [
                "Read(//h/worktrees/intent-x/worktree/shop-api/*.env)",
                "Read(//h/worktrees/intent-x/worktree/shop-api/**/*.env)",
            ]
        );
        assert_eq!(
            rewrite_rule("Edit(secrets/**)", copy),
            [
                "Edit(//h/worktrees/intent-x/worktree/shop-api/secrets/**)",
                "Edit(//h/worktrees/intent-x/worktree/shop-api/**/secrets/**)",
            ]
        );
        // Already at any depth: one rule.
        assert_eq!(
            rewrite_rule("Read(**/.env)", copy),
            ["Read(//h/worktrees/intent-x/worktree/shop-api/**/.env)"]
        );
    }

    #[test]
    fn an_absolute_or_home_path_is_kept() {
        let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
        assert_eq!(
            rewrite_rule("Read(//etc/hosts)", copy),
            ["Read(//etc/hosts)"]
        );
        assert_eq!(rewrite_rule("Read(~/.ssh/**)", copy), ["Read(~/.ssh/**)"]);
    }

    #[test]
    fn a_rule_that_names_no_path_is_unchanged() {
        let copy = Path::new("/h/worktrees/intent-x/worktree/shop-api");
        for rule in [
            "Bash(rm -rf*)",
            "WebFetch(domain:example.com)",
            "WebFetch",
            "Read",
            "mcp__x__y",
        ] {
            assert_eq!(rewrite_rule(rule, copy), [rule], "{rule}");
        }
    }

    #[test]
    fn a_path_rule_of_a_copy_whose_path_holds_a_pattern_is_dropped() {
        assert!(rewrite_rule("Read(./x)", Path::new("/h/a[1]/shop-api")).is_empty());
        assert_eq!(
            rewrite_rule("Bash(ls)", Path::new("/h/a[1]/shop-api")),
            ["Bash(ls)"]
        );
    }

    #[test]
    fn only_a_well_formed_rule_is_kept() {
        for rule in [
            "Bash",
            "Bash(ls)",
            "Bash(echo (a) b)",
            "WebFetch(domain:example.com)",
            "Read(src/**/*.{ts,tsx})",
            "mcp__shop-db__query",
            "mcp__x__y(z)",
            "_x",
        ] {
            assert!(well_formed(rule), "{rule}");
        }
        for rule in [
            "",
            "Bash((",
            "Bash(a))",
            "Bash(a",
            "Bash)",
            "Bash(a)b",
            "1Bash",
            "Ba sh",
            "Bash-x",
            "Bash()x",
            "Bash(a\nb)",
            "Bash(a\tb)",
            "shop-db__query",
            "Bash(a))(b",
        ] {
            assert!(!well_formed(rule), "{rule:?}");
        }
        // `Bash(` and `)` are six characters: 1,018 more make 1,024.
        assert!(well_formed(&format!("Bash({})", "x".repeat(1_018))));
        assert!(!well_formed(&format!("Bash({})", "x".repeat(1_019))));
        assert!(
            well_formed(&format!("Bash({})", "é".repeat(1_018))),
            "characters, not bytes"
        );
    }

    #[test]
    fn only_strings_of_permissions_deny_are_rules() {
        assert_eq!(
            deny_rules_of(r#"{"permissions":{"deny":["A",1,"B"],"allow":["C"]},"env":{"X":"1"}}"#),
            Ok(vec!["A".into(), "B".into()])
        );
        assert_eq!(deny_rules_of(r#"{"env":{}}"#), Ok(vec![]));
        assert_eq!(deny_rules_of("not json"), Err(DenyUnread::NotJson));
        assert_eq!(deny_rules_of("[1]"), Err(DenyUnread::NotJson));
        assert_eq!(
            deny_rules_of(r#"{"permissions":{"deny":"A"}}"#),
            Err(DenyUnread::NotRules)
        );
    }
}
