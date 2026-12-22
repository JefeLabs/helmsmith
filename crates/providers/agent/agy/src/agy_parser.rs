//! Parser for the lines of `agy -p --output-format stream-json`.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use futures::stream::BoxStream;
use futures::StreamExt;
use helmsmith_agent_run::run::{FirstStep, RunParser};
use helmsmith_contracts::agent::{HarnessEvent, Refusal};
use helmsmith_contracts::isolation::{StderrLine, StderrSorter};
use helmsmith_protocol::limits::TurnUsage;
use serde_json::Value;

/// What an `interrupted` run says in place of agy's own words.
pub(crate) const INTERRUPTED: &str = "the turn was interrupted";
/// The longest result text kept: a longer one is cut to this many characters,
/// the last of them the mark of a cut.
pub(crate) const RESULT_TEXT_MAX_CHARS: usize = 300;

/// A structured run's `result.structured_output`, kept by the parser for its
/// harness.
pub(crate) type StructuredSlot = Arc<Mutex<Option<serde_json::Value>>>;

/// The longest tool summary kept, in characters.
const SUMMARY_MAX_CHARS: usize = 80;
/// The parameters a tool's summary is taken from, in order of preference.
const SUMMARY_KEYS: [&str; 6] = [
    "CommandLine",
    "Path",
    "AbsolutePath",
    "TargetFile",
    "Query",
    "Url",
];
/// The mark of a cut text, which the masker reads.
const CUT: char = '…';

/// One run's lines. It keeps what a later line needs of an earlier one: the
/// session id, the steps it named, and the tokens its answers used.
pub struct AgyLines {
    /// The run's id, from its `init` line.
    session_id: Option<String>,
    /// The index of every step that gave a block or a tool use.
    seen: BTreeSet<i64>,
    /// The tokens of the `DONE` answers so far: this run's own, where the
    /// `result` line's sum would hold the whole conversation's.
    usage: TurnUsage,
    /// Where a structured run's answer is left.
    slot: Option<StructuredSlot>,
    /// The limit on the run's first step, if it has one.
    first: Option<FirstStep>,
    /// Whether any `step_update` line has been read: the first step's limit
    /// is over from then on, whatever the line gives.
    began: bool,
    /// The model the daemon gave agy (`--model`): only a refusal of this
    /// one is read as a refused option.
    model: Option<String>,
    /// Whether the run gave text or a tool use: a refusal after it is read
    /// as any error.
    worked: bool,
}

impl AgyLines {
    /// The parser of a conversational turn.
    pub fn turn() -> AgyLines {
        AgyLines {
            session_id: None,
            seen: BTreeSet::new(),
            usage: TurnUsage::default(),
            slot: None,
            first: None,
            began: false,
            model: None,
            worked: false,
        }
    }

    /// The parser of a structured run: its answer is left in `slot`.
    pub(crate) fn structured(slot: StructuredSlot) -> AgyLines {
        AgyLines {
            slot: Some(slot),
            ..AgyLines::turn()
        }
    }

    /// The same parser, with a limit on its run's first step.
    pub(crate) fn with_first_step(self, step: FirstStep) -> AgyLines {
        AgyLines {
            first: Some(step),
            ..self
        }
    }

    /// Whether this parser reads a structured run (a polish pass).
    pub(crate) fn is_pass(&self) -> bool {
        self.slot.is_some()
    }

    /// The same parser, for a run given `model` (`--model`), if any.
    pub(crate) fn with_model(self, model: Option<String>) -> AgyLines {
        AgyLines { model, ..self }
    }

    /// An `init` line: the run's id.
    fn init(&mut self, line: &Value) -> Vec<HarnessEvent> {
        let id = str_at(line, "conversation_id");
        self.session_id.clone_from(&id);
        id.map(|session_id| HarnessEvent::SessionStarted { session_id })
            .into_iter()
            .collect()
    }

    /// A `step_update` line.
    fn step(&mut self, line: &Value) -> Vec<HarnessEvent> {
        self.began = true;
        let Some(step) = line.get("step_update") else {
            return Vec::new();
        };
        if present(line, "subagent_info") || present(step, "subagent_info") {
            return Vec::new();
        }
        let new = match step.get("step_index").and_then(Value::as_i64) {
            Some(index) => self.seen.insert(index),
            None => true,
        };
        match str_at(step, "step_type").as_deref() {
            Some("agent_response") => self.answer_step(step, new),
            Some("tool") if new => {
                let used = tool_use(step);
                self.worked |= used.is_some();
                used.into_iter().collect()
            }
            _ => Vec::new(),
        }
    }

