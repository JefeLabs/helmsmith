//! One folder of an agent's folder, as `GET /v1/agents/{id}/files` answers it.

use serde::{Deserialize, Serialize};

/// The most entries one folder answers; the rest are cut, with `truncated`.
pub const MAX_FOLDER_ENTRIES: usize = 2_000;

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
