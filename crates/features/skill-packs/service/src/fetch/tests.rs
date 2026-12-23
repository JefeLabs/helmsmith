use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use helmsmith_kernel::events::EventBus;
use helmsmith_kernel::git::{with_git_program, FETCH_WITHIN};
use helmsmith_kernel::paths::Paths;
use helmsmith_kernel::store::Store;
use helmsmith_kernel::tasks::TaskScope;
use helmsmith_protocol::event::EventKind;
use helmsmith_protocol::skill_packs::{
    AddressRule, FetchAnswer, FetchSkillPacksRequest, PackRef, SkillPackChoice, SkillPackPin,
    SkillPackState, SkillPackStatus,
};
use tempfile::TempDir;

use crate::fetch::declares_servers;
use crate::rows::SkillPackRows;
use crate::{PackFolder, SkillPacksConfig, SkillPacksError, SkillPacksService, MAX_PACK_BYTES};

/// The most a wait for a fetch is given: an upper bound for a busy machine.
const PATIENCE: Duration = Duration::from_secs(30);

/// git for the test's own setup, with none of the runner's configuration.
fn setup_git(cwd: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(cwd)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A stand-in script at `path`, with the guard line every stand-in has.
fn script(path: &Path, body: &str) {
    std::fs::write(
        path,
        format!("#!/bin/sh\n[ -z \"$STAND_IN_WARM_UP\" ] || exit 0\n{body}\n"),
    )
    .unwrap();
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
}

/// Lets a waiting stand-in git go on when dropped, so a failing assertion
/// never leaves it waiting.
struct Release(PathBuf);

impl Drop for Release {
    fn drop(&mut self) {
        let _ = std::fs::write(&self.0, "go");
    }
}

/// A stand-in git that, for a `fetch`, counts the run in `count` and waits
/// for `release` (at most 30 seconds), then runs git.
fn waiting_git(dir: &Path, count: &Path, release: &Path) -> PathBuf {
    let git = dir.join("waiting-git");
    script(
        &git,
        &format!(
            "for a in \"$@\"; do\n  if [ \"$a\" = fetch ]; then\n    echo run >> '{count}'\n    n=0\n    \
             while [ ! -e '{release}' ] && [ $n -lt 600 ]; do sleep 0.05; n=$((n+1)); done\n  fi\n\
             done\nexec git \"$@\"",
            count = count.display(),
            release = release.display()
        ),
    );
    git
}

struct Fx {
    tmp: TempDir,
    store: Store,
    paths: Paths,
    bus: EventBus,
    work: PathBuf,
    bare: PathBuf,
}

impl Fx {
    /// A store, a home, and a pack repository whose plugin is named `name`.
    async fn new(name: &str) -> Fx {
        let tmp = TempDir::new().unwrap();
        let work = tmp.path().join("work");
        std::fs::create_dir_all(work.join(".claude-plugin")).unwrap();
        std::fs::write(
            work.join(".claude-plugin/plugin.json"),
            format!(r#"{{"name":"{name}"}}"#),
        )
        .unwrap();
        std::fs::create_dir_all(work.join("skills/tdd")).unwrap();
        std::fs::write(work.join("skills/tdd/SKILL.md"), "# Test first\n").unwrap();
        setup_git(&work, &["init", "-q"]);
        let bare = tmp.path().join("shop-pack.git");
        Fx {
            paths: Paths {
                home: tmp.path().join("home"),
            },
            store: Store::open_in_memory().await.unwrap(),
            bus: EventBus::new(64),
            tmp,
            work,
            bare,
        }
    }

    /// Commits what is in the work folder, brings the bare copy up to date,
    /// and answers the commit.
    fn commit(&self, message: &str) -> String {
        setup_git(&self.work, &["add", "-A"]);
        setup_git(&self.work, &["commit", "-q", "-m", message]);
        if self.bare.exists() {
            setup_git(
                &self.work,
                &["push", "-q", self.bare.to_str().unwrap(), "main"],
            );
        } else {
            setup_git(
                self.tmp.path(),
                &[
                    "clone",
                    "-q",
                    "--bare",
                    self.work.to_str().unwrap(),
                    self.bare.to_str().unwrap(),
                ],
            );
            setup_git(
                &self.bare,
                &["config", "uploadpack.allowAnySHA1InWant", "true"],
            );
        }
        setup_git(&self.work, &["rev-parse", "HEAD"])
    }

    fn address(&self) -> String {
        format!("file://{}", self.bare.display())
    }

    fn choice(&self, commit: &str) -> SkillPackChoice {
        SkillPackChoice {
            pin: SkillPackPin {
                pack: "shop-pack".into(),
                address: self.address(),
                version: "1.0.0".into(),
                commit: commit.to_owned(),
            },
            on: true,
        }
    }

    async fn open_with(&self, fetch_within: Duration, max_bytes: u64) -> SkillPacksService {
        SkillPacksService::open(SkillPacksConfig {
            store: self.store.clone(),
            paths: self.paths.clone(),
            bus: self.bus.clone(),
            tasks: TaskScope::new(),
            catalogue: Vec::new(),
            rule: AddressRule::AlsoFile,
            fetch_within,
            max_bytes,
        })
        .await
        .unwrap()
    }

    async fn open(&self) -> SkillPacksService {
        self.open_with(FETCH_WITHIN, MAX_PACK_BYTES).await
    }

    fn pack_dir(&self) -> PathBuf {
        self.paths.skill_packs_dir().join("shop-pack")
    }

    /// The names in the pack's folder that a fetch leaves while it runs.
    fn leftovers(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(self.pack_dir()) else {
            return Vec::new();
        };
        entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".fetch-"))
            .collect()
    }
}