    /// An `agent_response` step: its text, and, once `DONE`, its tokens.
    fn answer_step(&mut self, step: &Value, new: bool) -> Vec<HarnessEvent> {
        let mut events = Vec::new();
        if let Some(text) = step
            .get("text_delta")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
        {
            if new {
                events.push(HarnessEvent::TextBlockStarted);
            }
            self.worked |= !text.trim().is_empty();
            events.push(HarnessEvent::AssistantText { text: text.into() });
        }
        if str_at(step, "state").as_deref() == Some("DONE") {
            if let Some(usage) = step.get("usage") {
                let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
                self.usage.input_tokens += count("input_tokens");
                self.usage.output_tokens += count("output_tokens");
                self.usage.cache_read_tokens += count("cache_read_tokens");
            }
        }
        events
    }

    /// The `result` line: this run's tokens, then how it ended.
    fn result(&self, line: &Value) -> Vec<HarnessEvent> {
        let mut events = vec![HarnessEvent::Usage(self.usage)];
        let result = line.get("result").unwrap_or(&Value::Null);
        let error = str_at(result, "error").unwrap_or_default();
        let first = error.lines().next().unwrap_or_default();
        let refused = self
            .model
            .as_deref()
            .filter(|sent| !self.worked && refuses_model(first, sent));
        // A refusal of the model comes before any conversation: one that
        // names none still ends the run, with no session.
        let Some(session_id) = str_at(result, "conversation_id")
            .or_else(|| self.session_id.clone())
            .or_else(|| refused.map(|_| String::new()))
        else {
            return events;
        };
        let completed = |is_error: bool, result_text: Option<String>| HarnessEvent::TurnCompleted {
            session_id: session_id.clone(),
            is_error,
            result_text,
        };
        match str_at(result, "status").as_deref() {
            Some("SUCCESS" | "WAITING") => {
                events.push(completed(false, str_at(result, "response")))
            }
            Some("ERROR")
                if str_at(result, "finished_reason").as_deref() == Some("interrupted") =>
            {
                events.push(HarnessEvent::Stopped);
                events.push(completed(true, Some(INTERRUPTED.into())));
            }
            _ => {
                if let Some(refusal) = refusal_of(&error) {
                    events.push(HarnessEvent::Refusal(refusal));
                }
                let text = if let Some(model) = refused {
                    // The daemon's option, not agy failing: not counted.
                    events.push(HarnessEvent::OptionRefused);
                    Some(unknown_model_text(model, self.slot.is_some()))
                } else {
                    (!first.is_empty()).then(|| cut(first))
                };
                events.push(completed(true, text));
            }
        }
        events
    }

    /// Leaves a structured run's answer in its slot.
    fn keep_answer(&self, line: &Value) {
        let Some(slot) = &self.slot else {
            return;
        };
        let answer = line
            .get("result")
            .and_then(|result| result.get("structured_output"))
            .filter(|answer| answer.is_object());
        if let Some(answer) = answer {
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer.clone());
        }
    }
}

impl RunParser for AgyLines {
    fn line(&mut self, line: &str) -> Result<Vec<HarnessEvent>, String> {
        // The error is a fixed text: it is logged, and it never holds the line.
        let value: Value = serde_json::from_str(line).map_err(|_| NOT_AN_OBJECT.to_owned())?;
        if !value.is_object() {
            return Err(NOT_AN_OBJECT.to_owned());
        }
        Ok(match str_at(&value, "event").as_deref() {
            Some("init") => self.init(&value),
            Some("step_update") => self.step(&value),
            Some("result") => {
                self.keep_answer(&value);
                self.result(&value)
            }
            _ => Vec::new(),
        })
    }

    fn end(&mut self) -> Vec<HarnessEvent> {
        Vec::new()
    }

    fn first_step(&self) -> Option<&FirstStep> {
        self.first.as_ref().filter(|_| !self.began)
    }
}

/// What an unreadable line is logged as.
const NOT_AN_OBJECT: &str = "not a JSON object";

/// The words of agy's refusal of a model it does not know, before any turn:
/// `invalid model selection (...): model <id> is not recognized as a known
/// model or custom model in settings`.
const UNKNOWN_MODEL: &str = " is not recognized as a known model";

/// The longest model name an unknown model's sentence holds: the longest a
/// model name may be.
const MODEL_MAX_CHARS: usize = 100;

/// The model of agy's refusal of a model it does not know, in the first line
/// of its error: `Some("")` when that model cannot be read, `None` for
/// another error.
fn unknown_model_of(first: &str) -> Option<&str> {
    let (head, _) = first.split_once(UNKNOWN_MODEL)?;
    Some(
        head.rsplit_once("model ")
            .map(|(_, model)| model)
            .filter(|model| !model.is_empty() && !model.contains(char::is_whitespace))
            .unwrap_or_default(),
    )
}

/// The words agy's refusal of a model begins with, on stdout and stderr.
const INVALID_MODEL: &str = "invalid model selection";

/// Whether `line` (an error's first line, or a line of stderr) is agy's
/// refusal of `sent`, the very model the daemon gave it: a refusal that
/// names another model is agy's own business, and is read as any error.
fn refuses_model(line: &str, sent: &str) -> bool {
    line.contains(INVALID_MODEL) && unknown_model_of(line) == Some(sent)
}

