//! End to end with a real voice; skipped unless `CFA4_PIPER_MODELS_DIR` (holding
//! `hu_HU-anna-medium.onnx` + `.onnx.json`) and `ORT_DYLIB_PATH` are set. Needs `espeak-ng`.
//! Without the variable the voices are looked for in `/opt/AI-modells/CFA4/piper/`.
#![cfg(feature = "ort")]

use std::io::Cursor;
use std::path::PathBuf;

use cfa4_ai_protocol::{Message, MessageReader};
use cfa4_piper_worker::{engine::load, serve};

#[test]
fn hungarian_text_to_audio() {
    synthesize("hu-hu-anna-medium", r#"{"text":"Szia, vil\u00e1g! 2026. december 5-\u00e9n 14:30 van."}"#, 2.0);
}

#[test]
fn german_text_to_audio() {
    synthesize("de-de-thorsten-medium", r#"{"text":"Am 5. Dezember um 14:30 Uhr kostet es 3,5 Euro."}"#, 2.0);
}

#[test]
fn dutch_text_to_audio() {
    synthesize("nl-nl-mls-medium", r#"{"text":"Op 5 december om 14:30 uur kost het 3,5 euro."}"#, 2.0);
}

#[test]
fn polish_text_to_audio() {
    synthesize("pl-pl-gosia-medium", r#"{"text":"Pięciu 5 grudnia o 14:30 to kosztuje 3 zł."}"#, 2.0);
}

#[test]
fn russian_text_to_audio() {
    synthesize("ru-ru-irina-medium", r#"{"text":"Пятого декабря в 14:30 это стоит 3 руб."}"#, 2.0);
}

#[test]
fn ukrainian_text_to_audio() {
    synthesize("uk-ua-lada-medium", r#"{"text":"П'ятого грудня о 14:30 це коштує 3 грн."}"#, 2.0);
}

#[test]
fn turkish_text_to_audio() {
    synthesize("tr-tr-dfki-medium", r#"{"text":"5 Aralık saat 14:30, fiyatı yüzde 50 indirimle 3 TL."}"#, 2.0);
}

#[test]
fn czech_text_to_audio() {
    synthesize("cs-cz-jirka-medium", r#"{"text":"Pátého prosince 5. v 14:30 to stojí 3 Kč."}"#, 2.0);
}

#[test]
fn swedish_text_to_audio() {
    synthesize("sv-se-nst-medium", r#"{"text":"Den 5 december klockan 14:30 kostar det 3 kr."}"#, 2.0);
}

#[test]
fn danish_text_to_audio() {
    synthesize("da-dk-talesyntese-medium", r#"{"text":"Den 5. december klokken 14:30 koster det 3 kr."}"#, 2.0);
}

#[test]
fn finnish_text_to_audio() {
    synthesize("fi-fi-harri-medium", r#"{"text":"5. joulukuuta kello 14:30 se maksaa 3 euroa."}"#, 2.0);
}

#[test]
fn greek_text_to_audio() {
    synthesize("el-gr-rapunzelina-medium", r#"{"text":"Στις 5 Δεκεμβρίου και ώρα 14:30 κοστίζει 3 ευρώ, δηλαδή 25%."}"#, 2.0);
}

#[test]
fn bulgarian_text_to_audio() {
    synthesize("bg-bg-dimitar-medium", r#"{"text":"На 5 декември в 14:30 струва 3 лв, тоест 25%."}"#, 2.0);
}

#[test]
fn serbian_text_to_audio() {
    synthesize("sr-rs-serbski-institut-medium", r#"{"text":"Dana 5. decembra u 14:30 košta 3 din, odnosno 25%."}"#, 2.0);
}

#[test]
fn slovenian_text_to_audio() {
    synthesize("sl-si-artur-medium", r#"{"text":"Dne 5. decembra ob 14:30 stane 3 evre, torej 25%."}"#, 2.0);
}

#[test]
fn estonian_text_to_audio() {
    synthesize("et-ee-news-medium", r#"{"text":"5. detsembril kell 14:30, see maksab 3 eurot, ehk 25%."}"#, 2.0);
}

#[test]
fn lithuanian_text_to_audio() {
    synthesize("lt-lt-ingute-medium", r#"{"text":"Gruodžio 5 d. 14:30 kainuoja 3 eurai, tai yra 25%."}"#, 2.0);
}

#[test]
fn georgian_text_to_audio() {
    synthesize("ka-ge-natia-medium", r#"{"text":"5. დეკემბერი 14:30, ღირს 3 ევრო, ანუ 25%."}"#, 2.0);
}

#[test]
fn kazakh_text_to_audio() {
    synthesize("kk-kz-issai-high", r#"{"text":"5. желтоқсан 14:30, құны 3 еуро, яғни 25%."}"#, 2.0);
}

#[test]
fn vietnamese_text_to_audio() {
    synthesize("vi-vn-vais1000-medium", r#"{"text":"Ngày 5 tháng 12 lúc 14:30, giá 3 euro, tức là 25%."}"#, 2.0);
}

#[test]
fn indonesian_text_to_audio() {
    synthesize("id-id-news-tts-medium", r#"{"text":"Pada 5 Desember pukul 14:30, harganya 3 euro, yaitu 25%."}"#, 2.0);
}

#[test]
fn telugu_text_to_audio() {
    synthesize("te-in-padmavathi-medium", r#"{"text":"డిసెంబర్ 5న 14:30కు ధర 3 యూరో, అంటే 25%."}"#, 2.0);
}

/// The shared test-model folder (AGENTS.md R9.1), if it holds this voice (`hu-hu-anna-medium` is
/// `hu_HU-anna-medium.onnx`).
fn shared_dir_with(voice: &str) -> Option<PathBuf> {
    let dir = PathBuf::from("/opt/AI-modells/CFA4/piper");
    let wanted = format!("{voice}.onnx");
    let found = std::fs::read_dir(&dir).ok()?.flatten().any(|f| f.file_name().to_string_lossy().to_lowercase().replace('_', "-") == wanted);
    found.then_some(dir)
}

fn synthesize(voice: &str, text: &str, min_secs: f64) {
    let Some(models) = std::env::var_os("CFA4_PIPER_MODELS_DIR").map(PathBuf::from).or_else(|| shared_dir_with(voice)) else {
        eprintln!("CFA4_PIPER_MODELS_DIR not set and {voice} not in /opt/AI-modells/CFA4/piper, skipping");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let padded = text.as_bytes().to_vec();
    let text_len = padded.len();
    std::fs::write(dir.path().join("cfa4-ai-t"), &padded).unwrap();
    std::fs::write(dir.path().join("cfa4-ai-a"), vec![0u8; 8 << 20]).unwrap();
    std::fs::write(dir.path().join("cfa4-ai-i"), vec![0u8; 256]).unwrap();
    let lines = [
        r#"{"type":"hello","id":1,"protocol":{"min":1,"max":3},"host":"test"}"#.to_string(),
        format!(r#"{{"type":"load","id":2,"impl":"piper-{voice}","device":"cpu","weights_dir":"{}"}}"#, models.display()),
        format!(
            r#"{{"type":"run","id":3,"job":"j","impl":"piper-{voice}","device":"cpu","tier":"standard","params":{{}},"inputs":{{"text":{{"shm":"/cfa4-ai-t","offset":0,"len":{text_len},"kind":"json"}}}},"outputs":{{"audio":{{"shm":"/cfa4-ai-a","offset":0,"len":{},"kind":"audio","format":"pcm-f32"}},"info":{{"shm":"/cfa4-ai-i","offset":0,"len":256,"kind":"json"}}}}}}"#,
            8 << 20
        ),
        r#"{"type":"shutdown","id":4}"#.to_string(),
    ];
    let mut out = Vec::new();
    serve(Cursor::new(lines.join("\n") + "\n"), &mut out, &load, dir.path()).unwrap();
    let mut r = MessageReader::new(Cursor::new(out));
    let mut msgs = Vec::new();
    while let Some(m) = r.next_message().unwrap() {
        msgs.push(m);
    }
    let kinds: Vec<_> = msgs.iter().map(Message::kind).collect();
    assert_eq!(kinds, ["caps", "loaded", "result"], "{msgs:?}");
    let Message::Result(res) = &msgs[2] else { panic!() };
    let samples = usize::try_from(res.outputs["audio"].len).unwrap() / 4;
    let secs = samples as f64 / 22_050.0;
    eprintln!("real voice: {secs:.2} s, {} ms", res.metrics.as_ref().and_then(|m| m.elapsed_ms).unwrap_or(0));
    assert!(secs > min_secs && secs < 30.0, "{secs}");
    let audio = std::fs::read(dir.path().join("cfa4-ai-a")).unwrap();
    let peak = audio[..samples * 4].chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]).abs()).fold(0f32, f32::max);
    assert!(peak > 0.05 && peak <= 1.5, "{peak}");
}
