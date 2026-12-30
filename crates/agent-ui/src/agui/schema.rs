//! The AG-UI 1.0 shapes (the pinned schema, see the module above).

use crate::shape::{Object, SAFE_INTEGER, Shape, Union, opt, req};

const ANY: Shape = Shape::Any;
const NOT_NULL: Shape = Shape::NotNull;
const STR: Shape = Shape::Str;
const BOOL: Shape = Shape::Bool;
const OPEN: Shape = Shape::OpenObject;
const SAFE_INT: Shape = Shape::Int { min: -SAFE_INTEGER, max: SAFE_INTEGER };
const COUNT: Shape = Shape::Int { min: 0, max: SAFE_INTEGER };
const POINTER: Shape = Shape::Pointer;
const TEXT_ROLE: Shape = Shape::Enum(&["developer", "system", "assistant", "user"]);
const ROLE_TOOL: Shape = Shape::Const("tool");
const ROLE_REASONING: Shape = Shape::Const("reasoning");
const SUBTYPE: Shape = Shape::Enum(&["tool-call", "message"]);

const OP_VALUE: Object = Object { fields: &[req("path", &POINTER), req("value", &ANY)], open: true };
const OP_PATH: Object = Object { fields: &[req("path", &POINTER)], open: true };
const OP_FROM: Object = Object { fields: &[req("from", &POINTER), req("path", &POINTER)], open: true };
const PATCH_OP: Shape = Shape::Union(&Union {
    tag: "op",
    variants: &[("add", &OP_VALUE), ("remove", &OP_PATH), ("replace", &OP_VALUE), ("move", &OP_FROM), ("copy", &OP_FROM), ("test", &OP_VALUE)],
});
const PATCH: Shape = Shape::Array(&PATCH_OP);
const SRC_DATA: Object = Object { fields: &[req("value", &STR), req("mimeType", &STR)], open: false };
const SRC_URL: Object = Object { fields: &[req("value", &STR), opt("mimeType", &STR)], open: false };
const SRC_FILE: Object = Object { fields: &[req("value", &STR), opt("provider", &STR), opt("mimeType", &STR)], open: false };
const SOURCE: Shape = Shape::Union(&Union { tag: "type", variants: &[("data", &SRC_DATA), ("url", &SRC_URL), ("file", &SRC_FILE)] });
const PART_TEXT: Object = Object { fields: &[opt("id", &STR), req("text", &STR), opt("metadata", &NOT_NULL)], open: false };
const PART_MEDIA: Object = Object { fields: &[opt("id", &STR), req("source", &SOURCE), opt("metadata", &NOT_NULL)], open: false };
const PART: Shape = Shape::Union(&Union {
    tag: "type",
    variants: &[("text", &PART_TEXT), ("image", &PART_MEDIA), ("audio", &PART_MEDIA), ("video", &PART_MEDIA), ("document", &PART_MEDIA)],
});
const PARTS: Shape = Shape::Array(&PART);
const CONTENT: Shape = Shape::StringOr(&PARTS);
const FUNCTION: Object = Object { fields: &[req("name", &STR), req("arguments", &STR)], open: false };
const FUNCTION_SHAPE: Shape = Shape::Object(&FUNCTION);
const FUNCTION_TYPE: Shape = Shape::Const("function");
const TOOL_CALL: Object = Object {
    fields: &[req("id", &STR), req("type", &FUNCTION_TYPE), req("function", &FUNCTION_SHAPE), opt("encryptedValue", &STR), opt("metadata", &OPEN)],
    open: false,
};
const TOOL_CALL_SHAPE: Shape = Shape::Object(&TOOL_CALL);
const TOOL_CALLS: Shape = Shape::Array(&TOOL_CALL_SHAPE);
const MSG_PLAIN: Object = Object {
    fields: &[opt("subagentRunId", &STR), req("id", &STR), opt("name", &STR), opt("encryptedValue", &STR), opt("metadata", &OPEN), req("content", &STR)],
    open: false,
};
const MSG_ASSISTANT: Object = Object {
    fields: &[
        opt("subagentRunId", &STR),
        req("id", &STR),
        opt("name", &STR),
        opt("encryptedValue", &STR),
        opt("metadata", &OPEN),
        opt("content", &STR),
        opt("toolCalls", &TOOL_CALLS),
    ],
    open: false,
};
const MSG_USER: Object = Object {
    fields: &[opt("subagentRunId", &STR), req("id", &STR), opt("name", &STR), opt("encryptedValue", &STR), opt("metadata", &OPEN), req("content", &CONTENT)],
    open: false,
};
const MSG_TOOL: Object = Object {
    fields: &[
        opt("subagentRunId", &STR),
        req("id", &STR),
        req("content", &CONTENT),
        req("toolCallId", &STR),
        opt("error", &STR),
        opt("encryptedValue", &STR),
        opt("metadata", &OPEN),
    ],
    open: false,
};
const MSG_ACTIVITY: Object =
    Object { fields: &[opt("subagentRunId", &STR), req("id", &STR), req("activityType", &STR), req("content", &OPEN), opt("metadata", &OPEN)], open: false };