/// The model the daemon gave agy, once agy's stderr refused it: shared by
/// the turn's stderr reader and its stream.
pub(crate) type RefusedModel = Arc<Mutex<Option<String>>>;

/// agy's stderr, read for its refusal of the model the daemon gave it: every
/// line is the program's, kept in the failure's tail as it was, and a line
/// that refuses that model ([`refuses_model`]) notes it. agy writes its list
/// of models after that line, so the tail may no longer hold it.
pub(crate) struct ModelRefusalReader {
    sent: Option<String>,
    refused: RefusedModel,
}

impl ModelRefusalReader {
    /// A reader of a run given `sent` (`--model`), if any, that notes its
    /// refusal in `refused`.
    pub(crate) fn new(sent: Option<String>, refused: RefusedModel) -> ModelRefusalReader {
        ModelRefusalReader { sent, refused }
    }
}

impl StderrSorter for ModelRefusalReader {
    fn line(&mut self, line: &str) -> StderrLine {
        if let Some(sent) = self
            .sent
            .as_deref()
            .filter(|sent| refuses_model(line, sent))
        {
            self.refused
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get_or_insert_with(|| sent.to_owned());
        }
        StderrLine::Program
    }

    fn sentence(&self) -> Option<String> {
        None
    }
}

/// `events`, with a failure of a run whose stderr refused the model it was
/// given (`refused`), said as a refused option: an
/// [`HarnessEvent::OptionRefused`], then the failure with the daemon's
/// sentence. Only before any result (a run whose result said so already
/// passes as it was) and before the run began (text, a tool use, a part or
/// a call: a failure after that is any run's).
pub(crate) fn with_model_refusal(
    events: BoxStream<'static, HarnessEvent>,
    refused: RefusedModel,
    pass: bool,
) -> BoxStream<'static, HarnessEvent> {
    let (mut ended, mut began) = (false, false);
    events
        .flat_map(move |event| {
            let model = match &event {
                HarnessEvent::TurnCompleted { .. } => {
                    ended = true;
                    None
                }
                HarnessEvent::AssistantText { text } if !text.trim().is_empty() => {
                    began = true;
                    None
                }
                HarnessEvent::ToolUse { .. }
                | HarnessEvent::Part(_)
                | HarnessEvent::CallNotShown => {
                    began = true;
                    None
                }
                HarnessEvent::Failed { .. } if !ended && !began => refused
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone(),
                _ => None,
            };
            let said = match model {
                Some(model) => vec![
                    HarnessEvent::OptionRefused,
                    HarnessEvent::Failed {
                        message: unknown_model_text(&model, pass),
                    },
                ],
                None => vec![event],
            };
            futures::stream::iter(said)
        })
        .boxed()
}

/// The daemon's sentence for agy's refusal of `model`, cut to
/// [`MODEL_MAX_CHARS`], saying where that model is set. A polish pass
/// (`pass`) takes agy's model in Agent defaults. A turn's model is its
/// agent's own, which the agent, or the operation or flow step that started
/// it, sets, else agy's model in Agent defaults: the turn is not told which,
/// so the sentence names each.
fn unknown_model_text(model: &str, pass: bool) -> String {
    let mut chars = model.chars();
    let mut head: String = chars.by_ref().take(MODEL_MAX_CHARS).collect();
    if chars.next().is_some() {
        head.push(CUT);
    }
    if pass {
        format!(
            "agy does not know the model {head}, agy's model in Agent defaults. Choose another there."
        )
    } else {
        format!(
            "agy does not know the model {head}. Choose another where this agent's model is set: \
             on the agent, on the operation or flow step that started it, or for agy in Agent \
             defaults."
        )
    }
}

/// agy's own refusal of its sign-in in an error's text: `API key not valid`
/// (a key it refused) is `AuthenticationFailed`, `authentication required`
/// (no sign-in) is `NotSignedIn`; anything else is none. The one reading of
/// a turn's error result and of a plan run that failed.
pub(crate) fn refusal_of(error: &str) -> Option<Refusal> {
    if error.contains("API key not valid") {
        Some(Refusal::AuthenticationFailed)
    } else if error.contains("authentication required") {
        Some(Refusal::NotSignedIn)
    } else {
        None
    }
}

