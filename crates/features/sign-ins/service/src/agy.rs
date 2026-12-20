//! agy's sign-in check: what it says, state by state.
//!
//! It is read from the plan run (`agy -p /usage`) the program service makes
//! with the environment its version check runs with, so it reads agy's stored
//! login and never a key. When the assigned sign-in is gone, or a Gemini API
//! key or Google Cloud credentials are in effect for agy's agents, nothing is
//! run and the row says why. This module is pure: it runs and reads nothing,
//! and agy's output names no account, so no check here holds readings.

use chrono::{DateTime, Utc};
use helmsmith_protocol::agent::AgentProgram;
use helmsmith_protocol::program::HoldReason;
use helmsmith_protocol::sign_ins::SignInState;

use super::rows::not_assigned;
use super::Checked;
use helmsmith_agent_agy::agy::AgyCredential;
use helmsmith_contracts::agent::PlanRunAnswer;
use helmsmith_limits_service::program_hold::hold_sentence;
use helmsmith_programs_service::{PlanRun, Unusable};

/// The row's sentence when a Gemini API key is in effect: nothing is run.
pub const KEY_ASSIGNED: &str = "A Gemini API key is assigned, and agy's /usage does not check one. agy's turns say whether it works.";
/// The row's sentence when Google Cloud credentials are in effect: nothing
/// is run.
pub const ADC_ASSIGNED: &str = "Google Cloud credentials are assigned (AGY_ADC_AUTH), and agy's /usage does not check them. agy's turns say whether they work.";
/// The row's sentence when the plan run could not be read, or none was had.
pub const PLAN_UNREAD: &str = "agy's plan report could not be read, so the daemon cannot tell whether agy is signed in. Its turns say when it is not.";
/// The row's sentence when the plan run's answer is kept because it may have
/// cost a model turn, and the way to run it again.
pub const PLAN_PINNED: &str = "agy's last plan report could not be read and may have cost a model turn, so the daemon does not run it again until Check again, a new version of agy or a restart. Press Check again beside agy's plan note in Settings, Limits, to run it once, then Check now here.";
/// The row's sentence when the plan run failed with agy's own refusal of its
/// sign-in.
pub const PLAN_REFUSED: &str = "agy refused its sign-in when the daemon read its plan. Its turns say whether the agents' sign-in works.";

/// The end of agy's check when no plan run is to be read: `gone` (the
/// choice `secrets` with no variable of agy's named) is `signed_out` with
/// the `gone` hold's sentence; a Gemini API key in effect, `unknown` with
/// `KEY_ASSIGNED`; Google Cloud credentials, `unknown` with
/// `ADC_ASSIGNED`. `None`: the stored login, or nothing known of the names.
pub fn before_run(
    gone: bool,
    credential: Option<AgyCredential>,
    at: DateTime<Utc>,
) -> Option<Checked> {
    if gone {
        let message = hold_sentence(AgentProgram::Agy, HoldReason::Gone, true);
        return Some(checked(SignInState::SignedOut, Some(message), at));
    }
    match credential? {
        AgyCredential::Key => Some(unknown(KEY_ASSIGNED.to_owned(), at)),
        AgyCredential::Adc => Some(unknown(ADC_ASSIGNED.to_owned(), at)),
        AgyCredential::Login => None,
    }
}

/// What a plan run says of agy's sign-in (`None`: no plan run could be
/// had), checked at the run's end (`now` without one). `named`:
/// `[agent_env]` names a sign-in variable of agy's. Never `signed_out` or
/// `refused`: a signed-out agy was never recorded, and a refusal of
/// `/usage` holds nothing.
pub fn run_outcome(run: Option<&PlanRun>, named: bool, now: DateTime<Utc>) -> Checked {
    let Some(PlanRun { answer, at }) = run else {
        return unknown(PLAN_UNREAD.to_owned(), now);
    };
    let at = *at;
    match answer {
        PlanRunAnswer::Read(_) => {
            let message = (!named).then(|| not_assigned(AgentProgram::Agy));
            checked(SignInState::SignedIn, message, at)
        }
        PlanRunAnswer::Refused(_) => unknown(PLAN_REFUSED.to_owned(), at),
        PlanRunAnswer::RefusesOwnFolder => {
            let refuses = Unusable::RefusesOwnFolder {
                program: AgentProgram::Agy,
            };
            unknown(refuses.for_message(), at)
        }
        PlanRunAnswer::Unknown { pinned: true } => unknown(PLAN_PINNED.to_owned(), at),
        PlanRunAnswer::Unknown { pinned: false } => unknown(PLAN_UNREAD.to_owned(), at),
    }
}

/// A check of `state` with `message`, made `at`, with no readings.
fn checked(state: SignInState, message: Option<String>, at: DateTime<Utc>) -> Checked {
    Checked {
        state,
        message,
        at,
        readings: None,
    }
}

