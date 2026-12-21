//! Which version of each flow META holds, read through git alone.
//!
//! - **D**, the default read, is `origin/<default>` when it exists, differs
//!   from the local `<default>` and is a fast-forward of it; else the local
//!   `<default>`.
//! - **A branch `flows/<id>` is the flow's own** when its tip is in D's
//!   history, or when every commit since its merge base with D changes
//!   nothing but `flows/<id>.flow.json`. Any other is left alone, and named
//!   in the list's `unreadable`.
//! - **An own branch is merged** when its tip is in D's history or its file
//!   is D's (both absent counts as equal): D's version shows. An unmerged one
//!   shows its own version, or the flow as deleted when it has no file.

use std::collections::BTreeMap;

use helmsmith_kernel::git::{self, Changes};
use helmsmith_protocol::flow::{FlowPlace, UnreadableFlow};

use crate::assess::TOO_LARGE;
use crate::error::{BranchBlock, FlowsError, ID_SENTENCE, LINK_SENTENCE, READ_META};
use crate::id::{is_flow_id, stem_of, FlowId, FLOWS_FOLDER, MAX_FILE_BYTES};
use crate::plumbing::{Entry, MetaGit, Refs};

/// The commits a branch's scope is read over.
pub(crate) const SCOPE_COMMITS: usize = 200;
/// Why a branch with other work is left alone.
pub(crate) const OUT_OF_SCOPE: &str =
    "This branch changes more than its flow, so Helmsmith leaves it alone.";
/// Why a branch past the commits read is left alone.
pub(crate) const AT_COMMIT_LIMIT: &str =
    "This flow's branch has reached its commit limit, so Helmsmith leaves it alone.";
/// Why a link or a submodule entry is not a flow.
pub(crate) const NOT_A_FILE: &str = "Not a file.";

/// D: the commit flows are read from, and which ref it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DRef {
    pub(crate) commit: String,
    pub(crate) place: FlowPlace,
}

/// What a `flows/<id>` branch is to Helmsmith.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BranchState {
    /// The flow's own, not merged: its version shows.
    Unmerged,
    /// The flow's own, merged into D: D's version shows.
    Merged,
    /// It changes more than the flow's file.
    OutOfScope,
    /// More commits since its merge base than are read.
    AtCommitLimit,
    /// A link to another ref.
    Link,
}

/// A `flows/<id>` branch, read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BranchOf {
    pub(crate) tip: String,
    pub(crate) state: BranchState,
    pub(crate) checked_out: bool,
}

/// META's `flows` at D.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Folder {
    /// No D, or no `flows` there.
    Absent,
    /// Something that is not a folder is named `flows`.
    Blocked,
    Entries(Vec<Entry>),
}

/// META as one call reads it.
#[derive(Debug, Clone)]
pub(crate) struct MetaRead {
    pub(crate) refs: Refs,
    pub(crate) d: Option<DRef>,
    pub(crate) folder: Folder,
    /// The branches whose name is an id, read; for a call about one id, that
    /// one alone.
    pub(crate) branches: BTreeMap<String, BranchOf>,
    /// The lines the branches and the folder give, never a file's.
    pub(crate) lines: Vec<UnreadableFlow>,
}

/// The file a version of a flow is, as listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FileAt {
    /// A regular file of at most 512 KiB.
    Blob { object: String, size: u64 },
    /// The flow's branch removes it.
    Deleted,
    /// Something that cannot be a flow, with why.
    Bad(&'static str),
}

/// The version of one flow that shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Version {
    pub(crate) place: FlowPlace,
    pub(crate) branch: Option<String>,
    pub(crate) revision: String,
    pub(crate) file: FileAt,
    /// What a line about it names: `flows/<name>` or `branch flows/<id>`.
    pub(crate) line: String,
}

