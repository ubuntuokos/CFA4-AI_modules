//! Conlang → audio-synthesis bridge (CFA4-AUDIO-LAYER-MASTER-PLAN-001 M5).
//!
//! IPA or a language spelling becomes a [`ConlangUtterancePlan`]: phoneme, syllable and sentence
//! times are [`Tick`]s (AC-05). [`ConlangSynthesisRequest`] is an `AudioTts` / `VoiceDesign`
//! payload compatible with `cfa4-ai-runtime-api`, with a deterministic source SHA-256 and an
//! AC-17 provenance digest (model, language id, phoneme-inventory hash, parameters). Nothing here
//! downloads a model or ships weights (R4.7). [`mock_synthesize`] is the offline contract: same
//! request, same digest; empty or invalid IPA is an error, never a panic.

use std::collections::BTreeSet;

use cfa4_time::Tick;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::language::Language;
use crate::phoneme::{CATALOG, PhonemeId};
use crate::settings::Stress;
use crate::word::{MAX_SEGMENTS, Segment, Word};

/// Longest IPA or spelling accepted, in characters.
pub const MAX_IPA_CHARS: usize = 4096;
/// Most phonemes in one utterance.
pub const MAX_PHONEMES: usize = 2048;
/// Default project sample rate (audio-layer D8).
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

const MS_CONSONANT: i64 = 60;
const MS_VOWEL: i64 = 90;
const MS_LONG_VOWEL: i64 = 160;
const MS_STRESS_EXTRA: i64 = 30;
const MS_WORD_GAP: i64 = 80;
const MS_SENTENCE_PAUSE: i64 = 200;
const TEMPO_MIN: u32 = 250;
const TEMPO_MAX: u32 = 4_000;
const PITCH_MIN: u32 = 50_000;
const PITCH_MAX: u32 = 400_000;

/// Why an utterance could not be planned or turned into a synthesis request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SynthError {
    #[error("the IPA or spelling is empty")]
    Empty,
    #[error("the IPA or spelling is longer than {MAX_IPA_CHARS} characters")]
    TooLong,
    #[error("the utterance has more than {MAX_PHONEMES} phonemes")]
    TooManyPhonemes,
    #[error("invalid IPA at character {index}: {reason}")]
    InvalidIpa { index: usize, reason: String },
    #[error("the spelling uses letters this language does not have, or is too long")]
    InvalidSpelling,
    #[error("a word has no vowel")]
    NoVowel,
    #[error("tempo_milli must be in {TEMPO_MIN}..={TEMPO_MAX}")]
    InvalidTempo,
    #[error("pitch_millihz must be in {PITCH_MIN}..={PITCH_MAX}")]
    InvalidPitch,
    #[error("job_id, model_id and trace_id must be 1–256 characters without control characters")]
    InvalidId,
    #[error("the source SHA-256 does not match the utterance")]
    SourceMismatch,
    #[error("the utterance plan is not a contiguous Tick timeline")]
    InvalidPlan,
}

/// Stress marked on a phoneme or syllable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StressMark {
    None,
    Secondary,
    Primary,
}

/// Prosody knobs. Integers only: no `f64` in the timeline (AC-05).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProsodyParams {
    /// 1000 = the default speaking rate. Clamped range 250–4000.
    pub tempo_milli: u32,
    /// Base pitch in millihertz (120_000 = 120 Hz).
    pub pitch_millihz: u32,
}

impl Default for ProsodyParams {
    fn default() -> Self {
        Self { tempo_milli: 1_000, pitch_millihz: 120_000 }
    }
}

impl ProsodyParams {
    fn check(self) -> Result<Self, SynthError> {
        if !(TEMPO_MIN..=TEMPO_MAX).contains(&self.tempo_milli) {
            return Err(SynthError::InvalidTempo);
        }
        if !(PITCH_MIN..=PITCH_MAX).contains(&self.pitch_millihz) {
            return Err(SynthError::InvalidPitch);
        }
        Ok(self)
    }
}

