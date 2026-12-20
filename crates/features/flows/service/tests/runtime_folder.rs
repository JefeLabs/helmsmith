mod common;

use common::*;
use helmsmith_flows_service::FlowsError;
use helmsmith_protocol::flow::{FlowPlace, FlowsKept};
use serde_json::json;

#[tokio::test]
async fn without_meta_flows_are_files_in_the_runtime_folder() {
    isolate_git_config();
    let home = tempfile::tempdir().unwrap();
    let flows = service_without_meta(home.path()).await;
    let record = flows.save(&id("a"), demo("a"), None).await.unwrap();
    let file = home.path().join("flows/a.flow.json");
    let bytes = std::fs::read(&file).unwrap();
    assert_eq!(bytes, pretty(&demo("a")).into_bytes());
    assert_eq!(
        (mode(&file), mode(&home.path().join("flows"))),
        (0o600, 0o700)
    );
    assert_eq!(
        (record.place, record.branch, record.revision.clone()),
        (FlowPlace::Runtime, None, runtime_rev(&bytes))
    );
    let list = flows.list().await.unwrap();
    assert_eq!(
        (list.kept, ids(&list)),
        (FlowsKept::Runtime, vec!["a".to_owned()])
    );
    assert_eq!(list.flows[0].revision, record.revision);
}

#[tokio::test]
async fn a_runtime_save_compares_its_revision() {
    isolate_git_config();
    let home = tempfile::tempdir().unwrap();
    let flows = service_without_meta(home.path()).await;
    let first = flows
        .save(&id("a"), demo("a"), None)
        .await
        .unwrap()
        .revision;
    let mut changed = demo("a");
    changed["description"] = json!("Changed.");
    let second = flows
        .save(&id("a"), changed.clone(), Some(&first))
        .await
        .unwrap()
        .revision;
    let e = flows
        .save(&id("a"), demo("a"), Some(&first))
        .await
        .unwrap_err();
    assert_eq!(e.code(), "flow_changed");
    assert_eq!(
        std::fs::read(home.path().join("flows/a.flow.json")).unwrap(),
        pretty(&changed).into_bytes()
    );
    assert_eq!(
        flows
            .save(&id("a"), demo("a"), None)
            .await
            .unwrap_err()
            .code(),
        "flow_changed"
    );
    assert_eq!(
        flows
            .delete(&id("a"), Some(&first))
            .await
            .unwrap_err()
            .code(),
        "flow_changed"
    );
    flows.delete(&id("a"), Some(&second)).await.unwrap();
    assert!(!home.path().join("flows/a.flow.json").exists());
    assert!(matches!(
        flows.delete(&id("a"), Some(&second)).await,
        Err(FlowsError::FlowNotFound(_))
    ));
}

#[tokio::test]
async fn a_link_in_the_runtime_folder_is_never_followed() {
    isolate_git_config();
    let home = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("flows")).unwrap();
    std::fs::write(outside.path().join("l.flow.json"), pretty(&demo("l"))).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("l.flow.json"),
        home.path().join("flows/l.flow.json"),
    )
    .unwrap();
    std::fs::write(
        home.path().join("flows/big.flow.json"),
        "x".repeat(600 * 1024),
    )
    .unwrap();
    std::fs::write(
        home.path().join("flows/Bad_Name.flow.json"),
        pretty(&demo("a")),
    )
    .unwrap();
    let list = service_without_meta(home.path())
        .await
        .list()
        .await
        .unwrap();
    assert!(list.flows.is_empty());
    assert_eq!(
        unreadable(&list),
        [
            (
                "Bad_Name.flow.json (this runtime)".to_owned(),
                ID_SENTENCE.to_owned()
            ),
            (
                "big.flow.json (this runtime)".into(),
                "The file is larger than 512 KB.".into()
            ),
            ("l.flow.json (this runtime)".into(), "Not a file.".into()),
        ]
    );
}

#[tokio::test]
async fn a_flows_folder_that_is_a_link_is_never_followed() {
    // Not read, written or removed through, with META or without.
    isolate_git_config();
    let outside = tempfile::tempdir().unwrap();
    let target = outside.path().join("a.flow.json");
    let bytes = pretty(&demo("a"));
    std::fs::write(&target, &bytes).unwrap();
    let rev = runtime_rev(bytes.as_bytes());
    let without = tempfile::tempdir().unwrap();
    let meta = Meta::new().await;
    for (home, flows) in [
        (
            without.path().to_owned(),
            service_without_meta(without.path()).await,
        ),
        (meta.home.path().to_owned(), meta.service()),
    ] {
        std::os::unix::fs::symlink(outside.path(), home.join("flows")).unwrap();
        assert!(flows.list().await.unwrap().flows.is_empty());
        assert_eq!(
            flows.get(&id("a")).await.unwrap_err().code(),
            "flow_not_found"
        );
        assert_eq!(
            flows.delete(&id("a"), Some(&rev)).await.unwrap_err().code(),
            "flow_not_found"
        );
        assert_eq!(std::fs::read_to_string(&target).unwrap(), bytes);
    }
    assert_eq!(
        scratch_git(&meta.root, &["branch", "--list", "flows/*"]),
        ""
    );
}

