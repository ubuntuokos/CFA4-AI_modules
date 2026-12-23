//! espeak-ng caller for the Piper/VITS voices (plan CFA4-AI-NYELVI-LEFEDETTSEG, NY-2b-1).
//!
//! Piper voices with `phoneme_type: espeak` expect espeak-ng's IPA output. espeak-ng is
//! GPL-3.0-or-later and runs here as a **separate process** (never linked): fixed
//! arguments, no shell, the text goes in on stdin, and the call has a time and an
//! output limit. It never panics; every failure is an [`EspeakError`].
//!
//! espeak-ng drops punctuation and splits clauses into lines, so the caller must
//! pass **one sentence per call** ([`phonemize_sentence`]) and handle pauses and
//! sentence ends itself (the [`crate::Token`] stream already does).

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Longest accepted sentence in bytes.
pub const MAX_SENTENCE_BYTES: usize = 8 * 1024;
/// Largest accepted espeak-ng output in bytes.
const MAX_OUTPUT_BYTES: usize = 64 * 1024;
/// Default time limit for one call.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(10);

/// espeak-ng call failures.
#[derive(Debug, thiserror::Error)]
pub enum EspeakError {
    /// The voice code is not a plain language code such as `hu` or `en-gb`.
    #[error("invalid espeak voice code")]
    InvalidVoice,
    /// The sentence is longer than [`MAX_SENTENCE_BYTES`].
    #[error("sentence too long")]
    TooLong,
    /// The espeak-ng program could not be started (not installed?).
    #[error("espeak-ng could not be started: {0}")]
    Spawn(String),
    /// The call exceeded the time limit and was stopped.
    #[error("espeak-ng timed out")]
    Timeout,
    /// espeak-ng exited with an error.
    #[error("espeak-ng failed (exit status {0})")]
    Failed(i32),
    /// The output exceeded the size limit or was not valid UTF-8.
    #[error("espeak-ng output rejected")]
    BadOutput,
    /// Reading or writing the pipes failed.
    #[error("espeak-ng pipe error: {0}")]
    Io(String),
}

/// Whether `voice` is a safe espeak-ng voice code: 2-12 chars of `a-z`, `0-9`, `-`,
/// starting with a letter (so it can never be read as an option).
#[must_use]
pub fn valid_voice(voice: &str) -> bool {
    let b = voice.as_bytes();
    (2..=12).contains(&b.len()) && b.first().is_some_and(u8::is_ascii_lowercase) && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
}

/// Phonemizes one sentence into IPA with `espeak-ng -q --ipa -v <voice>`; the clause
/// lines of the output are joined with a space. `program` is normally `"espeak-ng"`.
///
/// # Errors
/// See [`EspeakError`].
pub fn phonemize_sentence(program: &str, voice: &str, sentence: &str, timeout: Duration) -> Result<String, EspeakError> {
    if !valid_voice(voice) {
        return Err(EspeakError::InvalidVoice);
    }
    if sentence.len() > MAX_SENTENCE_BYTES {
        return Err(EspeakError::TooLong);
    }
    let mut child = Command::new(program)
        .args(["-q", "--ipa", "-v", voice, "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| EspeakError::Spawn(e.to_string()))?;
    let mut stdin = child.stdin.take().ok_or_else(|| EspeakError::Io("no stdin".into()))?;
    let mut stdout = child.stdout.take().ok_or_else(|| EspeakError::Io("no stdout".into()))?;
    let input = sentence.to_owned();
    let writer = std::thread::spawn(move || {
        let _ = stdin.write_all(input.as_bytes());
    });
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(MAX_OUTPUT_BYTES as u64 + 1).read_to_end(&mut buf);
        buf
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() >= timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(EspeakError::Timeout);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => {
                let _ = child.kill();
                return Err(EspeakError::Io(e.to_string()));
            }
        }
    };
    let _ = writer.join();
    let out = reader.join().map_err(|_| EspeakError::Io("reader failed".into()))?;
    if !status.success() {
        return Err(EspeakError::Failed(status.code().unwrap_or(-1)));
    }
    if out.len() > MAX_OUTPUT_BYTES {
        return Err(EspeakError::BadOutput);
    }
    let text = String::from_utf8(out).map_err(|_| EspeakError::BadOutput)?;
    Ok(text.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_codes() {
        for ok in ["hu", "en-gb", "pt-br", "cmn"] {
            assert!(valid_voice(ok), "{ok}");
        }
        for bad in ["", "h", "-v", "--x", "hu;rm", "HU", "hu hu", "a/b", "abcdefghijklm"] {
            assert!(!valid_voice(bad), "{bad}");
        }
    }

    #[test]
    fn rejects_bad_input_without_spawning() {
        assert!(matches!(phonemize_sentence("espeak-ng", "-x", "a", DEFAULT_TIMEOUT), Err(EspeakError::InvalidVoice)));
        let long = "a".repeat(MAX_SENTENCE_BYTES + 1);
        assert!(matches!(phonemize_sentence("espeak-ng", "hu", &long, DEFAULT_TIMEOUT), Err(EspeakError::TooLong)));
    }

    #[test]
    fn missing_program_is_an_error() {
        assert!(matches!(phonemize_sentence("/nonexistent/espeak-ng", "hu", "a", DEFAULT_TIMEOUT), Err(EspeakError::Spawn(_))));
    }

    #[test]
    fn hung_process_times_out() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("cfa4-espeak-hang-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let script = dir.join("hang.sh");
        std::fs::write(&script, "#!/bin/sh\nsleep 5\n").expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let started = Instant::now();
        // A parallel test may fork while the script's write handle is still open, which makes the
        // first exec fail with ETXTBSY ("Text file busy"); that is a test-setup race, so retry it.
        let mut r = phonemize_sentence(script.to_str().expect("utf-8 path"), "hu", "a", Duration::from_millis(200));
        for _ in 0..20 {
            match &r {
                Err(EspeakError::Spawn(m)) if m.contains("Text file busy") => {
                    std::thread::sleep(Duration::from_millis(50));
                    r = phonemize_sentence(script.to_str().expect("utf-8 path"), "hu", "a", Duration::from_millis(200));
                }
                _ => break,
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(matches!(r, Err(EspeakError::Timeout)), "{r:?}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// Golden file test against the real program; skipped when espeak-ng is not installed.
    #[test]
    fn hungarian_golden() {
        let Ok(out) = phonemize_sentence("espeak-ng", "hu", "Szia, világ!", DEFAULT_TIMEOUT) else {
            eprintln!("espeak-ng not installed, skipping");
            return;
        };
        assert_eq!(out, "sˈiɑ vˈilaːɡ", "pinned on espeak-ng 1.51; re-pin on 1.52 (plan NY-2b-1)");
    }
}
