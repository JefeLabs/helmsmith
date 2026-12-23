//! The skills each work role is pointed at, and where the fetched packs hold
//! them.
//!
//! A pack's skills are folders holding a `SKILL.md`: the ones its manifest's
//! `skills` array names, or else every `skills/<folder>/`. Nothing here
//! follows a link or reads outside the pack's folder.

use std::path::{Component, Path, PathBuf};

use helmsmith_protocol::skill_packs::WorkRole;

use crate::fetch::read_at_most;
use crate::SkillPacksService;

/// The most skills read from one pack.
pub const MAX_SKILLS: usize = 200;

/// The most of a manifest that is read.
const MANIFEST_MAX: u64 = 64 * 1024;

/// The most of a `SKILL.md` read for its name.
pub(crate) const SKILL_FILE_MAX: u64 = 256 * 1024;

/// The skills of `role`, in order: each entry lists its alternatives, the
/// preferred first.
pub fn role_skills(role: WorkRole) -> &'static [&'static [&'static str]] {
    match role {
        WorkRole::ChiefOfStaff => &[
            &["brainstorming"],
            &["writing-plans"],
            &["requesting-code-review"],
            &["receiving-code-review"],
            &["grilling"],
            &["research"],
        ],
        WorkRole::Designer => &[
            &["brainstorming"],
            &["domain-modeling"],
            &["codebase-design"],
        ],
        WorkRole::Checker | WorkRole::Reviewer => &[&["requesting-code-review"], &["code-review"]],
        WorkRole::Planner => &[&["writing-plans"]],
        WorkRole::Builder => &[
            &["test-driven-development", "tdd"],
            &["verification-before-completion"],
            &["systematic-debugging", "diagnosing-bugs"],
        ],
        WorkRole::Merger => &[&["finishing-a-development-branch"], &["pr"]],
        WorkRole::Researcher => &[&["research"], &["prototype"]],
    }
}

/// A skill a pack holds: its name and its `SKILL.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSkill {
    pub name: String,
    pub file: PathBuf,
}

/// A skill chosen for a role: the pack that holds it, its name and its
/// `SKILL.md`. Shown as `<pack>:<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSkill {
    pub pack: String,
    pub name: String,
    pub file: PathBuf,
}

/// The skills of the pack in `pack_folder`, at most [`MAX_SKILLS`]: the
/// folders its manifest's `skills` array names (relative to the pack, never
/// absolute, never through `..`, and inside the pack once made canonical),
/// or else every `skills/<folder>/`. A folder counts when it is a real folder
/// holding a `SKILL.md` file; a link is never read. A skill's name is its
/// front matter's `name:`, else its folder's name.
pub fn find_skills(pack_folder: &Path) -> Vec<FoundSkill> {
    let folders = match manifest_entries(pack_folder) {
        Some(entries) => entries,
        None => listed_folders(&pack_folder.join("skills")),
    };
    folders
        .into_iter()
        .filter_map(|folder| skill_in(&folder))
        .take(MAX_SKILLS)
        .collect()
}

/// The folders the manifest's `skills` array names, each checked; `None`
/// when the manifest has no such array.
fn manifest_entries(pack_folder: &Path) -> Option<Vec<PathBuf>> {
    let manifest = pack_folder.join(".claude-plugin").join("plugin.json");
    let text = read_at_most(&manifest, MANIFEST_MAX)?;
    let value: serde_json::Value = serde_json::from_slice(&text).ok()?;
    let entries = value.get("skills")?.as_array()?;
    let top = std::fs::canonicalize(pack_folder).ok();
    Some(
        entries
            .iter()
            .filter_map(serde_json::Value::as_str)
            .filter_map(|entry| inside(pack_folder, top.as_deref(), entry))
            .take(MAX_SKILLS)
            .collect(),
    )
}

/// `entry` as a folder of the pack, when it is relative, has no `..`, and
/// stays inside the pack once made canonical.
fn inside(pack_folder: &Path, top: Option<&Path>, entry: &str) -> Option<PathBuf> {
    let relative = Path::new(entry);
    let plain = relative
        .components()
        .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    if !plain {
        return None;
    }
    let folder = pack_folder.join(relative);
    let canonical = std::fs::canonicalize(&folder).ok()?;
    canonical.starts_with(top?).then_some(folder)
}

