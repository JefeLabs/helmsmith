mod common;

use common::*;
use helmsmith_kernel::test_log::Log;
use helmsmith_protocol::flow::FlowPlace;

#[tokio::test]
async fn fetch_brings_origin_s_flows() {
    isolate_git_config();
    let meta = Meta::with_origin().await;
    push_from_another_clone(&meta, "flows/a.flow.json", &pretty(&demo("a")));
    let list = meta.service().fetch().await.unwrap();
    assert_eq!(
        places(&list),
        [(
            "a".into(),
            FlowPlace::MainFetched,
            None,
            meta.tip("refs/remotes/origin/main")
        )]
    );
}

#[tokio::test]
async fn fetch_without_origin_is_refused() {
    isolate_git_config();
    let e = Meta::new().await.service().fetch().await.unwrap_err();
    assert_eq!(
        (e.code(), e.status().as_u16(), e.to_string().as_str()),
        ("no_remote", 409, "META has no remote named origin.")
    );
    let home = tempfile::tempdir().unwrap();
    let e = service_without_meta(home.path())
        .await
        .fetch()
        .await
        .unwrap_err();
    assert_eq!(
        (e.code(), e.to_string().as_str()),
        (
            "no_remote",
            "Flows are kept on this runtime only, so there is nothing to fetch."
        )
    );
}

#[tokio::test]
async fn a_failed_fetch_answers_no_secret_and_no_path() {
    isolate_git_config();
    let meta = Meta::new().await;
    let missing = meta.dir.path().join("missing.git");
    scratch_git(&meta.root, &["remote", "add", "origin", "placeholder"]);
    for origin in [
        "https://flow-user:tok-5ecret-in-url@127.0.0.1:9/shop-meta.git",
        missing.to_str().unwrap(),
    ] {
        scratch_git(&meta.root, &["remote", "set-url", "origin", origin]);
        let (log, _capturing) = Log::capture();
        let e = meta.service().fetch().await.unwrap_err();
        assert_eq!((e.code(), e.status().as_u16()), ("fetch_failed", 502));
        let text = e.to_string();
        assert!(
            text.starts_with("git could not fetch from origin: "),
            "{text}"
        );
        let home = std::env::var("HOME").unwrap();
        let kept_out = [
            "tok-5ecret-in-url",
            "flow-user",
            meta.dir.path().to_str().unwrap(),
            home.as_str(),
        ];
        assert!(kept_out.iter().all(|s| !text.contains(s)), "{text}");
        let lines = floored(log.lines("fetch"));
        assert!(
            lines
                .iter()
                .all(|l| kept_out.iter().all(|s| !l.contains(s))),
            "{lines:?}"
        );
    }
}

#[tokio::test]
async fn fetch_never_moves_a_local_branch() {
    // A person's refspec that maps into refs/heads/*.
    isolate_git_config();
    let meta = Meta::with_origin().await;
    meta.commit(
        "flows/a",
        &[("flows/a.flow.json", Some(&pretty(&demo("a"))))],
        "flows: save a",
    );
    scratch_git(&meta.root, &["push", "-q", "origin", "flows/a"]);
    scratch_git(
        &meta.root,
        &[
            "config",
            "--replace-all",
            "remote.origin.fetch",
            "+refs/heads/*:refs/heads/up/*",
        ],
    );
    push_from_another_clone(&meta, "flows/c.flow.json", &pretty(&demo("c")));
    let heads = scratch_git(&meta.root, &["for-each-ref", "refs/heads/"]);
    meta.service().fetch().await.unwrap();
    assert_eq!(
        scratch_git(&meta.root, &["for-each-ref", "refs/heads/"]),
        heads
    );
    assert_eq!(
        meta.tip("refs/remotes/origin/main"),
        scratch_git(meta.origin.as_ref().unwrap(), &["rev-parse", "main"])
    );
}
