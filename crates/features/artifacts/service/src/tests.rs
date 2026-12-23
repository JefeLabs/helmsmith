//! The service's storage: commit, the caps, open's sweep and the reads.

use std::path::Path;
use std::sync::Arc;

use async_trait::async_trait;
use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::{Store, StoreError};
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::artifacts::{
    Artifact, ArtifactKind, ArtifactSource, ArtifactsQuery, MadeBy, Media, Stored,
};
use helmsmith_protocol::ids::{AgentId, ArtifactId, IntentId};
use tempfile::TempDir;

use crate::rows::ArtifactRows;
use crate::{
    ArtifactHeader, ArtifactsConfig, ArtifactsError, ArtifactsService, Committed, IntentGroup,
    IntentGroups, Owner, SourceKey, StorageLimits,
};

pub(crate) const SMALL: StorageLimits = StorageLimits {
    file_bytes: 64,
    artifact_bytes: 128,
    owner_bytes: 256,
    total_bytes: 1024,
};

/// No reviewer's copies changed anything.
pub(crate) struct NoChanges;

#[async_trait]
impl crate::ReviewChanges for NoChanges {
    async fn copies_changed(&self, _agent: AgentId) -> helmsmith_agents_service::CopiesChanged {
        helmsmith_agents_service::CopiesChanged::Unchanged
    }

    async fn check_skipped(&self, _agent: AgentId) {}
}

/// Every intent exists and has no group.
pub(crate) struct NoGroups;

#[async_trait]
impl IntentGroups for NoGroups {
    async fn group_of(&self, _intent: IntentId) -> Result<IntentGroup, StoreError> {
        Ok(IntentGroup::NoGroup)
    }
}

pub(crate) struct Fx {
    pub tmp: TempDir,
    pub store: Store,
    pub paths: Paths,
    pub service: ArtifactsService,
}

impl Fx {
    pub async fn new(limits: StorageLimits) -> Fx {
        let tmp = tempfile::tempdir().unwrap();
        let paths = Paths {
            home: tmp.path().join("home"),
        };
        let store = Store::open_in_memory().await.unwrap();
        let service = open(&store, &paths, limits).await;
        Fx {
            tmp,
            store,
            paths,
            service,
        }
    }

    pub fn dir(&self) -> std::path::PathBuf {
        self.paths.artifacts_dir()
    }

    /// Stages `files` and commits them under `header`.
    pub async fn commit(
        &self,
        header: ArtifactHeader,
        files: &[(&str, &[u8])],
    ) -> Result<Committed, ArtifactsError> {
        let mut staging = self.service.staging().await.unwrap();
        for (name, bytes) in files {
            staging.add_file(name, *bytes).await.unwrap();
        }
        self.service.commit(staging, header).await
    }
}

async fn open(store: &Store, paths: &Paths, limits: StorageLimits) -> ArtifactsService {
    ArtifactsService::open(ArtifactsConfig {
        store: store.clone(),
        paths: paths.clone(),
        bus: EventBus::new(64),
        tasks: TaskScope::new(),
        intents: Arc::new(NoGroups),
        limits,
        changes: Arc::new(NoChanges),
    })
    .await
    .unwrap()
}

pub(crate) fn of_intent(intent: IntentId) -> Owner {
    Owner::of(Some(intent), None).unwrap()
}

/// A header of `kind` from the route, with no key.
pub(crate) fn routed(kind: ArtifactKind, owner: Owner) -> ArtifactHeader {
    ArtifactHeader::new(
        kind,
        ArtifactSource::Route,
        "Flow list",
        None,
        None,
        owner,
        MadeBy {
            agent: None,
            role: None,
        },
        None,
    )
    .unwrap()
}

/// A design filed from a folder, keyed by its bare document.
pub(crate) fn filed_design(owner: Owner, agent: AgentId) -> ArtifactHeader {
    ArtifactHeader::new(
        ArtifactKind::Design,
        ArtifactSource::Folder,
        "Flow list",
        Some("s3".into()),
        None,
        owner,
        MadeBy {
            agent: Some(agent),
            role: None,
        },
        Some(SourceKey::Doc("design.md".into())),
    )
    .unwrap()
}

fn added(committed: Committed) -> Artifact {
    match committed {
        Committed::Added(a) => a,
        Committed::Unchanged(id) => panic!("expected a new artifact, got {id} unchanged"),
    }
}

