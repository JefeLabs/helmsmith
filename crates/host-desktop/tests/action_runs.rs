//! The runs of plugins' actions the plugins' feature holds
//! (`ActionRunsModel`): which copy of a run is kept, the order they are held
//! in, where an older page goes on from, the news of a run that ended or
//! whose plan changed, and what a failed read drops. Each step says whether
//! it changed anything held, which is what decides a redraw.

mod common;

use chrono::TimeDelta;
use common::action_runs::{
    approved, at, batch_id, conflict_awaiting, digest, done, failed, local_command, proposed,
    refused, run_id, running, updated,
};
use helmsmith_desktop_app::app::action_runs::{
    ActionRunsAction, ActionRunsModel, NewsKind, RunNews, MAX_NEWS,
};
use helmsmith_protocol::action::ActionRun;
use helmsmith_protocol::ids::ActionRunId;

/// `page` as an older page asked for now: of the listings the model holds.
fn older(model: &ActionRunsModel, page: Vec<ActionRun>) -> ActionRunsAction {
    ActionRunsAction::OlderLoaded {
        epoch: model.epoch(),
        page,
    }
}

fn ids(model: &ActionRunsModel) -> Vec<ActionRunId> {
    model.runs().iter().map(|run| run.id).collect()
}

/// A model after the load at connect: runs 2 and 1 in the newest listing,
/// and run 9, proposed ten hours before, with run 1 among those that await
/// a decision.
fn loaded() -> ActionRunsModel {
    let mut model = ActionRunsModel::default();
    model.apply(ActionRunsAction::Loaded {
        newest: vec![at(proposed(2, "i-2"), 2), at(proposed(1, "i-1"), 1)],
        awaiting: vec![at(proposed(9, "i-9"), -600), at(proposed(1, "i-1"), 1)],
    });
    model
}

#[test]
fn a_connects_listings_replace_what_was_awaiting() {
    let mut model = loaded();
    // A run proposed after the newest listing was read, told by an event.
    model.apply(ActionRunsAction::Upserted(vec![at(proposed(5, "i-5"), 10)]));
    // A run held as awaiting that ended while the app was offline, and a
    // run that ended: neither is in the new listings.
    model.apply(ActionRunsAction::Upserted(vec![at(proposed(7, "i-7"), -1)]));
    let ended = at(done(running(approved(proposed(8, "i-8"))), None), -2);
    model.apply(ActionRunsAction::Upserted(vec![ended.clone()]));
    assert_eq!(model.awaiting(), 5);
    // The next connect: run 9 and run 7 are in neither listing.
    model.apply(ActionRunsAction::Loaded {
        newest: vec![at(proposed(2, "i-2"), 2), at(proposed(1, "i-1"), 1)],
        awaiting: vec![at(proposed(1, "i-1"), 1)],
    });
    assert!(model.run(run_id(9)).is_none());
    assert!(model.run(run_id(7)).is_none());
    // Run 5 is newer than the listing's newest run: it stays, as does a
    // run that is not awaiting.
    assert!(model.run(run_id(5)).is_some());
    assert!(model.run(run_id(8)).is_some());
    assert_eq!(model.awaiting(), 3);
    // Nothing was told of what was dropped.
    assert!(model
        .news()
        .iter()
        .all(|news| news.run != run_id(9) && news.run != run_id(7)));
}

#[test]
fn the_runs_are_kept_newest_first_and_the_later_copy_wins() {
    let mut model = ActionRunsModel::default();
    assert!(!model.known());
    model.apply(ActionRunsAction::Loaded {
        newest: vec![at(proposed(2, "i-2"), 2), at(proposed(1, "i-1"), 1)],
        awaiting: vec![at(proposed(9, "i-9"), -600), at(proposed(1, "i-1"), 1)],
    });
    assert!(model.known());
    assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(9)]);
    assert_eq!(model.awaiting(), 3);
    // The same copy again changes nothing the shell draws.
    let same = model.apply(ActionRunsAction::Upserted(vec![at(proposed(1, "i-1"), 1)]));
    assert!(!same);
    // A later copy replaces the one held; an earlier one after it does not.
    let later = model.apply_event(&updated(approved(at(proposed(1, "i-1"), 1))));
    assert!(later);
    assert!(!model.run(run_id(1)).unwrap().awaits_decision);
    assert_eq!(model.awaiting(), 2);
    let earlier = model.apply(ActionRunsAction::Upserted(vec![at(proposed(1, "i-1"), 1)]));
    assert!(!model.run(run_id(1)).unwrap().awaits_decision);
    assert!(!earlier);
    // Runs proposed at the same time are held by their ids, the later first.
    model.apply(ActionRunsAction::Upserted(vec![
        at(proposed(4, "i-4"), 1),
        at(proposed(0, "i-0"), 1),
    ]));
    assert_eq!(
        ids(&model),
        [run_id(2), run_id(4), run_id(1), run_id(0), run_id(9)]
    );
}

