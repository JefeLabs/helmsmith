//! The key-source notice: an Ask or Plan turn leaves out the person's own
//! Claude Code settings, so a key or key helper set there reaches Agent turns
//! only. Each turn's init line says where its key came from
//! ([`KeySource`]); the daemon keeps, in memory and by agent, the source of
//! the agent's last Agent turn, and an Ask or Plan turn that read another
//! source says so once in the chat, with
//! [`helmsmith_protocol::agent::KEY_SOURCE_NOTICE`].
//!
//! - **Once for each pair.** Once the notice was said for a kept source and
//!   another, a later Ask or Plan turn under the same two says nothing. An
//!   Agent turn that reads another source keeps that one, and starts again;
//!   one that reads the kept source again keeps what was said.
//! - **A turn that found no sign-in at all** (an Ask or Plan turn whose only
//!   refusal is no sign-in) did not sign in another way, so it never says the
//!   notice. It says the reason alone,
//!   [`helmsmith_protocol::agent::SETTINGS_KEY_NOTICE`], once for the agent,
//!   whether or not a source is kept: the line says where a key set in those
//!   settings reaches, which is true however the Agent turns sign in. It is
//!   said once more after an Agent turn replaces the kept source with
//!   another, and after a clear; the first source kept is no change.
//! - **Cleared** when the agent is closed, and when a turn runs under another
//!   program or another sign-in than the kept source's. After a clear, the
//!   next Agent turn keeps a source again.
//! - **The sign-in** is the names of its program's sign-in variables that the
//!   turn was given (a token, a key, the program's own folder), never a
//!   value: a change of the runtime's sign-in choice changes them.
//! - **A container's or a sandbox's turn** is never told here: it signs in
//!   with what its container or sandbox carries, so its readings are
//!   compared with nothing and keep nothing.
//!
//! Kept limits:
//! - After a daemon restart nothing is kept, so an Ask or Plan turn before
//!   the agent's next Agent turn says no notice, and the first one that
//!   found no sign-in says the reason again.
//! - A change that leaves the same names (another value in the same
//!   variable, or a sign-in on the machine itself changed outside the daemon)
//!   does not clear the kept source. The next Agent turn keeps what it reads.

use std::collections::{HashMap, HashSet};

use helmsmith_protocol::agent::{AgentProgram, TurnMode};
use helmsmith_protocol::ids::AgentId;

use helmsmith_contracts::agent::KeySource;

/// What one turn ran under, as the notice compares it: its program, its mode
/// and the names of its program's sign-in variables it was given. Names only,
/// never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct KeyTurn {
    pub(super) program: AgentProgram,
    pub(super) mode: TurnMode,
    pub(super) sign_in: Vec<String>,
}

/// The key source each agent's Agent turns read.
#[derive(Debug, Default)]
pub(crate) struct KeySources {
    kept: HashMap<AgentId, Kept>,
    /// The agents a turn that found no sign-in said why for, since their
    /// kept source was last replaced or cleared.
    explained: HashSet<AgentId>,
}

#[derive(Debug)]
struct Kept {
    program: AgentProgram,
    sign_in: Vec<String>,
    source: KeySource,
    /// The other sources the notice was said for since `source` was kept.
    said: Vec<KeySource>,
}

impl KeySources {
    /// A turn of `agent` ended, having read `source` (`None`: no reading).
    /// Whether the turn says the notice.
    pub(super) fn turn_ended(
        &mut self,
        agent: AgentId,
        turn: &KeyTurn,
        source: Option<KeySource>,
    ) -> bool {
        self.clear_if_moved(agent, turn);
        let Some(source) = source else {
            return false;
        };
        if turn.mode == TurnMode::Agent {
            let kept = self.kept.get(&agent);
            // The first source kept is no change of sign-in; another one is.
            let replaced = kept.is_some_and(|kept| kept.source != source);
            if replaced || kept.is_none() {
                self.kept.insert(
                    agent,
                    Kept {
                        program: turn.program,
                        sign_in: turn.sign_in.clone(),
                        source,
                        said: Vec::new(),
                    },
                );
            }
            if replaced {
                self.explained.remove(&agent);
            }
            return false;
        }
        let Some(kept) = self.kept.get_mut(&agent) else {
            return false;
        };
        if kept.source == source || kept.said.contains(&source) {
            return false;
        }
        kept.said.push(source);
        true
    }

    /// An Ask or Plan turn of `agent` ended having found no sign-in at all.
    /// Whether it says why: once for the agent, whether or not a source is
    /// kept, and once more after an Agent turn replaces the kept source with
    /// another or the kept one is cleared.
    pub(super) fn found_no_sign_in(&mut self, agent: AgentId, turn: &KeyTurn) -> bool {
        self.clear_if_moved(agent, turn);
        turn.mode != TurnMode::Agent && self.explained.insert(agent)
    }

