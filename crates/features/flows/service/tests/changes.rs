mod common;

use common::*;
use helmsmith_protocol::flow::{FlowPlace, FlowsKept};

#[tokio::test]
async fn a_save_and_a_delete_each_publish_one() {
    isolate_git_config();
    let meta = Meta::new().await;
    let flows = meta.service();
    assert_eq!(published(&meta.bus, flows.list()).await.0, 0); // the first read
    let (count, saved) = published(&meta.bus, flows.save(&id("a"), demo("a"), None)).await;
    assert_eq!(count, 1);
    assert_eq!(published(&meta.bus, flows.list()).await.0, 0);
    assert_eq!(
        published(
            &meta.bus,
            flows.delete(&id("a"), Some(&saved.unwrap().revision))
        )
        .await
        .0,
        1
    );
    assert_eq!(published(&meta.bus, flows.list()).await.0, 0);
}

#[tokio::test]
async fn a_read_publishes_once_when_a_ref_moved_outside_helmsmith() {
    isolate_git_config();
    let meta = Meta::with_origin().await;
    let flows = meta.service();
    assert_eq!(published(&meta.bus, flows.list()).await.0, 0);
    meta.commit(
        "main",
        &[("flows/a.flow.json", Some(&pretty(&demo("a"))))],
        "by hand",
    );
    assert_eq!(published(&meta.bus, flows.list()).await.0, 1);
    assert_eq!(published(&meta.bus, flows.list()).await.0, 0);
    meta.commit(
        "flows/b",
        &[("flows/b.flow.json", Some(&pretty(&demo("b"))))],
        "by hand",
    );
    assert_eq!(published(&meta.bus, flows.get(&id("b"))).await.0, 1);
    push_from_another_clone(&meta, "flows/c.flow.json", &pretty(&demo("c")));
    assert_eq!(published(&meta.bus, flows.fetch()).await.0, 1);
}

#[tokio::test]
async fn a_pull_publishes_once_though_d_s_commit_is_the_same() {
    // The person pulls: local main fast-forwards to origin/main's commit. D's commit is the same, but D
    // moves from origin/main to main, and every flow's `where` changes from main_fetched to main.
    // A Seen that held only D's commit and origin/main's would publish nothing here.
    isolate_git_config();
    let meta = Meta::with_origin().await;
    let flows = meta.service();
    push_from_another_clone(&meta, "flows/c.flow.json", &pretty(&demo("c")));
    flows.fetch().await.unwrap();
    assert_eq!(published(&meta.bus, flows.list()).await.0, 0);
    assert_eq!(
        flows.list().await.unwrap().flows[0].place,
        FlowPlace::MainFetched
    );
    let fetched = meta.tip("refs/remotes/origin/main");
    scratch_git(&meta.root, &["update-ref", "refs/heads/main", &fetched]);
    assert_eq!(published(&meta.bus, flows.get(&id("c"))).await.0, 1); // a get reads the whole state
    assert_eq!(published(&meta.bus, flows.list()).await.0, 0); // and records it whole
    assert_eq!(flows.list().await.unwrap().flows[0].place, FlowPlace::Main);
}

#[tokio::test]
async fn a_runtime_file_changed_by_hand_publishes_on_the_next_read() {
    isolate_git_config();
    let home = tempfile::tempdir().unwrap();
    let (flows, bus) = service_without_meta_and_bus(home.path()).await;
    flows.save(&id("a"), demo("a"), None).await.unwrap();
    assert_eq!(published(&bus, flows.list()).await.0, 0);
    std::fs::write(
        home.path().join("flows/a.flow.json"),
        pretty(&agent_flow("a", "agy-cli")),
    )
    .unwrap();
    assert_eq!(published(&bus, flows.list()).await.0, 1);
}

#[tokio::test]
async fn naming_meta_publishes_on_the_next_read() {
    isolate_git_config();
    let meta = Meta::new().await;
    meta.unname().await; // feedback's setting cleared, and a second repository added, so none is implied
    let flows = meta.service();
    assert_eq!(flows.list().await.unwrap().kept, FlowsKept::Runtime);
    meta.name().await;
    assert_eq!(published(&meta.bus, flows.list()).await.0, 1);
}