/// An `unknown` check with `message`, made `at`.
fn unknown(message: String, at: DateTime<Utc>) -> Checked {
    checked(SignInState::Unknown, Some(message), at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use helmsmith_contracts::agent::Refusal;

    const GONE: &str = "the sign-in assigned to agy cannot be found in Secrets, so its agents wait. Check that the secrets file can be read, assign one again in Sign-ins, or choose the machine's own sign-in there.";
    const NOT_ASSIGNED: &str = "Not assigned: the agents use the agy sign-in of the machine the daemon runs on, which every daemon there without a sign-in of its own shares.";
    const OWN_FOLDER: &str = "This agy does not take --gemini_dir, which SmithAgents needs to run agy in a folder of its own rather than in yours. Use a version of agy that takes it on this runtime, then Check again in Settings, Agent defaults.";

    fn at() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-13T10:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn said(checked: &Checked) -> (SignInState, Option<&str>) {
        (checked.state, checked.message.as_deref())
    }

    #[test]
    fn the_sentences_are_these() {
        assert_eq!(KEY_ASSIGNED, "A Gemini API key is assigned, and agy's /usage does not check one. agy's turns say whether it works.");
        assert_eq!(ADC_ASSIGNED, "Google Cloud credentials are assigned (AGY_ADC_AUTH), and agy's /usage does not check them. agy's turns say whether they work.");
        assert_eq!(PLAN_UNREAD, "agy's plan report could not be read, so the daemon cannot tell whether agy is signed in. Its turns say when it is not.");
        assert_eq!(PLAN_PINNED, "agy's last plan report could not be read and may have cost a model turn, so the daemon does not run it again until Check again, a new version of agy or a restart. Press Check again beside agy's plan note in Settings, Limits, to run it once, then Check now here.");
        assert_eq!(PLAN_REFUSED, "agy refused its sign-in when the daemon read its plan. Its turns say whether the agents' sign-in works.");
    }

    #[test]
    fn nothing_runs_when_gone_or_on_a_key_or_cloud_credentials() {
        assert_eq!(
            said(&before_run(true, Some(AgyCredential::Login), at()).unwrap()),
            (SignInState::SignedOut, Some(GONE))
        );
        assert_eq!(
            said(&before_run(true, Some(AgyCredential::Key), at()).unwrap()),
            (SignInState::SignedOut, Some(GONE)),
            "gone first"
        );
        assert_eq!(
            said(&before_run(false, Some(AgyCredential::Key), at()).unwrap()),
            (SignInState::Unknown, Some(KEY_ASSIGNED))
        );
        assert_eq!(
            said(&before_run(false, Some(AgyCredential::Adc), at()).unwrap()),
            (SignInState::Unknown, Some(ADC_ASSIGNED))
        );
        assert_eq!(before_run(false, Some(AgyCredential::Login), at()), None);
        assert_eq!(before_run(false, None, at()), None);
    }

    #[test]
    fn gone_reads_signed_out_with_nothing_known_of_the_names() {
        assert_eq!(
            said(&before_run(true, None, at()).unwrap()),
            (SignInState::SignedOut, Some(GONE))
        );
    }

    /// A run of `answer` that ended a minute before `at()`.
    fn ran(answer: PlanRunAnswer) -> PlanRun {
        PlanRun {
            answer,
            at: at() - chrono::TimeDelta::minutes(1),
        }
    }

    #[test]
    fn a_plan_run_reads_signed_in_or_says_why_it_cannot_tell() {
        let read = ran(PlanRunAnswer::Read(vec![]));
        assert_eq!(
            said(&run_outcome(Some(&read), false, at())),
            (SignInState::SignedIn, Some(NOT_ASSIGNED))
        );
        assert_eq!(
            said(&run_outcome(Some(&read), true, at())),
            (SignInState::SignedIn, None)
        );
        for refusal in [Refusal::NotSignedIn, Refusal::AuthenticationFailed] {
            let refused = ran(PlanRunAnswer::Refused(refusal));
            assert_eq!(
                said(&run_outcome(Some(&refused), false, at())),
                (SignInState::Unknown, Some(PLAN_REFUSED))
            );
        }
        let own_folder = ran(PlanRunAnswer::RefusesOwnFolder);
        assert_eq!(
            said(&run_outcome(Some(&own_folder), false, at())),
            (SignInState::Unknown, Some(OWN_FOLDER))
        );
        let pinned = ran(PlanRunAnswer::Unknown { pinned: true });
        assert_eq!(
            said(&run_outcome(Some(&pinned), false, at())),
            (SignInState::Unknown, Some(PLAN_PINNED))
        );
        let unread = ran(PlanRunAnswer::Unknown { pinned: false });
        assert_eq!(
            said(&run_outcome(Some(&unread), false, at())),
            (SignInState::Unknown, Some(PLAN_UNREAD))
        );
        assert_eq!(
            said(&run_outcome(None, false, at())),
            (SignInState::Unknown, Some(PLAN_UNREAD))
        );
    }

    /// One plan run's answer of each kind.
    fn answers() -> [PlanRunAnswer; 5] {
        [
            PlanRunAnswer::Read(vec![]),
            PlanRunAnswer::Refused(Refusal::NotSignedIn),
            PlanRunAnswer::RefusesOwnFolder,
            PlanRunAnswer::Unknown { pinned: true },
            PlanRunAnswer::Unknown { pinned: false },
        ]
    }

    #[test]
    fn a_check_is_as_old_as_the_run_it_read() {
        for answer in answers() {
            let kept = ran(answer);
            for named in [false, true] {
                assert_eq!(
                    run_outcome(Some(&kept), named, at()).at,
                    at() - chrono::TimeDelta::minutes(1),
                    "{kept:?}"
                );
            }
        }
        assert_eq!(run_outcome(None, false, at()).at, at());
    }

    #[test]
    fn no_answer_reads_signed_out_or_refused_or_names_an_account() {
        let runs: Vec<PlanRun> = answers().into_iter().map(ran).collect();
        for run in runs.iter().map(Some).chain([None]) {
            for named in [false, true] {
                let checked = run_outcome(run, named, at());
                assert!(
                    !matches!(checked.state, SignInState::SignedOut | SignInState::Refused),
                    "{run:?}"
                );
                assert_eq!(checked.readings, None);
            }
        }
    }
}