fn str_at(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Whether `value` has a member `key` that is not null.
fn present(value: &Value, key: &str) -> bool {
    value.get(key).is_some_and(|member| !member.is_null())
}

/// The tool use a `tool` step names: its name, and a summary of its
/// parameters.
fn tool_use(step: &Value) -> Option<HarnessEvent> {
    let info = step.get("tool_info");
    let name = str_at(step, "tool_name").or_else(|| info.and_then(|i| str_at(i, "name")))?;
    let summary = info
        .and_then(|info| info.get("parameters"))
        .map(summarize)
        .unwrap_or_default();
    Some(HarnessEvent::ToolUse { name, summary })
}

/// A short description of a tool call's parameters: the first known one,
/// else the first string in the order of the parameters' names, cut after 80
/// characters. The order is the names' own, whatever order the JSON map keeps
/// its members in, so a summary is the same in every build.
fn summarize(parameters: &Value) -> String {
    let text = SUMMARY_KEYS
        .iter()
        .find_map(|key| parameters.get(key).and_then(Value::as_str))
        .or_else(|| {
            parameters.as_object().and_then(|map| {
                let mut members: Vec<(&String, &Value)> = map.iter().collect();
                members.sort_by_key(|(name, _)| *name);
                members.into_iter().find_map(|(_, value)| value.as_str())
            })
        })
        .unwrap_or_default();
    let mut chars = text.chars();
    let head: String = chars.by_ref().take(SUMMARY_MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}{CUT}")
    } else {
        head
    }
}

/// `text`, or its first 299 characters and the mark of a cut when it is
/// longer than [`RESULT_TEXT_MAX_CHARS`].
fn cut(text: &str) -> String {
    if text.chars().count() <= RESULT_TEXT_MAX_CHARS {
        return text.to_owned();
    }
    let head: String = text.chars().take(RESULT_TEXT_MAX_CHARS - 1).collect();
    format!("{head}{CUT}")
}

#[cfg(test)]
mod tests {
    use helmsmith_contracts::agent::Refusal;
    use helmsmith_protocol::limits::TurnUsage;
    use serde_json::json;

    use super::*;

    const HELLO: &str =
        include_str!("../../../../daemons/runtime/tests/fixtures/agy_stream_hello.jsonl");
    const RESUMED: &str =
        include_str!("../../../../daemons/runtime/tests/fixtures/agy_stream_resumed.jsonl");
    const TOOL_USE: &str =
        include_str!("../../../../daemons/runtime/tests/fixtures/agy_stream_tool_use.jsonl");
    const INTERRUPTED_RUN: &str =
        include_str!("../../../../daemons/runtime/tests/fixtures/agy_stream_interrupted.jsonl");
    const AFTER_STOP: &str = include_str!(
        "../../../../daemons/runtime/tests/fixtures/agy_stream_resumed_after_stop.jsonl"
    );
    const KEY_REFUSED: &str =
        include_str!("../../../../daemons/runtime/tests/fixtures/agy_stream_key_refused.jsonl");
    const STRUCTURED: &str =
        include_str!("../../../../daemons/runtime/tests/fixtures/agy_stream_structured.jsonl");
    const DENIED: &str = include_str!(
        "../../../../daemons/runtime/tests/fixtures/agy_stream_structured_denied.jsonl"
    );

    const HELLO_ID: &str = "11111111-2222-4333-8444-555555555555";

    /// Feeds each line that is not blank to `parser`, in order.
    fn events_of(parser: &mut AgyLines, text: &str) -> Vec<HarnessEvent> {
        text.lines()
            .filter(|line| !line.trim().is_empty())
            .flat_map(|line| {
                parser
                    .line(line)
                    .unwrap_or_else(|e| panic!("a line was not read: {e}"))
            })
            .collect()
    }

    fn events(text: &str) -> Vec<HarnessEvent> {
        events_of(&mut AgyLines::turn(), text)
    }

    fn usage(input: u64, output: u64, cache_read: u64) -> HarnessEvent {
        HarnessEvent::Usage(TurnUsage {
            input_tokens: input,
            output_tokens: output,
            cache_creation_tokens: 0,
            cache_read_tokens: cache_read,
            cost_usd: None,
        })
    }

