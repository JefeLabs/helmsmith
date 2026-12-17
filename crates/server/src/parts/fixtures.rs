//! Parts the tests of the parts and of the store build, every path under
//! `/work/`.

use helmsmith_protocol::parts::{
    FilePatch, LinkMeta, LinkType, Notice, NoticeMeta, NoticeSeverity, ResourceLink, ToolCall,
    ToolCallContent, ToolCallMeta, ToolKind, ToolStatus,
};

/// A text output saying `text`.
pub(crate) fn text_item(text: &str) -> ToolCallContent {
    super::bound::text_item(text)
}

/// A completed call of `tool`, titled with the tool and `/work/a.rs`, with
/// nothing else.
pub(crate) fn call(tool: &str, kind: ToolKind) -> ToolCall {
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

pub(crate) fn file_patch(path: &str, patch: String, added: u32, removed: u32) -> FilePatch {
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
pub(crate) fn link() -> ResourceLink {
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
pub(crate) fn notice() -> Notice {
    Notice {
        title: "The branch is behind.".into(),
        severity: NoticeSeverity::Info,
        meta: NoticeMeta {
            source: "sandbox".into(),
            more: false,
        },
    }
}