const MSG_REASONING: Object =
    Object { fields: &[opt("subagentRunId", &STR), req("id", &STR), req("content", &STR), opt("encryptedValue", &STR), opt("metadata", &OPEN)], open: false };
const MESSAGE: Shape = Shape::Union(&Union {
    tag: "role",
    variants: &[
        ("developer", &MSG_PLAIN),
        ("system", &MSG_PLAIN),
        ("assistant", &MSG_ASSISTANT),
        ("user", &MSG_USER),
        ("tool", &MSG_TOOL),
        ("activity", &MSG_ACTIVITY),
        ("reasoning", &MSG_REASONING),
    ],
});
const MESSAGES: Shape = Shape::Array(&MESSAGE);
const STATUS: Shape = Shape::Enum(&["resolved", "cancelled"]);
const CONTEXT: Object = Object { fields: &[req("description", &STR), req("value", &STR)], open: false };
const TOOL: Object = Object { fields: &[req("name", &STR), req("description", &STR), opt("parameters", &NOT_NULL), opt("metadata", &OPEN)], open: false };
const RESUME: Object = Object { fields: &[req("interruptId", &STR), req("status", &STATUS), opt("payload", &NOT_NULL), opt("metadata", &OPEN)], open: false };
const CONTEXT_SHAPE: Shape = Shape::Object(&CONTEXT);
const CONTEXTS: Shape = Shape::Array(&CONTEXT_SHAPE);
const TOOL_SHAPE: Shape = Shape::Object(&TOOL);
const TOOLS: Shape = Shape::Array(&TOOL_SHAPE);
const RESUME_SHAPE: Shape = Shape::Object(&RESUME);
const RESUMES: Shape = Shape::Array(&RESUME_SHAPE);
const INPUT_OBJECT: Object = Object {
    fields: &[
        req("threadId", &STR),
        req("runId", &STR),
        opt("protocolVersion", &STR),
        opt("parentRunId", &STR),
        opt("state", &NOT_NULL),
        req("messages", &MESSAGES),
        opt("tools", &TOOLS),
        opt("context", &CONTEXTS),
        opt("forwardedProps", &NOT_NULL),
        opt("resume", &RESUMES),
    ],
    open: false,
};
const INPUT: Shape = Shape::Object(&INPUT_OBJECT);
pub(super) const RUN_AGENT_INPUT: Shape = INPUT;
const INTERRUPT: Object = Object {
    fields: &[
        opt("subagentRunId", &STR),
        req("id", &STR),
        req("reason", &STR),
        opt("message", &STR),
        opt("toolCallId", &STR),
        opt("responseSchema", &OPEN),
        opt("expiresAt", &STR),
        opt("metadata", &OPEN),
    ],
    open: false,
};
const INTERRUPT_SHAPE: Shape = Shape::Object(&INTERRUPT);
const INTERRUPTS: Shape = Shape::Array(&INTERRUPT_SHAPE);
const STRINGS: Shape = Shape::Array(&STR);
const OUT_SUCCESS: Object = Object { fields: &[opt("pendingToolCallIds", &STRINGS)], open: false };
const OUT_INTERRUPT: Object = Object { fields: &[req("interrupts", &Shape::NonEmpty(&INTERRUPTS))], open: false };
const OUT_EMPTY: Object = Object { fields: &[], open: false };
const OUT_SUSPENDED: Object = Object { fields: &[opt("interruptIds", &STRINGS)], open: false };
const OUTCOME: Shape = Shape::Union(&Union { tag: "type", variants: &[("success", &OUT_SUCCESS), ("interrupt", &OUT_INTERRUPT), ("cancelled", &OUT_EMPTY)] });
const SUB_OUTCOME: Shape = Shape::Union(&Union { tag: "type", variants: &[("success", &OUT_EMPTY), ("suspended", &OUT_SUSPENDED)] });
const TOKEN_USAGE: Object = Object {
    fields: &[
        opt("provider", &STR),
        opt("model", &STR),
        opt("inputTokens", &COUNT),
        opt("outputTokens", &COUNT),
        opt("totalTokens", &COUNT),
        opt("reasoningTokens", &COUNT),
        opt("cachedInputTokens", &COUNT),
        opt("cacheWriteInputTokens", &COUNT),
    ],
    open: false,
};
const TOKEN_USAGE_SHAPE: Shape = Shape::Object(&TOKEN_USAGE);
const USAGE: Shape = Shape::Array(&TOKEN_USAGE_SHAPE);

