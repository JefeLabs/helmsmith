//! What a document tab gives its page: the content for a read's answer, each text cut to the
//! page's bound whatever a daemon sent, and which read is the latest. GPUI-free, so another
//! client's document tab can reuse it.

use helmsmith_client::ClientError;
use helmsmith_desktop_model::link_types::LinkError;
use helmsmith_protocol::agent_files::{
    DiffSide, DocumentContent, DocumentRef, FileDiff, FileText, MAX_FILE_TEXT,
};

/// What a document's page shows when its read failed for a reason the daemon did not word.
pub const READ_FAILED_TEXT: &str = "Could not read the agent's files. Press ↻ to try again.";

/// The daemon's refusals whose own message the page shows: the agent's environment could not
/// be resolved, or its program is held.
const WORDED_REFUSALS: [&str; 2] = ["agent_env_unresolved", "program_held"];

/// A read's answer: a file's text, or both sides of a diff.
#[derive(Clone, PartialEq, Eq)]
pub enum DocumentAnswer {
    File(FileText),
    Diff(FileDiff),
}

/// The page's content for `answer`, a read of `document`, each text side cut to
/// [`MAX_FILE_TEXT`] whatever the daemon sent.
pub fn content_of(
    document: &DocumentRef,
    answer: Result<DocumentAnswer, &LinkError>,
) -> DocumentContent {
    let name = document.name().to_owned();
    match answer {
        Ok(DocumentAnswer::File(text)) => DocumentContent::File {
            name,
            text: bounded_text(text),
        },
        Ok(DocumentAnswer::Diff(diff)) => DocumentContent::Diff {
            name,
            original: bounded_side(diff.original),
            modified: bounded_side(diff.modified),
        },
        Err(LinkError::Client(ClientError::Api { code, message, .. }))
            if WORDED_REFUSALS.contains(&code.as_str()) =>
        {
            DocumentContent::Failed {
                message: message.clone(),
            }
        }
        Err(_) => DocumentContent::Failed {
            message: READ_FAILED_TEXT.to_owned(),
        },
    }
}

/// `text`, cut to [`MAX_FILE_TEXT`] when it is longer.
fn bounded_text(text: FileText) -> FileText {
    match text {
        FileText::Text { text, truncated } => {
            let (text, cut) = bounded(text);
            FileText::Text {
                text,
                truncated: truncated || cut,
            }
        }
        binary @ FileText::Binary { .. } => binary,
    }
}

/// `side`, its text cut to [`MAX_FILE_TEXT`] when it is longer.
fn bounded_side(side: DiffSide) -> DiffSide {
    match side {
        DiffSide::Text { text, truncated } => {
            let (text, cut) = bounded(text);
            DiffSide::Text {
                text,
                truncated: truncated || cut,
            }
        }
        other => other,
    }
}

/// `text` cut to at most [`MAX_FILE_TEXT`] bytes on a character's boundary, and whether it was.
fn bounded(mut text: String) -> (String, bool) {
    if text.len() <= MAX_FILE_TEXT {
        return (text, false);
    }
    let mut end = MAX_FILE_TEXT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    (text, true)
}

/// The rounds of a document's reads: an answer of any round but the latest is dropped.
#[derive(Debug, Default)]
pub struct ReadRounds {
    latest: u64,
}

impl ReadRounds {
    /// A new round, which is now the latest.
    pub fn next_round(&mut self) -> u64 {
        self.latest += 1;
        self.latest
    }

    /// Whether `round` is the latest.
    pub fn is_latest(&self, round: u64) -> bool {
        round == self.latest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login() -> DocumentRef {
        DocumentRef::File {
            path: "src/login.rs".into(),
        }
    }

    fn api(status: u16, code: &str, message: &str) -> LinkError {
        LinkError::Client(ClientError::Api {
            status,
            code: code.to_owned(),
            message: message.to_owned(),
        })
    }

    #[test]
    fn content_of_reads_each_answer() {
        let text = FileText::Text {
            text: "fn main() {}".into(),
            truncated: false,
        };
        assert_eq!(
            content_of(&login(), Ok(DocumentAnswer::File(text.clone()))),
            DocumentContent::File {
                name: "login.rs".into(),
                text,
            }
        );
        let binary = FileText::Binary { size: 42 };
        assert_eq!(
            content_of(&login(), Ok(DocumentAnswer::File(binary.clone()))),
            DocumentContent::File {
                name: "login.rs".into(),
                text: binary,
            }
        );
        let diff = FileDiff {
            base: Some("main".into()),
            original: DiffSide::Absent,
            modified: DiffSide::Text {
                text: "new".into(),
                truncated: false,
            },
        };
        let changed = DocumentRef::Diff {
            copy: "alpha".into(),
            path: "src/login.rs".into(),
            from: None,
        };
        assert_eq!(
            content_of(&changed, Ok(DocumentAnswer::Diff(diff.clone()))),
            DocumentContent::Diff {
                name: "login.rs".into(),
                original: diff.original,
                modified: diff.modified,
            }
        );
        let held = api(409, "program_held", "Claude Code is held.");
        assert_eq!(
            content_of(&login(), Err(&held)),
            DocumentContent::Failed {
                message: "Claude Code is held.".into()
            }
        );
        let timed_out = api(504, "timeout", "the daemon did not answer");
        assert_eq!(
            content_of(&login(), Err(&timed_out)),
            DocumentContent::Failed {
                message: READ_FAILED_TEXT.into()
            }
        );
    }

    #[test]
    fn content_of_cuts_what_a_daemon_sent() {
        let long = "a".repeat(MAX_FILE_TEXT + 10);
        let file = FileText::Text {
            text: long.clone(),
            truncated: false,
        };
        let DocumentContent::File {
            text: FileText::Text { text, truncated },
            ..
        } = content_of(&login(), Ok(DocumentAnswer::File(file)))
        else {
            panic!("a file's text");
        };
        assert_eq!((text.len(), truncated), (MAX_FILE_TEXT, true));

        let side = || DiffSide::Text {
            text: long.clone(),
            truncated: false,
        };
        let diff = FileDiff {
            base: None,
            original: side(),
            modified: side(),
        };
        let DocumentContent::Diff {
            original, modified, ..
        } = content_of(&login(), Ok(DocumentAnswer::Diff(diff)))
        else {
            panic!("a diff");
        };
        for side in [original, modified] {
            let DiffSide::Text { text, truncated } = side else {
                panic!("a text side");
            };
            assert_eq!((text.len(), truncated), (MAX_FILE_TEXT, true));
        }
    }

    #[test]
    fn a_cut_keeps_whole_characters() {
        let text = format!("{}é", "a".repeat(MAX_FILE_TEXT - 1));
        let (cut, was) = bounded(text);
        assert!(was);
        assert_eq!(cut.len(), MAX_FILE_TEXT - 1);
    }

    #[test]
    fn only_the_latest_round_is_read() {
        let mut rounds = ReadRounds::default();
        let first = rounds.next_round();
        let second = rounds.next_round();
        assert!(!rounds.is_latest(first));
        assert!(rounds.is_latest(second));
    }
}
