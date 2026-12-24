//! What each pack of the list holds, as `GET /v1/skill-packs/skills`
//! answers it: its manifest's description and its skills by the listing
//! rule ([`listed_skills`]), each with its front matter's description and
//! the built-in roles whose skills resolve to it.
//!
//! A fetched pin never changes, so what a pack holds is read once per pack
//! and commit and kept: its skills' files relative to the pack's folder, and
//! both descriptions as read, unmasked and uncut. Each answer masks them
//! with the masker it is given, then trims and cuts them; with none, it
//! answers no description at all. Every file is opened below the skill
//! packs' folder one folder at a time, never through a link.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use helmsmith_kernel::mask::Masker;
use helmsmith_protocol::skill_packs::{
    is_pack_name, PackSkill, PackSkills, SkillCatalog, WorkRole, MAX_DESCRIPTION_CHARS,
};
use rustix::fs::{FileType, Mode, OFlags};

use crate::skills::{
    find_skills, front_matter_value, listed_skills, resolve_role, FoundSkill, FRONT_MATTER_MAX,
    MANIFEST_MAX, SKILL_FILE_MAX,
};
use crate::SkillPacksService;

/// What one pack holds at one commit, as read.
#[derive(Debug, Default)]
pub(crate) struct KeptPack {
    /// Its manifest's description, unmasked and uncut.
    description: Option<String>,
    pub(crate) skills: Vec<KeptSkill>,
}

/// One listed skill of a kept pack.
#[derive(Debug)]
pub(crate) struct KeptSkill {
    pub(crate) name: String,
    /// Its `SKILL.md`, relative to the pack's folder: plain names only.
    pub(crate) file: PathBuf,
    /// Its front matter's description, unmasked and uncut.
    description: Option<String>,
}

/// What is kept of the packs read, by pack and commit.
pub(crate) type Kept = Mutex<HashMap<(String, String), Arc<KeptPack>>>;

/// A pack of the list and the commit its skills can be read at: its pin's
/// when it is on, fetched at its pin and its folder is a folder now.
pub(crate) type Readable = (String, Option<String>);

impl SkillPacksService {
    /// Every pack of the list, in order, from one snapshot of the list and
    /// its fetched folders, so a pack is never paired with another pin's
    /// folder. A pack on and fetched at its pin is read, with `commit` its
    /// pin's; any other is `read: false`. What a pack holds is read once per
    /// pack and commit, on the blocking pool, and kept by the blocking task
    /// itself, so a read that ends after its caller left is still kept.
    /// Each description is masked with `masker`, then trimmed and cut at
    /// [`MAX_DESCRIPTION_CHARS`]; with no masker, every description is
    /// `None`. Each skill's roles are worked out on every call from the
    /// kept skills of the packs read, in the list's order, by the rule
    /// [`Self::skills_for`] follows.
    pub async fn catalog(&self, masker: Option<&Masker>) -> SkillCatalog {
        let snapshot = self.readable_packs();
        let kept = self.kept_packs(&snapshot).await;
        let read: Vec<(String, Vec<FoundSkill>)> = snapshot
            .iter()
            .filter_map(|(pack, _)| {
                let held = kept.get(pack)?;
                let found = held
                    .skills
                    .iter()
                    .map(|skill| FoundSkill {
                        name: skill.name.clone(),
                        file: skill.file.clone(),
                    })
                    .collect();
                Some((pack.clone(), found))
            })
            .collect();
        let resolved: Vec<(WorkRole, Vec<(String, String)>)> = WorkRole::ALL
            .into_iter()
            .map(|role| {
                let skills = resolve_role(role, &read)
                    .into_iter()
                    .map(|skill| (skill.pack, skill.name))
                    .collect();
                (role, skills)
            })
            .collect();
        let roles_of = |pack: &str, name: &str| -> Vec<WorkRole> {
            resolved
                .iter()
                .filter(|(_, skills)| skills.iter().any(|(p, n)| p == pack && n == name))
                .map(|(role, _)| *role)
                .collect()
        };
        let packs = snapshot
            .into_iter()
            .map(|(pack, commit)| match (commit, kept.get(&pack)) {
                (Some(commit), Some(held)) => PackSkills {
                    description: shown(held.description.as_deref(), masker),
                    skills: held
                        .skills
                        .iter()
                        .map(|skill| PackSkill {
                            name: skill.name.clone(),
                            description: shown(skill.description.as_deref(), masker),
                            roles: roles_of(&pack, &skill.name),
                        })
                        .collect(),
                    pack,
                    read: true,
                    commit: Some(commit),
                },
                _ => PackSkills {
                    pack,
                    read: false,
                    commit: None,
                    description: None,
                    skills: Vec::new(),
                },
            })
            .collect();
        SkillCatalog { packs }
    }