/// The answer Fetch for `shop-pack` at `address` and `commit`.
fn fetch(address: &str, commit: &str) -> FetchSkillPacksRequest {
    FetchSkillPacksRequest {
        answer: FetchAnswer::Fetch,
        packs: vec![PackRef {
            pack: "shop-pack".into(),
            address: address.to_owned(),
            commit: commit.to_owned(),
        }],
    }
}

/// The pack's status once no fetch runs, waited for at most [`PATIENCE`].
async fn settled(service: &SkillPacksService) -> SkillPackStatus {
    let start = Instant::now();
    loop {
        let fetching = !service.known().in_flight.is_empty();
        if !fetching {
            return service.list().await.packs.remove(0);
        }
        assert!(start.elapsed() < PATIENCE, "the fetch did not end");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn fetch_answers_fetching_at_once_then_ready_and_turn_packs_holds_the_folder() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    let count = fx.tmp.path().join("fetches");
    let release = fx.tmp.path().join("release");
    let git = waiting_git(fx.tmp.path(), &count, &release);
    let status = with_git_program(git, async {
        let _release = Release(release.clone());
        let answered = service.answer(fetch(&fx.address(), &commit)).await.unwrap();
        assert_eq!(answered.packs[0].state, SkillPackState::Fetching);
        drop(_release);
        settled(&service).await
    })
    .await;
    assert_eq!(status.state, SkillPackState::Ready, "{:?}", status.sentence);
    assert!(status.fetched_at.is_some());
    let folder = fx.pack_dir().join(&commit);
    assert_eq!(
        service.turn_packs(),
        [PackFolder {
            pack: "shop-pack".into(),
            folder: folder.clone(),
            declares_servers: false,
        }]
    );
    assert!(folder.join("skills/tdd/SKILL.md").is_file());
    assert!(!folder.join(".git").exists());
    assert!(fx.leftovers().is_empty());
}

#[tokio::test]
async fn a_checkout_whose_manifest_names_another_plugin_fails_with_its_sentence_and_leaves_no_folder(
) {
    let fx = Fx::new("other-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    service.answer(fetch(&fx.address(), &commit)).await.unwrap();
    let status = settled(&service).await;
    assert_eq!(status.state, SkillPackState::Failed);
    assert_eq!(
        status.sentence.as_deref(),
        Some("No plugin named shop-pack at the top of its repository.")
    );
    assert!(!fx.pack_dir().join(&commit).exists());
    assert!(fx.leftovers().is_empty());
}

#[tokio::test]
async fn a_pack_with_a_link_fails_and_leaves_no_folder() {
    let fx = Fx::new("shop-pack").await;
    std::os::unix::fs::symlink("/tmp", fx.work.join("skills/x")).unwrap();
    let commit = fx.commit("with a link");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    service.answer(fetch(&fx.address(), &commit)).await.unwrap();
    let status = settled(&service).await;
    assert_eq!(status.state, SkillPackState::Failed);
    assert_eq!(
        status.sentence.as_deref(),
        Some("shop-pack holds a link, which a skill pack may not.")
    );
    assert!(!fx.pack_dir().join(&commit).exists());
    assert!(fx.leftovers().is_empty());
}

#[tokio::test]
async fn a_pack_over_the_limit_fails_with_its_sentence() {
    let fx = Fx::new("shop-pack").await;
    std::fs::write(fx.work.join("big.bin"), vec![7_u8; 16 * 1024]).unwrap();
    let commit = fx.commit("big");
    let service = fx.open_with(FETCH_WITHIN, 4 * 1024).await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    service.answer(fetch(&fx.address(), &commit)).await.unwrap();
    let status = settled(&service).await;
    assert_eq!(status.state, SkillPackState::Failed);
    assert_eq!(
        status.sentence.as_deref(),
        Some("shop-pack is larger than 4 KiB.")
    );
    assert!(!fx.pack_dir().join(&commit).exists());
    assert!(fx.leftovers().is_empty());
}

#[tokio::test]
async fn a_git_failure_s_sentence_holds_neither_the_address_nor_a_folder() {
    let fx = Fx::new("shop-pack").await;
    fx.commit("first");
    let missing = "b".repeat(40);
    let service = fx.open().await;
    service.put(vec![fx.choice(&missing)]).await.unwrap();
    service
        .answer(fetch(&fx.address(), &missing))
        .await
        .unwrap();
    let status = settled(&service).await;
    assert_eq!(status.state, SkillPackState::Failed);
    let sentence = status.sentence.unwrap_or_default();
    assert!(
        sentence.starts_with("Could not fetch shop-pack from this computer (git exited with ")
            && sentence.ends_with(")."),
        "{sentence}"
    );
    let tmp = fx.tmp.path().to_string_lossy().into_owned();
    assert!(!sentence.contains(&tmp) && !sentence.contains("file://"));
    assert!(fx.leftovers().is_empty());
}

#[tokio::test]
async fn a_second_answer_does_not_fetch_a_pin_already_in_flight() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    let count = fx.tmp.path().join("fetches");
    let release = fx.tmp.path().join("release");
    let git = waiting_git(fx.tmp.path(), &count, &release);
    let status = with_git_program(git, async {
        let release = Release(release.clone());
        service.answer(fetch(&fx.address(), &commit)).await.unwrap();
        let again = service.answer(fetch(&fx.address(), &commit)).await.unwrap();
        assert_eq!(again.packs[0].state, SkillPackState::Fetching);
        drop(release);
        settled(&service).await
    })
    .await;
    assert_eq!(status.state, SkillPackState::Ready);
    let runs = std::fs::read_to_string(&count).unwrap();
    assert_eq!(runs.lines().count(), 1, "{runs}");
}

#[tokio::test]
async fn a_fetch_killed_mid_way_never_reaches_a_turn() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let git = fx.tmp.path().join("slow-git");
    script(
        &git,
        "for a in \"$@\"; do [ \"$a\" = fetch ] && sleep 30; done\nexec git \"$@\"",
    );
    let service = fx
        .open_with(Duration::from_millis(200), MAX_PACK_BYTES)
        .await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    let status = with_git_program(git, async {
        service.answer(fetch(&fx.address(), &commit)).await.unwrap();
        settled(&service).await
    })
    .await;
    assert_eq!(status.state, SkillPackState::Failed);
    assert_eq!(
        status.sentence.as_deref(),
        Some("Fetching shop-pack did not end within 1 second.")
    );
    assert!(!fx.pack_dir().join(&commit).exists());
    assert!(service.turn_packs().is_empty());
    assert!(fx.leftovers().is_empty());
}

