//! The daemon's own artifacts: decisions and spending.

use chrono::{NaiveDate, TimeZone, Utc};
use helmsmith_protocol::artifacts::{
    AgentSpending, ArtifactBody, ArtifactKind, ArtifactSource, MadeBy, SpendingReport,
};
use helmsmith_protocol::ids::{AgentId, IntentId};
use helmsmith_protocol::limits::PeriodUsage;

use crate::tests::{Fx, SMALL};
use crate::{ArtifactsError, Owner, StorageLimits};

const ROOMY: StorageLimits = StorageLimits {
    file_bytes: 64 * 1024,
    artifact_bytes: 128 * 1024,
    owner_bytes: 1024 * 1024,
    total_bytes: 4 * 1024 * 1024,
};

fn owner() -> Owner {
    Owner::of(Some(IntentId::new()), None).unwrap()
}

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 26).unwrap()
}

fn report(runs: u64, counted: u64) -> SpendingReport {
    let agent = AgentId::new();
    SpendingReport {
        usage: PeriodUsage {
            from: Utc.with_ymd_and_hms(2026, 12, 26, 0, 0, 0).unwrap(),
            to: Utc.with_ymd_and_hms(2026, 12, 27, 0, 0, 0).unwrap(),
            counted_tokens: counted,
            input_tokens: counted,
            output_tokens: 0,
            cache_creation_tokens: 0,
            cache_read_tokens: 0,
            cost_usd: Some(41.2),
            runs,
        },
        est_usd: Some("41.20".into()),
        by_agent: vec![AgentSpending {
            agent,
            counted_tokens: counted,
            est_usd: Some("41.20".into()),
        }],
    }
}

fn file_text(fx: &Fx, artifact: &helmsmith_protocol::artifacts::Artifact, name: &str) -> String {
    std::fs::read_to_string(fx.dir().join(artifact.id.to_string()).join(name)).unwrap()
}

#[tokio::test]
async fn a_decision_is_one_markdown_file_titled_by_its_first_line() {
    let fx = Fx::new(ROOMY).await;
    let by = MadeBy {
        agent: Some(AgentId::new()),
        role: None,
    };
    let text = "Preview runs use the fake programs only.\nBecause a real run costs.";
    let a = fx
        .service
        .add_decision(owner(), by.clone(), text)
        .await
        .unwrap();
    assert_eq!(a.kind, ArtifactKind::Decision);
    assert_eq!(a.title, "Preview runs use the fake programs only.");
    assert_eq!(a.made_by, by);
    assert_eq!(a.made_from, ArtifactSource::Daemon);
    assert_eq!(a.body, None);
    assert_eq!(a.files.len(), 1);
    assert_eq!(file_text(&fx, &a, "decision.md"), format!("{text}\n"));
    // A decision has no key, so the same text is kept again.
    let again = fx.service.add_decision(owner(), by, text).await.unwrap();
    assert_ne!(again.id, a.id);
}

#[tokio::test]
async fn a_long_first_line_is_cut_at_120_characters_on_a_character_boundary() {
    let fx = Fx::new(ROOMY).await;
    let text = "é".repeat(300);
    let a = fx
        .service
        .add_decision(
            owner(),
            MadeBy {
                agent: None,
                role: None,
            },
            &text,
        )
        .await
        .unwrap();
    assert_eq!(a.title.chars().count(), 120);
    assert!(a.title.ends_with('…'));
    assert!(a.title.starts_with("éé"));
}

#[tokio::test]
async fn an_empty_or_too_long_decision_is_invalid() {
    let fx = Fx::new(ROOMY).await;
    for text in ["".to_owned(), "  \n ".to_owned(), "a".repeat(4001)] {
        let refused = fx
            .service
            .add_decision(
                owner(),
                MadeBy {
                    agent: None,
                    role: None,
                },
                &text,
            )
            .await;
        assert!(
            matches!(&refused, Err(ArtifactsError::Invalid(s)) if s == "A decision is 1 to 4000 characters."),
            "{refused:?}"
        );
    }
    assert!(fx
        .service
        .add_decision(
            owner(),
            MadeBy {
                agent: None,
                role: None
            },
            &"a".repeat(4000)
        )
        .await
        .is_ok());
}

#[tokio::test]
async fn a_day_with_no_runs_makes_no_spending_artifact() {
    let fx = Fx::new(SMALL).await;
    assert_eq!(
        fx.service
            .add_spending(owner(), day(), report(0, 0))
            .await
            .unwrap(),
        None
    );
    assert!(std::fs::read_dir(fx.dir()).unwrap().next().is_none());
}

#[tokio::test]
async fn spending_is_one_json_file_with_its_report_as_body() {
    let fx = Fx::new(ROOMY).await;
    let report = report(3, 1200);
    let a = fx
        .service
        .add_spending(owner(), day(), report.clone())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(a.kind, ArtifactKind::Spending);
    assert_eq!(a.title, "Spending on 2026-12-26");
    assert_eq!(
        a.made_by,
        MadeBy {
            agent: None,
            role: None
        }
    );
    assert_eq!(a.made_from, ArtifactSource::Daemon);
    let stored: SpendingReport =
        serde_json::from_str(&file_text(&fx, &a, "spending.json")).unwrap();
    assert_eq!(stored, report);
    assert_eq!(a.body, Some(ArtifactBody::Spending(report)));
}

#[tokio::test]
async fn the_same_day_again_is_unchanged_and_a_new_count_supersedes() {
    let fx = Fx::new(ROOMY).await;
    let owner = owner();
    let first = fx
        .service
        .add_spending(owner, day(), report(3, 1200))
        .await
        .unwrap()
        .unwrap();
    let mut same = report(3, 1200);
    same.by_agent = first_report_agents(&fx, &first);
    assert_eq!(
        fx.service.add_spending(owner, day(), same).await.unwrap(),
        None
    );
    let mut more = report(4, 1500);
    more.by_agent = first_report_agents(&fx, &first);
    let second = fx
        .service
        .add_spending(owner, day(), more)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.supersedes, Some(first.id));
    // Another day is its own.
    let next_day = fx
        .service
        .add_spending(owner, day().succ_opt().unwrap(), report(1, 10))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next_day.supersedes, None);
}

/// The first report's agents, so a report made again says the same.
fn first_report_agents(
    fx: &Fx,
    first: &helmsmith_protocol::artifacts::Artifact,
) -> Vec<AgentSpending> {
    let stored: SpendingReport =
        serde_json::from_str(&file_text(fx, first, "spending.json")).unwrap();
    stored.by_agent
}

#[tokio::test]
async fn no_owner_is_invalid() {
    assert!(matches!(
        Owner::of(None, None),
        Err(ArtifactsError::Invalid(s)) if s == "An artifact belongs to an intent or a group."
    ));
}

#[tokio::test]
async fn a_report_s_estimates_must_be_dollars_with_two_decimals() {
    let fx = Fx::new(ROOMY).await;
    let mut bad = report(1, 10);
    bad.est_usd = Some("lots".into());
    let refused = fx.service.add_spending(owner(), day(), bad).await;
    assert!(
        matches!(refused, Err(ArtifactsError::Invalid(_))),
        "{refused:?}"
    );
    let mut bad_agent = report(1, 10);
    bad_agent.by_agent[0].est_usd = Some("-1.00".into());
    let refused = fx.service.add_spending(owner(), day(), bad_agent).await;
    assert!(
        matches!(refused, Err(ArtifactsError::Invalid(_))),
        "{refused:?}"
    );
}
