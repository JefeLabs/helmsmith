//! The text of a role's skills, for a program that takes no plugin: each
//! skill's `SKILL.md`, whole when it is short, else its headings and first
//! paragraphs.

use helmsmith_protocol::agent::AgentProgram;

use crate::skills::{read_prefix, ResolvedSkill, SKILL_FILE_MAX};

/// The most bytes of one skill's text.
pub const SKILL_TEXT_MAX: usize = 12 * 1024;

/// The last line of a skill's text that was cut.
pub const CUT_LINE: &str = "(Cut at 12 KB: the pack's SKILL.md has the rest.)";

/// `text` without its YAML front matter, whole when it is within `max`
/// bytes; else each heading line and the first paragraph after it (and the
/// first paragraph before any heading), in order, while the whole stays
/// within `max` with [`CUT_LINE`] at its end. A paragraph that does not fit
/// is left out and its heading kept; nothing after a heading that does not
/// fit is kept. A character is never split.
pub fn excerpt(text: &str, max: usize) -> String {
    let text = without_front_matter(text).trim_start_matches(['\n', '\r']);
    if text.len() <= max {
        return text.to_owned();
    }
    let room = max.saturating_sub(CUT_LINE.len() + BETWEEN.len());
    let mut kept = String::new();
    let fits = |kept: &str, more: &str| kept.len() + BETWEEN.len() + more.len() <= room;
    for (heading, paragraph) in sections(text) {
        if let Some(heading) = heading {
            if !fits(&kept, heading) {
                break;
            }
            push_block(&mut kept, heading);
        }
        if let Some(paragraph) = paragraph {
            if fits(&kept, &paragraph) {
                push_block(&mut kept, &paragraph);
            }
        }
    }
    push_block(&mut kept, CUT_LINE);
    kept
}

/// What stands between two blocks of an excerpt: a blank line.
const BETWEEN: &str = "\n\n";

/// Adds `block` to `kept`, after a blank line when `kept` has something.
fn push_block(kept: &mut String, block: &str) {
    if !kept.is_empty() {
        kept.push_str(BETWEEN);
    }
    kept.push_str(block);
}

/// `text` after a leading `---` block, when there is one.
fn without_front_matter(text: &str) -> &str {
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return text;
    };
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        at += line.len();
        if line.trim_end() == "---" {
            return &rest[at..];
        }
    }
    text
}

/// A heading line (none before the first) and the first paragraph after it.
type Section<'a> = (Option<&'a str>, Option<String>);

/// The text's sections: each heading line with the first paragraph after
/// it, and the paragraph before the first heading with no heading.
fn sections(text: &str) -> Vec<Section<'_>> {
    let mut out = Vec::new();
    let mut heading: Option<&str> = None;
    let mut paragraph: Vec<&str> = Vec::new();
    // Whether the section's first paragraph has ended.
    let mut ended = false;
    for line in text.lines() {
        if line.starts_with('#') {
            close(heading, &mut paragraph, &mut out);
            heading = Some(line);
            ended = false;
        } else if line.trim().is_empty() {
            ended |= !paragraph.is_empty();
        } else if !ended {
            paragraph.push(line);
        }
    }
    close(heading, &mut paragraph, &mut out);
    out
}

/// Ends a section, keeping it when it has a heading or a paragraph.
fn close<'a>(heading: Option<&'a str>, paragraph: &mut Vec<&str>, out: &mut Vec<Section<'a>>) {
    let text = (!paragraph.is_empty()).then(|| paragraph.join("\n"));
    if heading.is_some() || text.is_some() {
        out.push((heading, text));
    }
    paragraph.clear();
}

/// The text a program that takes no plugin is given for `skills`: `None`
/// for none; else a first line, then each skill under `## <pack>:<name>`
/// with its excerpt. A file that cannot be read gives its heading only.
pub fn skill_text(skills: &[ResolvedSkill]) -> Option<String> {
    if skills.is_empty() {
        return None;
    }
    let mut text = String::from("Skills to use, from the skill packs:");
    for skill in skills {
        let body = read_prefix(&skill.file, SKILL_FILE_MAX).unwrap_or_default();
        text.push_str(&format!("\n\n## {}:{}\n\n", skill.pack, skill.name));
        text.push_str(excerpt(&body, SKILL_TEXT_MAX).trim_end());
    }
    text.push('\n');
    Some(text)
}