#[tokio::test]
async fn a_fetch_that_ends_after_the_pin_changed_leaves_the_new_pin_alone() {
    let fx = Fx::new("shop-pack").await;
    let old = fx.commit("first");
    std::fs::write(
        fx.work.join("skills/tdd/SKILL.md"),
        "# Test first, always\n",
    )
    .unwrap();
    let new = fx.commit("second");
    let service = fx.open().await;
    service.put(vec![fx.choice(&old)]).await.unwrap();
    let count = fx.tmp.path().join("fetches");
    let release = fx.tmp.path().join("release");
    let git = waiting_git(fx.tmp.path(), &count, &release);
    let (status, mut events) = with_git_program(git, async {
        let release = Release(release.clone());
        service.answer(fetch(&fx.address(), &old)).await.unwrap();
        service.put(vec![fx.choice(&new)]).await.unwrap();
        let events = fx.bus.subscribe(None).unwrap();
        drop(release);
        (settled(&service).await, events)
    })
    .await;
    assert_eq!(status.choice.pin.commit, new);
    assert_eq!(status.state, SkillPackState::NotAsked);
    assert_eq!(status.sentence, None);
    assert!(!fx.pack_dir().join(&old).exists());
    assert!(fx.leftovers().is_empty());
    assert!(
        events.live.try_recv().is_err(),
        "the dropped fetch published"
    );
    let rows = fx.store.skill_pack_rows().await.unwrap();
    assert_eq!(rows[0].fetched_commit, None);
    assert_eq!(rows[0].failure, None);
}