    fn texts(events: &[HarnessEvent]) -> String {
        events
            .iter()
            .filter_map(|event| match event {
                HarnessEvent::AssistantText { text } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    /// The `result` line of `text`, as the value under `result`.
    fn last_line(text: &str) -> serde_json::Value {
        let line = text.lines().last().unwrap_or_default();
        serde_json::from_str(line).unwrap_or_else(|e| panic!("the last line: {e}"))
    }

    #[test]
    fn the_hello_turn_gives_its_events_in_order() {
        let got = events(HELLO);
        assert_eq!(
            got,
            [
                HarnessEvent::SessionStarted {
                    session_id: HELLO_ID.into()
                },
                HarnessEvent::TextBlockStarted,
                HarnessEvent::AssistantText {
                    text: "hello".into()
                },
                HarnessEvent::AssistantText { text: "\n".into() },
                usage(9511, 1, 0),
                HarnessEvent::TurnCompleted {
                    session_id: HELLO_ID.into(),
                    is_error: false,
                    result_text: Some("hello\n".into()),
                },
            ]
        );
        let result = last_line(HELLO);
        assert_eq!(
            Some(texts(&got).as_str()),
            result["result"]["response"].as_str()
        );
    }

    #[test]
    fn a_resumed_turn_counts_only_its_own_steps() {
        let got = events(RESUMED);
        assert_eq!(
            got,
            [
                HarnessEvent::SessionStarted {
                    session_id: HELLO_ID.into()
                },
                HarnessEvent::TextBlockStarted,
                HarnessEvent::AssistantText {
                    text: "again".into()
                },
                HarnessEvent::AssistantText { text: "\n".into() },
                usage(2251, 1, 7469),
                HarnessEvent::TurnCompleted {
                    session_id: HELLO_ID.into(),
                    is_error: false,
                    result_text: Some("again\n".into()),
                },
            ]
        );
    }

    #[test]
    fn a_turn_with_tools_names_each_tool_once() {
        let got = events(TOOL_USE);
        let tools: Vec<&HarnessEvent> = got
            .iter()
            .filter(|event| matches!(event, HarnessEvent::ToolUse { .. }))
            .collect();
        assert_eq!(
            tools,
            [
                &HarnessEvent::ToolUse {
                    name: "run_command".into(),
                    summary: "ls".into()
                },
                &HarnessEvent::ToolUse {
                    name: "write_file".into(),
                    summary: "/work/note.txt".into()
                },
            ]
        );
        // Step 1 ended with no text: no block began for it, only step 4's.
        let blocks = got
            .iter()
            .filter(|event| **event == HarnessEvent::TextBlockStarted)
            .count();
        assert_eq!(blocks, 1);
        assert!(got.contains(&usage(9520 + 2303, 95 + 2, 7473)), "{got:?}");
    }

    #[test]
    fn a_stopped_turn_counts_only_its_done_steps() {
        let got = events(INTERRUPTED_RUN);
        let id = "66666666-7777-4888-8999-aaaaaaaaaaaa";
        assert_eq!(
            got,
            [
                HarnessEvent::SessionStarted {
                    session_id: id.into()
                },
                HarnessEvent::ToolUse {
                    name: "schedule".into(),
                    summary: "check again later".into()
                },
                usage(9509, 35, 0),
                HarnessEvent::Stopped,
                HarnessEvent::TurnCompleted {
                    session_id: id.into(),
                    is_error: true,
                    result_text: Some(INTERRUPTED.into()),
                },
            ]
        );
    }

    #[test]
    fn an_interrupted_result_is_a_stop() {
        let line = json!({"event":"result","result":{
            "conversation_id":"abc","status":"ERROR","response":"",
            "error":"interrupted","finished_reason":"interrupted"}});
        let got = AgyLines::turn()
            .line(&line.to_string())
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            got,
            [
                usage(0, 0, 0),
                HarnessEvent::Stopped,
                HarnessEvent::TurnCompleted {
                    session_id: "abc".into(),
                    is_error: true,
                    result_text: Some(INTERRUPTED.into()),
                },
            ]
        );
        // An error with another reason is no stop.
        let line = json!({"event":"result","result":{
            "conversation_id":"abc","status":"ERROR","error":"boom","finished_reason":"error"}});
        let got = AgyLines::turn()
            .line(&line.to_string())
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(!got.contains(&HarnessEvent::Stopped), "{got:?}");
    }

    #[test]
    fn a_resumed_turn_after_a_stop_starts_its_block_on_a_done_step() {
        let got = events(AFTER_STOP);
        assert_eq!(
            got[1..4],
            [
                HarnessEvent::TextBlockStarted,
                HarnessEvent::AssistantText {
                    text: "again\n".into()
                },
                usage(2263, 1, 7724),
            ]
        );
    }

    /// The first line of the key-refused fixture's `result.error`.
    fn refused_first_line() -> String {
        let result = last_line(KEY_REFUSED);
        let error = result["result"]["error"].as_str().unwrap_or_default();
        error.lines().next().unwrap_or_default().to_owned()
    }

    fn completed_text(got: &[HarnessEvent]) -> String {
        match got.last() {
            Some(HarnessEvent::TurnCompleted {
                is_error: true,
                result_text: Some(text),
                ..
            }) => text.clone(),
            other => panic!("not an error completion: {other:?}"),
        }
    }

    /// agy's refusal of `model`, before any turn, as agy prints it:
    /// no conversation, its words, then its list of models.
    fn unknown_model_line(model: &str) -> String {
        let error = format!(
            "invalid model selection (--model \"{model}\" --effort \"\"): model {model} is not \
             recognized as a known model or custom model in settings\nAvailable models:\n  \
             Gemini Carbon (Medium)"
        );
        json!({"event":"result","result":{"conversation_id":"","status":"ERROR",
            "response":"","error":error,"num_turns":0,"finished_reason":"error"}})
        .to_string()
    }

    #[test]
    fn an_unknown_model_is_a_refused_option_with_the_daemons_sentence() {
        let got = AgyLines::turn()
            .with_model(Some("gemini-3.8-flash-low".into()))
            .line(&unknown_model_line("gemini-3.8-flash-low"))
            .unwrap_or_else(|e| panic!("the line was not read: {e}"));
        assert_eq!(
            got,
            [
                usage(0, 0, 0),
                HarnessEvent::OptionRefused,
                HarnessEvent::TurnCompleted {
                    session_id: String::new(),
                    is_error: true,
                    result_text: Some(
                        "agy does not know the model gemini-3.8-flash-low. Choose another where \
                         this agent's model is set: on the agent, on the operation or flow step \
                         that started it, or for agy in Agent defaults."
                            .into()
                    ),
                },
            ]
        );
        // No refusal of the sign-in is read in it.
        assert!(!got.iter().any(|e| matches!(e, HarnessEvent::Refusal(_))));
    }

    #[test]
    fn a_refusal_that_names_no_conversation_still_ends_the_run() {
        let mut refusal: Value = serde_json::from_str(&unknown_model_line("gemini-3.8-flash-low"))
            .unwrap_or_else(|e| panic!("the line: {e}"));
        if let Some(result) = refusal["result"].as_object_mut() {
            result.remove("conversation_id");
        }
        let got = AgyLines::turn()
            .with_model(Some("gemini-3.8-flash-low".into()))
            .line(&refusal.to_string())
            .unwrap_or_else(|e| panic!("the line was not read: {e}"));
        assert!(got.contains(&HarnessEvent::OptionRefused), "{got:?}");
        assert!(
            matches!(got.last(), Some(HarnessEvent::TurnCompleted { session_id, is_error: true, .. })
                if session_id.is_empty()),
            "{got:?}"
        );
    }

    #[test]
    fn a_refusal_of_another_model_or_after_work_is_any_error() {
        let refusal = unknown_model_line("gemini-3.8-flash-low");
        let any_error = |got: &[HarnessEvent]| {
            !got.contains(&HarnessEvent::OptionRefused)
                && completed_text(got).starts_with("invalid model selection")
        };
        // Given another model, or none.
        for sent in [Some("gemini-4-carbon-low"), None] {
            let got = AgyLines::turn()
                .with_model(sent.map(str::to_owned))
                .line(&refusal)
                .unwrap_or_else(|e| panic!("the line was not read: {e}"));
            assert!(any_error(&got), "{sent:?}: {got:?}");
        }
        // Given that model, after an answer's text.
        let mut lines = AgyLines::turn().with_model(Some("gemini-3.8-flash-low".into()));
        let text = json!({"event":"step_update","step_update":{"step_index":1,
            "step_type":"agent_response","state":"DONE","text_delta":"hi"}});
        let mut got = events_of(&mut lines, &text.to_string());
        got.extend(events_of(&mut lines, &refusal));
        assert!(any_error(&got), "{got:?}");
    }

    #[test]
    fn an_unknown_models_name_is_kept_to_100_characters() {
        assert_eq!(
            unknown_model_of("model x is not recognized as a known model"),
            Some("x")
        );
        assert_eq!(
            unknown_model_of(" is not recognized as a known model"),
            Some("")
        );
        assert_eq!(unknown_model_of("API key not valid"), None);
        let long = "m".repeat(150);
        let text = unknown_model_text(&long, false);
        assert!(
            text.starts_with(&format!(
                "agy does not know the model {}…. ",
                "m".repeat(100)
            )),
            "{text}"
        );
    }

    #[test]
    fn a_refused_key_is_a_refusal_and_one_line_of_at_most_300_characters() {
        let got = events(KEY_REFUSED);
        assert!(got.contains(&usage(0, 0, 0)), "{got:?}");
        let at = got.len() - 2;
        assert_eq!(
            got[at],
            HarnessEvent::Refusal(Refusal::AuthenticationFailed)
        );
        let text = completed_text(&got);
        assert!(!text.contains('\n'));
        assert!(text.starts_with(
            "agent executor error: generating and executing: Error 400, Message: API key not valid"
        ));
        let first = refused_first_line();
        if first.chars().count() > RESULT_TEXT_MAX_CHARS {
            assert_eq!(text.chars().count(), RESULT_TEXT_MAX_CHARS);
            assert!(text.ends_with('…'));
            let head: String = first.chars().take(RESULT_TEXT_MAX_CHARS - 1).collect();
            assert_eq!(text, format!("{head}…"));
        } else {
            assert_eq!(text, first);
        }
        // A hand-made error of 400 characters is always cut.
        let long = "x".repeat(400);
        let line = json!({"event":"result","result":{
            "conversation_id":"abc","status":"ERROR","error":long,"finished_reason":"error"}});
        let got = AgyLines::turn()
            .line(&line.to_string())
            .unwrap_or_else(|e| panic!("{e}"));
        let text = completed_text(&got);
        assert_eq!(text.chars().count(), 300);
        assert_eq!(text, format!("{}…", "x".repeat(299)));
        // Only its first line is kept.
        let line = json!({"event":"result","result":{
            "conversation_id":"abc","status":"ERROR","error":"first\nsecond"}});
        let got = AgyLines::turn()
            .line(&line.to_string())
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(completed_text(&got), "first");
        // An empty error has no text to show: the turn's own words follow.
        let line = json!({"event":"result","result":{
            "conversation_id":"abc","status":"ERROR","error":""}});
        let got = AgyLines::turn()
            .line(&line.to_string())
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(
            matches!(
                got.last(),
                Some(HarnessEvent::TurnCompleted {
                    is_error: true,
                    result_text: None,
                    ..
                })
            ),
            "{got:?}"
        );
    }

    #[test]
    fn the_first_step_limit_lasts_until_a_step_update() {
        let limit = FirstStep {
            within: std::time::Duration::from_secs(1),
            failure: "made-up failure".into(),
        };
        let mut parser = AgyLines::turn().with_first_step(limit);
        assert!(parser.first_step().is_some(), "before any line");
        let mut lines = HELLO.lines();
        let init = lines.next().unwrap_or_default();
        parser.line(init).unwrap_or_else(|e| panic!("{e}"));
        let held = parser.first_step().map(|step| step.failure.as_str());
        assert_eq!(held, Some("made-up failure"), "after init");
        // A1's `user_input` step is a step update: the limit is over.
        let user_input = lines.next().unwrap_or_default();
        parser.line(user_input).unwrap_or_else(|e| panic!("{e}"));
        assert!(parser.first_step().is_none(), "after the first step");
        // A parser given no limit has none.
        assert!(AgyLines::turn().first_step().is_none());
    }

    #[test]
    fn any_step_update_line_ends_the_limit_even_one_that_gives_no_event() {
        let limit = FirstStep {
            within: std::time::Duration::from_secs(1),
            failure: "made-up failure".into(),
        };
        let nothing = r#"{"event":"step_update"}"#;
        let subagent = r#"{"event":"step_update","subagent_info":{"id":"x"},"step_update":{"step_type":"agent_response","text_delta":"hi"}}"#;
        for line in [nothing, subagent] {
            let mut parser = AgyLines::turn().with_first_step(limit.clone());
            parser.line(line).unwrap_or_else(|e| panic!("{e}"));
            assert!(parser.first_step().is_none(), "{line}");
        }
    }

    #[test]
    fn authentication_required_is_a_refusal_too() {
        let line = json!({"event":"result","result":{
            "conversation_id":"abc","status":"ERROR","finished_reason":"error",
            "error":"authentication required"}});
        let got = AgyLines::turn()
            .line(&line.to_string())
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            got,
            [
                usage(0, 0, 0),
                HarnessEvent::Refusal(Refusal::NotSignedIn),
                HarnessEvent::TurnCompleted {
                    session_id: "abc".into(),
                    is_error: true,
                    result_text: Some("authentication required".into()),
                },
            ]
        );
    }

    #[test]
    fn waiting_is_a_completed_turn() {
        let line = json!({"event":"result","result":{
            "conversation_id":"abc","status":"WAITING","response":"Which file?"}});
        let got = AgyLines::turn()
            .line(&line.to_string())
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            got[1],
            HarnessEvent::TurnCompleted {
                session_id: "abc".into(),
                is_error: false,
                result_text: Some("Which file?".into()),
            }
        );
    }