/// One timed phoneme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedPhoneme {
    pub ipa: String,
    pub start: Tick,
    pub duration: Tick,
    pub stress: StressMark,
    pub pitch_millihz: u32,
}

/// One timed syllable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedSyllable {
    pub ipa: String,
    pub start: Tick,
    pub duration: Tick,
    pub stress: StressMark,
    pub phoneme_start: usize,
    pub phoneme_count: usize,
}

/// One timed word (or a pause token with empty IPA).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedWord {
    pub ipa: String,
    pub start: Tick,
    pub duration: Tick,
}

/// Timed prosodic plan of one utterance. Every time is a [`Tick`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConlangUtterancePlan {
    pub language_id: String,
    pub ipa: String,
    pub phonemes: Vec<TimedPhoneme>,
    pub syllables: Vec<TimedSyllable>,
    pub words: Vec<TimedWord>,
    pub sentence_start: Tick,
    pub sentence_end: Tick,
    pub prosody: ProsodyParams,
}

/// Which runtime task the request is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SynthTask {
    AudioTts,
    VoiceDesign,
}

impl SynthTask {
    /// Capability token used by `cfa4-ai-runtime-api`.
    pub fn capability_id(self) -> &'static str {
        match self {
            Self::AudioTts => "tts",
            Self::VoiceDesign => "voice_design",
        }
    }

    fn as_task_name(self) -> &'static str {
        match self {
            Self::AudioTts => "AudioTts",
            Self::VoiceDesign => "VoiceDesign",
        }
    }
}

/// AC-17 provenance extract. No calendar time: the job layer stamps that with `chrono`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProvenanceDigest {
    pub model_id: String,
    pub model_version: String,
    pub language_id: String,
    pub phoneme_inventory_sha256: String,
    pub params_sha256: String,
    pub source_sha256: String,
    pub digest_sha256: String,
}

/// Runtime-compatible synthesis request. Serializes to the JSON an `InferenceRequest` with
/// `AudioTts` / `VoiceDesign` and `Structured` input accepts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConlangSynthesisRequest {
    pub job_id: String,
    pub model_id: String,
    pub trace_id: String,
    pub task: SynthTask,
    pub language_id: String,
    pub model_version: String,
    pub plan: ConlangUtterancePlan,
    pub source_sha256: String,
    pub provenance: ProvenanceDigest,
    pub voice_description: Option<String>,
    pub sample_rate: u32,
}

/// Deterministic offline stand-in for a TTS engine. No model, no audio device, no download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MockSynthesisOutput {
    pub source_sha256: String,
    pub output_sha256: String,
    pub duration: Tick,
    pub sample_rate: u32,
    pub channels: u16,
    pub provenance: ProvenanceDigest,
}

/// SHA-256 hex of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(hex_digit(b >> 4));
        out.push(hex_digit(b & 0x0f));
    }
    out
}

fn hex_digit(n: u8) -> char {
    match n {
        0..=9 => char::from(b'0' + n),
        _ => char::from(b'a' + (n - 10)),
    }
}

/// Inventory hash of the catalogue, or of a language's own phoneme set.
pub fn phoneme_inventory_sha256(ipa_symbols: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let mut set = BTreeSet::new();
    for s in ipa_symbols {
        set.insert(s.as_ref().to_owned());
    }
    let joined = set.into_iter().collect::<Vec<_>>().join("\n");
    sha256_hex(joined.as_bytes())
}

fn catalogue_inventory_sha256() -> String {
    phoneme_inventory_sha256(CATALOG.iter().map(|p| p.ipa))
}

fn language_inventory_sha256(lang: &Language) -> String {
    phoneme_inventory_sha256(lang.phonology.inventory().map(PhonemeId::ipa))
}

fn check_id(value: &str) -> Result<(), SynthError> {
    let n = value.chars().count();
    if n == 0 || n > 256 || value.chars().any(char::is_control) {
        return Err(SynthError::InvalidId);
    }
    Ok(())
}

fn ms_ticks(ms: i64) -> Tick {
    Tick::from_units(ms, 1_000)
}