/// A copy already at `<pack>/<commit>`, as an earlier fetch left it, holding `kept.txt`.
fn earlier_copy(fx: &Fx, commit: &str) -> PathBuf {
    let folder = fx.pack_dir().join(commit);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("kept.txt"), "earlier").unwrap();
    folder
}

#[tokio::test]
async fn a_fetch_the_store_refuses_puts_the_earlier_copy_back() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    let folder = earlier_copy(&fx, &commit);
    let count = fx.tmp.path().join("fetches");
    let release = fx.tmp.path().join("release");
    let git = waiting_git(fx.tmp.path(), &count, &release);
    with_git_program(git, async {
        let release = Release(release.clone());
        service.answer(fetch(&fx.address(), &commit)).await.unwrap();
        // The row stops being the answered one while git runs: the store refuses the end.
        sqlx::query("UPDATE skill_packs SET answered_commit = NULL")
            .execute(fx.store.writer())
            .await
            .unwrap();
        drop(release);
        settled(&service).await
    })
    .await;
    assert_eq!(
        std::fs::read_to_string(folder.join("kept.txt")).unwrap(),
        "earlier",
        "the earlier copy was not kept"
    );
    assert!(!folder.join("skills").exists(), "the refused copy stayed");
    assert!(fx.leftovers().is_empty(), "{:?}", fx.leftovers());
}

#[tokio::test]
async fn a_fetch_the_store_takes_replaces_the_earlier_copy() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    let folder = earlier_copy(&fx, &commit);
    service.answer(fetch(&fx.address(), &commit)).await.unwrap();
    let status = settled(&service).await;
    assert_eq!(status.state, SkillPackState::Ready);
    assert!(!folder.join("kept.txt").exists());
    assert!(folder.join("skills/tdd/SKILL.md").is_file());
    assert!(fx.leftovers().is_empty(), "{:?}", fx.leftovers());
}

#[tokio::test]
async fn not_now_said_while_the_fetch_runs_keeps_no_copy() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    let count = fx.tmp.path().join("fetches");
    let release = fx.tmp.path().join("release");
    let git = waiting_git(fx.tmp.path(), &count, &release);
    let status = with_git_program(git, async {
        let release = Release(release.clone());
        service.answer(fetch(&fx.address(), &commit)).await.unwrap();
        let mut not_now = fetch(&fx.address(), &commit);
        not_now.answer = FetchAnswer::NotNow;
        service.answer(not_now).await.unwrap();
        drop(release);
        settled(&service).await
    })
    .await;
    assert_eq!(status.state, SkillPackState::NotNow, "{status:?}");
    assert!(!fx.pack_dir().join(&commit).exists(), "the copy was kept");
    assert!(fx.leftovers().is_empty(), "{:?}", fx.leftovers());
    let rows = fx.store.skill_pack_rows().await.unwrap();
    assert_eq!(rows[0].fetched_commit, None);
}

