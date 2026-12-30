//! One consumer's view of an AG-UI stream: chunk expansion, the order rules,
//! and the messages, activity and shared state the events build.
//!
//! A view only: nothing here writes a task, a project or a database, and no
//! tool is run (plan 5A.3).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::{Event, PROTOCOL_VERSION, Parsed, parse};
use crate::{Limits, ProtocolError, Warning, patch};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RunState {
    #[default]
    Idle,
    Running,
    Finished,
    Errored,
}

/// The `subagentRunId` owning an entity; `None` is the parent agent.
type Owner = Option<String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Text,
    Tool,
    Reasoning,
}

/// A chunk stream being assembled, one per owner.
#[derive(Clone, Debug)]
struct Lane {
    kind: Kind,
    id: String,
    /// Text role, or tool call name.
    opener: String,
    /// Text `name`, or tool call `parentMessageId`.
    extra: Option<String>,
}

#[derive(Debug, Default)]
struct Open {
    text: BTreeMap<String, Owner>,
    tools: BTreeMap<String, Owner>,
    reasoning: BTreeMap<String, Owner>,
    spans: BTreeMap<String, Owner>,
    steps: BTreeSet<(Owner, String)>,
    /// Announced subagents; `true` while active.
    subagents: BTreeMap<String, bool>,
    lanes: BTreeMap<Owner, Lane>,
}

#[derive(Debug, Default)]
pub struct Session {
    limits: Limits,
    run: RunState,
    thread_id: Option<String>,
    run_id: Option<String>,
    run_error: Option<String>,
    messages: Vec<Value>,
    state: Value,
    bytes: usize,
    open: Open,
    /// Set after a fatal error: the stream cannot continue.
    failed: bool,
}

fn fail(reason: impl Into<String>) -> ProtocolError {
    ProtocolError::sequence(reason)
}

fn owner_of(message: &Value) -> Owner {
    message.get("subagentRunId").and_then(Value::as_str).map(Into::into)
}

fn agree(owner: &Owner, tag: &Owner, id: &str) -> Result<(), ProtocolError> {
    match tag {
        Some(t) if owner.as_ref() != Some(t) => Err(fail(format!("subagentRunId of '{id}' does not match its opener"))),
        _ => Ok(()),
    }
}

/// Shallow, last write wins (specification, "Metadata").
fn merge_metadata(target: &mut Value, metadata: Option<&Value>) {
    let (Some(target), Some(Value::Object(new))) = (target.as_object_mut(), metadata) else { return };
    let slot = target.entry("metadata").or_insert_with(|| Value::Object(Map::new()));
    if let Some(slot) = slot.as_object_mut() {
        slot.extend(new.clone());
    }
}

fn set_opt(target: &mut Value, key: &str, value: Option<&str>) {
    if let (Some(target), Some(value)) = (target.as_object_mut(), value) {
        target.insert(key.into(), value.into());
    }
}

fn append_str(target: &mut Value, key: &str, delta: &str) {
    if let Some(target) = target.as_object_mut() {
        match target.get_mut(key) {
            Some(Value::String(s)) => s.push_str(delta),
            _ => {
                target.insert(key.into(), delta.into());
            }
        }
    }
}

impl Session {
    pub fn new(limits: Limits) -> Self {
        Self { limits, ..Self::default() }
    }

    /// Start from messages the client already holds.
    pub fn with_messages(limits: Limits, messages: Vec<Value>) -> Result<Self, ProtocolError> {
        let mut session = Self::new(limits);
        session.messages = messages;
        session.recount()?;
        Ok(session)
    }

    pub fn run_state(&self) -> RunState {
        self.run
    }

    pub fn thread_id(&self) -> Option<&str> {
        self.thread_id.as_deref()
    }

    pub fn run_id(&self) -> Option<&str> {
        self.run_id.as_deref()
    }

    /// The message of the last `RUN_ERROR` of the current run.
    pub fn run_error(&self) -> Option<&str> {
        self.run_error.as_deref()
    }

    pub fn messages(&self) -> &[Value] {
        &self.messages
    }

    pub fn state(&self) -> &Value {
        &self.state
    }

