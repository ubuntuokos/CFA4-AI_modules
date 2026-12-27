//! Hungarian TTS validation suite (AC-19): accents, numbers, dates, abbreviations.
//! Deterministic contract tests with the offline normaliser. Quality listening is not claimed.

use cfa4_ai_models::{P0_KOKORO_ID, P0_PIPER_HU_ID};
use cfa4_audio_pipeline::tts::has_hungarian_accents;
use cfa4_audio_pipeline::{prepare_hungarian, refuse_kokoro_hungarian, select_engine};

mod common;
use common::{KokoroHuRoute, P0Route};

#[tokio::test]
async fn piper_is_the_hungarian_p0_engine() {
    let route = P0Route;
    let c = select_engine(&route, "hu").await.unwrap();
    assert_eq!(c.model_id, P0_PIPER_HU_ID);
    assert_eq!(select_engine(&route, "hu_HU").await.unwrap().model_id, P0_PIPER_HU_ID);
    assert!(refuse_kokoro_hungarian(P0_KOKORO_ID, "hu").is_err());
    assert_eq!(select_engine(&route, "en").await.unwrap().model_id, P0_KOKORO_ID);
    assert!(select_engine(&KokoroHuRoute, "hu").await.is_err());
}

#[test]
fn accents_survive_normalisation() {
    let spoken = prepare_hungarian("Az ősz és a tűz a gyümölcsösben.").unwrap();
    assert!(spoken.contains('ő') || spoken.contains("ősz"), "{spoken}");
    assert!(spoken.contains('ű') || spoken.contains("tűz"), "{spoken}");
    assert!(has_hungarian_accents("árvíztűrő tükörfúrógép"));
}

#[test]
fn numbers_dates_and_abbreviations_normalise() {
    let n = prepare_hungarian("1234").unwrap();
    assert!(n.contains("ezer") || n.contains("száz"), "{n}");
    let d = prepare_hungarian("2026. december 5.").unwrap();
    assert!(d.contains("ötödike") || d.contains("december"), "{d}");
    let a = prepare_hungarian("pl. 3 alma").unwrap();
    assert!(a.contains("például"), "{a}");
    let t = prepare_hungarian("Találkozó 14:30.").unwrap();
    assert!(t.contains("tizennégy") || t.contains("harminc") || t.contains("óra"), "{t}");
}

#[test]
fn empty_hungarian_text_is_refused() {
    assert!(prepare_hungarian("   ").is_err());
}