#[tokio::test]
async fn an_answer_for_a_pin_not_in_the_list_or_off_is_not_approved() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    assert!(matches!(
        service.answer(fetch(&fx.address(), &commit)).await,
        Err(SkillPacksError::NotApproved)
    ));
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    assert!(matches!(
        service.answer(fetch(&fx.address(), &"c".repeat(40))).await,
        Err(SkillPacksError::NotApproved)
    ));
    let mut off = fx.choice(&commit);
    off.on = false;
    service.put(vec![off]).await.unwrap();
    assert!(matches!(
        service.answer(fetch(&fx.address(), &commit)).await,
        Err(SkillPacksError::NotApproved)
    ));
    assert_eq!(
        service.list().await.packs[0].state,
        SkillPackState::NotAsked
    );
}

#[tokio::test]
async fn an_approval_for_one_address_never_fetches_from_another() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    let count = fx.tmp.path().join("fetches");
    let release = fx.tmp.path().join("release");
    let git = waiting_git(fx.tmp.path(), &count, &release);
    // A copy of the same repository at another address: the same pack and
    // commit, another host as far as the person knows.
    let other = fx.tmp.path().join("other.git");
    setup_git(
        fx.tmp.path(),
        &[
            "clone",
            "-q",
            "--bare",
            fx.bare.to_str().unwrap(),
            other.to_str().unwrap(),
        ],
    );
    let other_address = format!("file://{}", other.display());
    let status = with_git_program(git, async {
        let release = Release(release.clone());
        assert!(matches!(
            service.answer(fetch(&other_address, &commit)).await,
            Err(SkillPacksError::NotApproved)
        ));
        // Approved for the first address, then the list moves the same pin
        // to the other one while the fetch waits: the approval is not carried.
        service.answer(fetch(&fx.address(), &commit)).await.unwrap();
        let mut moved = fx.choice(&commit);
        moved.pin.address = other_address.clone();
        service.put(vec![moved]).await.unwrap();
        let after = service.list().await.packs.remove(0);
        assert_eq!(after.state, SkillPackState::NotAsked);
        drop(release);
        settled(&service).await
    })
    .await;
    assert_eq!(status.choice.pin.address, other_address);
    assert_eq!(status.state, SkillPackState::NotAsked);
    assert!(!fx.pack_dir().join(&commit).exists());
    let runs = std::fs::read_to_string(&count).unwrap_or_default();
    assert_eq!(runs.lines().count(), 1, "{runs}");
    let rows = fx.store.skill_pack_rows().await.unwrap();
    assert_eq!(rows[0].answer, None);
    assert_eq!(rows[0].fetched_commit, None);
}

#[tokio::test]
async fn not_now_is_kept_for_that_commit_only() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    let mut events = fx.bus.subscribe(None).unwrap();
    let mut answer = fetch(&fx.address(), &commit);
    answer.answer = FetchAnswer::NotNow;
    let answered = service.answer(answer).await.unwrap();
    assert_eq!(answered.packs[0].state, SkillPackState::NotNow);
    assert_eq!(
        events.live.try_recv().map(|e| e.kind).ok(),
        Some(EventKind::SkillPacksUpdated {})
    );
    assert!(service.known().in_flight.is_empty());
    service.put(vec![fx.choice(&"d".repeat(40))]).await.unwrap();
    assert_eq!(
        service.list().await.packs[0].state,
        SkillPackState::NotAsked
    );
}

#[tokio::test]
async fn a_pack_folder_that_is_a_link_is_never_written_through() {
    let fx = Fx::new("shop-pack").await;
    let commit = fx.commit("first");
    let service = fx.open().await;
    service.put(vec![fx.choice(&commit)]).await.unwrap();
    let outside = fx.tmp.path().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::create_dir_all(fx.paths.skill_packs_dir()).unwrap();
    std::os::unix::fs::symlink(&outside, fx.pack_dir()).unwrap();
    service.answer(fetch(&fx.address(), &commit)).await.unwrap();
    let status = settled(&service).await;
    assert_eq!(status.state, SkillPackState::Failed);
    assert_eq!(
        status.sentence.as_deref(),
        Some("Could not keep the fetched copy of shop-pack.")
    );
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
}