const TEXT_MESSAGE_START: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("messageId", &STR),
        opt("role", &TEXT_ROLE),
        opt("name", &STR),
    ],
    open: false,
};
const TEXT_MESSAGE_CONTENT: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("messageId", &STR),
        req("delta", &STR),
    ],
    open: false,
};
const TEXT_MESSAGE_END: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), opt("subagentRunId", &STR), req("messageId", &STR)],
    open: false,
};
const TEXT_MESSAGE_CHUNK: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        opt("messageId", &STR),
        opt("role", &TEXT_ROLE),
        opt("delta", &STR),
        opt("name", &STR),
    ],
    open: false,
};
const TOOL_CALL_START: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("toolCallId", &STR),
        req("toolCallName", &STR),
        opt("parentMessageId", &STR),
    ],
    open: false,
};
const TOOL_CALL_ARGS: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("toolCallId", &STR),
        req("delta", &STR),
    ],
    open: false,
};
const TOOL_CALL_END: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), opt("subagentRunId", &STR), req("toolCallId", &STR)],
    open: false,
};
const TOOL_CALL_CHUNK: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        opt("toolCallId", &STR),
        opt("toolCallName", &STR),
        opt("parentMessageId", &STR),
        opt("delta", &STR),
    ],
    open: false,
};
const TOOL_CALL_RESULT: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("messageId", &STR),
        req("toolCallId", &STR),
        req("content", &CONTENT),
        opt("role", &ROLE_TOOL),
    ],
    open: false,
};
const STATE_SNAPSHOT: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), opt("subagentRunId", &STR), req("snapshot", &ANY)],
    open: false,
};
const STATE_DELTA: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), opt("subagentRunId", &STR), req("delta", &PATCH)],
    open: false,
};
const MESSAGES_SNAPSHOT: Object =
    Object { fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), req("messages", &MESSAGES)], open: false };
