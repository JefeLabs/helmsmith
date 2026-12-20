//! The feedback feature's desktop part: the Feedback pane, the rail's hold
//! button and the annotator ([`views::feedback`]), an idea intent's actions
//! in the Intents pane ([`views::feedback::idea_actions`]), the draft's
//! entity and its work ([`feedback`]) and the feedback's link
//! ([`link::feedback`]). It fills the shell (`helmsmith-desktop`).
//!
//! The shell's and the models' modules are named here as the moved files
//! name them (`crate::registry`, `crate::intent_vm`, ...).

pub mod feedback;

use helmsmith_agents_model::agent_rows_vm;
use helmsmith_desktop::{model, shell, theme_adapter, view_models};
use helmsmith_desktop_model::persistence;
use helmsmith_intents_model::intent_vm;

/// The feature's views, beside the shell's (`helmsmith_desktop::views`) and
/// the lower features' it adds to.
pub mod views {
    pub use helmsmith_desktop::views::*;
    pub use helmsmith_intents_desktop::views::intents;

    pub mod feedback;
}

/// The shell's state (`helmsmith_desktop::shell_state`) and the lower
/// features' the moved files read.
pub mod shell_state {
    pub use helmsmith_agents_desktop::shell_state::agents;
    pub use helmsmith_desktop::shell_state::*;
    pub use helmsmith_intents_desktop::shell_state::intents;
}

/// The feature's commands over the link, beside the link itself
/// (`helmsmith_desktop::link`) and the intents' link, whose answer and
/// command runner they share.
pub mod link {
    pub use helmsmith_desktop::link::*;
    pub use helmsmith_intents_desktop::link::{intents, IntentAnswer};

    pub mod feedback;

    pub use feedback::{FeedbackCommands, FeedbackCommandsOf, FeedbackLinkCommands};
}