    /// What each readable pack of `snapshot` holds, by its name: kept, or
    /// read now. A read that fails leaves its pack out.
    async fn kept_packs(&self, snapshot: &[Readable]) -> HashMap<String, Arc<KeptPack>> {
        let wanted: Vec<(String, String)> = snapshot
            .iter()
            .filter_map(|(pack, commit)| Some((pack.clone(), commit.clone()?)))
            .collect();
        let missing: Vec<(String, String)> = {
            let mut kept = lock(&self.inner.kept);
            kept.retain(|key, _| wanted.contains(key));
            wanted
                .iter()
                .filter(|key| !kept.contains_key(*key))
                .cloned()
                .collect()
        };
        if !missing.is_empty() {
            let service = self.clone();
            let dir = self.inner.paths.skill_packs_dir();
            // The blocking task keeps what it read itself. A panic in it leaves those packs
            // out of this answer, and the next asks again.
            let _ = tokio::task::spawn_blocking(move || {
                for (pack, commit) in missing {
                    let held = Arc::new(read_pack(&dir, &pack, &commit));
                    lock(&service.inner.kept).insert((pack, commit), held);
                }
            })
            .await;
        }
        let kept = lock(&self.inner.kept);
        wanted
            .into_iter()
            .filter_map(|key| {
                let held = kept.get(&key)?.clone();
                Some((key.0, held))
            })
            .collect()
    }
}

/// The start of a skill's `SKILL.md`, as [`SkillPacksService::skill_file_start`] reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillFileStart {
    /// Its first bytes, up to [`SKILL_FILE_MAX`]; `whole` when that is all of it.
    Text { read: Vec<u8>, whole: bool },
    /// Its first [`BINARY_PROBE`] bytes hold a NUL: its size in bytes.
    Binary { size: u64 },
}

/// Where a file whose first bytes hold a NUL is binary.
const BINARY_PROBE: u64 = 8 * 1024;

impl SkillPacksService {
    /// The start of skill `skill`'s `SKILL.md` in pack `pack`. `pack` must be
    /// a pack name, and the name of a pack of the list that is on and fetched
    /// at its pin here; `skill` must be one of the names that pack's kept
    /// catalogue lists, read now when it is not kept. Neither is ever joined
    /// into a path: the kept file, relative to the pack's folder, is opened
    /// below the skill packs' folder one folder at a time and never through a
    /// link ([`open_below`]), and checked to be a regular file. A NUL in its
    /// first 8 KiB answers `Binary`; else its first [`SKILL_FILE_MAX`] bytes,
    /// read as one more so that `whole` is exact. Run on the blocking pool.
    pub fn skill_file_start(&self, pack: &str, skill: &str) -> Option<SkillFileStart> {
        if !is_pack_name(pack) {
            return None;
        }
        let commit = self
            .readable_packs()
            .into_iter()
            .find_map(|(name, commit)| (name == pack).then_some(commit))??;
        let kept = self.kept_pack_now(pack, &commit);
        let file = &kept.skills.iter().find(|s| s.name == skill)?.file;
        let top = [OsStr::new(pack), OsStr::new(&commit)];
        let mut opened = open_below(&self.inner.paths.skill_packs_dir(), &top, file)?;
        let size = opened.metadata().ok()?.len();
        let mut read = Vec::new();
        (&mut opened)
            .take(BINARY_PROBE)
            .read_to_end(&mut read)
            .ok()?;
        if read.contains(&0) {
            return Some(SkillFileStart::Binary { size });
        }
        let more = (SKILL_FILE_MAX + 1).saturating_sub(read.len() as u64);
        opened.take(more).read_to_end(&mut read).ok()?;
        let whole = read.len() as u64 <= SKILL_FILE_MAX;
        read.truncate(usize::try_from(SKILL_FILE_MAX).unwrap_or(usize::MAX));
        Some(SkillFileStart::Text { read, whole })
    }

