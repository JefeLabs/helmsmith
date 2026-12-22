//! One folder of an agent's folder, as `GET /v1/agents/{id}/files` answers it, one file of it,
//! as `GET /v1/agents/{id}/file` answers it, what the agent's branch changes, as
//! `GET /v1/agents/{id}/changes` answers it, and both sides of one changed file, as
//! `GET /v1/agents/{id}/diff` answers them.

use serde::{Deserialize, Serialize};

use crate::ids::RepoId;

/// The most entries one folder answers; the rest are cut, with `truncated`.
pub const MAX_FOLDER_ENTRIES: usize = 2_000;

/// The most changed files one answer holds; the rest are cut, with `truncated`.
pub const MAX_CHANGED_FILES: usize = 1_000;

/// The most bytes of one file's text, or of one side of a diff, answered: the rest is cut,
/// with `truncated`.
pub const MAX_FILE_TEXT: usize = 1_048_576;

/// One file of an agent's folder, as `GET /v1/agents/{id}/file` answers it: its text, each
/// value of the agent's environment in it masked, then cut at [`MAX_FILE_TEXT`] on a
/// character's boundary (`truncated`); or, for a file whose first bytes hold a NUL, its size
/// in bytes alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FileText {
    Text { text: String, truncated: bool },
    Binary { size: u64 },
}

/// One side of a changed file, as `GET /v1/agents/{id}/diff` answers it: its text, masked and
/// cut as [`FileText`]'s, a binary file's size, or `absent` (the side of an added file before
/// it, or of a deleted file after it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DiffSide {
    Text { text: String, truncated: bool },
    Binary { size: u64 },
    Absent,
}

impl From<FileText> for DiffSide {
    fn from(text: FileText) -> Self {
        match text {
            FileText::Text { text, truncated } => Self::Text { text, truncated },
            FileText::Binary { size } => Self::Binary { size },
        }
    }
}

/// Both sides of one changed file of a working copy: `original` as the copy's changes count
/// it from (its `base`), `modified` the file as it is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FileDiff {
    pub base: Option<String>,
    pub original: DiffSide,
    pub modified: DiffSide,
}

/// Which document of an agent's folder a tab shows. Not a wire type. `Debug` prints its kind
/// only: a path is the person's own.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DocumentRef {
    /// A file, its path from the agent's folder as Files names it.
    File { path: String },
    /// One changed file of a working copy: its path from the copy, and a rename's old path.
    Diff {
        copy: String,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
    },
}

impl DocumentRef {
    /// The document's path, from the agent's folder or from its copy.
    pub fn path(&self) -> &str {
        match self {
            Self::File { path } | Self::Diff { path, .. } => path,
        }
    }

    /// The last segment of its path: the file's name.
    pub fn name(&self) -> &str {
        let path = self.path();
        path.rsplit('/').next().unwrap_or(path)
    }
}

impl std::fmt::Debug for DocumentRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::File { .. } => "DocumentRef::File",
            Self::Diff { .. } => "DocumentRef::Diff",
        })
    }
}

/// What a document tab's page shows: a file, both sides of a diff, or the sentence of a read
/// that failed. Not a wire type: the app gives it to its page. Here, and not with the page's
/// host, so a client with no window can make one. `Debug` prints its state only.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum DocumentContent {
    File {
        name: String,
        text: FileText,
    },
    Diff {
        name: String,
        original: DiffSide,
        modified: DiffSide,
    },
    Failed {
        message: String,
    },
}

impl std::fmt::Debug for DocumentContent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::File { .. } => "DocumentContent::File",
            Self::Diff { .. } => "DocumentContent::Diff",
            Self::Failed { .. } => "DocumentContent::Failed",
        })
    }
}

/// What an entry of a folder is. A link is never followed: it is listed as a link, whatever
/// it points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Folder,
    Link,
}

/// One entry of a folder: its name exactly as on disk, its kind, and for a file its size in
/// bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FolderEntry {
    pub name: String,
    pub kind: EntryKind,
    /// A file's size in bytes; left out for a folder and a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

/// One folder of an agent's folder: its folders first, then its files and links, each by its
/// name in lower case, then exactly. `truncated`: there were more than
/// [`MAX_FOLDER_ENTRIES`], and only the first are here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FolderListing {
    pub entries: Vec<FolderEntry>,
    pub truncated: bool,
}

/// How a file changed since the point the agent's branch left its base.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ChangeStatus {
    Added,
    Modified,
    Deleted,
    Renamed,
}

/// One changed file: its path from the agent's folder, exactly as on disk, how it changed,
/// and its lines added and removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChangedFile {
    pub path: String,
    pub status: ChangeStatus,
    /// A renamed file's path before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// Lines added; left out for a binary file and a nested repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added: Option<u64>,
    /// Lines removed; left out as `added` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<u64>,
    pub binary: bool,
}

/// What the agent's branch changes since it left its base: committed, uncommitted and
/// untracked files, in path order. `git` false (and `base` none): the repository was added
/// without source control, and nothing was read. `truncated`: there were more than
/// [`MAX_CHANGED_FILES`], and only the first are here. The daemon reads one folder into it;
/// the wire carries each copy's as a [`CopyChanges`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangesListing {
    pub git: bool,
    /// The branch the changes are counted against; named also when it no longer resolves,
    /// and they are counted from the folder's `HEAD`.
    pub base: Option<String>,
    pub files: Vec<ChangedFile>,
    pub truncated: bool,
}

impl ChangesListing {
    /// The answer for a repository added without source control.
    pub fn plain() -> Self {
        Self {
            git: false,
            base: None,
            files: Vec::new(),
            truncated: false,
        }
    }
}