/// Reads META's refs once, D, its `flows` folder, and the branches under
/// `flows` (only `only`'s when given).
///
/// # Errors
///
/// `Git` when git cannot read META.
pub(crate) async fn read(
    meta: &MetaGit,
    default: &str,
    only: Option<&FlowId>,
) -> Result<MetaRead, FlowsError> {
    let refs = meta.read_refs(default).await?;
    let d = default_read(meta, &refs).await?;
    let mut lines = Vec::new();
    let folder = match &d {
        None => Folder::Absent,
        Some(d) => match meta.entry_at(&d.commit, FLOWS_FOLDER).await? {
            None => Folder::Absent,
            Some(entry) if entry.kind == "tree" => {
                Folder::Entries(meta.entries(&d.commit, FLOWS_FOLDER).await?)
            }
            Some(_) => {
                lines.push(line(
                    FLOWS_FOLDER,
                    FlowsError::FolderBlocked(default.to_owned()).to_string(),
                ));
                Folder::Blocked
            }
        },
    };
    let mut branches = BTreeMap::new();
    if d.is_none() {
        // Nothing is read without the default branch, branches included:
        // whose they are is read against it.
        lines.push(line(
            "META",
            FlowsError::DefaultBranchMissing(default.to_owned()).to_string(),
        ));
    }
    for branch in refs.branches.iter().filter(|_| d.is_some()) {
        if branch.name.is_empty() {
            lines.push(line(FLOWS_FOLDER, BranchBlock::NamedFlows.to_string()));
            continue;
        }
        if only.is_some_and(|id| id.as_str() != branch.name) {
            continue;
        }
        let label = format!("branch {FLOWS_FOLDER}/{}", branch.name);
        if !is_flow_id(&branch.name) {
            lines.push(line(&label, ID_SENTENCE.to_owned()));
            continue;
        }
        let state = if branch.link {
            BranchState::Link
        } else {
            let id = FlowId::parse(&branch.name)?;
            match &d {
                Some(d) => branch_state(meta, &id, &branch.tip, d).await?,
                None => continue,
            }
        };
        match state {
            BranchState::Link => lines.push(line(&label, LINK_SENTENCE.to_owned())),
            BranchState::OutOfScope => lines.push(line(&label, OUT_OF_SCOPE.to_owned())),
            BranchState::AtCommitLimit => lines.push(line(&label, AT_COMMIT_LIMIT.to_owned())),
            BranchState::Unmerged | BranchState::Merged => {}
        }
        branches.insert(
            branch.name.clone(),
            BranchOf {
                tip: branch.tip.clone(),
                state,
                checked_out: branch.checked_out,
            },
        );
    }
    Ok(MetaRead {
        refs,
        d,
        folder,
        branches,
        lines,
    })
}

fn line(file: &str, reason: String) -> UnreadableFlow {
    UnreadableFlow {
        file: file.to_owned(),
        reason,
    }
}

/// D, from the refs read: `origin/<default>` when it is a fast-forward of
/// a different local `<default>`, else the local one; `None` without it.
async fn default_read(meta: &MetaGit, refs: &Refs) -> Result<Option<DRef>, FlowsError> {
    let Some(local) = &refs.local else {
        return Ok(None);
    };
    if let Some(fetched) = &refs.fetched {
        if fetched != local && meta.is_ancestor(local, fetched).await? {
            return Ok(Some(DRef {
                commit: fetched.clone(),
                place: FlowPlace::MainFetched,
            }));
        }
    }
    Ok(Some(DRef {
        commit: local.clone(),
        place: FlowPlace::Main,
    }))
}