fn scale_duration(base: Tick, tempo_milli: u32) -> Tick {
    if tempo_milli == 0 {
        return base;
    }
    let scaled = (base.0 as i128).saturating_mul(1_000).checked_div(i128::from(tempo_milli)).unwrap_or(0);
    Tick(i64::try_from(scaled).unwrap_or(i64::MAX))
}

fn pitch_for(base: u32, stress: StressMark) -> u32 {
    match stress {
        StressMark::Primary => base.saturating_add(20_000).min(PITCH_MAX),
        StressMark::Secondary => base.saturating_add(8_000).min(PITCH_MAX),
        StressMark::None => base.saturating_sub(4_000).max(PITCH_MIN),
    }
}

#[derive(Clone, Copy)]
struct ParsedPhone {
    id: PhonemeId,
    long: bool,
    stress: StressMark,
}

#[derive(Clone)]
enum Token {
    Phone(ParsedPhone),
    WordBreak,
    SyllableBreak,
    SentencePause,
}

fn ipa_table() -> Vec<(&'static str, PhonemeId)> {
    let mut rows: Vec<_> = PhonemeId::all().filter_map(|id| id.get().map(|p| (p.ipa, id))).collect();
    rows.sort_by_key(|(ipa, _)| std::cmp::Reverse(ipa.len()));
    rows
}

/// Parses IPA (optional `/…/` or `[…]`, stress, length, syllable dots, spaces).
pub fn parse_ipa(input: &str) -> Result<Vec<(String, bool, StressMark, bool)>, SynthError> {
    let tokens = tokenize_ipa(input)?;
    let mut out = Vec::new();
    for t in tokens {
        match t {
            Token::Phone(p) => {
                let mut ipa = p.id.ipa().to_owned();
                if p.long {
                    ipa.push('ː');
                }
                out.push((ipa, p.long, p.stress, false));
            }
            Token::WordBreak => out.push((String::new(), false, StressMark::None, true)),
            Token::SyllableBreak | Token::SentencePause => {}
        }
    }
    if out.iter().all(|(_, _, _, br)| *br) {
        return Err(SynthError::Empty);
    }
    Ok(out)
}

fn tokenize_ipa(input: &str) -> Result<Vec<Token>, SynthError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(SynthError::Empty);
    }
    if trimmed.chars().count() > MAX_IPA_CHARS {
        return Err(SynthError::TooLong);
    }
    if trimmed.chars().any(char::is_control) {
        return Err(SynthError::InvalidIpa { index: 0, reason: "control character".into() });
    }
    let inner = strip_delimiters(trimmed);
    let table = ipa_table();
    let chars: Vec<char> = inner.chars().collect();
    let mut i = 0usize;
    let mut pending_stress = StressMark::None;
    let mut tokens = Vec::new();
    let mut phones = 0usize;
    while i < chars.len() {
        let Some(&ch) = chars.get(i) else { break };
        if ch.is_whitespace() {
            if !matches!(tokens.last(), Some(Token::WordBreak) | None) {
                tokens.push(Token::WordBreak);
            }
            i = i.saturating_add(1);
            pending_stress = StressMark::None;
            continue;
        }
        if ch == '.' {
            tokens.push(Token::SyllableBreak);
            i = i.saturating_add(1);
            continue;
        }
        if matches!(ch, ',' | ';' | '!' | '?' | '。') && look_ahead_not_ipa(&chars, i, &table) {
            tokens.push(Token::SentencePause);
            i = i.saturating_add(1);
            continue;
        }
        if ch == 'ˈ' {
            pending_stress = StressMark::Primary;
            i = i.saturating_add(1);
            continue;
        }
        if ch == 'ˌ' {
            pending_stress = StressMark::Secondary;
            i = i.saturating_add(1);
            continue;
        }
        if ch == 'ː' || ch == ':' {
            match tokens.last_mut() {
                Some(Token::Phone(p)) if p.id.get().is_some_and(|ph| ph.can_be_long()) => {
                    p.long = true;
                    i = i.saturating_add(1);
                    continue;
                }
                _ => {
                    return Err(SynthError::InvalidIpa { index: i, reason: "length mark without a lengthenable vowel".into() });
                }
            }
        }
        let rest: String = chars.get(i..).unwrap_or(&[]).iter().collect();
        let matched = table.iter().find(|(sym, _)| rest.starts_with(sym));
        let Some(&(sym, id)) = matched else {
            return Err(SynthError::InvalidIpa { index: i, reason: format!("unknown symbol {ch}") });
        };
        phones = phones.saturating_add(1);
        if phones > MAX_PHONEMES {
            return Err(SynthError::TooManyPhonemes);
        }
        tokens.push(Token::Phone(ParsedPhone { id, long: false, stress: pending_stress }));
        pending_stress = StressMark::None;
        i = i.saturating_add(sym.chars().count());
    }
    if phones == 0 {
        return Err(SynthError::Empty);
    }
    Ok(tokens)
}