#[tokio::test]
async fn once_meta_is_named_runtime_flows_stay_where_they_are() {
    isolate_git_config();
    let meta = Meta::new().await;
    let folder = meta.home.path().join("flows");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("r.flow.json"), pretty(&demo("r"))).unwrap();
    std::fs::write(folder.join("k.flow.json"), pretty(&demo("k"))).unwrap();
    meta.commit(
        "main",
        &[
            ("flows/m.flow.json", Some(&pretty(&demo("m")))),
            ("flows/r.flow.json", Some(&pretty(&demo("r")))),
        ],
        "m and r",
    );
    let flows = meta.service();
    let list = flows.list().await.unwrap();
    let main = meta.tip("refs/heads/main");
    assert_eq!(
        places(&list),
        [
            (
                "k".into(),
                FlowPlace::Runtime,
                None,
                runtime_rev(pretty(&demo("k")).as_bytes())
            ),
            ("m".into(), FlowPlace::Main, None, main.clone()),
            ("r".into(), FlowPlace::Main, None, main)
        ]
    );
    assert_eq!(
        unreadable(&list),
        [(
            "r.flow.json (this runtime)".into(),
            "A flow of this id is kept in META too, and META's is used.".into()
        )]
    );
    let k = list.flows[0].revision.clone();
    let mut changed = demo("k");
    changed["description"] = json!("Still here.");
    assert_eq!(
        flows
            .save(&id("k"), changed.clone(), Some(&k))
            .await
            .unwrap()
            .place,
        FlowPlace::Runtime
    );
    assert_eq!(
        std::fs::read(folder.join("k.flow.json")).unwrap(),
        pretty(&changed).into_bytes()
    );
    assert_eq!(
        scratch_git(&meta.root, &["branch", "--list", "flows/k"]),
        ""
    );
    assert_eq!(
        flows.save(&id("n"), demo("n"), None).await.unwrap().place,
        FlowPlace::Branch
    );
    assert!(!folder.join("n.flow.json").exists());
}

#[tokio::test]
async fn with_meta_unreadable_the_runtime_folder_is_still_listed() {
    // Nothing is hidden silently: the folder's flows are listed beside the line.
    isolate_git_config();
    let meta = Meta::new().await;
    let folder = meta.home.path().join("flows");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("r.flow.json"), pretty(&demo("r"))).unwrap();
    std::fs::rename(meta.root.join(".git"), meta.dir.path().join("moved.git")).unwrap();
    let list = meta.service().list().await.unwrap();
    assert_eq!(list.kept, FlowsKept::Meta);
    assert_eq!(
        places(&list),
        [(
            "r".into(),
            FlowPlace::Runtime,
            None,
            runtime_rev(pretty(&demo("r")).as_bytes())
        )]
    );
    assert_eq!(unreadable(&list), [("META".into(), META_UNREADABLE.into())]);
}

#[tokio::test]
async fn a_runtime_flow_this_build_does_not_understand_is_never_changed() {
    // The folder follows the same rules: read-only stays, not valid needs a replace.
    isolate_git_config();
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("flows")).unwrap();
    let mut newer = demo("a");
    newer["retries"] = json!(3);
    let mut typed = demo("b");
    typed["description"] = json!(7);
    std::fs::write(home.path().join("flows/a.flow.json"), pretty(&newer)).unwrap();
    std::fs::write(home.path().join("flows/b.flow.json"), pretty(&typed)).unwrap();
    let flows = service_without_meta(home.path()).await;
    let list = flows.list().await.unwrap();
    assert_eq!(
        list.flows
            .iter()
            .map(|f| (f.valid, f.read_only))
            .collect::<Vec<_>>(),
        [(false, true), (false, false)]
    );
    let (a, b) = (
        list.flows[0].revision.clone(),
        list.flows[1].revision.clone(),
    );
    for e in [
        flows.save(&id("a"), demo("a"), Some(&a)).await.unwrap_err(),
        flows
            .save_replacing(&id("a"), demo("a"), Some(&a))
            .await
            .unwrap_err(),
        flows.delete(&id("a"), Some(&a)).await.unwrap_err(),
    ] {
        assert_eq!(e.code(), "flow_made_by_newer_helmsmith");
    }
    assert_eq!(
        std::fs::read(home.path().join("flows/a.flow.json")).unwrap(),
        pretty(&newer).into_bytes()
    );
    assert_eq!(
        flows
            .save(&id("b"), demo("b"), Some(&b))
            .await
            .unwrap_err()
            .code(),
        "flow_replace_needed"
    );
    flows
        .save_replacing(&id("b"), demo("b"), Some(&b))
        .await
        .unwrap();
}