    /// What is kept of `pack` at `commit`, read now when it is not: for the
    /// text of one of its skills. Run on the blocking pool.
    fn kept_pack_now(&self, pack: &str, commit: &str) -> Arc<KeptPack> {
        let key = (pack.to_owned(), commit.to_owned());
        if let Some(held) = lock(&self.inner.kept).get(&key) {
            return held.clone();
        }
        let held = Arc::new(read_pack(&self.inner.paths.skill_packs_dir(), pack, commit));
        lock(&self.inner.kept).insert(key, held.clone());
        held
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `description` as an answer shows it: masked whole with `masker`, then
/// trimmed and cut at [`MAX_DESCRIPTION_CHARS`] on a character, ending with
/// `…`. `None` with no masker, and for none or an empty one.
fn shown(description: Option<&str>, masker: Option<&Masker>) -> Option<String> {
    let masked = masker?.mask(description?);
    let text = masked.trim();
    if text.is_empty() {
        return None;
    }
    if text.chars().count() <= MAX_DESCRIPTION_CHARS {
        return Some(text.to_owned());
    }
    let mut cut: String = text.chars().take(MAX_DESCRIPTION_CHARS - 1).collect();
    cut.push('…');
    Some(cut)
}

/// What `pack` holds at `commit`, read from its folder under `dir`: its
/// manifest's description, and its skills by the listing rule, each with its
/// file relative to the folder and its front matter's description.
fn read_pack(dir: &Path, pack: &str, commit: &str) -> KeptPack {
    let folder = dir.join(pack).join(commit);
    let top = [OsStr::new(pack), OsStr::new(commit)];
    let manifest = Path::new(".claude-plugin").join("plugin.json");
    let description = read_below(dir, &top, &manifest, MANIFEST_MAX)
        .and_then(|text| serde_json::from_slice::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("description")?.as_str().map(str::to_owned));
    let skills = listed_skills(find_skills(&folder))
        .into_iter()
        .filter_map(|skill| {
            let file = plain(skill.file.strip_prefix(&folder).ok()?)?;
            let description = read_start(dir, &top, &file, FRONT_MATTER_MAX).and_then(|text| {
                front_matter_value(&String::from_utf8_lossy(&text), "description")
            });
            Some(KeptSkill {
                name: skill.name,
                file,
                description,
            })
        })
        .collect();
    KeptPack {
        description,
        skills,
    }
}

/// `relative` with its `.` parts taken out, when every other part is a
/// plain name; else `None`.
pub(crate) fn plain(relative: &Path) -> Option<PathBuf> {
    let mut kept = PathBuf::new();
    for part in relative.components() {
        match part {
            Component::Normal(name) => kept.push(name),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!kept.as_os_str().is_empty()).then_some(kept)
}

/// At most `max` bytes of the file `file` names below `dir`'s folders
/// `top`, opened by [`open_below`]; `None` for a longer file.
fn read_below(dir: &Path, top: &[&OsStr], file: &Path, max: u64) -> Option<Vec<u8>> {
    let read = read_start(dir, top, file, max + 1)?;
    (read.len() as u64 <= max).then_some(read)
}

/// The first `max` bytes of the file `file` names below `dir`'s folders
/// `top`, opened by [`open_below`].
fn read_start(dir: &Path, top: &[&OsStr], file: &Path, max: u64) -> Option<Vec<u8>> {
    let mut read = Vec::new();
    open_below(dir, top, file)?
        .take(max)
        .read_to_end(&mut read)
        .ok()?;
    Some(read)
}

/// The file `file` (plain names, relative) names below `dir`'s folders
/// `top`: `dir` opened by its path and not through a link at its end, then
/// each folder below it from the one before, never through a link; the file
/// itself not through one either, without waiting (a pipe in its place
/// answers at once) and never as a controlling terminal, then checked
/// through its own handle to be a regular file.
pub(crate) fn open_below(dir: &Path, top: &[&OsStr], file: &Path) -> Option<std::fs::File> {
    let parts: Vec<&OsStr> = top
        .iter()
        .copied()
        .chain(file.components().map(|part| match part {
            Component::Normal(name) => name,
            _ => OsStr::new(".."),
        }))
        .collect();
    let (name, folders) = parts.split_last()?;
    if parts.iter().any(|part| *part == ".." || part.is_empty()) {
        return None;
    }
    let mut at = rustix::fs::open(dir, folder_flags(), Mode::empty()).ok()?;
    for folder in folders {
        at = rustix::fs::openat(&at, *folder, folder_flags(), Mode::empty()).ok()?;
    }
    let flags =
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC;
    let opened = rustix::fs::openat(&at, *name, flags, Mode::empty()).ok()?;
    let stat = rustix::fs::fstat(&opened).ok()?;
    (FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile)
        .then(|| std::fs::File::from(opened))
}

/// How a folder on the way is opened: never through a link, and only a folder.
fn folder_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC
}