fn look_ahead_not_ipa(chars: &[char], i: usize, table: &[(&str, PhonemeId)]) -> bool {
    let rest: String = chars.get(i..).unwrap_or(&[]).iter().collect();
    !table.iter().any(|(sym, _)| rest.starts_with(sym))
}

fn strip_delimiters(s: &str) -> &str {
    let mut chars = s.chars();
    let first = chars.next();
    let last = s.chars().next_back();
    if matches!((first, last), (Some('/'), Some('/')) | (Some('['), Some(']'))) && s.chars().count() >= 2 {
        let start = first.map(char::len_utf8).unwrap_or(0);
        let end = s.len().saturating_sub(last.map(char::len_utf8).unwrap_or(0));
        return s.get(start..end).unwrap_or("");
    }
    s
}

fn default_stress_for_word(phones: &[ParsedPhone], stress: Stress) -> Vec<ParsedPhone> {
    if phones.iter().any(|p| p.stress != StressMark::None) {
        return phones.to_vec();
    }
    let word = Word { segments: phones.iter().map(|p| Segment { phoneme: p.id, long: p.long }).collect() };
    let starts = word.syllable_starts(2);
    if starts.len() <= 1 {
        return phones.to_vec();
    }
    let idx = stress.index(starts.len());
    let Some(&mark_at) = starts.get(idx) else {
        return phones.to_vec();
    };
    phones
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mut q = *p;
            if i == mark_at {
                q.stress = StressMark::Primary;
            }
            q
        })
        .collect()
}