    /// A kept source is the agent's under one program and one sign-in:
    /// another of either clears it, whatever the turn read.
    fn clear_if_moved(&mut self, agent: AgentId, turn: &KeyTurn) {
        if self
            .kept
            .get(&agent)
            .is_some_and(|kept| kept.program != turn.program || kept.sign_in != turn.sign_in)
        {
            self.kept.remove(&agent);
            self.explained.remove(&agent);
        }
    }

    /// The agent is gone: its kept source with it.
    pub(super) fn forget(&mut self, agent: AgentId) {
        self.kept.remove(&agent);
        self.explained.remove(&agent);
    }

    /// Whether a source of `agent`'s is kept.
    #[cfg(test)]
    pub(super) fn is_kept(&self, agent: AgentId) -> bool {
        self.kept.contains_key(&agent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLAUDE: AgentProgram = AgentProgram::ClaudeCode;
    const HELPER: Option<KeySource> = Some(KeySource::ApiKeyHelper);
    const NONE: Option<KeySource> = Some(KeySource::None);
    const API_KEY: Option<KeySource> = Some(KeySource::AnthropicApiKey);

    fn turn(mode: TurnMode) -> KeyTurn {
        KeyTurn {
            program: CLAUDE,
            mode,
            sign_in: Vec::new(),
        }
    }

    #[test]
    fn an_ask_or_plan_turn_under_another_source_says_so_once_for_each_source() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(
            sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "another source than the Agent turn's"
        );
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the same pair is said once"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Plan), NONE));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), HELPER),
            "the Agent turn's own source"
        );
        assert!(
            sources.turn_ended(agent, &turn(TurnMode::Plan), API_KEY),
            "a pair not said yet"
        );
    }

