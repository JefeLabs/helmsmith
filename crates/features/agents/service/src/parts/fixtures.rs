//! Parts the tests of the parts and of the store build, every path under
//! `/work/`.

use helmsmith_protocol::flow_run::StepState;
use helmsmith_protocol::ids::{ActionRunId, FlowRunId, IntentId};
use helmsmith_protocol::intent::IntentState;
use helmsmith_protocol::parts::{
    Approval, ApprovalState, ApprovalSubject, Ask, AskState, FilePatch, FoldMeta, LinkMeta,
    LinkType, Notice, NoticeMeta, NoticeSeverity, ResourceLink, StepPart, TaskPart, ToolCall,
    ToolCallContent, ToolCallMeta, ToolKind, ToolStatus,
};
use uuid::Uuid;

/// A text output saying `text`.
pub fn text_item(text: &str) -> ToolCallContent {
    super::bound::text_item(text)
}

/// A completed call of `tool`, titled with the tool and `/work/a.rs`, with
/// nothing else.
pub fn call(tool: &str, kind: ToolKind) -> ToolCall {
    ToolCall {
        tool_call_id: "toolu_01".into(),
        title: format!("{tool} /work/a.rs"),
        kind,
        status: ToolStatus::Completed,
        raw_input: None,
        raw_output: None,
        content: vec![],
        locations: vec![],
        meta: ToolCallMeta {
            tool: tool.into(),
            more: false,
            ended_with_turn: false,
            diffs: vec![],
            more_files: None,
            diffs_folded: None,
            sub_agent: None,
        },
    }
}

pub fn file_patch(path: &str, patch: String, added: u32, removed: u32) -> FilePatch {
    FilePatch {
        path: path.into(),
        patch,
        added,
        removed,
        cut: false,
        positions: true,
        texts_omitted: false,
    }
}

/// An artifact: `/work/report.md`.
pub fn link() -> ResourceLink {
    ResourceLink {
        link: LinkType::ResourceLink,
        uri: "file:///work/report.md".into(),
        name: "report.md".into(),
        mime_type: Some("text/markdown".into()),
        title: None,
        size: Some(12),
        meta: LinkMeta {
            relative_path: "report.md".into(),
            more: false,
        },
    }
}

/// A sandbox's notice: "The branch is behind."
pub fn notice() -> Notice {
    Notice {
        title: "The branch is behind.".into(),
        severity: NoticeSeverity::Info,
        meta: NoticeMeta {
            source: "sandbox".into(),
            more: false,
            cli: None,
        },
    }
}

/// An approval of an action run: "Merge octo/alpha#12".
pub fn approval() -> Approval {
    Approval {
        subject: ApprovalSubject::ActionRun {
            id: ActionRunId(Uuid::from_u128(7)),
            plan_digest: Some("sha256:ab12".into()),
        },
        title: "Merge octo/alpha#12".into(),
        summary: "Merges the branch into main.".into(),
        state: ApprovalState::Waiting,
        deadline: None,
        meta: FoldMeta { more: false },
    }
}

/// The agent's question: "Which branch?"
pub fn ask() -> Ask {
    Ask {
        question: "Which branch?".into(),
        state: AskState::Waiting,
        meta: FoldMeta { more: false },
    }
}

/// A flow run's step named "review", running its first attempt.
pub fn step() -> StepPart {
    StepPart {
        run_id: FlowRunId(Uuid::from_u128(8)),
        step: "review".into(),
        kind: "agent".into(),
        state: StepState::Running,
        attempt: 1,
        note: None,
        meta: FoldMeta { more: false },
    }
}

/// An intent titled "Add the export button", queued.
pub fn task() -> TaskPart {
    TaskPart {
        intent_id: IntentId(Uuid::from_u128(9)),
        title: "Add the export button".into(),
        state: IntentState::Queued,
        meta: FoldMeta { more: false },
    }
}