fn plan_from_tokens(
    language_id: &str,
    ipa: &str,
    tokens: Vec<Token>,
    prosody: ProsodyParams,
    default_stress: Stress,
) -> Result<ConlangUtterancePlan, SynthError> {
    let prosody = prosody.check()?;
    let mut words_raw: Vec<Vec<ParsedPhone>> = vec![Vec::new()];
    let mut pauses_after: Vec<bool> = vec![false];
    for t in tokens {
        match t {
            Token::Phone(p) => {
                if let Some(w) = words_raw.last_mut() {
                    w.push(p);
                }
            }
            Token::WordBreak => {
                if words_raw.last().is_some_and(|w| !w.is_empty()) {
                    words_raw.push(Vec::new());
                    pauses_after.push(false);
                }
            }
            Token::SyllableBreak => {}
            Token::SentencePause => {
                if let Some(flag) = pauses_after.last_mut() {
                    *flag = true;
                }
            }
        }
    }
    words_raw.retain(|w| !w.is_empty());
    if words_raw.is_empty() {
        return Err(SynthError::Empty);
    }
    if words_raw.iter().any(|w| w.iter().all(|p| !p.id.get().is_some_and(|ph| ph.is_vowel()))) {
        return Err(SynthError::NoVowel);
    }

    let mut phonemes = Vec::new();
    let mut syllables = Vec::new();
    let mut words = Vec::new();
    let mut t = Tick::ZERO;
    let sentence_start = t;

    for (wi, raw) in words_raw.iter().enumerate() {
        let phones = default_stress_for_word(raw, default_stress);
        let word_start = t;
        let word = Word { segments: phones.iter().map(|p| Segment { phoneme: p.id, long: p.long }).collect() };
        if word.segments.len() > MAX_SEGMENTS {
            return Err(SynthError::TooManyPhonemes);
        }
        let starts = word.syllable_starts(2);
        let mut syl_i = 0usize;
        let mut current_syl_start = t;
        let mut current_syl_phones = 0usize;
        let mut current_syl_ipa = String::new();
        let mut current_syl_stress = StressMark::None;
        let phoneme_base = phonemes.len();

        for (pi, phone) in phones.iter().enumerate() {
            if starts.get(syl_i + 1).copied() == Some(pi) && current_syl_phones > 0 {
                let dur = t.0.saturating_sub(current_syl_start.0);
                syllables.push(TimedSyllable {
                    ipa: current_syl_ipa.clone(),
                    start: Tick(current_syl_start.0),
                    duration: Tick(dur),
                    stress: current_syl_stress,
                    phoneme_start: phoneme_base + pi.saturating_sub(current_syl_phones),
                    phoneme_count: current_syl_phones,
                });
                syl_i = syl_i.saturating_add(1);
                current_syl_start = t;
                current_syl_phones = 0;
                current_syl_ipa.clear();
                current_syl_stress = StressMark::None;
            }
            let is_vowel = phone.id.get().is_some_and(|p| p.is_vowel());
            let mut ms = if is_vowel { if phone.long { MS_LONG_VOWEL } else { MS_VOWEL } } else { MS_CONSONANT };
            if phone.stress == StressMark::Primary {
                ms = ms.saturating_add(MS_STRESS_EXTRA);
            }
            let duration = scale_duration(ms_ticks(ms), prosody.tempo_milli);
            let mut ipa_sym = phone.id.ipa().to_owned();
            if phone.long {
                ipa_sym.push('ː');
            }
            if phone.stress != StressMark::None {
                current_syl_stress = phone.stress;
            }
            current_syl_ipa.push_str(&ipa_sym);
            current_syl_phones = current_syl_phones.saturating_add(1);
            phonemes.push(TimedPhoneme {
                ipa: ipa_sym,
                start: t,
                duration,
                stress: phone.stress,
                pitch_millihz: pitch_for(prosody.pitch_millihz, phone.stress),
            });
            t = Tick(t.0.saturating_add(duration.0));
        }
        if current_syl_phones > 0 {
            let dur = t.0.saturating_sub(current_syl_start.0);
            syllables.push(TimedSyllable {
                ipa: current_syl_ipa,
                start: current_syl_start,
                duration: Tick(dur),
                stress: current_syl_stress,
                phoneme_start: phonemes.len().saturating_sub(current_syl_phones),
                phoneme_count: current_syl_phones,
            });
        }
        let word_ipa = phones
            .iter()
            .map(|p| {
                let mut s = p.id.ipa().to_owned();
                if p.long {
                    s.push('ː');
                }
                s
            })
            .collect::<String>();
        words.push(TimedWord { ipa: word_ipa, start: word_start, duration: Tick(t.0.saturating_sub(word_start.0)) });

        let last = wi + 1 == words_raw.len();
        if !last {
            let gap_ms = if pauses_after.get(wi).copied().unwrap_or(false) { MS_SENTENCE_PAUSE } else { MS_WORD_GAP };
            t = Tick(t.0.saturating_add(scale_duration(ms_ticks(gap_ms), prosody.tempo_milli).0));
        } else if pauses_after.get(wi).copied().unwrap_or(false) {
            t = Tick(t.0.saturating_add(scale_duration(ms_ticks(MS_SENTENCE_PAUSE), prosody.tempo_milli).0));
        }
    }

    let plan =
        ConlangUtterancePlan { language_id: language_id.to_owned(), ipa: ipa.to_owned(), phonemes, syllables, words, sentence_start, sentence_end: t, prosody };
    validate_plan(&plan)?;
    Ok(plan)
}