/// What the branch `flows/<id>` at `tip` is, against D.
pub(crate) async fn branch_state(
    meta: &MetaGit,
    id: &FlowId,
    tip: &str,
    d: &DRef,
) -> Result<BranchState, FlowsError> {
    if meta.is_ancestor(tip, &d.commit).await? {
        return Ok(BranchState::Merged);
    }
    let Some(base) = meta.merge_base(tip, &d.commit).await? else {
        return Ok(BranchState::OutOfScope);
    };
    let path = id.path();
    match git::changes_since(meta.root(), &base, tip, SCOPE_COMMITS).await {
        Ok(Changes::Paths(paths)) if paths.iter().all(|p| *p == path) => {}
        Ok(Changes::TooMany) => return Ok(BranchState::AtCommitLimit),
        Ok(Changes::Paths(_) | Changes::NotOnBase) => return Ok(BranchState::OutOfScope),
        Err(_) => return Err(FlowsError::git(READ_META, None)),
    }
    let at_tip = meta.blob_at(tip, &path).await?;
    let at_d = meta.blob_at(&d.commit, &path).await?;
    Ok(if at_tip == at_d {
        BranchState::Merged
    } else {
        BranchState::Unmerged
    })
}

impl MetaRead {
    /// The version of every flow that shows, by id, and the lines for files
    /// that are not flows. Each listed file's bytes are not read here.
    pub(crate) async fn versions(
        &self,
        meta: &MetaGit,
    ) -> Result<(BTreeMap<String, Version>, Vec<UnreadableFlow>), FlowsError> {
        let mut versions = BTreeMap::new();
        let mut lines = self.lines.clone();
        if let (Some(d), Folder::Entries(entries)) = (&self.d, &self.folder) {
            for entry in entries {
                let Some(stem) = stem_of(&entry.name) else {
                    continue;
                };
                let label = format!("{FLOWS_FOLDER}/{}", entry.name);
                if !is_flow_id(stem) {
                    lines.push(line(&label, ID_SENTENCE.to_owned()));
                    continue;
                }
                versions.insert(
                    stem.to_owned(),
                    Version {
                        place: d.place,
                        branch: None,
                        revision: d.commit.clone(),
                        file: file_of(Some(entry)),
                        line: label,
                    },
                );
            }
        }
        for (name, branch) in &self.branches {
            if branch.state != BranchState::Unmerged {
                continue;
            }
            let id = FlowId::parse(name)?;
            versions.insert(name.clone(), self.branch_version(meta, &id, branch).await?);
        }
        Ok((versions, lines))
    }

    /// The version of `id` that shows; `None` when META holds no such flow.
    pub(crate) async fn version_of(
        &self,
        meta: &MetaGit,
        id: &FlowId,
    ) -> Result<Option<Version>, FlowsError> {
        if let Some(branch) = self.branches.get(id.as_str()) {
            if branch.state == BranchState::Unmerged {
                return Ok(Some(self.branch_version(meta, id, branch).await?));
            }
        }
        let (Some(d), Folder::Entries(entries)) = (&self.d, &self.folder) else {
            return Ok(None);
        };
        let name = id.file_name();
        Ok(entries
            .iter()
            .find(|e| e.name == name)
            .map(|entry| Version {
                place: d.place,
                branch: None,
                revision: d.commit.clone(),
                file: file_of(Some(entry)),
                line: format!("{FLOWS_FOLDER}/{name}"),
            }))
    }

    async fn branch_version(
        &self,
        meta: &MetaGit,
        id: &FlowId,
        branch: &BranchOf,
    ) -> Result<Version, FlowsError> {
        let entry = meta.entry_at(&branch.tip, &id.path()).await?;
        Ok(Version {
            place: FlowPlace::Branch,
            branch: Some(id.branch()),
            revision: branch.tip.clone(),
            file: match entry {
                None => FileAt::Deleted,
                entry => file_of(entry.as_ref()),
            },
            line: format!("branch {}", id.branch()),
        })
    }
}

/// A listed entry as a flow's file.
fn file_of(entry: Option<&Entry>) -> FileAt {
    match entry {
        None => FileAt::Deleted,
        Some(entry) if !entry.is_file() => FileAt::Bad(NOT_A_FILE),
        Some(entry) => match entry.size {
            Some(size) if size <= MAX_FILE_BYTES => FileAt::Blob {
                object: entry.object.clone(),
                size,
            },
            _ => FileAt::Bad(TOO_LARGE),
        },
    }
}