/// A video of `n` bytes, its leading bytes an MP4's.
fn mp4(n: usize) -> Vec<u8> {
    let mut v = b"\0\0\0\x18ftypisom".to_vec();
    v.resize(n, 0);
    v
}

/// A JSON string of `n` bytes.
fn json(n: usize) -> Vec<u8> {
    format!("\"{}\"", "a".repeat(n - 2)).into_bytes()
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[tokio::test]
async fn commit_writes_the_manifest_and_files_under_the_id() {
    let fx = Fx::new(SMALL).await;
    let agent = AgentId::new();
    let intent = IntentId::new();
    let a = added(
        fx.commit(
            filed_design(of_intent(intent), agent),
            &[("design.md", b"# Flow list\n")],
        )
        .await
        .unwrap(),
    );
    assert_eq!(a.intent, Some(intent));
    assert_eq!(a.made_by.agent, Some(agent));
    assert_eq!(a.made_from, ArtifactSource::Folder);
    assert_eq!(a.step.as_deref(), Some("s3"));
    let folder = fx.dir().join(a.id.to_string());
    let manifest: Artifact =
        serde_json::from_slice(&std::fs::read(folder.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest, a);
    assert_eq!(
        std::fs::read(folder.join("design.md")).unwrap(),
        b"# Flow list\n"
    );
    assert!(a.files.iter().all(|f| f.stored == Stored::Data));
    assert_eq!((a.files[0].media, a.files[0].bytes), (Media::Markdown, 12));
    assert_eq!(fx.service.get(a.id).await.unwrap(), Some(a.clone()));
    let listed = fx
        .service
        .list(ArtifactsQuery {
            intent: Some(intent),
            group: None,
        })
        .await
        .unwrap();
    assert_eq!(listed.artifacts, [a]);
    // Nothing staged is left beside it.
    assert_eq!(entries(&fx.dir()).len(), 1);
}

#[tokio::test]
async fn the_same_content_from_the_same_source_is_unchanged_and_a_change_supersedes() {
    let fx = Fx::new(SMALL).await;
    let owner = of_intent(IntentId::new());
    let maker = AgentId::new();
    let first = added(
        fx.commit(filed_design(owner, maker), &[("design.md", b"one")])
            .await
            .unwrap(),
    );
    // The same agent, the same content: unchanged.
    let again = fx
        .commit(filed_design(owner, maker), &[("design.md", b"one")])
        .await
        .unwrap();
    assert_eq!(again, Committed::Unchanged(first.id));
    // Another agent, the same content: its own artifact, which supersedes the first.
    let theirs = added(
        fx.commit(
            filed_design(owner, AgentId::new()),
            &[("design.md", b"one")],
        )
        .await
        .unwrap(),
    );
    assert_eq!(theirs.supersedes, Some(first.id));
    let second = added(
        fx.commit(filed_design(owner, maker), &[("design.md", b"two")])
            .await
            .unwrap(),
    );
    assert_eq!(second.supersedes, Some(theirs.id));
    // A route's artifact has no key, so it is never unchanged.
    let routed_once = added(
        fx.commit(
            routed(ArtifactKind::Design, owner),
            &[("design.md", b"two")],
        )
        .await
        .unwrap(),
    );
    assert_eq!(routed_once.supersedes, None);
    added(
        fx.commit(
            routed(ArtifactKind::Design, owner),
            &[("design.md", b"two")],
        )
        .await
        .unwrap(),
    );
    // Only the staged folders committed are left: two of the first maker's, the other
    // maker's, and two of the route's.
    assert_eq!(entries(&fx.dir()).len(), 5);
}

#[tokio::test]
async fn a_check_result_without_a_good_result_json_is_not_committed() {
    let fx = Fx::new(SMALL).await;
    let owner = of_intent(IntentId::new());
    let header = routed(ArtifactKind::CheckResult, owner);
    let refused = fx.commit(header, &[("result.json", br#"{"x":1}"#)]).await;
    assert!(
        matches!(&refused, Err(ArtifactsError::BadManifest(s)) if s == "result.json must give command, exit and summary."),
        "{refused:?}"
    );
    assert!(entries(&fx.dir()).is_empty());
    let good = br#"{"command":"cargo test","exit":2,"summary":"1 failed"}"#;
    let a = added(
        fx.commit(
            routed(ArtifactKind::CheckResult, owner),
            &[("result.json", good)],
        )
        .await
        .unwrap(),
    );
    assert!(matches!(
        a.body,
        Some(helmsmith_protocol::artifacts::ArtifactBody::Check(ref c)) if c.exit == 2
    ));
    // A kind's must-hold file missing is refused too.
    let missing = fx
        .commit(routed(ArtifactKind::Plan, owner), &[("notes.md", b"x")])
        .await;
    assert!(
        matches!(&missing, Err(ArtifactsError::BadManifest(s)) if s == "A plan artifact must hold plan.md."),
        "{missing:?}"
    );
}

#[tokio::test]
async fn past_the_owner_s_cap_the_oldest_walkthrough_videos_are_dropped_first() {
    let fx = Fx::new(SMALL).await;
    let owner = of_intent(IntentId::new());
    let video = mp4(60);
    let steps = json(40);
    let older = added(
        fx.commit(
            routed(ArtifactKind::Walkthrough, owner),
            &[("run.mp4", &video), ("steps.json", &steps)],
        )
        .await
        .unwrap(),
    );
    let newer = added(
        fx.commit(
            routed(ArtifactKind::Walkthrough, owner),
            &[("run.mp4", &video), ("steps.json", &steps)],
        )
        .await
        .unwrap(),
    );
    let fifty = [b'a'; 50];
    let new = added(
        fx.commit(
            routed(ArtifactKind::Design, owner),
            &[("design.md", &fifty), ("notes.md", &fifty)],
        )
        .await
        .unwrap(),
    );
    let older_now = fx.service.get(older.id).await.unwrap().unwrap();
    assert_eq!(
        older_now
            .files
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["steps.json"]
    );
    assert_eq!(older_now.refused.len(), 1);
    assert_eq!(older_now.refused[0].name, "run.mp4");
    assert_eq!(
        older_now.refused[0].why,
        "Dropped to keep these artifacts within 4 GiB."
    );
    let older_folder = fx.dir().join(older.id.to_string());
    assert!(!older_folder.join("run.mp4").exists());
    let on_disk: Artifact =
        serde_json::from_slice(&std::fs::read(older_folder.join("manifest.json")).unwrap())
            .unwrap();
    assert_eq!(on_disk, older_now);
    assert_eq!(fx.service.get(newer.id).await.unwrap(), Some(newer.clone()));
    assert!(fx.dir().join(newer.id.to_string()).join("run.mp4").exists());
    assert!(fx.service.get(new.id).await.unwrap().is_some());
}

#[tokio::test]
async fn with_no_video_left_to_drop_the_new_artifact_is_not_kept() {
    let fx = Fx::new(SMALL).await;
    let owner = of_intent(IntentId::new());
    let fifty = [b'a'; 50];
    for _ in 0..2 {
        added(
            fx.commit(
                routed(ArtifactKind::Design, owner),
                &[("design.md", &fifty), ("notes.md", &fifty)],
            )
            .await
            .unwrap(),
        );
    }
    let refused = fx
        .commit(
            routed(ArtifactKind::Design, owner),
            &[("design.md", &fifty), ("notes.md", &fifty)],
        )
        .await;
    assert!(
        matches!(
            refused,
            Err(ArtifactsError::NoRoom(
                "These artifacts are at their 4 GiB limit."
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(entries(&fx.dir()).len(), 2);
}

#[tokio::test]
async fn past_the_runtime_s_total_nothing_is_kept_and_no_video_is_dropped() {
    let fx = Fx::new(StorageLimits {
        total_bytes: 300,
        ..SMALL
    })
    .await;
    let (a, b) = (of_intent(IntentId::new()), of_intent(IntentId::new()));
    let walkthrough = added(
        fx.commit(
            routed(ArtifactKind::Walkthrough, a),
            &[("run.mp4", &mp4(60)), ("steps.json", &json(40))],
        )
        .await
        .unwrap(),
    );
    let fifty = [b'a'; 50];
    let design = [("design.md", &fifty[..]), ("notes.md", &fifty[..])];
    added(
        fx.commit(routed(ArtifactKind::Design, a), &design)
            .await
            .unwrap(),
    );
    added(
        fx.commit(routed(ArtifactKind::Design, b), &design)
            .await
            .unwrap(),
    );
    let refused = fx.commit(routed(ArtifactKind::Design, b), &design).await;
    assert!(
        matches!(
            refused,
            Err(ArtifactsError::NoRoom(
                "This runtime's artifacts are at their 32 GiB limit."
            ))
        ),
        "{refused:?}"
    );
    assert_eq!(
        fx.service.get(walkthrough.id).await.unwrap(),
        Some(walkthrough.clone())
    );
    assert!(fx
        .dir()
        .join(walkthrough.id.to_string())
        .join("run.mp4")
        .exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_commits_at_once_never_both_pass() {
    let fx = Arc::new(Fx::new(SMALL).await);
    let owner = of_intent(IntentId::new());
    let maker = AgentId::new();
    let both = {
        let (one, two) = (Arc::clone(&fx), Arc::clone(&fx));
        let first = tokio::spawn(async move {
            one.commit(filed_design(owner, maker), &[("design.md", b"same")])
                .await
        });
        let second = tokio::spawn(async move {
            two.commit(filed_design(owner, maker), &[("design.md", b"same")])
                .await
        });
        [
            first.await.unwrap().unwrap(),
            second.await.unwrap().unwrap(),
        ]
    };
    let added_count = both
        .iter()
        .filter(|c| matches!(c, Committed::Added(_)))
        .count();
    let unchanged = both
        .iter()
        .filter(|c| matches!(c, Committed::Unchanged(_)))
        .count();
    assert_eq!((added_count, unchanged), (1, 1), "{both:?}");

    // Each of two fits the owner's room alone, and not both together.
    let other = of_intent(IntentId::new());
    let fill = [b'a'; 50];
    added(
        fx.commit(
            routed(ArtifactKind::Design, other),
            &[("design.md", &fill), ("notes.md", &fill)],
        )
        .await
        .unwrap(),
    );
    let sixty = [b'b'; 60];
    let (one, two) = (Arc::clone(&fx), Arc::clone(&fx));
    let first = tokio::spawn(async move {
        one.commit(
            routed(ArtifactKind::Design, other),
            &[("design.md", &sixty), ("notes.md", &sixty)],
        )
        .await
    });
    let second = tokio::spawn(async move {
        two.commit(
            routed(ArtifactKind::Design, other),
            &[("design.md", &sixty), ("notes.md", &sixty)],
        )
        .await
    });
    let results = [first.await.unwrap(), second.await.unwrap()];
    let kept = results
        .iter()
        .filter(|r| matches!(r, Ok(Committed::Added(_))))
        .count();
    let no_room = results
        .iter()
        .filter(|r| matches!(r, Err(ArtifactsError::NoRoom(_))))
        .count();
    assert_eq!((kept, no_room), (1, 1), "{results:?}");
}

#[tokio::test]
async fn a_header_is_checked_when_made() {
    let owner = of_intent(IntentId::new());
    let made = |kind, source, title: &str, step: Option<&str>, key| {
        ArtifactHeader::new(
            kind,
            source,
            title,
            step.map(str::to_owned),
            None,
            owner,
            MadeBy {
                agent: None,
                role: None,
            },
            key,
        )
    };
    let invalid =
        |r: Result<ArtifactHeader, ArtifactsError>| matches!(r, Err(ArtifactsError::Invalid(_)));
    assert!(invalid(made(
        ArtifactKind::Design,
        ArtifactSource::Folder,
        "a\nb",
        None,
        None
    )));
    assert!(invalid(made(
        ArtifactKind::Design,
        ArtifactSource::Folder,
        "Flow",
        Some("S 3"),
        None
    )));
    assert!(invalid(made(
        ArtifactKind::Design,
        ArtifactSource::Daemon,
        "Flow",
        None,
        None
    )));
    assert!(invalid(made(
        ArtifactKind::Design,
        ArtifactSource::Route,
        "Flow",
        None,
        Some(SourceKey::Doc("design.md".into()))
    )));
    assert!(invalid(made(
        ArtifactKind::Design,
        ArtifactSource::Folder,
        "Flow",
        None,
        Some(SourceKey::Daemon("spending-2026-12-26".into()))
    )));
    assert!(made(
        ArtifactKind::Design,
        ArtifactSource::Folder,
        "Flow",
        Some("s3"),
        Some(SourceKey::Folder("tour".into()))
    )
    .is_ok());
    assert!(matches!(
        Owner::of(None, None),
        Err(ArtifactsError::Invalid(s)) if s == "An artifact belongs to an intent or a group."
    ));
}

#[tokio::test]
async fn a_row_that_does_not_parse_says_so_without_its_text() {
    let fx = Fx::new(SMALL).await;
    let id = ArtifactId::new();
    sqlx::query(
        "INSERT INTO artifacts (id, kind, intent_id, content_hash, data_bytes, made_at, artifact_json) \
         VALUES (?, 'design', ?, 'h', 0, '2026-12-26T00:00:00Z', ?)",
    )
    .bind(id.to_string())
    .bind(IntentId::new().to_string())
    .bind(r#"{"title":"SECRET-MARKER"#)
    .execute(fx.store.writer())
    .await
    .unwrap();
    let e = fx.store.artifact(id).await.unwrap_err();
    assert!(matches!(e, StoreError::Corrupt(_)), "{e:?}");
    assert!(!e.to_string().contains("SECRET-MARKER"), "{e}");
    let e = fx.service.get(id).await.unwrap_err();
    assert!(!e.to_string().contains("SECRET-MARKER"), "{e}");
}

#[tokio::test]
async fn open_removes_staging_sets_unnamed_folders_aside_and_follows_no_link() {
    let fx = Fx::new(SMALL).await;
    let kept = added(
        fx.commit(
            routed(ArtifactKind::Design, of_intent(IntentId::new())),
            &[("design.md", b"x")],
        )
        .await
        .unwrap(),
    );
    let dir = fx.dir();
    std::fs::create_dir(dir.join(".new-x")).unwrap();
    std::fs::write(dir.join(".new-x").join("a.md"), "half").unwrap();
    let unnamed = ArtifactId::new().to_string();
    std::fs::create_dir(dir.join(&unnamed)).unwrap();
    std::fs::write(dir.join(&unnamed).join("a.md"), "kept").unwrap();
    let target = fx.tmp.path().join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(target.join("t.md"), "untouched").unwrap();
    std::os::unix::fs::symlink(&target, dir.join("lnk")).unwrap();
    std::os::unix::fs::symlink(&target, dir.join(ArtifactId::new().to_string())).unwrap();

    let _reopened = open(&fx.store, &fx.paths, SMALL).await;

    assert!(!dir.join(".new-x").exists());
    assert_eq!(
        std::fs::read_to_string(dir.join(".orphaned").join(&unnamed).join("a.md")).unwrap(),
        "kept"
    );
    assert!(std::fs::symlink_metadata(dir.join("lnk")).is_err());
    assert_eq!(
        std::fs::read_to_string(target.join("t.md")).unwrap(),
        "untouched"
    );
    assert!(dir.join(kept.id.to_string()).join("design.md").exists());
    assert_eq!(entries(&dir), [".orphaned".to_owned(), kept.id.to_string()]);
}

#[tokio::test]
async fn open_file_refuses_a_name_that_is_not_one_of_its_files() {
    let fx = Fx::new(SMALL).await;
    let a = added(
        fx.commit(
            routed(ArtifactKind::Design, of_intent(IntentId::new())),
            &[("design.md", b"# Hi\n")],
        )
        .await
        .unwrap(),
    );
    for name in ["../manifest.json", "manifest.json", "x.md"] {
        let refused = fx.service.open_file(a.id, name).await;
        assert!(
            matches!(refused, Err(ArtifactsError::NotFound("file_not_found"))),
            "{name}"
        );
    }
    assert!(matches!(
        fx.service.open_file(ArtifactId::new(), "design.md").await,
        Err(ArtifactsError::NotFound("artifact_not_found"))
    ));
    let (file, mut open) = fx.service.open_file(a.id, "design.md").await.unwrap();
    assert_eq!(file.bytes, 5);
    let mut text = String::new();
    tokio::io::AsyncReadExt::read_to_string(&mut open, &mut text)
        .await
        .unwrap();
    assert_eq!(text, "# Hi\n");
}

#[tokio::test]
async fn list_needs_exactly_one_of_intent_and_group() {
    let fx = Fx::new(SMALL).await;
    for query in [
        ArtifactsQuery::default(),
        ArtifactsQuery {
            intent: Some(IntentId::new()),
            group: Some(helmsmith_protocol::ids::GroupId::new()),
        },
    ] {
        assert!(matches!(
            fx.service.list(query).await,
            Err(ArtifactsError::Invalid(s)) if s == "Give one of intent or group."
        ));
    }
}

/// Makes the artifacts folder read-only until dropped, so nothing can be
/// renamed into it; dropped, it is writable again even when a test fails.
struct ReadOnly(std::path::PathBuf);

impl ReadOnly {
    fn new(dir: &Path) -> ReadOnly {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        ReadOnly(dir.to_path_buf())
    }
}

impl Drop for ReadOnly {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
    }
}

#[tokio::test]
async fn files_are_placed_before_rows_so_a_failed_placement_leaves_no_row() {
    let fx = Fx::new(SMALL).await;
    let owner = of_intent(IntentId::new());
    let mut staging = fx.service.staging().await.unwrap();
    staging.add_file("design.md", &b"# Flow"[..]).await.unwrap();
    let read_only = ReadOnly::new(&fx.dir());
    let refused = fx
        .service
        .commit(staging, routed(ArtifactKind::Design, owner))
        .await;
    drop(read_only);
    assert!(matches!(refused, Err(ArtifactsError::Io(_))), "{refused:?}");
    let listed = fx
        .service
        .list(ArtifactsQuery {
            intent: owner.intent(),
            group: None,
        })
        .await
        .unwrap();
    assert!(listed.artifacts.is_empty(), "a row with no folder");
}

#[tokio::test]
async fn a_placed_folder_never_outlives_a_failed_insert() {
    let fx = Fx::new(SMALL).await;
    sqlx::query(
        "CREATE TRIGGER no_artifacts BEFORE INSERT ON artifacts \
         BEGIN SELECT RAISE(ABORT, 'refused'); END",
    )
    .execute(fx.store.writer())
    .await
    .unwrap();
    let refused = fx
        .commit(
            routed(ArtifactKind::Design, of_intent(IntentId::new())),
            &[("design.md", b"# Flow")],
        )
        .await;
    assert!(
        matches!(refused, Err(ArtifactsError::Store(_))),
        "{refused:?}"
    );
    assert!(entries(&fx.dir()).is_empty(), "{:?}", entries(&fx.dir()));
}

/// The files are written and placed before the store's write transaction is
/// taken, so no disk work runs while every other write of the daemon waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn files_are_placed_before_the_write_transaction_is_taken() {
    let fx = Arc::new(Fx::new(SMALL).await);
    let held = fx.store.begin_write().await.unwrap();
    let committing = Arc::clone(&fx);
    let commit = tokio::spawn(async move {
        committing
            .commit(
                routed(ArtifactKind::Design, of_intent(IntentId::new())),
                &[("design.md", b"# Flow")],
            )
            .await
    });
    let placed = tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let placed = entries(&fx.dir())
                .iter()
                .any(|name| name.parse::<ArtifactId>().is_ok());
            if placed {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await;
    drop(held);
    assert!(
        placed.is_ok(),
        "nothing was placed while the writer was held"
    );
    assert!(matches!(commit.await.unwrap(), Ok(Committed::Added(_))));
}

/// A staged file the daemon could not write fails the whole artifact, so
/// the next filing tries it again, instead of keeping it without the file.
#[tokio::test]
async fn a_write_failure_on_the_daemon_s_side_keeps_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let fx = Fx::new(SMALL).await;
    let mut staging = fx.service.staging().await.unwrap();
    staging.add_file("design.md", &b"# Flow"[..]).await.unwrap();
    let path = staging.path().to_path_buf();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o500)).unwrap();
    let refused = staging.add_file("notes.md", &b"notes"[..]).await;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert!(refused.is_err());
    let committed = fx
        .service
        .commit(
            staging,
            routed(ArtifactKind::Design, of_intent(IntentId::new())),
        )
        .await;
    assert!(
        matches!(committed, Err(ArtifactsError::Io(_))),
        "{committed:?}"
    );
}

/// The content hash every artifact filed before the review mark was kept
/// with: a filed design of one file, as today's code hashes it.
const HASH_BEFORE_THE_MARK: &str =
    "de280670b472d260e92ccb1c8d103ad8f5173a128e0c7f7a15fe9b52317d467f";

#[tokio::test]
async fn a_used_mark_leaves_the_hash_as_before() {
    let fx = Fx::new(StorageLimits::default()).await;
    let intent = IntentId("6f1c2b0a-7d3e-4a59-9b1e-2c8d4f6a0e13".parse().unwrap());
    let agent = AgentId("1d2e3f40-5a6b-4c7d-8e9f-a0b1c2d3e4f5".parse().unwrap());
    let header = filed_design(of_intent(intent), agent);
    let Committed::Added(artifact) = fx
        .commit(header, &[("design.md", b"# Flow list\n")])
        .await
        .unwrap()
    else {
        panic!("not added");
    };
    let stored: String = sqlx::query_scalar("SELECT content_hash FROM artifacts WHERE id = ?")
        .bind(artifact.id.to_string())
        .fetch_one(fx.store.reader())
        .await
        .unwrap();
    assert_eq!(stored, HASH_BEFORE_THE_MARK);
}