#[test]
fn what_was_typed_is_not_kept() {
    let mut read = proposed(1, "i-1");
    read.inputs = Some(serde_json::json!({"body": "s3cr3t-action-value"}));
    let mut model = ActionRunsModel::default();
    model.apply(ActionRunsAction::Upserted(vec![read.clone()]));
    assert_eq!(model.run(run_id(1)).unwrap().inputs, None);
    // Nor by any other way in: a listing, an older page, a later copy.
    let mut later = approved(read.clone());
    later.inputs = read.inputs.clone();
    model.apply(ActionRunsAction::Upserted(vec![later]));
    let mut two = proposed(2, "i-2");
    two.inputs = read.inputs.clone();
    let mut three = proposed(3, "i-3");
    three.inputs = read.inputs.clone();
    let mut four = at(proposed(4, "i-4"), -5);
    four.inputs = read.inputs.clone();
    model.apply(ActionRunsAction::Loaded {
        newest: vec![two],
        awaiting: vec![three],
    });
    model.apply(older(&model, vec![four]));
    let runs = model.runs();
    assert_eq!(runs.len(), 4);
    assert!(runs.iter().all(|run| run.inputs.is_none()));
    assert!(!format!("{model:?}").contains("s3cr3t-action-value"));
}

#[test]
fn older_pages_follow_the_newest_listing_not_an_old_run_that_awaits() {
    let mut model = loaded();
    assert_eq!(model.older_before(), Some(run_id(1)));
    assert!(!model.complete());
    model.apply(older(&model, vec![at(proposed(3, "i-3"), -5)]));
    assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(3), run_id(9)]);
    assert_eq!(model.older_before(), Some(run_id(3)));
    assert!(!model.complete());
    let end = model.apply(older(&model, Vec::new()));
    assert!(model.complete());
    assert_eq!(model.older_before(), Some(run_id(3)));
    assert!(end);
    // A second empty page says nothing new.
    let again = model.apply(older(&model, Vec::new()));
    assert!(!again);

    // A load whose newest listing is empty is complete at once, whatever
    // awaits a decision.
    let mut model = ActionRunsModel::default();
    model.apply(ActionRunsAction::Loaded {
        newest: Vec::new(),
        awaiting: vec![at(proposed(9, "i-9"), -600)],
    });
    assert!(model.known());
    assert!(model.complete());
    assert_eq!(model.older_before(), None);
    assert_eq!(ids(&model), [run_id(9)]);
    // The next load's listing has runs again: older pages follow it.
    model.apply(ActionRunsAction::Loaded {
        newest: vec![proposed(1, "i-1")],
        awaiting: Vec::new(),
    });
    assert!(!model.complete());
    assert_eq!(model.older_before(), Some(run_id(1)));
    // Run 9 awaited and is in neither listing: it ended in the meantime.
    assert_eq!(ids(&model), [run_id(1)]);
}

#[test]
fn news_is_told_of_a_held_open_run_that_ends_or_whose_plan_changed() {
    let mut model = ActionRunsModel::default();
    let one = running(approved(proposed(1, "i-1")));
    let two = approved(proposed(2, "i-2"));
    model.apply(ActionRunsAction::Loaded {
        newest: vec![two.clone(), one.clone()],
        awaiting: Vec::new(),
    });
    assert!(model.news().is_empty());
    model.apply_event(&updated(failed(
        one,
        "the service answered 500 to request 1 of 1",
        1,
    )));
    let conflict = conflict_awaiting(two);
    model.apply_event(&updated(conflict.clone()));
    // A run first heard of when it had already ended makes no news.
    model.apply_event(&updated(refused(proposed(3, "i-3"), "the issue is locked")));
    assert_eq!(
        model.news(),
        [
            RunNews {
                serial: 1,
                run: run_id(1),
                kind: NewsKind::Ended
            },
            RunNews {
                serial: 2,
                run: run_id(2),
                kind: NewsKind::PlanChanged
            },
        ]
    );

    // 70 more endings: the last MAX_NEWS are kept, the serial goes on.
    for n in 10..80 {
        let open = running(approved(proposed(n, "i-n")));
        model.apply(ActionRunsAction::Upserted(vec![open.clone()]));
        model.apply_event(&updated(done(open, Some("Commented"))));
    }
    let news = model.news();
    assert_eq!(news.len(), MAX_NEWS);
    assert_eq!(news.last().unwrap().serial, 72);
    assert_eq!(news.first().unwrap().serial, 9);
    assert!(news.windows(2).all(|pair| pair[0].serial < pair[1].serial));
    assert!(news.iter().all(|n| n.kind == NewsKind::Ended));

    // A later copy of the conflict with the plan it held is no news; one
    // with another plan is.
    let mut same_plan = conflict.clone();
    same_plan.updated_at += TimeDelta::seconds(1);
    model.apply_event(&updated(same_plan.clone()));
    assert_eq!(model.news().last().unwrap().serial, 72);
    let mut other_plan = same_plan;
    other_plan.updated_at += TimeDelta::seconds(1);
    other_plan.plan_digest = Some(digest("third"));
    model.apply_event(&updated(other_plan.clone()));
    assert_eq!(
        model.news().last(),
        Some(&RunNews {
            serial: 73,
            run: run_id(2),
            kind: NewsKind::PlanChanged
        })
    );
    // An older copy that had ended is not taken in, and makes no news.
    let mut stale = done(conflict, None);
    stale.updated_at = other_plan.updated_at;
    model.apply_event(&updated(stale));
    assert!(model.run(run_id(2)).unwrap().approvable());
    assert_eq!(model.news().last().unwrap().serial, 73);
}