    /// The summary of a tool step whose parameters are `parameters`.
    fn summary_of(parameters: serde_json::Value) -> String {
        let line = json!({"event":"step_update","step_update":{
            "step_index":1,"state":"ACTIVE","step_type":"tool","tool_name":"a_tool",
            "tool_info":{"name":"a_tool","parameters":parameters}}});
        match AgyLines::turn().line(&line.to_string()).as_deref() {
            Ok([HarnessEvent::ToolUse { summary, .. }]) => summary.clone(),
            other => panic!("not one tool use: {other:?}"),
        }
    }

    #[test]
    fn a_summary_is_the_first_known_parameter_then_the_first_string() {
        let all = json!({"Url":"u","Query":"q","TargetFile":"t","AbsolutePath":"a",
            "Path":"p","CommandLine":"c","Other":"o"});
        assert_eq!(summary_of(all), "c");
        let mut order = vec![
            "CommandLine",
            "Path",
            "AbsolutePath",
            "TargetFile",
            "Query",
            "Url",
        ];
        while !order.is_empty() {
            let params: serde_json::Map<String, serde_json::Value> = order
                .iter()
                .map(|key| ((*key).to_owned(), json!(*key)))
                .collect();
            assert_eq!(summary_of(params.into()), order[0]);
            order.remove(0);
        }
        // No known one: the first string, a number before it passed over.
        assert_eq!(summary_of(json!({"Count":3,"Zeta":"z","Alpha":"a"})), "a");
        assert_eq!(summary_of(json!({"Count":3})), "");
        assert_eq!(summary_of(json!({})), "");
        let long = "y".repeat(90);
        let cut = summary_of(json!({ "CommandLine": long }));
        assert_eq!(cut, format!("{}…", "y".repeat(80)));
        let exact = "z".repeat(80);
        assert_eq!(summary_of(json!({ "CommandLine": exact })), exact);
    }