/// Whether a turn is given its skills as text: every program but Claude
/// Code, and Claude Code in a sandbox, where no pack folder reaches it.
pub fn needs_skill_text(program: AgentProgram, sandboxed: bool) -> bool {
    program != AgentProgram::ClaudeCode || sandboxed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use tempfile::TempDir;

    #[test]
    fn a_short_skill_is_whole_and_a_long_one_keeps_headings_and_first_paragraphs_within_12_kb() {
        let short = "---\nname: tdd\n---\n# TDD\n\nTest first.\n\nThen code.\n";
        assert_eq!(
            excerpt(short, SKILL_TEXT_MAX),
            "# TDD\n\nTest first.\n\nThen code.\n"
        );
        let mut long = String::from("---\nname: big\n---\nIntro line.\n\n");
        let headings: Vec<String> = (0..20).map(|i| format!("## Part {i}")).collect();
        for heading in &headings {
            long.push_str(&format!(
                "{heading}\n\nFirst {}.\n\n{}\n\n",
                "a".repeat(200),
                "later ".repeat(300)
            ));
        }
        assert!(long.len() > SKILL_TEXT_MAX);
        let cut = excerpt(&long, SKILL_TEXT_MAX);
        assert!(cut.len() <= SKILL_TEXT_MAX, "{}", cut.len());
        for heading in &headings {
            assert!(cut.contains(heading.as_str()), "{heading}");
        }
        assert!(cut.starts_with("Intro line."));
        assert!(!cut.contains("later") && !cut.contains("name: big"));
        assert_eq!(cut.lines().last(), Some(CUT_LINE));
    }

    #[test]
    fn a_long_paragraph_is_left_out_and_its_heading_kept() {
        let text = format!(
            "# One\n\n{}\n\n# Two\n\nShort.\n",
            "x".repeat(SKILL_TEXT_MAX)
        );
        let cut = excerpt(&text, SKILL_TEXT_MAX);
        assert_eq!(cut, format!("# One\n\n# Two\n\nShort.\n\n{CUT_LINE}"));
    }

    #[test]
    fn excerpt_never_splits_a_character() {
        let text = format!(
            "# É\n\n{}\n\n# Ü\n\n{}\n",
            "é".repeat(5000),
            "ü".repeat(100)
        );
        let cut = excerpt(&text, SKILL_TEXT_MAX);
        assert!(cut.len() <= SKILL_TEXT_MAX);
        assert!(cut.contains("# Ü") && cut.contains(&"ü".repeat(100)));
        for max in [3, 5, 50, 101] {
            let small = excerpt(&format!("# {}\n\n{}", "é".repeat(40), "ü".repeat(40)), max);
            assert!(small.len() <= max.max(CUT_LINE.len()), "{max}");
        }
    }

    #[test]
    fn skill_text_heads_each_skill_with_its_pack_and_name() {
        assert_eq!(skill_text(&[]), None);
        let tmp = TempDir::new().unwrap();
        let file = |name: &str, text: &str| -> PathBuf {
            let file = tmp.path().join(name);
            std::fs::write(&file, text).unwrap();
            file
        };
        let skills = [
            ResolvedSkill {
                pack: "shop-pack".into(),
                name: "test-driven-development".into(),
                file: file(
                    "a.md",
                    "---\nname: test-driven-development\n---\n# TDD\n\nTest first.\n",
                ),
            },
            ResolvedSkill {
                pack: "shop-skills".into(),
                name: "grilling".into(),
                file: file("b.md", "# Grill\n\nAsk again.\n"),
            },
        ];
        assert_eq!(
            skill_text(&skills).as_deref(),
            Some(
                "Skills to use, from the skill packs:\n\n\
                 ## shop-pack:test-driven-development\n\n# TDD\n\nTest first.\n\n\
                 ## shop-skills:grilling\n\n# Grill\n\nAsk again.\n"
            )
        );
    }

    #[test]
    fn needs_skill_text_is_every_program_but_claude_code_and_sandboxed_claude_code() {
        assert!(!needs_skill_text(AgentProgram::ClaudeCode, false));
        assert!(needs_skill_text(AgentProgram::ClaudeCode, true));
        for program in [AgentProgram::Agy, AgentProgram::Codex] {
            assert!(needs_skill_text(program, false) && needs_skill_text(program, true));
        }
    }
}
