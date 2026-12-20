use helmsmith_protocol::agent::{ContainerCode, ContainerRefusal};

use super::execution::agent_start_error;
use super::polish::PassFailure;
use super::*;
use crate::service::{named_repo_of_start, repeats_set_refusal};
use crate::working_copies::{stopping, unusable, UnitKind, Unusable};

#[test]
fn a_set_cut_by_the_daemon_s_stop_records_what_a_container_s_records() {
    let stops = "The daemon is stopping.";
    let container = IntentError::Service(ServiceError::Container(ContainerRefusal {
        code: ContainerCode::Unavailable,
        sentence: stops.to_owned(),
    }));
    let set = IntentError::Service(ServiceError::Set(stopping(stops)));
    assert_eq!(
        agent_start_error(&set),
        "could not start the agent: The daemon is stopping."
    );
    assert_eq!(agent_start_error(&set), agent_start_error(&container));
    // Any other refusal of a set is its sentence alone: it names the repository.
    let gone = IntentError::Service(ServiceError::Set(unusable(
        UnitKind::Intent,
        Some("shop-api"),
        Unusable::FolderGone,
    )));
    assert_eq!(
        agent_start_error(&gone),
        "shop-api cannot be used for this intent: its folder is gone."
    );
}

#[test]
fn a_pass_failure_is_logged_as_its_own_error() {
    let env = PassFailure::AgentEnv(
        "the agent's environment could not be put together: GH_TOKEN (its command printed \
             nothing). See Settings, Secrets."
            .into(),
    );
    assert_eq!(env.logged(), AGENT_ENV_CLASS);
    // Another error of the agent service is logged as what it is, never
    // by the environment's class.
    let other = PassFailure::Service(ServiceError::Git(GitError::NotInstalled));
    assert_eq!(other.logged(), "git failed: git_not_installed");
    assert_eq!(
        other.user_message(1, AgentProgram::ClaudeCode),
        "polish pass 1 could not start; retry"
    );
}

#[test]
fn a_refused_pass_is_logged_by_class() {
    let refused = PassFailure::Harness(HarnessError::Refused("made-up-marker".into()));
    assert_eq!(refused.logged(), "the program refused its sign-in");
    assert!(!refused.logged().contains("made-up-marker"));
    // The person's message is fixed, with none of the program's words.
    let message = refused.user_message(1, AgentProgram::ClaudeCode);
    assert_eq!(message, "polish pass 1 failed in Claude Code; retry");
    assert!(!message.contains("made-up-marker"));
}

#[test]
fn a_failed_pass_is_logged_by_a_fixed_word_never_the_run_s_text() {
    // A run in a container fails with the engine's words, which can name a
    // variable, an image or a file: the log has a fixed word only.
    let failed = PassFailure::Harness(HarnessError::Failed(
        "claude exited with exit status: 125; stderr: made-up-marker SA_SECRET_NAME".into(),
    ));
    assert_eq!(failed.logged(), "the program's run failed");
    assert!(!failed.logged().contains("made-up-marker") && !failed.logged().contains("SA_SECRET"));
    // The person's message stays fixed too.
    let message = failed.user_message(1, AgentProgram::ClaudeCode);
    assert!(!message.contains("made-up-marker"), "{message}");
}

#[test]
fn a_held_pass_is_logged_by_class() {
    let sentence = crate::program_hold::hold_sentence(
        AgentProgram::ClaudeCode,
        helmsmith_protocol::program::HoldReason::Failing,
        false,
    );
    let held = PassFailure::Held(sentence.clone());
    assert_eq!(held.logged(), "the program is held");
    // The person's message is the sentence.
    assert_eq!(
        held.user_message(1, AgentProgram::ClaudeCode),
        format!("polish pass 1 could not start: {sentence}")
    );
}

#[test]
fn a_program_that_cannot_run_is_logged_by_class_and_never_with_its_sentence() {
    // The sentence of a flag's file that is gone names that file.
    let sentence = "Claude Code is not installed on this runtime: nothing can run at /path/to/claude-dev, \
                        which the daemon was given with --claude-bin. Install it there, then Check again in \
                        Settings, Agent defaults.";
    let refused = PassFailure::Harness(HarnessError::ProgramUnavailable {
        program: AgentProgram::ClaudeCode,
        sentence: sentence.into(),
    });
    assert_eq!(
        refused.user_message(2, AgentProgram::ClaudeCode),
        format!("polish pass 2 could not start: {sentence}")
    );
    assert_eq!(refused.logged(), "Claude Code cannot run here");
    assert!(!refused.logged().contains("/path/to") && !refused.logged().contains("--claude-bin"));
}

/// The start errors a set's refusal repeats, word for word: a set's refusal
/// is its sentence alone, and one of a stopping daemon follows `could not
/// start the agent: `.
#[test]
fn a_set_refusal_repeats_the_start_error_it_records_word_for_word() {
    let gone = unusable(UnitKind::Intent, Some("shop-api"), Unusable::FolderGone);
    let stops = stopping("The daemon is stopping.");
    let mut intent = crate::store::fixtures::intent(RepoId::new(), "one");
    intent.last_start_error =
        Some("shop-api cannot be used for this intent: its folder is gone.".into());
    assert!(repeats_set_refusal(&intent, &gone));
    assert!(!repeats_set_refusal(&intent, &stops));
    intent.last_start_error = Some("could not start the agent: The daemon is stopping.".into());
    assert!(repeats_set_refusal(&intent, &stops));
    assert!(!repeats_set_refusal(&intent, &gone));
    intent.last_start_error = None;
    assert!(!repeats_set_refusal(&intent, &gone));
}

/// A repository an intent names whose row cannot be read, at a start: the
/// fixed sentence, warned of the first time and logged at debug (below the
/// captured level) once the intent has recorded that start error, word for
/// word.
#[tokio::test]
async fn an_unreadable_named_repository_is_warned_of_until_the_intent_records_it() {
    use crate::repositories::rows::repos::{write_repo_unreadable, RepoRows};

    let store = Store::open_in_memory().await.unwrap();
    let repo = crate::store::fixtures::repo("/path/to/shop-api");
    store.insert_repo(&repo).await.unwrap();
    write_repo_unreadable(&store, repo.id).await;
    let mut intent = crate::store::fixtures::intent(repo.id, "one");
    let line = "a repository an intent names cannot be read";
    for (recorded, warned) in [
        (None, true),
        (Some("could not start the agent: something else"), true),
        (
            Some("could not start the agent: corrupt stored value: a repository this intent names cannot be read"),
            false,
        ),
    ] {
        intent.last_start_error = recorded.map(str::to_owned);
        let (log, capturing) = crate::test_log::Log::capture();
        let read = named_repo_of_start(&store, repo.id, &intent).await;
        drop(capturing);
        match read {
            Err(StoreError::Corrupt(sentence)) => {
                assert_eq!(sentence, "a repository this intent names cannot be read");
            }
            other => panic!("not refused as unreadable: {other:?}"),
        }
        let lines = log.lines(line);
        assert_eq!(
            lines.iter().filter(|l| l.contains("WARN")).count(),
            usize::from(warned),
            "{recorded:?}: {lines:?}"
        );
    }
}