    #[test]
    fn steps_that_give_nothing() {
        let nothing = |line: serde_json::Value| {
            let got = AgyLines::turn()
                .line(&line.to_string())
                .unwrap_or_else(|e| panic!("{e}"));
            assert!(got.is_empty(), "{line}: {got:?}");
        };
        for step_type in ["user_input", "system_message", "error_message", "finish"] {
            nothing(json!({"event":"step_update","step_update":{
                "step_index":1,"state":"DONE","step_type":step_type}}));
        }
        nothing(json!({"event":"step_update","step_update":{
            "step_index":1,"state":"DONE","step_type":"something_new"}}));
        nothing(json!({"event":"step_update","step_update":{
            "step_index":1,"state":"ACTIVE","step_type":"tool","tool_name":"x",
            "subagent_info":{"id":"made-up"}}}));
        nothing(
            json!({"event":"step_update","subagent_info":{"id":"made-up"},"step_update":{
            "step_index":1,"state":"DONE","step_type":"agent_response","text_delta":"hi"}}),
        );
        // `status` is no `state`: its usage adds nothing.
        let line = json!({"event":"step_update","step_update":{
            "step_index":1,"status":"DONE","step_type":"agent_response",
            "usage":{"input_tokens":5,"output_tokens":5}}});
        let mut parser = AgyLines::turn();
        let first = parser.line(&line.to_string()).unwrap_or_default();
        assert!(first.is_empty());
        let result =
            json!({"event":"result","result":{"conversation_id":"abc","status":"SUCCESS"}});
        let got = parser.line(&result.to_string()).unwrap_or_default();
        assert_eq!(got[0], usage(0, 0, 0));
        // A tool's later update of an index already seen names it no more,
        // whatever its state.
        let mut parser = AgyLines::turn();
        let update = |state: &str| {
            json!({"event":"step_update","step_update":{
                "step_index":2,"state":state,"step_type":"tool","tool_name":"x",
                "tool_info":{"name":"x","parameters":{"Path":"/work/a"}}}})
            .to_string()
        };
        assert_eq!(parser.line(&update("DONE")).unwrap_or_default().len(), 1);
        for state in ["ACTIVE", "DONE", "ERROR"] {
            assert!(parser.line(&update(state)).unwrap_or_default().is_empty());
        }
    }