const ACTIVITY_SNAPSHOT: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("messageId", &STR),
        req("activityType", &STR),
        req("content", &OPEN),
        opt("replace", &BOOL),
    ],
    open: false,
};
const ACTIVITY_DELTA: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("messageId", &STR),
        req("activityType", &STR),
        req("patch", &PATCH),
    ],
    open: false,
};
const RAW: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("event", &ANY),
        opt("source", &STR),
    ],
    open: false,
};
const CUSTOM: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("name", &STR),
        req("value", &ANY),
    ],
    open: false,
};
const RUN_STARTED: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        req("threadId", &STR),
        req("runId", &STR),
        opt("protocolVersion", &STR),
        opt("parentRunId", &STR),
        opt("input", &INPUT),
    ],
    open: false,
};
const RUN_FINISHED: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        req("threadId", &STR),
        req("runId", &STR),
        opt("result", &NOT_NULL),
        opt("outcome", &OUTCOME),
        opt("usage", &USAGE),
    ],
    open: false,
};
const RUN_ERROR: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), req("message", &STR), opt("code", &STR), opt("usage", &USAGE)],
    open: false,
};
const STEP_STARTED: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), opt("subagentRunId", &STR), req("stepName", &STR)],
    open: false,
};
const STEP_FINISHED: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), opt("subagentRunId", &STR), req("stepName", &STR)],
    open: false,
};
const REASONING_START: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), opt("subagentRunId", &STR), req("messageId", &STR)],
    open: false,
};
const REASONING_MESSAGE_START: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("messageId", &STR),
        req("role", &ROLE_REASONING),
    ],
    open: false,
};
const REASONING_MESSAGE_CONTENT: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("messageId", &STR),
        req("delta", &STR),
    ],
    open: false,
};
const REASONING_MESSAGE_END: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), opt("subagentRunId", &STR), req("messageId", &STR)],
    open: false,
};
const REASONING_MESSAGE_CHUNK: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        opt("messageId", &STR),
        opt("delta", &STR),
    ],
    open: false,
};
const REASONING_END: Object = Object {
    fields: &[opt("timestamp", &SAFE_INT), opt("rawEvent", &NOT_NULL), opt("metadata", &OPEN), opt("subagentRunId", &STR), req("messageId", &STR)],
    open: false,
};
const REASONING_ENCRYPTED_VALUE: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        opt("subagentRunId", &STR),
        req("subtype", &SUBTYPE),
        req("entityId", &STR),
        req("encryptedValue", &STR),
    ],
    open: false,
};
const SUBAGENT_STARTED: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        req("subagentRunId", &STR),
        req("name", &STR),
        opt("description", &STR),
        opt("parentSubagentRunId", &STR),
        opt("parentToolCallId", &STR),
        opt("parentMessageId", &STR),
    ],
    open: false,
};
const SUBAGENT_FINISHED: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        req("subagentRunId", &STR),
        opt("result", &NOT_NULL),
        opt("outcome", &SUB_OUTCOME),
    ],
    open: false,
};
const SUBAGENT_ERROR: Object = Object {
    fields: &[
        opt("timestamp", &SAFE_INT),
        opt("rawEvent", &NOT_NULL),
        opt("metadata", &OPEN),
        req("subagentRunId", &STR),
        req("message", &STR),
        opt("code", &STR),
    ],
    open: false,
};

pub(super) const EVENT: Shape = Shape::Union(&Union {
    tag: "type",
    variants: &[
        ("TEXT_MESSAGE_START", &TEXT_MESSAGE_START),
        ("TEXT_MESSAGE_CONTENT", &TEXT_MESSAGE_CONTENT),
        ("TEXT_MESSAGE_END", &TEXT_MESSAGE_END),
        ("TEXT_MESSAGE_CHUNK", &TEXT_MESSAGE_CHUNK),
        ("TOOL_CALL_START", &TOOL_CALL_START),
        ("TOOL_CALL_ARGS", &TOOL_CALL_ARGS),
        ("TOOL_CALL_END", &TOOL_CALL_END),
        ("TOOL_CALL_CHUNK", &TOOL_CALL_CHUNK),
        ("TOOL_CALL_RESULT", &TOOL_CALL_RESULT),
        ("STATE_SNAPSHOT", &STATE_SNAPSHOT),
        ("STATE_DELTA", &STATE_DELTA),
        ("MESSAGES_SNAPSHOT", &MESSAGES_SNAPSHOT),
        ("ACTIVITY_SNAPSHOT", &ACTIVITY_SNAPSHOT),
        ("ACTIVITY_DELTA", &ACTIVITY_DELTA),
        ("RAW", &RAW),
        ("CUSTOM", &CUSTOM),
        ("RUN_STARTED", &RUN_STARTED),
        ("RUN_FINISHED", &RUN_FINISHED),
        ("RUN_ERROR", &RUN_ERROR),
        ("STEP_STARTED", &STEP_STARTED),
        ("STEP_FINISHED", &STEP_FINISHED),
        ("REASONING_START", &REASONING_START),
        ("REASONING_MESSAGE_START", &REASONING_MESSAGE_START),
        ("REASONING_MESSAGE_CONTENT", &REASONING_MESSAGE_CONTENT),
        ("REASONING_MESSAGE_END", &REASONING_MESSAGE_END),
        ("REASONING_MESSAGE_CHUNK", &REASONING_MESSAGE_CHUNK),
        ("REASONING_END", &REASONING_END),
        ("REASONING_ENCRYPTED_VALUE", &REASONING_ENCRYPTED_VALUE),
        ("SUBAGENT_STARTED", &SUBAGENT_STARTED),
        ("SUBAGENT_FINISHED", &SUBAGENT_FINISHED),
        ("SUBAGENT_ERROR", &SUBAGENT_ERROR),
    ],
});