/// Checks that phoneme times form a contiguous non-overlapping Tick timeline inside the sentence.
pub fn validate_plan(plan: &ConlangUtterancePlan) -> Result<(), SynthError> {
    if plan.phonemes.is_empty() {
        return Err(SynthError::Empty);
    }
    if plan.sentence_end.0 < plan.sentence_start.0 {
        return Err(SynthError::InvalidPlan);
    }
    let mut prev_end = plan.sentence_start;
    for p in &plan.phonemes {
        if p.duration.0 <= 0 || p.start.0 < prev_end.0 {
            return Err(SynthError::InvalidPlan);
        }
        prev_end = Tick(p.start.0.saturating_add(p.duration.0));
        if prev_end.0 > plan.sentence_end.0 {
            return Err(SynthError::InvalidPlan);
        }
    }
    for s in &plan.syllables {
        if s.duration.0 <= 0 || s.start.0 < plan.sentence_start.0 {
            return Err(SynthError::InvalidPlan);
        }
        let end = s.start.0.saturating_add(s.duration.0);
        if end > plan.sentence_end.0 {
            return Err(SynthError::InvalidPlan);
        }
        let _ = plan.phonemes.get(s.phoneme_start).ok_or(SynthError::InvalidPlan)?;
    }
    Ok(())
}

/// Plans an IPA string with the catalogue inventory (no generated language required).
pub fn plan_ipa(ipa: &str, language_id: &str, prosody: ProsodyParams) -> Result<ConlangUtterancePlan, SynthError> {
    let tokens = tokenize_ipa(ipa)?;
    plan_from_tokens(language_id, ipa.trim(), tokens, prosody, Stress::Penultimate)
}

impl Language {
    /// Plans a spelling in this language (words separated by spaces).
    pub fn plan_spelling(&self, spelling: &str, prosody: ProsodyParams) -> Result<ConlangUtterancePlan, SynthError> {
        let trimmed = spelling.trim();
        if trimmed.is_empty() {
            return Err(SynthError::Empty);
        }
        if trimmed.chars().count() > MAX_IPA_CHARS {
            return Err(SynthError::TooLong);
        }
        let orthography = self.phonology.orthography();
        let mut ipa_parts = Vec::new();
        for word in trimmed.split_whitespace() {
            let parsed = orthography.read(word).ok_or(SynthError::InvalidSpelling)?;
            if parsed.syllable_count() == 0 {
                return Err(SynthError::NoVowel);
            }
            ipa_parts.push(self.ipa(&parsed));
        }
        let ipa = ipa_parts.join(" ");
        self.plan_ipa(&ipa, prosody)
    }

    /// Plans an IPA string, using this language's stress when the IPA has no stress marks.
    pub fn plan_ipa(&self, ipa: &str, prosody: ProsodyParams) -> Result<ConlangUtterancePlan, SynthError> {
        let tokens = tokenize_ipa(ipa)?;
        plan_from_tokens(&self.tag, ipa.trim(), tokens, prosody, self.phonology.stress)
    }

    /// Builds a runtime-compatible synthesis request for this language.
    pub fn synthesis_request(
        &self,
        plan: ConlangUtterancePlan,
        task: SynthTask,
        job_id: &str,
        model_id: &str,
        model_version: &str,
        trace_id: &str,
        voice_description: Option<String>,
    ) -> Result<ConlangSynthesisRequest, SynthError> {
        build_request(plan, task, job_id, model_id, model_version, trace_id, voice_description, language_inventory_sha256(self))
    }
}

/// Builds a request from a plan that is not tied to a generated [`Language`].
pub fn synthesis_request(
    plan: ConlangUtterancePlan,
    task: SynthTask,
    job_id: &str,
    model_id: &str,
    model_version: &str,
    trace_id: &str,
    voice_description: Option<String>,
) -> Result<ConlangSynthesisRequest, SynthError> {
    build_request(plan, task, job_id, model_id, model_version, trace_id, voice_description, catalogue_inventory_sha256())
}

