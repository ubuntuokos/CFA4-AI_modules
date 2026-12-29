//! The default ports of local AI servers (C2, §7A.2), from each program's own documentation
//! (checked 2026-12-29). Discovery asks exactly these on `127.0.0.1`, only when the user asks, and
//! adds nothing by itself.

/// One program's default port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KnownServer {
    pub port: u16,
    pub name: &'static str,
}

/// Sources: docs.ollama.com/faq; lmstudio.ai/docs/developer/openai-compat; llama.cpp
/// `tools/server/README.md` (9931; 8080 in earlier releases and its Docker examples);
/// docs.vllm.ai `vllm serve`; docs.sglang.ai.
pub const KNOWN_SERVERS: &[KnownServer] = &[
    KnownServer { port: 11434, name: "Ollama" },
    KnownServer { port: 1234, name: "LM Studio" },
    KnownServer { port: 9931, name: "llama-server" },
    KnownServer { port: 8080, name: "llama-server" },
    KnownServer { port: 8000, name: "vLLM" },
    KnownServer { port: 30000, name: "SGLang" },
];

/// The program that usually listens on `port`. Only a hint: anything may listen there.
#[must_use]
pub fn known_name(port: u16) -> Option<&'static str> {
    KNOWN_SERVERS.iter().find(|s| s.port == port).map(|s| s.name)
}
