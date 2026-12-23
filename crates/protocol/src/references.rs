//! References: the documents an intent points its agent at, each a file of a
//! repository of the runtime or a file of an artifact. A Reference never
//! names a path outside its repository, git's own files, or a secret file
//! ([`crate::secret_files`]).

use serde::{Deserialize, Serialize};

use crate::artifacts::is_file_name;
use crate::ids::{ArtifactId, RepoId};
use crate::secret_files::{is_git_path, is_secret_file};
use crate::skill_packs::is_commit;
use crate::text::line;

pub use crate::secret_files::is_private_key_name;

/// The most References one intent has.
pub const MAX_REFERENCES: usize = 32;
/// The most bytes a Reference's path has.
pub const PATH_MAX_BYTES: usize = 300;
/// The most bytes one segment of a Reference's path has.
pub const SEGMENT_MAX_BYTES: usize = 255;
/// The most `/`-separated segments a Reference's path has.
pub const PATH_MAX_SEGMENTS: usize = 16;
/// The most characters of a Reference's anchor.
pub const ANCHOR_MAX: usize = 40;
/// The most characters of a Reference's label.
pub const LABEL_MAX: usize = 120;

/// What a Reference points at, as its agent is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    Design,
    PlanTask,
    Adr,
    JourneyStep,
    Criterion,
    Doc,
}

impl ReferenceKind {
    /// Its words in a brief.
    pub fn words(self) -> &'static str {
        match self {
            Self::Design => "design",
            Self::PlanTask => "plan task",
            Self::Adr => "ADR",
            Self::JourneyStep => "journey step",
            Self::Criterion => "criterion",
            Self::Doc => "document",
        }
    }
}

/// Where a Reference points. Wire: `{"repo": {"repo_id", "path", "commit"}}`
/// or `{"artifact": {"artifact_id", "file"}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ReferenceAt {
    /// A file of a repository of the runtime, at `path` inside it: at
    /// `commit` (40 lowercase hex digits) when one is given, else as the
    /// agent's copy has it, or the default branch's.
    Repo {
        repo_id: RepoId,
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
    },
    /// A file of an artifact.
    Artifact {
        artifact_id: ArtifactId,
        file: String,
    },
}

/// One document an intent points its agent at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Reference {
    pub kind: ReferenceKind,
    pub at: ReferenceAt,
    /// Where in the document to read (a section's number or name).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// What the brief calls it; none: the file's name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl Reference {
    /// Its name in a brief or a list: the label, else the path's last
    /// segment or the artifact's file, then ` §<anchor>` when it has one.
    pub fn shown_label(&self) -> String {
        let name = self
            .label
            .clone()
            .unwrap_or_else(|| self.file_name().to_owned());
        match &self.anchor {
            Some(anchor) => format!("{name} §{anchor}"),
            None => name,
        }
    }

    /// The name of the file it points at: the path's last segment, or the
    /// artifact's file.
    pub fn file_name(&self) -> &str {
        match &self.at {
            ReferenceAt::Repo { path, .. } => path.rsplit('/').next().unwrap_or(path),
            ReferenceAt::Artifact { file, .. } => file,
        }
    }
}

/// Whether `name` can be one segment of a Reference's path: 1 to
/// [`SEGMENT_MAX_BYTES`] bytes of ASCII letters, digits, `-`, `_` and `.`,
/// neither `.` nor `..`.
pub fn is_reference_segment(name: &str) -> bool {
    (1..=SEGMENT_MAX_BYTES).contains(&name.len())
        && !matches!(name, "." | "..")
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Whether `path` is a plain path inside a repository: 1 to
/// [`PATH_MAX_BYTES`] bytes, at most [`PATH_MAX_SEGMENTS`] `/`-separated
/// segments, each one [`is_reference_segment`] and none `.git` in any case,
/// the first not starting with `-`.
pub fn is_reference_path(path: &str) -> bool {
    let segments: Vec<&str> = path.split('/').collect();
    (1..=PATH_MAX_BYTES).contains(&path.len())
        && segments.len() <= PATH_MAX_SEGMENTS
        && segments.iter().all(|s| is_reference_segment(s))
        && !is_git_path(path)
        && !path.starts_with('-')
}

/// Why a Reference may not name a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// A secret file.
    Secret,
    /// One of git's own files (under a `.git` folder).
    GitOwn,
}