    #[test]
    fn lines_that_miss_fields_never_panic() {
        let lines = [
            "{}",
            r#"{"event":"step_update"}"#,
            r#"{"event":"result"}"#,
            r#"{"event":"init"}"#,
            r#"{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":7}}"#,
            r#"{"event":7}"#,
            r#"{"event":"result","result":7}"#,
        ];
        for line in lines {
            let got = AgyLines::turn().line(line);
            let events = got.unwrap_or_else(|e| panic!("{line}: {e}"));
            assert!(
                events
                    .iter()
                    .all(|event| !matches!(event, HarnessEvent::TurnCompleted { .. })),
                "{line}: {events:?}"
            );
        }
        assert!(AgyLines::turn().line("{}").unwrap_or_default().is_empty());
        assert_eq!(
            AgyLines::turn()
                .line(r#"{"event":"result"}"#)
                .unwrap_or_default(),
            [usage(0, 0, 0)]
        );
    }

    #[test]
    fn an_unreadable_line_is_logged_without_its_text() {
        let mut parser = AgyLines::turn();
        let Err(e) = parser.line("not json SECRET-made-up") else {
            panic!("an unreadable line was read");
        };
        assert!(!e.contains("SECRET"), "{e}");
        let Err(e) = parser.line("[\"SECRET-made-up\"]") else {
            panic!("a line that is no object was read");
        };
        assert!(!e.contains("SECRET"), "{e}");
    }

    #[test]
    fn a_structured_run_keeps_its_answer() {
        let answer = json!({"current_behavior":"none","kind":"task","questions":[],
            "title":"Add a note file"});
        for (text, tools) in [(STRUCTURED, 0), (DENIED, 2)] {
            let slot = StructuredSlot::default();
            let got = events_of(&mut AgyLines::structured(slot.clone()), text);
            let kept = slot
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert_eq!(kept.as_ref(), Some(&answer));
            let used = got
                .iter()
                .filter(|event| matches!(event, HarnessEvent::ToolUse { .. }))
                .count();
            assert_eq!(used, tools);
            assert!(matches!(
                got.last(),
                Some(HarnessEvent::TurnCompleted {
                    is_error: false,
                    ..
                })
            ));
        }
        // A turn's parser keeps nothing, and a run with no answer leaves the slot empty.
        let slot = StructuredSlot::default();
        events_of(&mut AgyLines::structured(slot.clone()), HELLO);
        assert!(slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none());
    }
}