fn params_sha256(plan: &ConlangUtterancePlan, task: SynthTask, sample_rate: u32, voice: Option<&str>) -> String {
    let canon = format!(
        "tempo_milli={}\npitch_millihz={}\ntask={}\nsample_rate={}\nvoice={}\n",
        plan.prosody.tempo_milli,
        plan.prosody.pitch_millihz,
        task.capability_id(),
        sample_rate,
        voice.unwrap_or("")
    );
    sha256_hex(canon.as_bytes())
}

fn source_sha256(plan: &ConlangUtterancePlan, language_id: &str, inventory: &str, params: &str) -> String {
    let canon = format!("conlang-synth-v1\nlanguage_id={language_id}\nipa={}\ninventory={inventory}\nparams={params}\n", plan.ipa);
    sha256_hex(canon.as_bytes())
}

fn provenance_digest(p: &ProvenanceDigest) -> String {
    let canon = format!(
        "model_id={}\nmodel_version={}\nlanguage_id={}\nphoneme_inventory_sha256={}\nparams_sha256={}\nsource_sha256={}\n",
        p.model_id, p.model_version, p.language_id, p.phoneme_inventory_sha256, p.params_sha256, p.source_sha256
    );
    sha256_hex(canon.as_bytes())
}

#[allow(clippy::too_many_arguments)]
fn build_request(
    plan: ConlangUtterancePlan,
    task: SynthTask,
    job_id: &str,
    model_id: &str,
    model_version: &str,
    trace_id: &str,
    voice_description: Option<String>,
    inventory: String,
) -> Result<ConlangSynthesisRequest, SynthError> {
    check_id(job_id)?;
    check_id(model_id)?;
    check_id(trace_id)?;
    if model_version.is_empty() || model_version.chars().count() > 256 || model_version.chars().any(char::is_control) {
        return Err(SynthError::InvalidId);
    }
    validate_plan(&plan)?;
    if task == SynthTask::VoiceDesign {
        let desc = voice_description.as_deref().unwrap_or("");
        if desc.trim().is_empty() {
            return Err(SynthError::InvalidId);
        }
    }
    let sample_rate = DEFAULT_SAMPLE_RATE;
    let params = params_sha256(&plan, task, sample_rate, voice_description.as_deref());
    let source = source_sha256(&plan, &plan.language_id, &inventory, &params);
    let mut provenance = ProvenanceDigest {
        model_id: model_id.to_owned(),
        model_version: model_version.to_owned(),
        language_id: plan.language_id.clone(),
        phoneme_inventory_sha256: inventory,
        params_sha256: params,
        source_sha256: source.clone(),
        digest_sha256: String::new(),
    };
    provenance.digest_sha256 = provenance_digest(&provenance);
    Ok(ConlangSynthesisRequest {
        job_id: job_id.to_owned(),
        model_id: model_id.to_owned(),
        trace_id: trace_id.to_owned(),
        task,
        language_id: plan.language_id.clone(),
        model_version: model_version.to_owned(),
        plan,
        source_sha256: source,
        provenance,
        voice_description,
        sample_rate,
    })
}

impl ConlangSynthesisRequest {
    /// JSON object matching `cfa4_ai_runtime_api::InferenceRequest` (`Structured` input).
    pub fn to_runtime_json(&self) -> serde_json::Value {
        serde_json::json!({
            "job_id": self.job_id,
            "model_id": self.model_id,
            "task": self.task.as_task_name(),
            "input": {
                "Structured": {
                    "payload": {
                        "capability": self.task.capability_id(),
                        "language_id": self.language_id,
                        "ipa": self.plan.ipa,
                        "source_sha256": self.source_sha256,
                        "sample_rate": self.sample_rate,
                        "plan": self.plan,
                        "provenance": self.provenance,
                        "voice_description": self.voice_description,
                    }
                }
            },
            "options": {
                "max_output_tokens": null,
                "temperature": null,
                "top_p": null,
                "seed": 0,
                "stop_sequences": [],
                "stream": false,
                "structured_output_schema": null
            },
            "device_preference": "CpuOnly",
            "resource_policy": "Background",
            "deadline_ms": null,
            "trace_id": self.trace_id
        })
    }
}