/// Every entry of `skills`, in name order, when `skills` is a real folder.
fn listed_folders(skills: &Path) -> Vec<PathBuf> {
    if !std::fs::symlink_metadata(skills).is_ok_and(|m| m.is_dir()) {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir(skills) else {
        return Vec::new();
    };
    let mut folders: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    folders.sort();
    folders
}

/// The skill in `folder`: a real folder (not a link) holding a `SKILL.md`
/// file (not a link).
fn skill_in(folder: &Path) -> Option<FoundSkill> {
    if !std::fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
        return None;
    }
    let file = folder.join("SKILL.md");
    if !std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let text = read_prefix(&file, SKILL_FILE_MAX)?;
    let name =
        front_matter_name(&text).or_else(|| folder.file_name()?.to_str().map(str::to_owned))?;
    Some(FoundSkill { name, file })
}

/// The first `max` bytes of `file`, as text (a character cut at the end
/// becomes a replacement character).
pub(crate) fn read_prefix(file: &Path, max: u64) -> Option<String> {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    std::fs::File::open(file)
        .ok()?
        .take(max)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// The `name:` of `text`'s YAML front matter, when it has one.
fn front_matter_name(text: &str) -> Option<String> {
    let rest = text.strip_prefix("---")?;
    let rest = rest
        .strip_prefix('\n')
        .or_else(|| rest.strip_prefix("\r\n"))?;
    for line in rest.lines() {
        let line = line.trim_end();
        if line == "---" {
            return None;
        }
        if let Some(value) = line.strip_prefix("name:") {
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
            return (!value.is_empty()).then(|| value.to_owned());
        }
    }
    None
}

impl SkillPacksService {
    /// The skills of `role`, from the packs a turn takes (on and fetched), in
    /// the role's order. For each entry, the first pack in the list that
    /// holds any of its alternatives gives it, its alternatives tried in
    /// order there. An entry no pack holds is left out.
    pub fn skills_for(&self, role: WorkRole) -> Vec<ResolvedSkill> {
        let packs: Vec<(String, Vec<FoundSkill>)> = self
            .turn_packs()
            .into_iter()
            .map(|pack| {
                let found = find_skills(&pack.folder);
                (pack.pack, found)
            })
            .collect();
        role_skills(role)
            .iter()
            .filter_map(|alternatives| {
                packs.iter().find_map(|(pack, found)| {
                    alternatives.iter().find_map(|wanted| {
                        found
                            .iter()
                            .find(|skill| skill.name == *wanted)
                            .map(|skill| ResolvedSkill {
                                pack: pack.clone(),
                                name: skill.name.clone(),
                                file: skill.file.clone(),
                            })
                    })
                })
            })
            .collect()
    }

    /// The skills `names` names, each `<pack>:<skill>`, looked up in that
    /// pack alone among the packs a turn takes (on and fetched), in the
    /// order given: those found, and the names no such pack holds.
    pub fn named_skills(&self, names: &[String]) -> (Vec<ResolvedSkill>, Vec<String>) {
        let packs = self.turn_packs();
        let mut found = Vec::new();
        let mut missing = Vec::new();
        for name in names {
            let resolved = name.split_once(':').and_then(|(pack, skill)| {
                let folder = packs.iter().find(|p| p.pack == pack)?;
                find_skills(&folder.folder)
                    .into_iter()
                    .find(|s| s.name == skill)
                    .map(|s| ResolvedSkill {
                        pack: pack.to_owned(),
                        name: s.name,
                        file: s.file,
                    })
            });
            match resolved {
                Some(skill) => found.push(skill),
                None => missing.push(name.clone()),
            }
        }
        (found, missing)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tempfile::TempDir;

    /// A skill folder `folder` holding a `SKILL.md` with `text`.
    pub(crate) fn skill(folder: &Path, text: &str) {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join("SKILL.md"), text).unwrap();
    }

    /// `shop-pack` in the `skills/<name>/` layout.
    pub(crate) fn shop_pack(folder: &Path) {
        std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
        std::fs::write(
            folder.join(".claude-plugin/plugin.json"),
            r#"{"name":"shop-pack"}"#,
        )
        .unwrap();
        skill(
            &folder.join("skills/test-driven-development"),
            "---\nname: test-driven-development\ndescription: x\n---\n# TDD\n\nTest first.\n",
        );
        skill(
            &folder.join("skills/brainstorming"),
            "# Brainstorm\n\nAsk.\n",
        );
    }

    /// `shop-skills`, whose manifest lists its skills.
    pub(crate) fn shop_skills(folder: &Path) {
        std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
        std::fs::write(
            folder.join(".claude-plugin/plugin.json"),
            r#"{"name":"shop-skills","skills":["./skills/engineering/tdd","./skills/productivity/grilling"]}"#,
        )
        .unwrap();
        skill(
            &folder.join("skills/engineering/tdd"),
            "# TDD\n\nRed, green.\n",
        );
        skill(
            &folder.join("skills/productivity/grilling"),
            "---\nname: grilling\n---\n# Grill\n\nAsk again.\n",
        );
        skill(&folder.join("skills/unlisted"), "# Not listed\n");
    }

    fn names(found: &[FoundSkill]) -> Vec<&str> {
        found.iter().map(|s| s.name.as_str()).collect()
    }

    #[test]
    fn both_layouts_are_found() {
        let tmp = TempDir::new().unwrap();
        let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
        shop_pack(&a);
        shop_skills(&b);
        assert_eq!(
            names(&find_skills(&a)),
            ["brainstorming", "test-driven-development"]
        );
        let found = find_skills(&b);
        assert_eq!(names(&found), ["tdd", "grilling"]);
        assert_eq!(found[0].file, b.join("./skills/engineering/tdd/SKILL.md"));
    }

    #[test]
    fn a_manifest_entry_outside_the_pack_or_a_linked_skill_is_not_found() {
        let tmp = TempDir::new().unwrap();
        let outside = tmp.path().join("outside");
        skill(&outside, "---\nname: research\n---\n# Out\n");
        let pack = tmp.path().join("pack");
        std::fs::create_dir_all(pack.join(".claude-plugin")).unwrap();
        skill(&pack.join("skills/inside"), "# In\n");
        std::os::unix::fs::symlink(&outside, pack.join("skills/linked")).unwrap();
        let outside_text = outside.to_str().unwrap();
        std::fs::write(
            pack.join(".claude-plugin/plugin.json"),
            format!(
                r#"{{"name":"pack","skills":["{outside_text}","../outside","./skills/linked","./skills/inside"]}}"#
            ),
        )
        .unwrap();
        assert_eq!(names(&find_skills(&pack)), ["inside"]);
        // Without a manifest list, the linked folder is not read either.
        std::fs::write(
            pack.join(".claude-plugin/plugin.json"),
            r#"{"name":"pack"}"#,
        )
        .unwrap();
        assert_eq!(names(&find_skills(&pack)), ["inside"]);
        // A SKILL.md that is a link is not a skill.
        let linked_file = pack.join("skills/by-file");
        std::fs::create_dir_all(&linked_file).unwrap();
        std::os::unix::fs::symlink(outside.join("SKILL.md"), linked_file.join("SKILL.md")).unwrap();
        assert_eq!(names(&find_skills(&pack)), ["inside"]);
    }

    #[test]
    fn the_table_is_the_design_s() {
        let flat =
            |role| -> Vec<Vec<&str>> { role_skills(role).iter().map(|e| e.to_vec()).collect() };
        assert_eq!(
            flat(WorkRole::ChiefOfStaff),
            [
                vec!["brainstorming"],
                vec!["writing-plans"],
                vec!["requesting-code-review"],
                vec!["receiving-code-review"],
                vec!["grilling"],
                vec!["research"],
            ]
        );
        assert_eq!(
            flat(WorkRole::Designer),
            [
                vec!["brainstorming"],
                vec!["domain-modeling"],
                vec!["codebase-design"]
            ]
        );
        for role in [WorkRole::Checker, WorkRole::Reviewer] {
            assert_eq!(
                flat(role),
                [vec!["requesting-code-review"], vec!["code-review"]]
            );
        }
        assert_eq!(flat(WorkRole::Planner), [vec!["writing-plans"]]);
        assert_eq!(
            flat(WorkRole::Builder),
            [
                vec!["test-driven-development", "tdd"],
                vec!["verification-before-completion"],
                vec!["systematic-debugging", "diagnosing-bugs"],
            ]
        );
        assert_eq!(
            flat(WorkRole::Merger),
            [vec!["finishing-a-development-branch"], vec!["pr"]]
        );
        assert_eq!(
            flat(WorkRole::Researcher),
            [vec!["research"], vec!["prototype"]]
        );
    }

    #[test]
    fn a_front_matter_name_is_read_and_a_folder_name_is_the_fallback() {
        assert_eq!(
            front_matter_name("---\nname: \"tdd\"\n---\n# x\n").as_deref(),
            Some("tdd")
        );
        assert_eq!(front_matter_name("# x\nname: no\n"), None);
        assert_eq!(front_matter_name("---\ntitle: x\n---\nname: no\n"), None);
    }
}
