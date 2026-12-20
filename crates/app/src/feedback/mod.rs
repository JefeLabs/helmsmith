//! Feedback: the annotation model, the annotated PNG, the checks on attached
//! files, the draft on disk and the Submit screen's view model (pure code:
//! no GPUI, no screen), plus the [`state::Feedback`] entity that holds the
//! draft, runs the capture and keeps the pending submission. No views here.

pub use helmsmith_feedback_model::{annotation, draft, files, render, submit_vm, text};

pub mod state;
mod work;

use std::path::Path;
use std::sync::Arc;

use helmsmith_capture::XcapCapturer;

use crate::shell_state::Given;
use draft::DraftStore;
use state::{native_file_picker, FeedbackOptions};

/// What feedback gives the shell of the runtime whose folder on this
/// computer is `folder`: its draft store, in that folder.
pub fn shell_given(folder: &Path) -> Given {
    Given::default().with(FeedbackOptions {
        store: Some(DraftStore::new(folder)),
        ..Default::default()
    })
}

/// What the app itself adds to a shell's feedback, and a test never does:
/// the screen capturer and the system's file dialog. The only place they
/// are made.
pub fn with_platform(given: &mut Given) {
    if let Some(feedback) = given.get::<FeedbackOptions>() {
        let feedback = FeedbackOptions {
            capturer: Some(Arc::new(XcapCapturer::new())),
            picker: Some(native_file_picker()),
            ..feedback.clone()
        };
        given.set(feedback);
    }
}