/// Offline mock: verifies hashes and returns a deterministic digest of the planned utterance.
pub fn mock_synthesize(req: &ConlangSynthesisRequest) -> Result<MockSynthesisOutput, SynthError> {
    validate_plan(&req.plan)?;
    let inventory = req.provenance.phoneme_inventory_sha256.clone();
    let params = params_sha256(&req.plan, req.task, req.sample_rate, req.voice_description.as_deref());
    let source = source_sha256(&req.plan, &req.language_id, &inventory, &params);
    if source != req.source_sha256 || source != req.provenance.source_sha256 {
        return Err(SynthError::SourceMismatch);
    }
    if params != req.provenance.params_sha256 {
        return Err(SynthError::SourceMismatch);
    }
    let duration = Tick(req.plan.sentence_end.0.saturating_sub(req.plan.sentence_start.0));
    let payload = format!(
        "mock-conlang-synth-v1\nsource={}\nduration_ticks={}\nsample_rate={}\nchannels=1\ninventory={}\n",
        req.source_sha256, duration.0, req.sample_rate, inventory
    );
    Ok(MockSynthesisOutput {
        source_sha256: req.source_sha256.clone(),
        output_sha256: sha256_hex(payload.as_bytes()),
        duration,
        sample_rate: req.sample_rate,
        channels: 1,
        provenance: req.provenance.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Settings, Style};

    #[test]
    fn empty_and_invalid_ipa_are_errors() {
        assert_eq!(plan_ipa("", "art-x-test", ProsodyParams::default()), Err(SynthError::Empty));
        assert_eq!(plan_ipa("   ", "art-x-test", ProsodyParams::default()), Err(SynthError::Empty));
        assert!(matches!(plan_ipa("@@@", "art-x-test", ProsodyParams::default()), Err(SynthError::InvalidIpa { .. })));
        assert!(matches!(plan_ipa("ˈ", "art-x-test", ProsodyParams::default()), Err(SynthError::Empty)));
        assert!(matches!(plan_ipa("ptk", "art-x-test", ProsodyParams::default()), Err(SynthError::NoVowel)));
    }

    #[test]
    fn ipa_plan_uses_ticks_and_is_deterministic() {
        let a = plan_ipa("ˈkasa taː", "art-x-test", ProsodyParams::default()).unwrap();
        let b = plan_ipa("ˈkasa taː", "art-x-test", ProsodyParams::default()).unwrap();
        assert_eq!(a, b);
        assert!(!a.phonemes.is_empty());
        assert!(a.sentence_end.0 > a.sentence_start.0);
        validate_plan(&a).unwrap();
        for p in &a.phonemes {
            assert!(p.duration.0 > 0);
        }
        assert_eq!(a.words.len(), 2);
    }

    #[test]
    fn language_spelling_round_trip_to_mock() {
        let lang = Language::generate("Khazar", 7, &Settings::preset(Style::Balanced)).unwrap();
        let fire = lang.word("fire").unwrap().word.spelling();
        let plan = lang.plan_spelling(&fire, ProsodyParams::default()).unwrap();
        let req = lang.synthesis_request(plan, SynthTask::AudioTts, "job-1", "model-local", "0", "trace-1", None).unwrap();
        let out1 = mock_synthesize(&req).unwrap();
        let out2 = mock_synthesize(&req).unwrap();
        assert_eq!(out1, out2);
        assert_eq!(out1.source_sha256, req.source_sha256);
        assert_eq!(req.provenance.language_id, lang.tag);
        assert_eq!(req.sample_rate, DEFAULT_SAMPLE_RATE);
    }

    #[test]
    fn voice_design_requires_description() {
        let plan = plan_ipa("ama", "art-x-test", ProsodyParams::default()).unwrap();
        let err = synthesis_request(plan, SynthTask::VoiceDesign, "j", "m", "1", "t", None).unwrap_err();
        assert_eq!(err, SynthError::InvalidId);
    }
}
