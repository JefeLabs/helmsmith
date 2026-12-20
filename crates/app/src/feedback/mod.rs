//! Feedback: the annotation model, the annotated PNG, the checks on attached
//! files, the draft on disk and the Submit screen's view model (pure code:
//! no GPUI, no screen), plus the [`state::Feedback`] entity that holds the
//! draft, runs the capture and keeps the pending submission. No views here.

pub use helmsmith_feedback_model::{annotation, draft, files, render, submit_vm, text};

pub mod state;
mod work;