impl Refused {
    /// Its sentence, after "Reference <n>: ".
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Secret => "a secret file cannot be referenced.",
            Self::GitOwn => "git's own files cannot be referenced.",
        }
    }
}

/// Whether a Reference may not name the file `name`: a secret file by the
/// defaults or by `patterns` ([`is_secret_file`]).
pub fn is_secret_name(name: &str, patterns: &[String]) -> bool {
    is_secret_file(name, patterns)
}

/// Why a Reference may not name `path` (a repository-relative path or an
/// artifact's file), by `patterns` too: `GitOwn` when a segment is `.git`,
/// else `Secret` when its last segment is a secret file's name.
pub fn reference_refusal(path: &str, patterns: &[String]) -> Option<Refused> {
    if is_git_path(path) {
        return Some(Refused::GitOwn);
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    is_secret_name(name, patterns).then_some(Refused::Secret)
}

/// Whether `text` is one line of 1 to `max` characters that
/// [`line`] leaves as it is: no line break, no hidden character, no space
/// at either end or two together.
fn one_line(text: &str, max: usize) -> bool {
    !text.is_empty() && text.chars().count() <= max && line(text, max) == text
}

/// Checks `refs` as an intent's References: at most [`MAX_REFERENCES`], and
/// each one plain, by the first rule it fails. The error names the
/// Reference's 1-based number and the rule, never its text.
///
/// # Errors
///
/// The sentence of the first rule a Reference fails.
pub fn check_references(refs: &[Reference]) -> Result<(), String> {
    if refs.len() > MAX_REFERENCES {
        return Err(format!("At most {MAX_REFERENCES} references."));
    }
    for (n, r) in refs.iter().enumerate() {
        check_one(r).map_err(|why| format!("Reference {}: {why}", n + 1))?;
    }
    Ok(())
}

/// The first rule `r` fails, by the defaults alone.
fn check_one(r: &Reference) -> Result<(), &'static str> {
    match &r.at {
        ReferenceAt::Repo { path, commit, .. } => {
            if is_git_path(path) {
                return Err(Refused::GitOwn.sentence());
            }
            if !is_reference_path(path) {
                return Err("the path must be a plain path inside the repository.");
            }
            if let Some(refused) = reference_refusal(path, &[]) {
                return Err(refused.sentence());
            }
            if commit.as_deref().is_some_and(|c| !is_commit(c)) {
                return Err("the commit must be 40 lowercase hexadecimal digits.");
            }
        }
        ReferenceAt::Artifact { file, .. } => {
            if let Some(refused) = reference_refusal(file, &[]) {
                return Err(refused.sentence());
            }
            if !is_file_name(file) {
                return Err("the file must be a file name of the artifact.");
            }
        }
    }
    if r.anchor
        .as_deref()
        .is_some_and(|a| !one_line(a, ANCHOR_MAX))
    {
        return Err("the anchor must be one line of 1 to 40 characters.");
    }
    if r.label.as_deref().is_some_and(|l| !one_line(l, LABEL_MAX)) {
        return Err("the label must be one line of 1 to 120 characters.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{ArtifactId, RepoId};

    fn repo(path: &str) -> Reference {
        Reference {
            kind: ReferenceKind::Design,
            at: ReferenceAt::Repo {
                repo_id: RepoId::new(),
                path: path.into(),
                commit: None,
            },
            anchor: None,
            label: None,
        }
    }

    fn artifact(file: &str) -> Reference {
        Reference {
            kind: ReferenceKind::Doc,
            at: ReferenceAt::Artifact {
                artifact_id: ArtifactId::new(),
                file: file.into(),
            },
            anchor: None,
            label: None,
        }
    }

    const PLAIN_PATH: &str = "Reference 1: the path must be a plain path inside the repository.";

    #[test]
    fn a_reference_path_outside_the_repository_is_refused() {
        let long_segment = "a".repeat(256);
        let long_path = format!("{}/x.md", "abcdefghi/".repeat(30));
        let deep = vec!["a"; 17].join("/");
        for path in [
            "..",
            "a/../b",
            "../../.ssh/id_ed25519",
            "/etc/passwd",
            "-c",
            "a//b",
            "a/./b",
            "a/b/",
            "",
            "docs/\u{200b}x.md",
            "docs/x y.md",
            long_segment.as_str(),
            long_path.as_str(),
            deep.as_str(),
        ] {
            assert!(!is_reference_path(path), "{path:?}");
            let refused = check_references(&[repo(path)]);
            assert!(refused.is_err(), "{path:?}");
        }
        assert_eq!(
            check_references(&[repo("a/../b")]),
            Err(PLAIN_PATH.to_owned())
        );
        assert_eq!(check_references(&[repo("-c")]), Err(PLAIN_PATH.to_owned()));
        assert_eq!(long_path.len(), 305);
        // At the bounds: 300 bytes, 16 segments, a 255-byte segment.
        let at_300 = format!("{}/{}", "c".repeat(44), "b".repeat(255));
        assert_eq!(at_300.len(), 300);
        assert!(is_reference_path(&at_300));
        assert!(is_reference_path(&vec!["a"; 16].join("/")));
        assert!(is_reference_path(&"a".repeat(255)));
    }

    #[test]
    fn a_plain_path_is_taken() {
        for path in [
            "docs/superpowers/specs/2026-12-17-x.md",
            "SHOP-NOTES.md",
            ".github/workflows/shop-ci.yml",
            "a/-b/c_d.e",
        ] {
            assert!(is_reference_path(path), "{path}");
            assert_eq!(check_references(&[repo(path)]), Ok(()), "{path}");
        }
    }

    #[test]
    fn a_reference_s_anchor_or_label_cannot_open_a_section() {
        for bad in [
            "4\n## x".to_owned(),
            "\u{202e}".to_owned(),
            "a\u{200b}b".to_owned(),
            " padded".to_owned(),
            String::new(),
            "x".repeat(41),
        ] {
            let mut r = repo("docs/design.md");
            r.anchor = Some(bad.clone());
            assert_eq!(
                check_references(&[r]),
                Err("Reference 1: the anchor must be one line of 1 to 40 characters.".to_owned()),
                "{bad:?}"
            );
        }
        for bad in ["4\n## x".to_owned(), "\u{202e}".to_owned(), "x".repeat(121)] {
            let mut r = repo("docs/design.md");
            r.label = Some(bad.clone());
            assert_eq!(
                check_references(&[r]),
                Err("Reference 1: the label must be one line of 1 to 120 characters.".to_owned()),
                "{bad:?}"
            );
        }
        let mut r = repo("docs/design.md");
        r.anchor = Some("x".repeat(40));
        r.label = Some("é".repeat(120));
        assert_eq!(check_references(&[r]), Ok(()));
    }

    #[test]
    fn a_commit_is_forty_hex_or_absent() {
        let with = |commit: &str| Reference {
            at: ReferenceAt::Repo {
                repo_id: RepoId::new(),
                path: "docs/plan.md".into(),
                commit: Some(commit.into()),
            },
            ..repo("x")
        };
        assert_eq!(check_references(&[with(&"a1".repeat(20))]), Ok(()));
        for bad in [
            "a".repeat(41),
            "A".repeat(40),
            "g".repeat(40),
            "a".repeat(39),
        ] {
            assert_eq!(
                check_references(&[with(&bad)]),
                Err("Reference 1: the commit must be 40 lowercase hexadecimal digits.".to_owned()),
                "{bad}"
            );
        }
        assert_eq!(check_references(&[repo("docs/plan.md")]), Ok(()));
    }

    #[test]
    fn thirty_three_references_are_refused() {
        let refs: Vec<Reference> = (0..MAX_REFERENCES).map(|_| repo("docs/a.md")).collect();
        assert_eq!(check_references(&refs), Ok(()));
        let mut more = refs;
        more.push(repo("docs/a.md"));
        assert_eq!(
            check_references(&more),
            Err("At most 32 references.".to_owned())
        );
    }

    #[test]
    fn the_error_names_the_number_never_the_text() {
        let secret_path = "docs/../SECRET-CANARY.md";
        let refs = [repo("docs/a.md"), repo("docs/b.md"), repo(secret_path)];
        let refused = check_references(&refs).unwrap_err();
        assert!(refused.starts_with("Reference 3: "), "{refused}");
        assert!(!refused.contains("CANARY"), "{refused}");
        let mut labelled = repo("docs/a.md");
        labelled.label = Some("CANARY\nx".into());
        let refused = check_references(&[labelled]).unwrap_err();
        assert!(!refused.contains("CANARY"), "{refused}");
    }

    #[test]
    fn shown_label_is_the_label_else_the_last_segment_and_anchor() {
        let mut r = repo("docs/specs/design.md");
        assert_eq!(r.shown_label(), "design.md");
        r.anchor = Some("4.2".into());
        assert_eq!(r.shown_label(), "design.md §4.2");
        r.label = Some("The design".into());
        assert_eq!(r.shown_label(), "The design §4.2");
        assert_eq!(artifact("plan.md").shown_label(), "plan.md");
    }

    #[test]
    fn secret_names_are_the_defaults_any_case_templates_excepted() {
        for path in [
            ".env",
            "config/.ENV.production",
            "deploy/key.pem",
            "a.KEY",
            "id_ed25519",
            "id_ed25519_sk",
            "id_github",
            "x.ppk",
            ".npmrc",
            ".netrc",
            "credentials.json",
        ] {
            assert_eq!(
                reference_refusal(path, &[]),
                Some(Refused::Secret),
                "{path}"
            );
            assert_eq!(
                check_references(&[repo(path)]),
                Err("Reference 1: a secret file cannot be referenced.".to_owned()),
                "{path}"
            );
        }
        for path in [
            ".env.example",
            ".ENV.Sample",
            ".env.template",
            "id_rsa.pub",
            "env",
            "a.pem.txt",
            "docs/design.md",
            "id_map/notes.md",
            ".env/notes.md",
        ] {
            assert_eq!(reference_refusal(path, &[]), None, "{path}");
            assert_eq!(check_references(&[repo(path)]), Ok(()), "{path}");
        }
    }

    #[test]
    fn a_pushed_pattern_refuses_a_reference() {
        let patterns = vec!["*.vault".to_owned(), ".env.example".to_owned()];
        assert_eq!(
            reference_refusal("a.VAULT", &patterns),
            Some(Refused::Secret)
        );
        assert_eq!(
            reference_refusal("config/.env.example", &patterns),
            Some(Refused::Secret)
        );
        assert!(is_secret_name(".env.example", &patterns));
        assert!(!is_secret_name(".env.example", &[]));
    }

    #[test]
    fn git_s_own_files_are_refused_in_any_case() {
        for path in [".git/config", "x/.Git/config", ".GIT"] {
            assert_eq!(
                reference_refusal(path, &[]),
                Some(Refused::GitOwn),
                "{path}"
            );
            assert_eq!(
                check_references(&[repo(path)]),
                Err("Reference 1: git's own files cannot be referenced.".to_owned()),
                "{path}"
            );
        }
        for path in [".github/workflows/shop-ci.yml", "x.git"] {
            assert_eq!(reference_refusal(path, &[]), None, "{path}");
        }
    }

    #[test]
    fn an_artifact_file_that_is_a_secret_is_refused() {
        assert_eq!(
            check_references(&[artifact("credentials.json")]),
            Err("Reference 1: a secret file cannot be referenced.".to_owned())
        );
        assert_eq!(check_references(&[artifact("design.md")]), Ok(()));
        assert_eq!(
            check_references(&[artifact("a/b.md")]),
            Err("Reference 1: the file must be a file name of the artifact.".to_owned())
        );
    }

    #[test]
    fn a_reference_round_trips_on_the_wire() {
        let json = serde_json::json!({
            "kind": "plan_task",
            "at": {"repo": {"repo_id": "4c1a6f5e-6a5b-4d8e-9a39-6a0d6f5e1b2c", "path": "docs/plan.md"}},
            "anchor": "Task 3"
        });
        let r: Reference = serde_json::from_value(json).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(r.kind, ReferenceKind::PlanTask);
        assert!(matches!(&r.at, ReferenceAt::Repo { commit: None, .. }));
        assert_eq!(r.label, None);
        let back = serde_json::to_value(&r).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(back["at"]["repo"]["path"], "docs/plan.md");
        let a: Reference = serde_json::from_value(serde_json::json!({
            "kind": "doc",
            "at": {"artifact": {"artifact_id": "4c1a6f5e-6a5b-4d8e-9a39-6a0d6f5e1b2c", "file": "design.md"}}
        }))
        .unwrap_or_else(|e| panic!("{e}"));
        assert!(matches!(a.at, ReferenceAt::Artifact { .. }));
        assert_eq!(ReferenceKind::Adr.words(), "ADR");
        assert_eq!(ReferenceKind::JourneyStep.words(), "journey step");
    }
}