#[test]
fn an_open_run_is_found_by_its_action_and_record_and_unknown_drops_everything() {
    let mut model = ActionRunsModel::default();
    model.apply(ActionRunsAction::Loaded {
        newest: vec![local_command(2, "e-1"), proposed(1, "i-1")],
        awaiting: vec![proposed(1, "i-1")],
    });
    let runs = &model;
    assert_eq!(
        runs.open_run("github", "comment", Some("issue"), Some("i-1"))
            .map(|r| r.id),
        Some(run_id(1))
    );
    assert!(runs
        .open_run("github", "set_state", Some("issue"), Some("i-1"))
        .is_none());
    assert!(runs
        .open_run("github", "comment", Some("pull_request"), Some("i-1"))
        .is_none());
    // Another record, no record, no resource and another plugin are each
    // another run's.
    assert!(runs
        .open_run("github", "comment", Some("issue"), Some("i-2"))
        .is_none());
    assert!(runs
        .open_run("github", "comment", Some("issue"), None)
        .is_none());
    assert!(runs
        .open_run("github", "comment", None, Some("i-1"))
        .is_none());
    assert!(runs
        .open_run("work", "comment", Some("issue"), Some("i-1"))
        .is_none());
    assert_eq!(
        runs.open_run("work", "finish", Some("effort"), Some("e-1"))
            .map(|r| r.id),
        Some(run_id(2))
    );
    assert_eq!(runs.batch(batch_id(1)).len(), 1);
    assert_eq!(runs.batch(batch_id(1))[0].id, run_id(1));
    assert!(runs.batch(batch_id(3)).is_empty());
    assert_eq!(runs.awaiting(), 1);

    // Once run 1 is done it is found no more.
    model.apply_event(&updated(done(
        running(approved(proposed(1, "i-1"))),
        Some("Commented"),
    )));
    assert!(model
        .open_run("github", "comment", Some("issue"), Some("i-1"))
        .is_none());
    assert_eq!(model.news().len(), 1);

    let dropped = model.apply(ActionRunsAction::Unknown);
    assert!(!model.known() && model.runs().is_empty());
    assert_eq!(model.older_before(), None);
    assert!(!model.complete());
    assert!(dropped);
    // The news of what ended stays, and the serial goes on from it.
    assert_eq!(
        model.news(),
        [RunNews {
            serial: 1,
            run: run_id(1),
            kind: NewsKind::Ended
        }]
    );
    // Nothing is left to drop a second time.
    let again = model.apply(ActionRunsAction::Unknown);
    assert!(!again);
    model.apply(ActionRunsAction::Upserted(vec![local_command(2, "e-1")]));
    model.apply_event(&updated(done(running(local_command(2, "e-1")), None)));
    assert_eq!(model.news().last().unwrap().serial, 2);
}

#[test]
fn an_older_page_asked_for_earlier_listings_is_dropped() {
    let mut model = loaded();
    let stale = |epoch, page| ActionRunsAction::OlderLoaded { epoch, page };
    // A page is asked for; before its answer the link connects again and
    // the listings are read anew.
    let asked = model.epoch();
    model.apply(ActionRunsAction::Loaded {
        newest: vec![at(proposed(2, "i-2"), 2), at(proposed(1, "i-1"), 1)],
        awaiting: vec![at(proposed(9, "i-9"), -600)],
    });
    assert!(model.epoch() > asked);
    // The answer is not applied: its run is not taken in and the next page
    // is still read before the new listing's last run.
    let page = model.apply(stale(asked, vec![at(proposed(3, "i-3"), -5)]));
    assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(9)]);
    assert_eq!(model.older_before(), Some(run_id(1)));
    // An empty page of the earlier listings is not the end of these.
    let end = model.apply(stale(asked, Vec::new()));
    assert!(!model.complete());
    assert_eq!((page, end), (false, false));
    // The same page asked for these listings is taken in.
    model.apply(older(&model, vec![at(proposed(3, "i-3"), -5)]));
    assert_eq!(ids(&model), [run_id(2), run_id(1), run_id(3), run_id(9)]);
    assert_eq!(model.older_before(), Some(run_id(3)));

    // A page asked for before the runs were dropped is dropped too.
    let asked = model.epoch();
    model.apply(ActionRunsAction::Unknown);
    assert!(model.epoch() > asked);
    let page = model.apply(stale(asked, vec![at(proposed(4, "i-4"), -9)]));
    let end = model.apply(stale(asked, Vec::new()));
    assert!(model.runs().is_empty());
    assert_eq!(model.older_before(), None);
    assert!(!model.complete());
    assert_eq!((page, end), (false, false));
    // Each reading of the listings has an epoch of its own, also one that
    // found what the model already held.
    let before = model.epoch();
    model.apply(ActionRunsAction::Unknown);
    assert!(model.epoch() > before);
}