#[tokio::test]
async fn open_sweeps_leftovers_and_follows_no_link_at_any_level() {
    let fx = Fx::new("shop-pack").await;
    let kept = "1".repeat(40);
    fx.store
        .replace_skill_packs(&[fx.choice(&kept)])
        .await
        .unwrap();
    let dir = fx.paths.skill_packs_dir();
    let pack = dir.join("shop-pack");
    // Outside the folder: what links point at, each with a marker.
    let outside = |name: &str| {
        let folder = fx.tmp.path().join(name);
        std::fs::create_dir_all(folder.join("2".repeat(40))).unwrap();
        std::fs::write(folder.join("marker"), "here").unwrap();
        folder
    };
    let (out_pack, out_commit, out_fetch) = (outside("o1"), outside("o2"), outside("o3"));
    std::fs::create_dir_all(dir.join(".fetch-x")).unwrap();
    std::fs::write(dir.join(".fetch-x/half"), "half").unwrap();
    std::fs::create_dir_all(pack.join("3".repeat(40))).unwrap();
    std::fs::create_dir_all(pack.join(&kept)).unwrap();
    std::fs::create_dir_all(pack.join(".fetch-z")).unwrap();
    std::os::unix::fs::symlink(&out_pack, dir.join("linked-pack")).unwrap();
    std::os::unix::fs::symlink(&out_commit, pack.join("4".repeat(40))).unwrap();
    std::os::unix::fs::symlink(&out_fetch, dir.join(".fetch-y")).unwrap();
    std::fs::write(dir.join("Notes.txt"), "mine").unwrap();
    std::fs::create_dir_all(dir.join("empty-pack")).unwrap();

    fx.open().await;

    assert!(!dir.join(".fetch-x").exists());
    assert!(!pack.join("3".repeat(40)).exists());
    assert!(!pack.join(".fetch-z").exists());
    assert!(pack.join(&kept).is_dir());
    for gone in [
        dir.join("linked-pack"),
        pack.join("4".repeat(40)),
        dir.join(".fetch-y"),
    ] {
        assert!(
            std::fs::symlink_metadata(&gone).is_err(),
            "{}",
            gone.display()
        );
    }
    for folder in [&out_pack, &out_commit, &out_fetch] {
        assert!(folder.join("marker").is_file());
        assert!(folder.join("2".repeat(40)).is_dir());
    }
    assert!(dir.join("Notes.txt").is_file());
    assert!(!dir.join("empty-pack").exists());
}

