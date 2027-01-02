//! The real `llama-server` under the real launcher and sandbox. Needs the engine built by
//! `scripts/llm-engine/build.sh` and a GGUF model; without them it prints `SKIPPED`:
//! `CFA4_TEST_LLAMA_SERVER=<llama-server> CFA4_TEST_LLM_MODEL_DIR=<folder with one .gguf>` (default `/opt/AI-modells/CFA4/llm`).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cfa4_ai_protocol::Device;
use cfa4_llm_worker::{Backend, Chunk, LlamaServerBackend, LlamaServerConfig};
use serde_json::json;

#[test]
fn the_confined_engine_loads_a_model_and_generates() {
    // the model folder defaults to the owner's one model folder `/opt/AI-modells/CFA4/llm`
    let models = std::env::var_os("CFA4_TEST_LLM_MODEL_DIR").unwrap_or_else(|| "/opt/AI-modells/CFA4/llm".into());
    let Some(binary) = std::env::var_os("CFA4_TEST_LLAMA_SERVER") else {
        eprintln!("SKIPPED: CFA4_TEST_LLAMA_SERVER is not set");
        return;
    };
    if !std::path::Path::new(&models).is_dir() {
        eprintln!("SKIPPED: {} not found (set CFA4_TEST_LLM_MODEL_DIR)", std::path::Path::new(&models).display());
        return;
    }
    let runtime = tempfile::tempdir().unwrap();
    let backend = LlamaServerBackend::new(LlamaServerConfig {
        binary: std::fs::canonicalize(PathBuf::from(binary)).unwrap(),
        launcher: Some(PathBuf::from(env!("CARGO_BIN_EXE_cfa4-llm-worker"))),
        // optional: a `build.sh --vulkan` engine, to run the same load on GPU 0 under the GPU sandbox
        gpu_binary: std::env::var_os("CFA4_TEST_LLAMA_SERVER_VULKAN").and_then(|p| std::fs::canonicalize(p).ok()),
        vulkan_visible: std::env::var("GGML_VK_VISIBLE_DEVICES").ok(),
        runtime_dir: runtime.path().to_path_buf(),
        threads: 2,
        context: 512,
        load_timeout: Duration::from_secs(120),
    });
    let device = if backend.config.gpu_binary.is_some() { Device::Gpu(0) } else { Device::Cpu };
    let mut model = backend.load(&PathBuf::from(models), device, &|| false).unwrap_or_else(|e| panic!("load: {e:?}"));
    let body = json!({"messages": [{"role": "user", "content": "Árvíztűrő tükörfúrógép"}], "max_tokens": 8, "stream": true,
                      "temperature": 0, "logit_bias": [[97, 100]], "stream_options": {"include_usage": true}});
    let mut answer = String::new();
    let finish = model
        .generate(&body, Instant::now() + Duration::from_secs(120), &mut |c| {
            if let Chunk::Answer(t) = c {
                answer.push_str(t);
            }
            true
        })
        .unwrap_or_else(|e| panic!("generate: {e:?}"));
    // the bias makes a random model answer with token 97, the byte `a`
    assert!(answer.starts_with('a'), "{answer:?}");
    assert!(finish.completion_tokens.is_some_and(|n| n > 0), "{finish:?}");
    assert!(model.rss_mb().is_some_and(|m| m > 0));
}