    /// Enforce, expand, verify and apply one wire event. Returns what the
    /// application may see.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(Vec<Event>, Vec<Warning>), ProtocolError> {
        let parsed = parse(bytes, &self.limits)?;
        self.push_parsed(parsed)
    }

    pub fn push_parsed(&mut self, parsed: Parsed) -> Result<(Vec<Event>, Vec<Warning>), ProtocolError> {
        if self.failed {
            return Err(fail("the stream already failed"));
        }
        let Parsed { event, mut warnings } = parsed;
        let Some(event) = event else { return Ok((Vec::new(), warnings)) };
        let result = self.charge(&event).and_then(|()| self.accept(event, &mut warnings)).and_then(|out| {
            self.bounded()?;
            Ok(out)
        });
        self.failed = result.is_err();
        result.map(|events| (events, warnings))
    }

    /// Metadata is merged into messages, so it counts towards the session.
    fn charge(&mut self, event: &Event) -> Result<(), ProtocolError> {
        let Some(metadata) = event.metadata() else { return Ok(()) };
        let size = patch::measure(metadata, self.limits.session_bytes, self.limits.depth).ok_or(ProtocolError::Limit("metadata"))?;
        self.grow(size)
    }

    /// The bookkeeping of open and announced things is bounded too.
    fn bounded(&self) -> Result<(), ProtocolError> {
        let o = &self.open;
        let counts = [o.text.len(), o.tools.len(), o.reasoning.len(), o.spans.len(), o.steps.len(), o.subagents.len(), o.lanes.len()];
        if counts.iter().fold(0usize, |n, c| n.saturating_add(*c)) > self.limits.messages {
            return Err(ProtocolError::Limit("open entries"));
        }
        Ok(())
    }

    fn accept(&mut self, event: Event, warnings: &mut Vec<Warning>) -> Result<Vec<Event>, ProtocolError> {
        let mut out = Vec::new();
        match &event {
            Event::TextMessageChunk { .. } | Event::ToolCallChunk { .. } | Event::ReasoningMessageChunk { .. } => {
                self.expand(event, &mut out, warnings)?;
            }
            _ => {
                self.close_lanes_for(&event, &mut out, warnings)?;
                self.apply(&event, warnings)?;
                out.push(event);
            }
        }
        Ok(out)
    }

    fn emit(&mut self, event: Event, out: &mut Vec<Event>, warnings: &mut Vec<Warning>) -> Result<(), ProtocolError> {
        self.apply(&event, warnings)?;
        out.push(event);
        Ok(())
    }

    fn close(&mut self, owner: &Owner, out: &mut Vec<Event>, warnings: &mut Vec<Warning>) -> Result<(), ProtocolError> {
        let Some(lane) = self.open.lanes.remove(owner) else { return Ok(()) };
        let subagent_run_id = owner.clone();
        let end = match lane.kind {
            Kind::Text => Event::TextMessageEnd { message_id: lane.id, subagent_run_id, timestamp: None, raw_event: None, metadata: None },
            Kind::Tool => Event::ToolCallEnd { tool_call_id: lane.id, subagent_run_id, timestamp: None, raw_event: None, metadata: None },
            Kind::Reasoning => Event::ReasoningMessageEnd { message_id: lane.id, subagent_run_id, timestamp: None, raw_event: None, metadata: None },
        };
        self.emit(end, out, warnings)
    }

    fn close_lanes_for(&mut self, event: &Event, out: &mut Vec<Event>, warnings: &mut Vec<Warning>) -> Result<(), ProtocolError> {
        let owners: Vec<Owner> = match event {
            Event::Raw { .. }
            | Event::ActivitySnapshot { .. }
            | Event::ActivityDelta { .. }
            | Event::ReasoningEncryptedValue { .. }
            | Event::SubagentStarted { .. } => Vec::new(),
            Event::RunStarted { .. } | Event::RunFinished { .. } | Event::RunError { .. } | Event::MessagesSnapshot { .. } => {
                self.open.lanes.keys().cloned().collect()
            }
            Event::SubagentFinished { subagent_run_id, .. } | Event::SubagentError { subagent_run_id, .. } => {
                vec![Some(subagent_run_id.clone())]
            }
            _ => {
                // The event's own lane, and any lane assembling the item it names.
                let id = match event {
                    Event::TextMessageStart { message_id, .. }
                    | Event::TextMessageContent { message_id, .. }
                    | Event::TextMessageEnd { message_id, .. }
                    | Event::ReasoningMessageStart { message_id, .. }
                    | Event::ReasoningMessageContent { message_id, .. }
                    | Event::ReasoningMessageEnd { message_id, .. } => Some(message_id),
                    Event::ToolCallStart { tool_call_id, .. } | Event::ToolCallArgs { tool_call_id, .. } | Event::ToolCallEnd { tool_call_id, .. } => {
                        Some(tool_call_id)
                    }
                    _ => None,
                };
                let own: Owner = event.subagent_run_id().map(Into::into);
                let mut owners: Vec<Owner> = self.open.lanes.iter().filter(|(_, l)| Some(&l.id) == id).map(|(o, _)| o.clone()).collect();
                if !owners.contains(&own) {
                    owners.push(own);
                }
                owners
            }
        };
        owners.iter().try_for_each(|o| self.close(o, out, warnings))
    }

    /// The lane a chunk continues, or `None` when it opens a new item.
    fn continued(&self, kind: Kind, id: Option<&str>, tag: &Owner) -> Result<Option<(Owner, Lane)>, ProtocolError> {
        let same_kind = || self.open.lanes.iter().filter(move |(_, l)| l.kind == kind);
        let found = match id {
            Some(id) => same_kind().find(|(_, l)| l.id == id),
            None if tag.is_some() => same_kind().find(|(o, _)| *o == tag),
            None => match same_kind().find(|(o, _)| o.is_none()) {
                Some(parent) => Some(parent),
                None if same_kind().count() > 1 => return Err(fail("ambiguous chunk: several streams are open and it names none")),
                None => same_kind().next(),
            },
        };
        match found {
            Some((owner, lane)) => {
                agree(owner, tag, &lane.id)?;
                Ok(Some((owner.clone(), lane.clone())))
            }
            None => Ok(None),
        }
    }

    fn expand(&mut self, chunk: Event, out: &mut Vec<Event>, warnings: &mut Vec<Warning>) -> Result<(), ProtocolError> {
        let (kind, name) = match chunk {
            Event::TextMessageChunk { .. } => (Kind::Text, "TEXT_MESSAGE_CHUNK"),
            Event::ToolCallChunk { .. } => (Kind::Tool, "TOOL_CALL_CHUNK"),
            _ => (Kind::Reasoning, "REASONING_MESSAGE_CHUNK"),
        };
        let (id, opener, extra, delta, tag, raw_event, metadata) = match chunk {
            Event::TextMessageChunk { message_id, role, name, delta, subagent_run_id, raw_event, metadata, .. } => {
                (message_id, role, name, delta, subagent_run_id, raw_event, metadata)
            }
            Event::ToolCallChunk { tool_call_id, tool_call_name, parent_message_id, delta, subagent_run_id, raw_event, metadata, .. } => {
                (tool_call_id, tool_call_name, parent_message_id, delta, subagent_run_id, raw_event, metadata)
            }
            Event::ReasoningMessageChunk { message_id, delta, subagent_run_id, raw_event, metadata, .. } => {
                (message_id, None, None, delta, subagent_run_id, raw_event, metadata)
            }
            _ => return Err(fail("not a chunk")),
        };
        let mut metadata = metadata;
        let mut raw_event = raw_event;
        let (owner, lane) = match self.continued(kind, id.as_deref(), &tag)? {
            Some((owner, lane)) => {
                let conflict = |field: &str| fail(format!("{name} {field} does not match the open stream's {field}"));
                let (opener_name, extra_name) = match kind {
                    Kind::Text => ("role", "name"),
                    _ => ("toolCallName", "parentMessageId"),
                };
                if opener.as_ref().is_some_and(|o| *o != lane.opener) {
                    return Err(conflict(opener_name));
                }
                if extra.is_some() && extra != lane.extra {
                    return Err(conflict(extra_name));
                }
                (owner, lane)
            }
            None => {
                let id_field = if kind == Kind::Tool { "toolCallId" } else { "messageId" };
                let Some(id) = id else { return Err(fail(format!("First {name} must have a {id_field}"))) };
                let opener = match (kind, opener) {
                    (Kind::Tool, None) => return Err(fail(format!("First {name} must have a toolCallName"))),
                    (Kind::Text, None) => "assistant".into(),
                    (Kind::Reasoning, _) => "reasoning".into(),
                    (_, Some(o)) => o,
                };
                self.close(&tag, out, warnings)?;
                let lane = Lane { kind, id: id.clone(), opener: opener.clone(), extra: extra.clone() };
                let (subagent_run_id, metadata, raw_event) = (tag.clone(), metadata.take(), raw_event.take());
                let start = match kind {
                    Kind::Text => {
                        Event::TextMessageStart { message_id: id, role: Some(opener), name: extra, subagent_run_id, timestamp: None, raw_event, metadata }
                    }
                    Kind::Tool => Event::ToolCallStart {
                        tool_call_id: id,
                        tool_call_name: opener,
                        parent_message_id: extra,
                        subagent_run_id,
                        timestamp: None,
                        raw_event,
                        metadata,
                    },
                    Kind::Reasoning => Event::ReasoningMessageStart { message_id: id, role: opener, subagent_run_id, timestamp: None, raw_event, metadata },
                };
                self.emit(start, out, warnings)?;
                // Registered after START: applying it must not close it.
                self.open.lanes.insert(tag.clone(), lane.clone());
                (tag, lane)
            }
        };
        let (id, subagent_run_id) = (lane.id, owner);
        if let Some(delta) = delta {
            let event = match kind {
                Kind::Text => Event::TextMessageContent { message_id: id, delta, subagent_run_id, timestamp: None, raw_event, metadata },
                Kind::Tool => Event::ToolCallArgs { tool_call_id: id, delta, subagent_run_id, timestamp: None, raw_event, metadata },
                Kind::Reasoning => Event::ReasoningMessageContent { message_id: id, delta, subagent_run_id, timestamp: None, raw_event, metadata },
            };
            self.emit(event, out, warnings)?;
        } else if metadata.is_some() {
            // A chunk carrying only metadata still reaches its item.
            let target = if kind == Kind::Tool { self.tool_call_mut(&id) } else { self.message_mut(&id) };
            if let Some(target) = target {
                merge_metadata(target, metadata.as_ref());
            }
        }
        Ok(())
    }

    fn grow(&mut self, bytes: usize) -> Result<(), ProtocolError> {
        self.bytes = self.bytes.saturating_add(bytes);
        if self.bytes > self.limits.session_bytes {
            return Err(ProtocolError::Limit("session size"));
        }
        Ok(())
    }

    fn recount(&mut self) -> Result<(), ProtocolError> {
        if self.messages.len() > self.limits.messages {
            return Err(ProtocolError::Limit("messages"));
        }
        self.bytes = 0;
        let total = self.messages.iter().try_fold(0usize, |n, m| patch::measure(m, self.limits.session_bytes, self.limits.depth).map(|s| n.saturating_add(s)));
        self.grow(total.ok_or(ProtocolError::Limit("session size"))?)
    }

    fn push_message(&mut self, message: Value) -> Result<(), ProtocolError> {
        if self.messages.len() >= self.limits.messages {
            return Err(ProtocolError::Limit("messages"));
        }
        let size = patch::measure(&message, self.limits.session_bytes, self.limits.depth).ok_or(ProtocolError::Limit("message"))?;
        self.grow(size)?;
        self.messages.push(message);
        Ok(())
    }

    fn message_mut(&mut self, id: &str) -> Option<&mut Value> {
        self.messages.iter_mut().rev().find(|m| m.get("id").and_then(Value::as_str) == Some(id))
    }

    fn tool_call_mut(&mut self, id: &str) -> Option<&mut Value> {
        self.messages
            .iter_mut()
            .rev()
            .filter_map(|m| m.get_mut("toolCalls").and_then(Value::as_array_mut))
            .flatten()
            .find(|c| c.get("id").and_then(Value::as_str) == Some(id))
    }

    fn check_run(&self, event: &Event) -> Result<(), ProtocolError> {
        let start = matches!(event, Event::RunStarted { .. });
        let error = matches!(event, Event::RunError { .. });
        match self.run {
            RunState::Idle if !(start || error) => Err(fail("First event must be 'RUN_STARTED'")),
            RunState::Running if start => Err(fail("Cannot send 'RUN_STARTED' while a run is still active")),
            RunState::Finished if !(start || error) => Err(fail("The run has already finished with 'RUN_FINISHED'")),
            RunState::Errored if !start => Err(fail("The run has already errored with 'RUN_ERROR'")),
            _ => Ok(()),
        }
    }

    fn check_finished(&self) -> Result<(), ProtocolError> {
        let open = &self.open;
        let active: Vec<&String> = open.subagents.iter().filter(|(_, a)| **a).map(|(id, _)| id).collect();
        let what = if !open.text.is_empty() {
            format!("text messages are still active: {:?}", open.text.keys())
        } else if !open.tools.is_empty() {
            format!("tool calls are still active: {:?}", open.tools.keys())
        } else if !open.reasoning.is_empty() || !open.spans.is_empty() {
            "reasoning is still active".into()
        } else if !open.steps.is_empty() {
            "steps are still active".into()
        } else if !active.is_empty() {
            format!("subagents are still active: {active:?}")
        } else {
            return Ok(());
        };
        Err(fail(format!("Cannot send 'RUN_FINISHED' while {what}")))
    }

    fn apply(&mut self, event: &Event, warnings: &mut Vec<Warning>) -> Result<(), ProtocolError> {
        self.check_run(event)?;
        let tag: Owner = event.subagent_run_id().map(Into::into);
        let metadata = event.metadata();
        match event {
            Event::RunStarted { thread_id, run_id, protocol_version, .. } => {
                if let Some(version) = protocol_version {
                    version_warning(version, warnings);
                }
                self.run = RunState::Running;
                self.thread_id = Some(thread_id.clone());
                self.run_id = Some(run_id.clone());
                self.run_error = None;
                self.open = Open::default();
            }
            Event::RunFinished { .. } => {
                self.check_finished()?;
                self.run = RunState::Finished;
            }
            Event::RunError { message, .. } => {
                self.run = RunState::Errored;
                self.run_error = Some(message.clone());
                self.open = Open::default();
            }
            Event::StepStarted { step_name, .. } => {
                if self.open.steps.len() >= self.limits.messages {
                    return Err(ProtocolError::Limit("steps"));
                }
                if !self.open.steps.insert((tag, step_name.clone())) {
                    return Err(fail(format!("Step '{step_name}' is already active")));
                }
            }
            Event::StepFinished { step_name, .. } => {
                if !self.open.steps.remove(&(tag, step_name.clone())) {
                    return Err(fail(format!("Cannot send 'STEP_FINISHED' for step '{step_name}' that was not started")));
                }
            }
            Event::TextMessageStart { message_id, role, name, .. } => {
                self.open_message(Kind::Text, message_id, role.as_deref().unwrap_or("assistant"), &tag)?;
                if let Some(message) = self.message_mut(message_id) {
                    set_opt(message, "name", name.as_deref());
                    merge_metadata(message, metadata);
                }
            }
            Event::ReasoningMessageStart { message_id, role, .. } => {
                self.open_message(Kind::Reasoning, message_id, role, &tag)?;
                if let Some(message) = self.message_mut(message_id) {
                    merge_metadata(message, metadata);
                }
            }
            Event::TextMessageContent { message_id, delta, .. } => self.extend(Kind::Text, message_id, delta, &tag, metadata)?,
            Event::ReasoningMessageContent { message_id, delta, .. } => {
                self.extend(Kind::Reasoning, message_id, delta, &tag, metadata)?;
            }
            Event::TextMessageEnd { message_id, .. } => self.end(Kind::Text, message_id, &tag, metadata)?,
            Event::ReasoningMessageEnd { message_id, .. } => self.end(Kind::Reasoning, message_id, &tag, metadata)?,
            Event::ToolCallStart { tool_call_id, tool_call_name, parent_message_id, .. } => {
                self.start_tool(tool_call_id, tool_call_name, parent_message_id.as_deref(), &tag)?;
                if let Some(call) = self.tool_call_mut(tool_call_id) {
                    merge_metadata(call, metadata);
                }
            }
            Event::ToolCallArgs { tool_call_id, delta, .. } => {
                let owner = self.open.tools.get(tool_call_id).ok_or_else(|| no_active("tool call", tool_call_id))?;
                agree(owner, &tag, tool_call_id)?;
                self.grow(delta.len())?;
                if let Some(call) = self.tool_call_mut(tool_call_id) {
                    merge_metadata(call, metadata);
                    if let Some(function) = call.get_mut("function") {
                        append_str(function, "arguments", delta);
                    }
                }
            }
            Event::ToolCallEnd { tool_call_id, .. } => {
                let owner = self.open.tools.get(tool_call_id).ok_or_else(|| no_active("tool call", tool_call_id))?;
                agree(owner, &tag, tool_call_id)?;
                self.open.tools.remove(tool_call_id);
                if let Some(call) = self.tool_call_mut(tool_call_id) {
                    merge_metadata(call, metadata);
                }
            }
            Event::ToolCallResult { message_id, tool_call_id, content, .. } => {
                let mut message = json!({"id": message_id, "role": "tool", "toolCallId": tool_call_id, "content": content});
                set_opt(&mut message, "subagentRunId", tag.as_deref());
                merge_metadata(&mut message, metadata);
                self.push_message(message)?;
            }
            Event::ReasoningStart { message_id, .. } => {
                if self.open.spans.len() >= self.limits.messages {
                    return Err(ProtocolError::Limit("reasoning spans"));
                }
                if self.open.spans.insert(message_id.clone(), tag).is_some() {
                    return Err(fail(format!("Reasoning '{message_id}' is already active")));
                }
            }
            Event::ReasoningEnd { message_id, .. } => {
                if self.open.spans.remove(message_id).is_none() {
                    return Err(no_active("reasoning", message_id));
                }
            }
            Event::ReasoningEncryptedValue { subtype, entity_id, encrypted_value, .. } => {
                self.grow(encrypted_value.len())?;
                let target = if subtype == "message" { self.message_mut(entity_id) } else { self.tool_call_mut(entity_id) };
                match target {
                    Some(target) => set_opt(target, "encryptedValue", Some(encrypted_value)),
                    None => warnings.push(Warning("dropped an encrypted value for an unknown entity".into())),
                }
            }
            Event::StateSnapshot { snapshot, .. } => {
                patch::measure(snapshot, self.limits.document_bytes, self.limits.depth).ok_or(ProtocolError::Limit("state"))?;
                self.state = snapshot.clone();
            }
            Event::StateDelta { delta, .. } => {
                if let Err(error) = patch::apply(&mut self.state, delta, &self.limits) {
                    warnings.push(Warning(format!("Failed to apply state patch: {error}")));
                }
            }
            Event::MessagesSnapshot { messages, .. } => self.reconcile(messages)?,
            Event::ActivitySnapshot { message_id, activity_type, content, replace, .. } => {
                let size = patch::measure(content, self.limits.document_bytes, self.limits.depth).ok_or(ProtocolError::Limit("activity"))?;
                match self.message_mut(message_id) {
                    Some(message) if message.get("role").and_then(Value::as_str) != Some("activity") => {
                        warnings.push(Warning(format!("activity {message_id} names a message that is not an activity")));
                    }
                    Some(message) => {
                        if replace.unwrap_or(true) {
                            if let Some(o) = message.as_object_mut() {
                                o.insert("content".into(), content.clone());
                                o.insert("activityType".into(), activity_type.clone().into());
                                o.remove("subagentRunId");
                            }
                            set_opt(message, "subagentRunId", tag.as_deref());
                        }
                        merge_metadata(message, metadata);
                        self.grow(size)?;
                    }
                    None => {
                        let mut message = json!({"id": message_id, "role": "activity", "activityType": activity_type, "content": content});
                        set_opt(&mut message, "subagentRunId", tag.as_deref());
                        merge_metadata(&mut message, metadata);
                        self.push_message(message)?;
                    }
                }
            }
            Event::ActivityDelta { message_id, activity_type, patch: ops, .. } => {
                let limits = self.limits;
                let Some(message) = self.message_mut(message_id).filter(|m| m.get("role").and_then(Value::as_str) == Some("activity")) else {
                    warnings.push(Warning(format!("skipped a delta for the unknown activity {message_id}")));
                    return Ok(());
                };
                let mut content = message.get("content").cloned().unwrap_or_default();
                match patch::apply(&mut content, ops, &limits) {
                    Ok(()) if content.is_object() => {
                        if let Some(o) = message.as_object_mut() {
                            o.insert("content".into(), content);
                            o.insert("activityType".into(), activity_type.clone().into());
                        }
                        merge_metadata(message, metadata);
                    }
                    Ok(()) => warnings.push(Warning("skipped an activity patch that leaves no object".into())),
                    Err(error) => warnings.push(Warning(format!("Failed to apply activity patch: {error}"))),
                }
                let size = patch::measure(message, limits.session_bytes, limits.depth).ok_or(ProtocolError::Limit("activity"))?;
                self.grow(size)?;
            }
            Event::SubagentStarted { subagent_run_id, parent_subagent_run_id, .. } => {
                if self.open.subagents.len() >= self.limits.messages {
                    return Err(ProtocolError::Limit("subagents"));
                }
                if self.open.subagents.contains_key(subagent_run_id) {
                    return Err(fail(format!("subagent '{subagent_run_id}' was already started")));
                }
                if let Some(parent) = parent_subagent_run_id.as_ref().filter(|p| !self.open.subagents.contains_key(*p)) {
                    return Err(fail(format!("parent subagent '{parent}' was never started")));
                }
                self.open.subagents.insert(subagent_run_id.clone(), true);
            }
            Event::SubagentFinished { subagent_run_id, .. } => self.end_subagent(subagent_run_id)?,
            Event::SubagentError { subagent_run_id, .. } => {
                self.end_subagent(subagent_run_id)?;
                let gone = Some(subagent_run_id.clone());
                // An errored invocation abandons what it had open.
                self.open.text.retain(|_, o| *o != gone);
                self.open.tools.retain(|_, o| *o != gone);
                self.open.reasoning.retain(|_, o| *o != gone);
                self.open.spans.retain(|_, o| *o != gone);
                self.open.steps.retain(|(o, _)| *o != gone);
            }
            Event::Raw { .. } | Event::Custom { .. } => {}
            Event::TextMessageChunk { .. } | Event::ToolCallChunk { .. } | Event::ReasoningMessageChunk { .. } => {
                return Err(fail("a chunk must be expanded before it is applied"));
            }
        }
        Ok(())
    }

    fn end_subagent(&mut self, id: &str) -> Result<(), ProtocolError> {
        match self.open.subagents.get_mut(id) {
            Some(active) if *active => {
                *active = false;
                Ok(())
            }
            _ => Err(fail(format!("subagent '{id}' is not active"))),
        }
    }

    fn open_map(&mut self, kind: Kind) -> &mut BTreeMap<String, Owner> {
        match kind {
            Kind::Text => &mut self.open.text,
            Kind::Tool => &mut self.open.tools,
            Kind::Reasoning => &mut self.open.reasoning,
        }
    }

    /// Open a text or reasoning message; a closed one with the same id is
    /// reopened and appended to.
    fn open_message(&mut self, kind: Kind, id: &str, role: &str, tag: &Owner) -> Result<(), ProtocolError> {
        if self.open_map(kind).contains_key(id) {
            return Err(fail(format!("message '{id}' is already active")));
        }
        if self.open_map(kind).len() >= self.limits.messages {
            return Err(ProtocolError::Limit("open messages"));
        }
        let owner = match self.message_mut(id) {
            Some(message) => {
                if message.get("role").and_then(Value::as_str) != Some(role) {
                    return Err(fail(format!("role of '{id}' does not match the message it reopens")));
                }
                let owner = owner_of(message);
                agree(&owner, tag, id)?;
                owner
            }
            None => {
                let mut message = json!({"id": id, "role": role, "content": ""});
                set_opt(&mut message, "subagentRunId", tag.as_deref());
                self.push_message(message)?;
                tag.clone()
            }
        };
        self.open_map(kind).insert(id.into(), owner);
        Ok(())
    }

    fn extend(&mut self, kind: Kind, id: &str, delta: &str, tag: &Owner, metadata: Option<&Value>) -> Result<(), ProtocolError> {
        let owner = self.open_map(kind).get(id).cloned().ok_or_else(|| no_active(label(kind), id))?;
        agree(&owner, tag, id)?;
        self.grow(delta.len())?;
        if let Some(message) = self.message_mut(id) {
            append_str(message, "content", delta);
            merge_metadata(message, metadata);
        }
        Ok(())
    }

    fn end(&mut self, kind: Kind, id: &str, tag: &Owner, metadata: Option<&Value>) -> Result<(), ProtocolError> {
        let owner = self.open_map(kind).get(id).cloned().ok_or_else(|| no_active(label(kind), id))?;
        agree(&owner, tag, id)?;
        self.open_map(kind).remove(id);
        if let Some(message) = self.message_mut(id) {
            merge_metadata(message, metadata);
        }
        Ok(())
    }

    fn start_tool(&mut self, id: &str, name: &str, parent: Option<&str>, tag: &Owner) -> Result<(), ProtocolError> {
        if self.open.tools.contains_key(id) {
            return Err(fail(format!("tool call '{id}' is already active")));
        }
        if self.open.tools.len() >= self.limits.messages {
            return Err(ProtocolError::Limit("open tool calls"));
        }
        if let Some(call) = self.tool_call_mut(id) {
            if call.pointer("/function/name").and_then(Value::as_str) != Some(name) {
                return Err(fail(format!("toolCallName of '{id}' does not match the call it reopens")));
            }
            self.open.tools.insert(id.into(), tag.clone());
            return Ok(());
        }
        let parent = parent.unwrap_or(id);
        let call = json!({"id": id, "type": "function", "function": {"name": name, "arguments": ""}});
        self.grow(id.len().saturating_add(name.len()))?;
        let mut owner = tag.clone();
        match self.message_mut(parent).filter(|m| m.get("role").and_then(Value::as_str) == Some("assistant")) {
            Some(message) => {
                let held = owner_of(message);
                agree(&held, tag, id)?;
                owner = held;
                if let Some(o) = message.as_object_mut() {
                    match o.entry("toolCalls").or_insert_with(|| Value::Array(Vec::new())) {
                        Value::Array(calls) if calls.len() < 1000 => calls.push(call),
                        _ => return Err(ProtocolError::Limit("tool calls of one message")),
                    }
                }
            }
            None => {
                let mut message = json!({"id": parent, "role": "assistant", "toolCalls": [call]});
                set_opt(&mut message, "subagentRunId", tag.as_deref());
                self.push_message(message)?;
            }
        }
        self.open.tools.insert(id.into(), owner);
        Ok(())
    }

    /// `MESSAGES_SNAPSHOT`: replace in place, append the new, drop the rest,
    /// except activity and reasoning the producer does not restate at all.
    fn reconcile(&mut self, snapshot: &[Value]) -> Result<(), ProtocolError> {
        let id = |m: &Value| m.get("id").and_then(Value::as_str).map(str::to_owned);
        let role = |m: &Value| m.get("role").and_then(Value::as_str).map(str::to_owned);
        let restated = |r: &str| snapshot.iter().any(|m| role(m).as_deref() == Some(r));
        let (activity, reasoning) = (restated("activity"), restated("reasoning"));
        let mut incoming: BTreeMap<Option<String>, &Value> = snapshot.iter().map(|m| (id(m), m)).collect();
        let mut next: Vec<Value> = Vec::new();
        for message in std::mem::take(&mut self.messages) {
            if let Some(new) = incoming.remove(&id(&message)) {
                next.push(new.clone());
            } else if (!activity && role(&message).as_deref() == Some("activity")) || (!reasoning && role(&message).as_deref() == Some("reasoning")) {
                next.push(message);
            }
        }
        next.extend(snapshot.iter().filter(|m| incoming.remove(&id(m)).is_some()).cloned());
        self.messages = next;
        self.recount()
    }
}

fn label(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "text message",
        Kind::Tool => "tool call",
        Kind::Reasoning => "reasoning message",
    }
}

fn no_active(what: &str, id: &str) -> ProtocolError {
    fail(format!("No active {what} found with ID '{id}'"))
}

fn version_warning(declared: &str, warnings: &mut Vec<Warning>) {
    let parse = |v: &str| {
        let (major, minor) = v.split_once('.')?;
        Some((major.parse::<u32>().ok()?, minor.split('.').next()?.parse::<u32>().ok()?))
    };
    let declared_short: String = declared.chars().take(32).collect();
    match (parse(declared), parse(PROTOCOL_VERSION)) {
        (Some(theirs), Some(ours)) if theirs > ours => {
            warnings.push(Warning(format!("the producer speaks the newer protocol {declared_short}")));
        }
        (Some(_), _) => {}
        (None, _) => warnings.push(Warning(format!("cannot interpret the protocol version '{declared_short}'"))),
    }
}
