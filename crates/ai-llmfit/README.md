# cfa4-ai-llmfit

MM-F3c (plan `docs/ai/CFA4-MODEL-MANAGER-001.md` §6a, D10, AC-27). The llmfit verdict (`llmfit-core` 1.1.22, MIT, pinned) as a library, for language models only. CFA4 hardware values are written over llmfit's detection and differences are returned for the log. Unknown model: `Unknown`; video/audio/image models: `NotApplicable`. `bench`, `providers`, `update` and `share` of llmfit are never called (`tests/no_network_modules.rs`); the model list is the embedded one, updated only on the user's explicit catalogue update through `cfa4-fetch` (later step).