#[test]
fn a_checkout_holding_a_link_is_refused_by_the_walk_too() {
    // A checkout git made cannot hold a link (its tree is refused first, and
    // links are written as files): the walk is the last guard, so it is shown
    // on a folder made by hand.
    let tmp = TempDir::new().unwrap();
    let checkout = tmp.path().join(".fetch-1");
    std::fs::create_dir_all(checkout.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(checkout.join(".git")).unwrap();
    std::fs::write(
        checkout.join(".claude-plugin/plugin.json"),
        r#"{"name":"shop-pack"}"#,
    )
    .unwrap();
    assert_eq!(
        super::check_checkout(&checkout, "shop-pack", MAX_PACK_BYTES),
        Ok(())
    );
    assert!(!checkout.join(".git").exists());
    std::fs::create_dir_all(checkout.join("skills/deep")).unwrap();
    std::os::unix::fs::symlink("/tmp", checkout.join("skills/deep/x")).unwrap();
    assert_eq!(
        super::check_checkout(&checkout, "shop-pack", MAX_PACK_BYTES),
        Err("shop-pack holds a link, which a skill pack may not.".to_owned())
    );
}

/// A checkout made by hand whose manifest names `shop-pack` and is padded to
/// 128 KiB.
fn padded_checkout(tmp: &Path) -> PathBuf {
    let checkout = tmp.join(".fetch-2");
    std::fs::create_dir_all(checkout.join(".claude-plugin")).unwrap();
    std::fs::create_dir_all(checkout.join(".git")).unwrap();
    let padding = " ".repeat(128 * 1024);
    std::fs::write(
        checkout.join(".claude-plugin/plugin.json"),
        format!(r#"{{"name":"shop-pack"{padding}}}"#),
    )
    .unwrap();
    checkout
}

#[test]
fn the_size_is_checked_before_the_manifest_is_read() {
    let tmp = TempDir::new().unwrap();
    let checkout = padded_checkout(tmp.path());
    assert_eq!(
        super::check_checkout(&checkout, "shop-pack", 16 * 1024),
        Err("shop-pack is larger than 16 KiB.".to_owned())
    );
}

#[test]
fn a_manifest_longer_than_its_limit_is_not_read() {
    let tmp = TempDir::new().unwrap();
    let checkout = padded_checkout(tmp.path());
    assert_eq!(
        super::check_checkout(&checkout, "shop-pack", MAX_PACK_BYTES),
        Err("No plugin named shop-pack at the top of its repository.".to_owned())
    );
}

#[tokio::test]
async fn tags_are_read_in_a_scratch_folder_that_is_removed_and_a_failure_names_the_host_only() {
    let fx = Fx::new("shop-pack").await;
    let service = fx.open().await;
    let address = "file:///path/to/shop-pack";
    let listing = fx.tmp.path().join("listing-git");
    script(
        &listing,
        &format!(
            "printf '{c}\\trefs/tags/v1.0.0\\n{c}\\trefs/tags/release/x\\n'\nexit 0",
            c = "a".repeat(40)
        ),
    );
    let tags = with_git_program(listing, service.tags(address))
        .await
        .unwrap();
    let names: Vec<&str> = tags.tags.iter().map(|t| t.tag.as_str()).collect();
    assert_eq!(names, ["v1.0.0"]);
    let failing = fx.tmp.path().join("failing-git");
    script(
        &failing,
        "echo 'fatal: /path/to/shop-pack is private' >&2\nexit 128",
    );
    let failed = with_git_program(failing, service.tags(address)).await;
    match failed {
        Err(SkillPacksError::TagsFailed(sentence)) => assert_eq!(
            sentence,
            "Could not read the tags at this computer (git exited with 128)."
        ),
        other => panic!("not a tags failure: {other:?}"),
    }
    let left: Vec<_> = std::fs::read_dir(fx.paths.skill_packs_dir())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert!(left.is_empty(), "{left:?}");
    assert!(matches!(
        service.tags("ssh://git.example/shop").await,
        Err(SkillPacksError::Invalid(_))
    ));
}

#[test]
fn durations_and_sizes_read_as_a_person_says_them() {
    use super::{spoken, spoken_bytes};
    assert_eq!(spoken(Duration::from_secs(120)), "2 minutes");
    assert_eq!(spoken(Duration::from_secs(60)), "1 minute");
    assert_eq!(spoken(Duration::from_secs(30)), "30 seconds");
    assert_eq!(spoken(Duration::from_millis(200)), "1 second");
    assert_eq!(spoken_bytes(64 * 1024 * 1024), "64 MiB");
    assert_eq!(spoken_bytes(4096), "4 KiB");
}

#[test]
fn a_pack_declares_a_server_by_its_files_or_its_manifest() {
    let tmp = TempDir::new().unwrap();
    let pack = |name: &str, manifest: Option<&str>, beside: &[&str]| -> PathBuf {
        let folder = tmp.path().join(name);
        std::fs::create_dir_all(folder.join(".claude-plugin")).unwrap();
        if let Some(text) = manifest {
            std::fs::write(folder.join(".claude-plugin/plugin.json"), text).unwrap();
        }
        for file in beside {
            std::fs::write(folder.join(file), "{}").unwrap();
        }
        folder
    };
    let plain = r#"{"name":"shop-pack","skills":"./skills"}"#;
    assert!(!declares_servers(&pack("plain", Some(plain), &[])));
    for (name, manifest, beside) in [
        ("mcp-file", Some(plain), &[".mcp.json"][..]),
        ("lsp-file", Some(plain), &[".lsp.json"][..]),
        (
            "mcp-key",
            Some(r#"{"name":"shop-pack","mcpServers":"./servers.json"}"#),
            &[][..],
        ),
        (
            "lsp-key",
            Some(r#"{"name":"shop-pack","lspServers":{}}"#),
            &[][..],
        ),
        ("no-manifest", None, &[][..]),
        ("not-json", Some("{ not json"), &[][..]),
        ("not-an-object", Some("[]"), &[][..]),
    ] {
        assert!(declares_servers(&pack(name, manifest, beside)), "{name}");
    }
}
