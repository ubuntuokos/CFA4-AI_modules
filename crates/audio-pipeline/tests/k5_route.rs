//! K5: audio / TTS / STT / Foley selection goes through RoutePort. Language rule stays.

use cfa4_ai_models::{P0_KOKORO_ID, P0_PIPER_HU_ID, P0_SILERO_ID, P0_WHISPER_ID};
use cfa4_audio_pipeline::route::{CAP_ASR, CAP_TTS, CAP_VAD, require_model, select_foley, select_tts};

mod common;
use common::{KokoroHuRoute, P0Route};

#[tokio::test]
async fn hungarian_tts_is_piper_via_route_port_and_kokoro_is_refused() {
    let c = select_tts(&P0Route, "hu").await.unwrap();
    assert_eq!(c.model_id, P0_PIPER_HU_ID);
    assert!(select_tts(&KokoroHuRoute, "hu").await.is_err());
    assert_eq!(select_tts(&P0Route, "en").await.unwrap().model_id, P0_KOKORO_ID);
}

#[tokio::test]
async fn vad_asr_and_foley_require_the_route_port_choice() {
    require_model(&P0Route, CAP_VAD, P0_SILERO_ID).await.unwrap();
    require_model(&P0Route, CAP_ASR, P0_WHISPER_ID).await.unwrap();
    select_foley(&P0Route, "foley/mock").await.unwrap();
    assert!(require_model(&P0Route, CAP_TTS, "not-a-tts-model").await.is_err());
    assert!(select_foley(&P0Route, "other-foley").await.is_err());
}

#[test]
fn adapter_registry_v1_is_not_in_this_repo() {
    let adapters = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/adapters");
    assert!(!adapters.exists(), "cfa4.adapter/v1 must not be copied into CFA4-AI_modules");
}
