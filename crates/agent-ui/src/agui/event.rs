//! The typed form of an enforced event.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Keeps `null` apart from an absent member.
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(d).map(Some)
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Interrupt {
    pub id: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub response_schema: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subagent_run_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Outcome {
    Success {
        #[serde(rename = "pendingToolCallIds", skip_serializing_if = "Option::is_none")]
        pending_tool_call_ids: Option<Vec<String>>,
    },
    Interrupt {
        interrupts: Vec<Interrupt>,
    },
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SubagentOutcome {
    Success,
    Suspended {
        #[serde(rename = "interruptIds", skip_serializing_if = "Option::is_none")]
        interrupt_ids: Option<Vec<String>>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write_input_tokens: Option<u64>,
}

/// The 31 event types of AG-UI 1.0.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Event {
    #[serde(rename = "TEXT_MESSAGE_START")]
    TextMessageStart {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "TEXT_MESSAGE_CONTENT")]
    TextMessageContent {
        #[serde(rename = "messageId")]
        message_id: String,
        delta: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "TEXT_MESSAGE_END")]
    TextMessageEnd {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "TEXT_MESSAGE_CHUNK")]
    TextMessageChunk {
        #[serde(rename = "messageId", skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "TOOL_CALL_START")]
    ToolCallStart {
        #[serde(rename = "toolCallId")]
        tool_call_id: String,
        #[serde(rename = "toolCallName")]
        tool_call_name: String,
        #[serde(rename = "parentMessageId", skip_serializing_if = "Option::is_none")]
        parent_message_id: Option<String>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "TOOL_CALL_ARGS")]
    ToolCallArgs {
        #[serde(rename = "toolCallId")]
        tool_call_id: String,
        delta: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "TOOL_CALL_END")]
    ToolCallEnd {
        #[serde(rename = "toolCallId")]
        tool_call_id: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "TOOL_CALL_CHUNK")]
    ToolCallChunk {
        #[serde(rename = "toolCallId", skip_serializing_if = "Option::is_none")]
        tool_call_id: Option<String>,
        #[serde(rename = "toolCallName", skip_serializing_if = "Option::is_none")]
        tool_call_name: Option<String>,
        #[serde(rename = "parentMessageId", skip_serializing_if = "Option::is_none")]
        parent_message_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "TOOL_CALL_RESULT")]
    ToolCallResult {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "toolCallId")]
        tool_call_id: String,
        content: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        role: Option<String>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "STATE_SNAPSHOT")]
    StateSnapshot {
        snapshot: Value,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "STATE_DELTA")]
    StateDelta {
        delta: Vec<Value>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "MESSAGES_SNAPSHOT")]
    MessagesSnapshot {
        messages: Vec<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "ACTIVITY_SNAPSHOT")]
    ActivitySnapshot {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "activityType")]
        activity_type: String,
        content: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        replace: Option<bool>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "ACTIVITY_DELTA")]
    ActivityDelta {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "activityType")]
        activity_type: String,
        patch: Vec<Value>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "RAW")]
    Raw {
        event: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "CUSTOM")]
    Custom {
        name: String,
        value: Value,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "RUN_STARTED")]
    RunStarted {
        #[serde(rename = "threadId")]
        thread_id: String,
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(rename = "protocolVersion", skip_serializing_if = "Option::is_none")]
        protocol_version: Option<String>,
        #[serde(rename = "parentRunId", skip_serializing_if = "Option::is_none")]
        parent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        input: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "RUN_FINISHED")]
    RunFinished {
        #[serde(rename = "threadId")]
        thread_id: String,
        #[serde(rename = "runId")]
        run_id: String,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        result: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        outcome: Option<Outcome>,
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<Vec<TokenUsage>>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "RUN_ERROR")]
    RunError {
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        usage: Option<Vec<TokenUsage>>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "STEP_STARTED")]
    StepStarted {
        #[serde(rename = "stepName")]
        step_name: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "STEP_FINISHED")]
    StepFinished {
        #[serde(rename = "stepName")]
        step_name: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "REASONING_START")]
    ReasoningStart {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "REASONING_MESSAGE_START")]
    ReasoningMessageStart {
        #[serde(rename = "messageId")]
        message_id: String,
        role: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "REASONING_MESSAGE_CONTENT")]
    ReasoningMessageContent {
        #[serde(rename = "messageId")]
        message_id: String,
        delta: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "REASONING_MESSAGE_END")]
    ReasoningMessageEnd {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "REASONING_MESSAGE_CHUNK")]
    ReasoningMessageChunk {
        #[serde(rename = "messageId", skip_serializing_if = "Option::is_none")]
        message_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        delta: Option<String>,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "REASONING_END")]
    ReasoningEnd {
        #[serde(rename = "messageId")]
        message_id: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "REASONING_ENCRYPTED_VALUE")]
    ReasoningEncryptedValue {
        subtype: String,
        #[serde(rename = "entityId")]
        entity_id: String,
        #[serde(rename = "encryptedValue")]
        encrypted_value: String,
        #[serde(rename = "subagentRunId", skip_serializing_if = "Option::is_none")]
        subagent_run_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "SUBAGENT_STARTED")]
    SubagentStarted {
        #[serde(rename = "subagentRunId")]
        subagent_run_id: String,
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(rename = "parentSubagentRunId", skip_serializing_if = "Option::is_none")]
        parent_subagent_run_id: Option<String>,
        #[serde(rename = "parentToolCallId", skip_serializing_if = "Option::is_none")]
        parent_tool_call_id: Option<String>,
        #[serde(rename = "parentMessageId", skip_serializing_if = "Option::is_none")]
        parent_message_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "SUBAGENT_FINISHED")]
    SubagentFinished {
        #[serde(rename = "subagentRunId")]
        subagent_run_id: String,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        result: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        outcome: Option<SubagentOutcome>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
    #[serde(rename = "SUBAGENT_ERROR")]
    SubagentError {
        #[serde(rename = "subagentRunId")]
        subagent_run_id: String,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        timestamp: Option<Value>,
        #[serde(rename = "rawEvent", skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        raw_event: Option<Value>,
        #[serde(skip_serializing_if = "Option::is_none", default, deserialize_with = "present")]
        metadata: Option<Value>,
    },
}