    #[test]
    fn no_kept_source_or_no_reading_says_nothing() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Plan), NONE),
            "no Agent turn before it"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), None));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "an Agent turn that read nothing keeps nothing"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), None),
            "an Ask turn that read nothing"
        );
        let other = AgentId::new();
        assert!(
            !sources.turn_ended(other, &turn(TurnMode::Ask), NONE),
            "another agent's Agent turn is not this one's"
        );
        assert!(
            sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the agent's own is kept through all of these"
        );
    }

    #[test]
    fn a_new_kept_source_starts_again_and_the_same_one_does_not() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(sources.turn_ended(agent, &turn(TurnMode::Ask), NONE));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER),
            "an Agent turn says nothing"
        );
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the same kept source keeps what was said"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), API_KEY));
        assert!(
            sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "a new kept source starts again"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Ask), API_KEY));
    }

    #[test]
    fn a_change_of_program_or_sign_in_clears_the_kept_source() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        let other_program = KeyTurn {
            program: AgentProgram::Agy,
            ..turn(TurnMode::Ask)
        };
        assert!(!sources.turn_ended(agent, &other_program, NONE));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the program's change cleared it"
        );
        // After a clear, the next Agent turn keeps a source again.
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        let given_a_token = KeyTurn {
            sign_in: vec!["EXAMPLE_TOKEN".into()],
            ..turn(TurnMode::Ask)
        };
        assert!(!sources.turn_ended(agent, &given_a_token, NONE));
        assert!(
            !sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "the sign-in's change cleared it"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(sources.turn_ended(agent, &turn(TurnMode::Ask), NONE));
    }

    #[test]
    fn a_removed_agent_s_source_is_forgotten() {
        let mut sources = KeySources::default();
        let (removed, kept) = (AgentId::new(), AgentId::new());
        assert!(!sources.turn_ended(removed, &turn(TurnMode::Agent), HELPER));
        assert!(!sources.turn_ended(kept, &turn(TurnMode::Agent), HELPER));
        sources.forget(removed);
        assert!(
            !sources.turn_ended(removed, &turn(TurnMode::Ask), NONE),
            "a removed agent's source is forgotten"
        );
        assert!(
            sources.turn_ended(kept, &turn(TurnMode::Ask), NONE),
            "another agent's is kept"
        );
        assert_eq!(sources.kept.len(), 1, "nothing is kept of a removed agent");
    }

    #[test]
    fn a_turn_without_a_sign_in_is_explained_once_and_again_when_the_kept_source_changes() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(
            sources.found_no_sign_in(agent, &turn(TurnMode::Ask)),
            "no Agent turn before it: said all the same"
        );
        assert!(
            !sources.found_no_sign_in(agent, &turn(TurnMode::Plan)),
            "once for the agent"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(
            !sources.found_no_sign_in(agent, &turn(TurnMode::Ask)),
            "the first keep is no change"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), API_KEY));
        assert!(
            sources.found_no_sign_in(agent, &turn(TurnMode::Ask)),
            "an Agent turn that signed in another way starts again"
        );
        assert!(
            !sources.found_no_sign_in(agent, &turn(TurnMode::Plan)),
            "once for the kept source"
        );
        assert!(
            sources.turn_ended(agent, &turn(TurnMode::Ask), NONE),
            "a turn that signed in another way is still said apart"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), API_KEY));
        assert!(
            !sources.found_no_sign_in(agent, &turn(TurnMode::Ask)),
            "the same kept source keeps what was said"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(
            sources.found_no_sign_in(agent, &turn(TurnMode::Plan)),
            "a new kept source starts again"
        );
    }

    #[test]
    fn a_turn_without_a_sign_in_under_another_program_or_sign_in_clears_the_kept_source() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(sources.found_no_sign_in(agent, &turn(TurnMode::Ask)));
        let given_a_token = KeyTurn {
            sign_in: vec!["EXAMPLE_TOKEN".into()],
            ..turn(TurnMode::Ask)
        };
        assert!(
            sources.found_no_sign_in(agent, &given_a_token),
            "the clear starts again"
        );
        assert!(!sources.is_kept(agent), "the sign-in's change cleared it");
        assert!(
            !sources.found_no_sign_in(agent, &turn(TurnMode::Ask)),
            "nothing kept, and said once since the clear"
        );
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), HELPER));
        assert!(
            !sources.found_no_sign_in(agent, &turn(TurnMode::Plan)),
            "the first keep after a clear is no change"
        );
        let other_program = KeyTurn {
            program: AgentProgram::Agy,
            ..turn(TurnMode::Ask)
        };
        assert!(
            sources.found_no_sign_in(agent, &other_program),
            "the clear starts again"
        );
        assert!(!sources.is_kept(agent), "the program's change cleared it");
    }

    #[test]
    fn a_turn_without_a_sign_in_is_explained_while_none_is_kept() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        // A login, a token or a cloud provider all read `none` in an Agent
        // turn; a token set in the settings' `env` is left out of Ask too.
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), NONE));
        assert!(sources.found_no_sign_in(agent, &turn(TurnMode::Ask)));
        assert!(sources.is_kept(agent), "said without clearing it");
        assert!(!sources.found_no_sign_in(agent, &turn(TurnMode::Plan)));
    }

    #[test]
    fn an_agent_turn_without_a_sign_in_says_nothing_and_takes_nothing() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        // An Agent turn that found no sign-in reads `none`, and ends as every
        // Agent turn does.
        assert!(!sources.turn_ended(agent, &turn(TurnMode::Agent), NONE));
        assert!(
            sources.found_no_sign_in(agent, &turn(TurnMode::Ask)),
            "the Agent turn did not use up the agent's once"
        );
    }

    #[test]
    fn an_agent_turn_that_found_no_sign_in_is_never_explained_and_keeps_the_once() {
        let mut sources = KeySources::default();
        let agent = AgentId::new();
        // An Agent turn reads the person's own settings: a missing sign-in is
        // its own failure, with no reason to give.
        assert!(!sources.found_no_sign_in(agent, &turn(TurnMode::Agent)));
        assert!(
            !sources.found_no_sign_in(agent, &turn(TurnMode::Agent)),
            "never, however often"
        );
        assert!(
            sources.found_no_sign_in(agent, &turn(TurnMode::Ask)),
            "the Agent turns did not use up the agent's once"
        );
        assert!(!sources.found_no_sign_in(agent, &turn(TurnMode::Agent)));
        assert!(
            !sources.found_no_sign_in(agent, &turn(TurnMode::Plan)),
            "said once"
        );
    }

    #[test]
    fn a_removed_agent_is_explained_again_and_another_agent_once_of_its_own() {
        let mut sources = KeySources::default();
        let (removed, other) = (AgentId::new(), AgentId::new());
        assert!(sources.found_no_sign_in(removed, &turn(TurnMode::Ask)));
        assert!(
            sources.found_no_sign_in(other, &turn(TurnMode::Ask)),
            "each agent once"
        );
        sources.forget(removed);
        assert!(
            sources.found_no_sign_in(removed, &turn(TurnMode::Ask)),
            "nothing is kept of a removed agent"
        );
        assert!(!sources.found_no_sign_in(other, &turn(TurnMode::Ask)));
    }
}
