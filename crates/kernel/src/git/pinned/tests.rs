use std::process::Command as StdCommand;

use helmsmith_protocol::skill_packs::ADDRESS_REFUSED;
use tempfile::TempDir;

use super::*;
use crate::git::tests::script;

/// A limit no test's pack comes near.
const BIG: u64 = 64 * 1024 * 1024;

/// git for a test's own setup, with none of the runner's configuration.
fn setup_git(cwd: &Path, args: &[&str]) -> String {
    let out = StdCommand::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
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

/// A pack repository made by the test: a work folder with a plugin at its
/// top and its bare copy, which lets a fetch name any commit.
struct Pack {
    tmp: TempDir,
    work: PathBuf,
    bare: PathBuf,
}

impl Pack {
    fn new() -> Pack {
        let tmp = TempDir::new().unwrap();
        let work = tmp.path().join("work");
        std::fs::create_dir_all(work.join(".claude-plugin")).unwrap();
        std::fs::write(
            work.join(".claude-plugin/plugin.json"),
            r#"{"name":"shop-pack"}"#,
        )
        .unwrap();
        std::fs::write(work.join("README.txt"), "a skill pack\n").unwrap();
        setup_git(&work, &["init", "-q"]);
        let bare = tmp.path().join("shop-pack.git");
        Pack { tmp, work, bare }
    }

    /// Commits what is in the work folder and answers the commit.
    fn commit(&self, message: &str) -> String {
        setup_git(&self.work, &["add", "-A"]);
        setup_git(&self.work, &["commit", "-q", "-m", message]);
        setup_git(&self.work, &["rev-parse", "HEAD"])
    }

    /// Commits the README's blob at each of `paths` besides what is there,
    /// through the index alone (no file is written, so a path longer than a
    /// file system takes is fine), and answers the commit.
    fn commit_paths(&self, paths: &[String]) -> String {
        use std::io::Write as _;
        setup_git(&self.work, &["add", "-A"]);
        let blob = setup_git(&self.work, &["hash-object", "-w", "README.txt"]);
        let mut child = StdCommand::new("git")
            .args(["update-index", "--add", "--index-info"])
            .current_dir(&self.work)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut info = String::new();
        for path in paths {
            info.push_str(&format!("100644 {blob}\t{path}\n"));
        }
        child
            .stdin
            .take()
            .unwrap()
            .write_all(info.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
        setup_git(&self.work, &["commit", "-q", "-m", "paths"]);
        setup_git(&self.work, &["rev-parse", "HEAD"])
    }

    /// Makes (or brings up to date) the bare copy, and answers its address.
    fn publish(&self) -> String {
        if !self.bare.exists() {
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
        } else {
            setup_git(
                &self.work,
                &["push", "-q", "--tags", self.bare.to_str().unwrap(), "main"],
            );
        }
        format!("file://{}", self.bare.display())
    }

    fn fetch_folder(&self) -> PathBuf {
        self.tmp.path().join("packs").join(".fetch-1")
    }
}

/// `into`'s parent made, as the service makes it.
fn parent_made(into: &Path) {
    std::fs::create_dir_all(into.parent().unwrap()).unwrap();
}

#[tokio::test]
async fn fetches_the_pinned_commit_and_nothing_of_the_person_s_configuration() {
    let pack = Pack::new();
    let commit = pack.commit("first");
    let address = pack.publish();
    // The person's home: a configuration that sends every `file://` address
    // nowhere. The repository's own attributes cannot undo it, as they undo
    // a filter: only not reading the file can.
    let person = pack.tmp.path().join("person");
    std::fs::create_dir_all(person.join("xdg")).unwrap();
    std::fs::write(
        person.join(".gitconfig"),
        "[url \"file:///nowhere/\"]\n\tinsteadOf = file://\n",
    )
    .unwrap();

    // The positive control: a plain clone under that home is sent nowhere.
    let control = pack.tmp.path().join("control");
    let out = StdCommand::new("git")
        .args(["clone", "-q", &address, control.to_str().unwrap()])
        .env("HOME", &person)
        .env("XDG_CONFIG_HOME", person.join("xdg"))
        .env_remove("GIT_CONFIG_GLOBAL")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        !out.status.success(),
        "the control read the person's configuration and still cloned"
    );

    // The fetch, by a git that runs under the same home.
    let wrapper = pack.tmp.path().join("git-at-home");
    script(
        &wrapper,
        &format!(
            "HOME='{}'; XDG_CONFIG_HOME='{}/xdg'; export HOME XDG_CONFIG_HOME\nexec git \"$@\"",
            person.display(),
            person.display()
        ),
    );
    let into = pack.fetch_folder();
    parent_made(&into);
    let fetched = with_git_program(
        wrapper,
        fetch_pinned(
            &into,
            &address,
            &commit,
            AddressRule::AlsoFile,
            FETCH_WITHIN,
            BIG,
        ),
    )
    .await;
    assert_eq!(fetched, Ok(()));
    assert_eq!(setup_git(&into, &["rev-parse", "HEAD"]), commit);
    assert!(into.join(".claude-plugin/plugin.json").is_file());
    assert!(!template_of(&into).exists());
}

#[tokio::test]
async fn inherited_git_variables_do_not_reach_the_fetch() {
    // Set once and never removed: a name no other test uses, which git
    // ignores.
    std::env::set_var("GIT_SKILL_PACKS_TEST_93", "inherited");
    let tmp = TempDir::new().unwrap();
    let dump = tmp.path().join("env");
    let git = tmp.path().join("dump-git");
    script(&git, &format!("env > '{}'\nexit 3", dump.display()));
    let into = tmp.path().join("packs/.fetch-1");
    parent_made(&into);
    let commit = "a".repeat(40);
    let refused = with_git_program(
        git.clone(),
        fetch_pinned(
            &into,
            "file:///path/to/shop-pack",
            &commit,
            AddressRule::HttpsOnly,
            FETCH_WITHIN,
            BIG,
        ),
    )
    .await;
    assert_eq!(refused, Err(PinnedError::Refused(ADDRESS_REFUSED)));
    assert!(!dump.exists());

    let failed = with_git_program(
        git,
        fetch_pinned(
            &into,
            "https://git.example/shop/shop-pack.git",
            &commit,
            AddressRule::HttpsOnly,
            FETCH_WITHIN,
            BIG,
        ),
    )
    .await;
    assert_eq!(failed, Err(PinnedError::Git { code: Some(3) }));
    assert!(!into.exists() && !template_of(&into).exists());
    let env = std::fs::read_to_string(&dump).unwrap();
    let lines: Vec<&str> = env.lines().collect();
    assert!(lines.contains(&"GIT_CONFIG_GLOBAL=/dev/null"), "{env}");
    assert!(lines.contains(&"GIT_CONFIG_NOSYSTEM=1"), "{env}");
    assert!(lines.contains(&"GIT_TERMINAL_PROMPT=0"), "{env}");
    assert!(!env.contains("GIT_SKILL_PACKS_TEST_93"), "{env}");
    // git's home is the fetch's empty template folder, not the person's: no
    // `~/.netrc` login, attributes or ignore file of theirs is read.
    let home = template_of(&into);
    let home = home.to_str().unwrap();
    assert!(lines.contains(&format!("HOME={home}").as_str()), "{env}");
    assert!(
        lines.contains(&format!("XDG_CONFIG_HOME={home}").as_str()),
        "{env}"
    );

    // The variables that would change what is fetched or how, as if
    // inherited: each is removed.
    let mut cmd = isolated_command(tmp.path(), &["version"]);
    let inherited = [
        "GIT_ALLOW_PROTOCOL",
        "GIT_TRACE",
        "GIT_SSL_NO_VERIFY",
        "GIT_DIR",
    ];
    for name in inherited {
        cmd.env(name, "1");
    }
    remove_inherited(
        &mut cmd,
        inherited
            .iter()
            .chain(&KERNEL_SETS)
            .map(|name| OsString::from(*name)),
    );
    let envs: std::collections::HashMap<_, _> = cmd.as_std().get_envs().collect();
    for name in inherited {
        assert_eq!(envs.get(std::ffi::OsStr::new(name)), Some(&None), "{name}");
    }
    for name in KERNEL_SETS {
        assert!(
            matches!(envs.get(std::ffi::OsStr::new(name)), Some(Some(_))),
            "{name} is the kernel's own"
        );
    }
}

#[tokio::test]
async fn remote_tags_runs_in_its_scratch_folder_under_a_ceiling() {
    let tmp = TempDir::new().unwrap();
    let scratch = tmp.path().join("skill-packs/.fetch-2-tags");
    std::fs::create_dir_all(&scratch).unwrap();
    let dump = tmp.path().join("seen");
    let git = tmp.path().join("dump-git");
    script(
        &git,
        &format!(
            "pwd -P > '{d}'\necho \"ceiling=$GIT_CEILING_DIRECTORIES\" >> '{d}'\n\
             echo \"home=$HOME xdg=$XDG_CONFIG_HOME\" >> '{d}'\n\
             echo \"args=$*\" >> '{d}'\nexit 0",
            d = dump.display()
        ),
    );
    let tags = with_git_program(
        git,
        remote_tags(
            &scratch,
            "https://git.example/shop/shop-pack.git",
            AddressRule::HttpsOnly,
            TAGS_WITHIN,
        ),
    )
    .await;
    assert_eq!(tags, Ok(Vec::new()));
    let seen = std::fs::read_to_string(&dump).unwrap();
    let lines: Vec<&str> = seen.lines().collect();
    let canonical = std::fs::canonicalize(&scratch).unwrap();
    assert_eq!(lines[0], canonical.to_str().unwrap());
    assert_eq!(
        lines[1],
        format!("ceiling={}", scratch.parent().unwrap().display())
    );
    assert_eq!(
        lines[2],
        format!("home={0} xdg={0}", scratch.display()),
        "git's home is the scratch folder"
    );
    assert!(
        lines[3].contains("-c http.followRedirects=false"),
        "{}",
        lines[3]
    );
}

#[tokio::test]
async fn refuses_a_bad_address_or_commit_before_git_runs() {
    let tmp = TempDir::new().unwrap();
    let marker = tmp.path().join("git-ran");
    let git = tmp.path().join("marking-git");
    script(&git, &format!("touch '{}'\nexit 0", marker.display()));
    let into = tmp.path().join("packs/.fetch-1");
    parent_made(&into);
    let good = "https://git.example/shop/shop-pack.git";
    let commit = "a".repeat(40);
    with_git_program(git, async {
        for bad in ["-uhttps://x", "ssh://git.example/shop", "https://u@h/a"] {
            assert_eq!(
                fetch_pinned(
                    &into,
                    bad,
                    &commit,
                    AddressRule::HttpsOnly,
                    FETCH_WITHIN,
                    BIG
                )
                .await,
                Err(PinnedError::Refused(ADDRESS_REFUSED)),
                "{bad}"
            );
            assert_eq!(
                remote_tags(tmp.path(), bad, AddressRule::HttpsOnly, TAGS_WITHIN).await,
                Err(PinnedError::Refused(ADDRESS_REFUSED)),
                "{bad}"
            );
        }
        for bad in ["A".repeat(40), "a".repeat(39), "--upload-pack=x".to_owned()] {
            assert_eq!(
                fetch_pinned(&into, good, &bad, AddressRule::HttpsOnly, FETCH_WITHIN, BIG).await,
                Err(PinnedError::Refused(NOT_A_COMMIT))
            );
        }
        std::fs::create_dir_all(&into).unwrap();
        assert!(matches!(
            fetch_pinned(
                &into,
                good,
                &commit,
                AddressRule::HttpsOnly,
                FETCH_WITHIN,
                BIG
            )
            .await,
            Err(PinnedError::Refused(_))
        ));
    })
    .await;
    assert!(!marker.exists(), "git ran");
}

#[tokio::test]
async fn a_commit_the_remote_does_not_have_is_a_git_failure_and_leaves_no_folder() {
    let pack = Pack::new();
    pack.commit("first");
    let address = pack.publish();
    let into = pack.fetch_folder();
    parent_made(&into);
    let fetched = fetch_pinned(
        &into,
        &address,
        &"b".repeat(40),
        AddressRule::AlsoFile,
        FETCH_WITHIN,
        BIG,
    )
    .await;
    assert!(
        matches!(fetched, Err(PinnedError::Git { .. })),
        "{fetched:?}"
    );
    assert!(!into.exists());
    assert!(!template_of(&into).exists());
}

#[tokio::test]
async fn an_address_git_may_not_use_is_a_git_failure() {
    // The rule is git's too: a file:// address fetched under the https-only
    // rule's configuration fails even if the check were passed by.
    let pack = Pack::new();
    let commit = pack.commit("first");
    let address = pack.publish();
    let into = pack.fetch_folder();
    parent_made(&into);
    std::fs::create_dir_all(&into).unwrap();
    setup_git(&into, &["init", "-q"]);
    let fetch = ["fetch", "--quiet", "--depth", "1", "--", &address, &commit];
    let refused = run_pinned(
        pinned_command(&into, &into, &fetch, AddressRule::HttpsOnly),
        Instant::now() + FETCH_WITHIN,
    )
    .await;
    let refused = refused.err();
    assert!(
        matches!(refused, Some(PinnedError::Git { .. })),
        "{refused:?}"
    );
    let allowed = run_pinned(
        pinned_command(&into, &into, &fetch, AddressRule::AlsoFile),
        Instant::now() + FETCH_WITHIN,
    )
    .await;
    assert!(allowed.is_ok());
}

#[tokio::test]
async fn a_pack_holding_a_link_is_refused_before_checkout() {
    let pack = Pack::new();
    std::fs::create_dir_all(pack.work.join("skills")).unwrap();
    std::os::unix::fs::symlink("/tmp", pack.work.join("skills/x")).unwrap();
    let commit = pack.commit("with a link");
    let address = pack.publish();
    let into = pack.fetch_folder();
    parent_made(&into);
    let fetched = fetch_pinned(
        &into,
        &address,
        &commit,
        AddressRule::AlsoFile,
        FETCH_WITHIN,
        BIG,
    )
    .await;
    assert_eq!(fetched, Err(PinnedError::HoldsLink));
    assert!(!into.exists());
}

#[tokio::test]
async fn a_head_that_is_not_the_commit_is_not_that_commit() {
    let pack = Pack::new();
    let commit = pack.commit("first");
    let address = pack.publish();
    let git = pack.tmp.path().join("lying-git");
    script(
        &git,
        &format!(
            "for a in \"$@\"; do [ \"$a\" = rev-parse ] && {{ echo {}; exit 0; }}; done\nexec git \"$@\"",
            "c".repeat(40)
        ),
    );
    let into = pack.fetch_folder();
    parent_made(&into);
    let fetched = with_git_program(
        git,
        fetch_pinned(
            &into,
            &address,
            &commit,
            AddressRule::AlsoFile,
            FETCH_WITHIN,
            BIG,
        ),
    )
    .await;
    assert_eq!(fetched, Err(PinnedError::NotThatCommit));
    assert!(!into.exists());
}

#[tokio::test]
async fn remote_tags_are_peeled_newest_first_and_only_what_a_pin_takes() {
    let pack = Pack::new();
    let first = pack.commit("first");
    setup_git(&pack.work, &["tag", "-a", "-m", "annotated", "v1.2.0"]);
    std::fs::write(pack.work.join("README.txt"), "more\n").unwrap();
    let second = pack.commit("second");
    for tag in ["v1.10.0", "1.9.0", "nightly", "release/1.0"] {
        setup_git(&pack.work, &["tag", tag]);
    }
    let address = pack.publish();
    let scratch = pack.tmp.path().join("packs/.fetch-2-tags");
    std::fs::create_dir_all(&scratch).unwrap();
    let tags = remote_tags(&scratch, &address, AddressRule::AlsoFile, TAGS_WITHIN)
        .await
        .unwrap();
    let names: Vec<&str> = tags.iter().map(|t| t.tag.as_str()).collect();
    assert_eq!(names, ["v1.10.0", "1.9.0", "v1.2.0", "nightly"]);
    assert_eq!(tags[2].commit, first);
    assert_eq!(tags[0].commit, second);
}

#[test]
fn a_tag_a_pin_cannot_take_is_dropped_and_versions_sort_by_number() {
    let long = "d".repeat(64);
    let short = "e".repeat(40);
    let listing = format!(
        "{long}\trefs/tags/v9.0.0\n{short}\trefs/tags/v2.0.0-rc.1\n{short}\trefs/tags/v2.0.0\n\
         {short}\trefs/heads/main\n{short}\trefs/tags/-x\n"
    );
    let names: Vec<String> = tags_of(&listing).into_iter().map(|t| t.tag).collect();
    assert_eq!(names, ["v2.0.0", "v2.0.0-rc.1"]);
}

#[test]
fn a_listing_with_a_link_or_a_submodule_holds_a_link_and_sizes_add_up() {
    assert_eq!(
        tree_bytes(b"100644 blob abc     12\ta\x00120000 blob def      3\tb\x00"),
        Err(PinnedError::HoldsLink)
    );
    assert_eq!(
        tree_bytes(b"160000 commit abc       -\tsub\x00"),
        Err(PinnedError::HoldsLink)
    );
    assert_eq!(
        tree_bytes(b"100644 blob abc     12\ta\x00100755 blob def    300\tb\x00"),
        Ok(312)
    );
}

#[test]
fn a_listing_of_too_many_files_or_cut_at_its_limit_holds_too_many_files() {
    let entry = b"100644 blob abc      0\tf\x00";
    let at_most = entry.repeat(FILES_MAX);
    assert_eq!(tree_bytes(&at_most), Ok(0));
    let one_more = entry.repeat(FILES_MAX + 1);
    assert_eq!(tree_bytes(&one_more), Err(PinnedError::TooManyFiles));
    let cut = vec![b'x'; usize::try_from(OUTPUT_MAX).unwrap()];
    assert_eq!(tree_bytes(&cut), Err(PinnedError::TooManyFiles));
}

#[tokio::test]
async fn a_tree_larger_than_the_limit_is_refused_before_checkout() {
    let pack = Pack::new();
    // Compressed, the fetch stays far under the limit; checked out, the file is over it.
    std::fs::write(pack.work.join("big.bin"), vec![7_u8; 1024 * 1024]).unwrap();
    let commit = pack.commit("big");
    let address = pack.publish();
    let log = pack.tmp.path().join("checkouts");
    let git = pack.tmp.path().join("noting-git");
    script(
        &git,
        &format!(
            "for a in \"$@\"; do [ \"$a\" = checkout ] && echo checkout >> '{}'; done\nexec git \"$@\"",
            log.display()
        ),
    );
    let into = pack.fetch_folder();
    parent_made(&into);
    let fetched = with_git_program(
        git,
        fetch_pinned(
            &into,
            &address,
            &commit,
            AddressRule::AlsoFile,
            FETCH_WITHIN,
            512 * 1024,
        ),
    )
    .await;
    assert_eq!(fetched, Err(PinnedError::TooLarge));
    assert!(!log.exists(), "git checked the commit out");
    assert!(!into.exists());
}

#[tokio::test]
async fn the_pack_s_attributes_never_make_a_file_larger_than_its_blob() {
    let pack = Pack::new();
    std::fs::write(
        pack.work.join(".gitattributes"),
        "*.txt text eol=crlf ident\n",
    )
    .unwrap();
    let text = format!("$Id$\n{}", "a\n".repeat(1000));
    std::fs::write(pack.work.join("lines.txt"), &text).unwrap();
    let commit = pack.commit("lines");
    let address = pack.publish();
    let into = pack.fetch_folder();
    parent_made(&into);
    let fetched = fetch_pinned(
        &into,
        &address,
        &commit,
        AddressRule::AlsoFile,
        FETCH_WITHIN,
        BIG,
    )
    .await;
    assert_eq!(fetched, Ok(()));
    let written = std::fs::read(into.join("lines.txt")).unwrap();
    assert_eq!(written, text.as_bytes(), "the checkout converted the file");
}

#[tokio::test]
async fn a_fetch_that_receives_more_than_the_limit_is_stopped() {
    let pack = Pack::new();
    let commit = pack.commit("first");
    let address = pack.publish();
    // For a fetch, a stand-in that writes 1 MiB where it runs and then waits.
    let git = pack.tmp.path().join("flooding-git");
    script(
        &git,
        "for a in \"$@\"; do\n  if [ \"$a\" = fetch ]; then head -c 1048576 /dev/zero > flood; sleep 30; exit 0; fi\n\
         done\nexec git \"$@\"",
    );
    let into = pack.fetch_folder();
    parent_made(&into);
    // Without the measuring, the stand-in would sleep 30 s and exit 0, and the fetch would then
    // fail as `Git` (nothing was fetched): only the measuring stops it at once as `TooLarge`.
    let fetched = with_git_program(
        git,
        fetch_pinned(
            &into,
            &address,
            &commit,
            AddressRule::AlsoFile,
            Duration::from_secs(60),
            64 * 1024,
        ),
    )
    .await;
    assert_eq!(fetched, Err(PinnedError::TooLarge));
    assert!(!into.exists());
}

#[test]
fn folders_count_with_files_and_cost_bytes_and_paths_are_bounded() {
    // Two files in `a/b`: the folders `a` and `a/b` count and cost.
    assert_eq!(
        tree_bytes(b"100644 blob abc      1\ta/b/x\x00100644 blob abc      2\ta/b/y\x00"),
        Ok(3 + 2 * FOLDER_COST)
    );
    // One file in each of many folders: files and folders together pass the cap.
    let mut many = Vec::new();
    for n in 0..FILES_MAX / 2 {
        many.extend_from_slice(format!("100644 blob abc      0\td{n}/f\x00").as_bytes());
    }
    assert_eq!(tree_bytes(&many), Ok(FOLDER_COST * (FILES_MAX as u64 / 2)));
    many.extend_from_slice(b"100644 blob abc      0\tlast/f\x00");
    assert_eq!(tree_bytes(&many), Err(PinnedError::TooManyFiles));
    // The deepest and the longest path taken, and one part or one byte more.
    let deep = |parts: usize| vec!["d"; parts].join("/");
    let listing = |path: &str| format!("100644 blob abc      0\t{path}\x00").into_bytes();
    assert!(tree_bytes(&listing(&deep(PATH_PARTS_MAX))).is_ok());
    assert_eq!(
        tree_bytes(&listing(&deep(PATH_PARTS_MAX + 1))),
        Err(PinnedError::PathTooLong)
    );
    let long = |bytes: usize| "x".repeat(bytes);
    assert!(tree_bytes(&listing(&long(PATH_BYTES_MAX))).is_ok());
    assert_eq!(
        tree_bytes(&listing(&long(PATH_BYTES_MAX + 1))),
        Err(PinnedError::PathTooLong)
    );
}

#[test]
fn each_folder_costs_bytes_to_the_watcher() {
    let tmp = TempDir::new().unwrap();
    for name in ["a", "a/b", "c"] {
        std::fs::create_dir(tmp.path().join(name)).unwrap();
    }
    std::fs::write(tmp.path().join("a/b/f"), "12345").unwrap();
    assert_eq!(folder_bytes(tmp.path()), 3 * FOLDER_COST + 5);
}

/// Fetches `commit` of `pack` with a git that notes each checkout, and
/// answers the result and whether git checked anything out.
async fn fetch_noting_checkouts(pack: &Pack, commit: &str) -> (Result<(), PinnedError>, bool) {
    let address = pack.publish();
    let log = pack.tmp.path().join("checkouts");
    let git = pack.tmp.path().join("noting-git");
    script(
        &git,
        &format!(
            "for a in \"$@\"; do [ \"$a\" = checkout ] && echo checkout >> '{}'; done\nexec git \"$@\"",
            log.display()
        ),
    );
    let into = pack.fetch_folder();
    parent_made(&into);
    let fetched = with_git_program(
        git,
        fetch_pinned(
            &into,
            &address,
            commit,
            AddressRule::AlsoFile,
            FETCH_WITHIN,
            BIG,
        ),
    )
    .await;
    assert!(!into.exists(), "the refused fetch left its folder");
    assert!(!template_of(&into).exists());
    (fetched, log.exists())
}

#[tokio::test]
async fn a_path_too_deep_is_refused_before_checkout() {
    let pack = Pack::new();
    let deep = format!("{}/f", vec!["d"; PATH_PARTS_MAX].join("/"));
    let commit = pack.commit_paths(&[deep]);
    let (fetched, checked_out) = fetch_noting_checkouts(&pack, &commit).await;
    assert_eq!(fetched, Err(PinnedError::PathTooLong));
    assert!(!checked_out, "git checked the commit out");
}

#[tokio::test]
async fn a_path_too_long_is_refused_before_checkout() {
    let pack = Pack::new();
    let long = vec!["x".repeat(250); 5].join("/");
    assert!(long.len() > PATH_BYTES_MAX);
    let commit = pack.commit_paths(&[long]);
    let (fetched, checked_out) = fetch_noting_checkouts(&pack, &commit).await;
    assert_eq!(fetched, Err(PinnedError::PathTooLong));
    assert!(!checked_out, "git checked the commit out");
}

#[tokio::test]
async fn many_folders_are_refused_before_checkout() {
    let pack = Pack::new();
    let paths: Vec<String> = (0..=FILES_MAX / 2).map(|n| format!("d{n}/f")).collect();
    let commit = pack.commit_paths(&paths);
    let (fetched, checked_out) = fetch_noting_checkouts(&pack, &commit).await;
    assert_eq!(fetched, Err(PinnedError::TooManyFiles));
    assert!(!checked_out, "git checked the commit out");
}
