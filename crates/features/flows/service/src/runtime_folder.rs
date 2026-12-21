//! Flows kept on this runtime alone, as files in `<home>/flows/`: where
//! flows go without META, and where flows kept there before META was named
//! stay. The folder is the owner's only (0700, each file 0600), a file is
//! replaced whole, and a link is never followed: neither one in the folder
//! nor a `flows` that is itself a link.

use std::path::PathBuf;

use helmsmith_kernel::paths::{ensure_private_real_dir, replace_private_file, Paths};
use sha2::{Digest, Sha256};

use crate::assess::TOO_LARGE;
use crate::error::{FlowsError, ID_SENTENCE};
use crate::id::{is_flow_id, stem_of, FlowId, FLOWS_FOLDER, MAX_FILE_BYTES};
use crate::meta::NOT_A_FILE;

/// The runtime's own flows folder.
pub(crate) struct RuntimeFolder {
    dir: PathBuf,
    /// Something that is not a real folder (a link, a file) is at `dir`:
    /// nothing is read, written or removed through it.
    blocked: bool,
}

/// One `<name>.flow.json` in the folder.
#[derive(Debug, Clone)]
pub(crate) struct RuntimeFile {
    /// The file's name.
    pub(crate) name: String,
    /// Its bytes, or why it is not a flow's file.
    pub(crate) read: Result<Vec<u8>, &'static str>,
}

impl RuntimeFile {
    /// The id its name gives, when the file is a flow's.
    pub(crate) fn id(&self) -> Option<FlowId> {
        stem_of(&self.name).and_then(|stem| FlowId::parse(stem).ok())
    }

    /// What a line about it names.
    pub(crate) fn line(&self) -> String {
        format!("{} (this runtime)", self.name)
    }
}

/// `runtime:` and the first 12 hex digits of the SHA-256 of `bytes`.
pub(crate) fn runtime_revision(bytes: &[u8]) -> String {
    let hex: String = Sha256::digest(bytes)
        .iter()
        .take(6)
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("runtime:{hex}")
}

impl RuntimeFolder {
    /// The folder under `paths`' home, looked at once, without following a
    /// link: one that is there and is not a real folder is blocked.
    pub(crate) fn of(paths: &Paths) -> RuntimeFolder {
        let dir = paths.home.join(FLOWS_FOLDER);
        let blocked = std::fs::symlink_metadata(&dir).is_ok_and(|meta| !meta.is_dir());
        RuntimeFolder { dir, blocked }
    }

    /// Every file named `<name>.flow.json` directly in the folder, by name.
    /// Anything that is not a regular file is `Not a file.` and never
    /// opened; one over 512 KiB is refused from its metadata, before its
    /// bytes are read. A folder that is not there (or is not a real folder)
    /// holds none.
    pub(crate) async fn read_all(&self) -> Result<Vec<RuntimeFile>, FlowsError> {
        let real = tokio::fs::symlink_metadata(&self.dir)
            .await
            .is_ok_and(|meta| meta.is_dir());
        if self.blocked || !real {
            return Ok(Vec::new());
        }
        let io = |source| FlowsError::Io {
            what: "read the runtime's flows",
            source,
        };
        let mut entries = tokio::fs::read_dir(&self.dir).await.map_err(io)?;
        let mut files = Vec::new();
        while let Some(entry) = entries.next_entry().await.map_err(io)? {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(stem) = stem_of(&name) else {
                continue;
            };
            let read = if is_flow_id(stem) {
                self.read_one(&name).await?
            } else {
                Err(ID_SENTENCE)
            };
            files.push(RuntimeFile { name, read });
        }
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(files)
    }

    /// The flow `id`'s file, when there is one; a blocked folder holds
    /// none.
    pub(crate) async fn read(&self, id: &FlowId) -> Result<Option<RuntimeFile>, FlowsError> {
        let name = id.file_name();
        if self.blocked {
            return Ok(None);
        }
        if tokio::fs::symlink_metadata(self.dir.join(&name))
            .await
            .is_err()
        {
            return Ok(None);
        }
        let read = self.read_one(&name).await?;
        Ok(Some(RuntimeFile { name, read }))
    }

    async fn read_one(&self, name: &str) -> Result<Result<Vec<u8>, &'static str>, FlowsError> {
        let path = self.dir.join(name);
        let Ok(meta) = tokio::fs::symlink_metadata(&path).await else {
            return Ok(Err(NOT_A_FILE));
        };
        if !meta.is_file() {
            return Ok(Err(NOT_A_FILE));
        }
        if meta.len() > MAX_FILE_BYTES {
            return Ok(Err(TOO_LARGE));
        }
        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|source| FlowsError::Io {
                what: "read the runtime's flows",
                source,
            })?;
        Ok(if bytes.len() as u64 > MAX_FILE_BYTES {
            Err(TOO_LARGE)
        } else {
            Ok(bytes)
        })
    }

    /// Writes the flow `id`'s file whole, owner-only, and answers its
    /// revision.
    pub(crate) async fn write(&self, id: &FlowId, bytes: &[u8]) -> Result<String, FlowsError> {
        let io = |source| FlowsError::Io {
            what: "write the runtime's flows",
            source,
        };
        ensure_private_real_dir(&self.dir).map_err(io)?;
        replace_private_file(&self.dir.join(id.file_name()), bytes).map_err(io)?;
        Ok(runtime_revision(bytes))
    }

    /// Removes the flow `id`'s file: a link is removed itself, never
    /// followed. A blocked folder is refused.
    pub(crate) async fn remove(&self, id: &FlowId) -> Result<(), FlowsError> {
        let io = |source| FlowsError::Io {
            what: "remove the runtime's flow",
            source,
        };
        if self.blocked {
            return Err(io(std::io::Error::other("not a real directory")));
        }
        tokio::fs::remove_file(self.dir.join(id.file_name()))
            .await
            .map_err(io)
    }
}