/// Whether one working copy was read: `read`; `timed_out`, its git ran past its time; `gone`,
/// its folder is not there; `unreadable`, its place is there but git could not read it as a
/// working copy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CopyState {
    Read,
    TimedOut,
    Gone,
    Unreadable,
}

/// What one working copy's branch changes since it left its base, as one folder's changes
/// are read, with the copy's folder name, its repository and whether it was read. Paths are
/// from the copy's folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CopyChanges {
    pub name: String,
    pub repo_id: RepoId,
    pub git: bool,
    /// The branch the changes are counted against; named also when it no longer resolves,
    /// and they are counted from the copy's `HEAD`.
    pub base: Option<String>,
    pub files: Vec<ChangedFile>,
    pub truncated: bool,
    pub state: CopyState,
    /// Why the copy was not read, in a sentence, when it is one the person can act on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// What an agent's working copies change, as `GET /v1/agents/{id}/changes` answers it: each
/// copy in the order of the agent's `working_copies`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AgentChanges {
    pub copies: Vec<CopyChanges>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_file_s_text_and_a_binary_file_round_trip() {
        for (wire, text) in [
            (
                json!({"kind": "text", "text": "a", "truncated": false}),
                FileText::Text {
                    text: "a".into(),
                    truncated: false,
                },
            ),
            (
                json!({"kind": "binary", "size": 3}),
                FileText::Binary { size: 3 },
            ),
        ] {
            assert_eq!(
                serde_json::from_value::<FileText>(wire.clone()).unwrap(),
                text
            );
            assert_eq!(serde_json::to_value(&text).unwrap(), wire);
        }
    }

    #[test]
    fn a_diff_s_sides_round_trip() {
        let diff = FileDiff {
            base: Some("main".into()),
            original: DiffSide::Absent,
            modified: DiffSide::from(FileText::Binary { size: 3 }),
        };
        let wire = json!({
            "base": "main",
            "original": {"kind": "absent"},
            "modified": {"kind": "binary", "size": 3},
        });
        assert_eq!(serde_json::to_value(&diff).unwrap(), wire);
        assert_eq!(serde_json::from_value::<FileDiff>(wire).unwrap(), diff);
        let text = FileText::Text {
            text: "a".into(),
            truncated: true,
        };
        assert_eq!(
            DiffSide::from(text),
            DiffSide::Text {
                text: "a".into(),
                truncated: true
            }
        );
    }

    #[test]
    fn a_document_ref_prints_its_kind_only() {
        let file = DocumentRef::File {
            path: "src/login.rs".into(),
        };
        let diff = DocumentRef::Diff {
            copy: "shop-web".into(),
            path: "src/login.rs".into(),
            from: Some("src/old.rs".into()),
        };
        for printed in [format!("{file:?}"), format!("{diff:?}")] {
            assert!(!printed.contains("login"), "{printed}");
            assert!(!printed.contains("shop"), "{printed}");
            assert!(!printed.contains("old"), "{printed}");
        }
        assert_eq!(format!("{file:?}"), "DocumentRef::File");
    }

    #[test]
    fn a_document_ref_knows_its_name() {
        let file = DocumentRef::File {
            path: "src/login.rs".into(),
        };
        assert_eq!((file.path(), file.name()), ("src/login.rs", "login.rs"));
        let diff = DocumentRef::Diff {
            copy: "shop-web".into(),
            path: "plan.txt".into(),
            from: None,
        };
        assert_eq!((diff.path(), diff.name()), ("plan.txt", "plan.txt"));
        let wire = serde_json::to_value(&diff).unwrap();
        assert_eq!(
            wire,
            json!({"kind": "diff", "copy": "shop-web", "path": "plan.txt"})
        );
    }

    #[test]
    fn document_content_prints_its_state_only() {
        let content = DocumentContent::File {
            name: "login.rs".into(),
            text: FileText::Text {
                text: "fn login() {}".into(),
                truncated: false,
            },
        };
        assert_eq!(format!("{content:?}"), "DocumentContent::File");
        let failed = DocumentContent::Failed {
            message: "a login sentence".into(),
        };
        assert_eq!(format!("{failed:?}"), "DocumentContent::Failed");
    }

    #[test]
    fn a_folder_entry_without_a_size_has_no_size_key() {
        let folder = FolderEntry {
            name: "src".into(),
            kind: EntryKind::Folder,
            size: None,
        };
        let wire = serde_json::to_value(&folder).unwrap();
        assert_eq!(wire, json!({"name": "src", "kind": "folder"}));
        assert_eq!(serde_json::from_value::<FolderEntry>(wire).unwrap(), folder);
        let file = FolderEntry {
            name: "b.txt".into(),
            kind: EntryKind::File,
            size: Some(3),
        };
        let wire = serde_json::to_value(&file).unwrap();
        assert_eq!(wire, json!({"name": "b.txt", "kind": "file", "size": 3}));
        assert_eq!(serde_json::from_value::<FolderEntry>(wire).unwrap(), file);
    }

    #[test]
    fn a_copy_without_a_note_has_no_note_key_and_an_older_answer_reads() {
        let wire = json!({
            "name": "shop-api",
            "repo_id": "65f294d3-5398-40e0-85e8-a4e0b07c2a67",
            "git": true,
            "base": "main",
            "files": [],
            "truncated": false,
            "state": "unreadable"
        });
        let copy: CopyChanges = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(copy.note, None);
        assert_eq!(serde_json::to_value(&copy).unwrap(), wire);
        let noted = CopyChanges {
            note: Some("Why.".into()),
            ..copy
        };
        assert_eq!(serde_json::to_value(&noted).unwrap()["note"], "Why.");
    }
}