impl Event {
    /// The subagent the event is attributed to, or speaks about.
    pub fn subagent_run_id(&self) -> Option<&str> {
        match self {
            Self::TextMessageStart { subagent_run_id, .. }
            | Self::TextMessageContent { subagent_run_id, .. }
            | Self::TextMessageEnd { subagent_run_id, .. }
            | Self::TextMessageChunk { subagent_run_id, .. }
            | Self::ToolCallStart { subagent_run_id, .. }
            | Self::ToolCallArgs { subagent_run_id, .. }
            | Self::ToolCallEnd { subagent_run_id, .. }
            | Self::ToolCallChunk { subagent_run_id, .. }
            | Self::ToolCallResult { subagent_run_id, .. }
            | Self::StateSnapshot { subagent_run_id, .. }
            | Self::StateDelta { subagent_run_id, .. }
            | Self::ActivitySnapshot { subagent_run_id, .. }
            | Self::ActivityDelta { subagent_run_id, .. }
            | Self::Raw { subagent_run_id, .. }
            | Self::Custom { subagent_run_id, .. }
            | Self::StepStarted { subagent_run_id, .. }
            | Self::StepFinished { subagent_run_id, .. }
            | Self::ReasoningStart { subagent_run_id, .. }
            | Self::ReasoningMessageStart { subagent_run_id, .. }
            | Self::ReasoningMessageContent { subagent_run_id, .. }
            | Self::ReasoningMessageEnd { subagent_run_id, .. }
            | Self::ReasoningMessageChunk { subagent_run_id, .. }
            | Self::ReasoningEnd { subagent_run_id, .. }
            | Self::ReasoningEncryptedValue { subagent_run_id, .. } => subagent_run_id.as_deref(),
            _ => None,
        }
    }

    pub fn metadata(&self) -> Option<&Value> {
        match self {
            Self::TextMessageStart { metadata, .. }
            | Self::TextMessageContent { metadata, .. }
            | Self::TextMessageEnd { metadata, .. }
            | Self::TextMessageChunk { metadata, .. }
            | Self::ToolCallStart { metadata, .. }
            | Self::ToolCallArgs { metadata, .. }
            | Self::ToolCallEnd { metadata, .. }
            | Self::ToolCallChunk { metadata, .. }
            | Self::ToolCallResult { metadata, .. }
            | Self::StateSnapshot { metadata, .. }
            | Self::StateDelta { metadata, .. }
            | Self::MessagesSnapshot { metadata, .. }
            | Self::ActivitySnapshot { metadata, .. }
            | Self::ActivityDelta { metadata, .. }
            | Self::Raw { metadata, .. }
            | Self::Custom { metadata, .. }
            | Self::RunStarted { metadata, .. }
            | Self::RunFinished { metadata, .. }
            | Self::RunError { metadata, .. }
            | Self::StepStarted { metadata, .. }
            | Self::StepFinished { metadata, .. }
            | Self::ReasoningStart { metadata, .. }
            | Self::ReasoningMessageStart { metadata, .. }
            | Self::ReasoningMessageContent { metadata, .. }
            | Self::ReasoningMessageEnd { metadata, .. }
            | Self::ReasoningMessageChunk { metadata, .. }
            | Self::ReasoningEnd { metadata, .. }
            | Self::ReasoningEncryptedValue { metadata, .. }
            | Self::SubagentStarted { metadata, .. }
            | Self::SubagentFinished { metadata, .. }
            | Self::SubagentError { metadata, .. } => metadata.as_ref(),
        }
    }
}
