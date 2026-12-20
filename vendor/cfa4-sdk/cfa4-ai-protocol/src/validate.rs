// SPDX-License-Identifier: MIT OR Apache-2.0
//! The value constraints of `schemas/protocol.schema.json` that serde types
//! alone do not express (patterns, ranges, conditional fields).

use std::collections::HashSet;
use std::fmt;

use crate::message::{
    Buffer, BufferKind, Buffers, Caps, ErrorMessage, Feature, Hello, Load, Loaded, Message,
    Partial, Progress, Run, RunResult, StateMode, Stats, Unload,
};

/// Largest integer every JSON implementation reads exactly (2^53 - 1).
pub const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
/// Largest buffer the protocol describes (4 GiB).
pub const MAX_BUFFER_LEN: u64 = 1 << 32;
pub const MAX_DIMENSION: u32 = 16_384;
pub const MAX_FRAMES: u32 = 100_000;
pub const MAX_JOBS: u32 = 64;

/// A field that breaks the protocol schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError {
    /// Dotted path of the field, e.g. `run.inputs.src.width`.
    pub field: String,
    pub reason: &'static str,
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.field, self.reason)
    }
}

impl std::error::Error for ValidationError {}

type Check = Result<(), ValidationError>;

fn fail(field: impl Into<String>, reason: &'static str) -> Check {
    Err(ValidationError {
        field: field.into(),
        reason,
    })
}

fn safe_int(field: &str, v: u64) -> Check {
    if v > MAX_SAFE_INTEGER {
        fail(field, "larger than 2^53 - 1")
    } else {
        Ok(())
    }
}

fn range<T: PartialOrd>(field: &str, v: T, min: T, max: T, reason: &'static str) -> Check {
    if v < min || v > max {
        fail(field, reason)
    } else {
        Ok(())
    }
}

fn max_chars(field: &str, s: &str, max: usize) -> Check {
    if s.chars().count() > max {
        fail(field, "too long")
    } else {
        Ok(())
    }
}

fn is_lower_alnum(c: char) -> bool {
    c.is_ascii_lowercase() || c.is_ascii_digit()
}

/// `^[a-z0-9][a-z0-9-]{0,63}$`: implementation ids and worker names.
fn slug(field: &str, s: &str) -> Check {
    let mut chars = s.chars();
    let first_ok = chars.next().is_some_and(is_lower_alnum);
    if first_ok && s.len() <= 64 && chars.all(|c| is_lower_alnum(c) || c == '-') {
        Ok(())
    } else {
        fail(field, "must match ^[a-z0-9][a-z0-9-]{0,63}$")
    }
}

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// `^[A-Za-z0-9_-]{1,64}$`: job ids and shared-memory name suffixes.
fn token(field: &str, s: &str) -> Check {
    if !s.is_empty() && s.len() <= 64 && s.chars().all(is_token_char) {
        Ok(())
    } else {
        fail(field, "must be 1-64 of A-Z a-z 0-9 _ -")
    }
}

/// `^[a-z][a-z0-9_]{0,31}$`: port names (buffer map keys).
fn port(field: &str, s: &str) -> Check {
    let mut chars = s.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_lowercase());
    if first_ok && s.len() <= 32 && chars.all(|c| is_lower_alnum(c) || c == '_') {
        Ok(())
    } else {
        fail(field, "port name must match ^[a-z][a-z0-9_]{0,31}$")
    }
}

/// Shared-memory names the host may hand out.
pub const SHM_PREFIX: &str = "/cfa4-ai-";

fn buffer(field: &str, b: &Buffer) -> Check {
    match b.shm.strip_prefix(SHM_PREFIX) {
        Some(rest) => token(&format!("{field}.shm"), rest)?,
        None => return fail(format!("{field}.shm"), "must start with /cfa4-ai-"),
    }
    range(
        &format!("{field}.len"),
        b.len,
        1,
        MAX_BUFFER_LEN,
        "must be 1..=4 GiB",
    )?;
    if let Some(w) = b.width {
        range(
            &format!("{field}.width"),
            w,
            1,
            MAX_DIMENSION,
            "must be 1..=16384",
        )?;
    }
    if let Some(h) = b.height {
        range(
            &format!("{field}.height"),
            h,
            1,
            MAX_DIMENSION,
            "must be 1..=16384",
        )?;
    }
    if b.stride == Some(0) {
        return fail(format!("{field}.stride"), "must be at least 1");
    }
    if let Some(n) = b.frames {
        range(
            &format!("{field}.frames"),
            n,
            1,
            MAX_FRAMES,
            "must be 1..=100000",
        )?;
    }
    if matches!(b.kind, BufferKind::Frame | BufferKind::Mask) {
        let missing = [
            ("width", b.width.is_none()),
            ("height", b.height.is_none()),
            ("stride", b.stride.is_none()),
            ("format", b.format.is_none()),
        ];
        if let Some((name, _)) = missing.iter().find(|(_, absent)| *absent) {
            return fail(
                format!("{field}.{name}"),
                "required for frame and mask buffers",
            );
        }
    }
    Ok(())
}

fn buffers(field: &str, map: &Buffers) -> Check {
    for (name, b) in map {
        port(&format!("{field}.{name}"), name)?;
        buffer(&format!("{field}.{name}"), b)?;
    }
    Ok(())
}

fn hello(m: &Hello) -> Check {
    safe_int("hello.id", m.id)?;
    if m.protocol.min == 0 || m.protocol.max == 0 {
        return fail("hello.protocol", "versions start at 1");
    }
    max_chars("hello.host", &m.host, 120)
}

fn caps(m: &Caps) -> Check {
    safe_int("caps.id", m.id)?;
    safe_int("caps.reply_to", m.reply_to)?;
    if m.protocol == 0 {
        return fail("caps.protocol", "versions start at 1");
    }
    slug("caps.worker.name", &m.worker.name)?;
    max_chars("caps.worker.version", &m.worker.version, 64)?;
    let mut seen = HashSet::new();
    for i in &m.impls {
        slug("caps.impls", i)?;
        if !seen.insert(i) {
            return fail("caps.impls", "duplicate implementation");
        }
    }
    let l = &m.limits;
    range(
        "caps.limits.max_jobs",
        l.max_jobs,
        1,
        MAX_JOBS,
        "must be 1..=64",
    )?;
    if l.max_buffer_bytes == Some(0) {
        return fail("caps.limits.max_buffer_bytes", "must be at least 1");
    }
    if let Some(devices) = &m.devices {
        let mut seen = HashSet::new();
        if !devices.iter().all(|d| seen.insert(*d)) {
            return fail("caps.devices", "duplicate device");
        }
    }
    if let Some(features) = &m.features {
        let mut seen = HashSet::new();
        if !features.iter().all(|f| seen.insert(*f)) {
            return fail("caps.features", "duplicate feature");
        }
    }
    if m.protocol == 1 && m.features.is_some() {
        return fail("caps.features", "not in protocol version 1");
    }
    if m.protocol < 5 {
        if let Some(f) = &m.features {
            if f.contains(&Feature::Stream) {
                return fail("caps.features", "stream needs protocol version 5");
            }
        }
    }
    if m.protocol < 4 {
        if let Some(f) = &m.features {
            if f.iter()
                .any(|x| matches!(x, Feature::Matte | Feature::Recurrent | Feature::Seek))
            {
                return fail(
                    "caps.features",
                    "matte, recurrent and seek need protocol version 4",
                );
            }
        }
    }
    Ok(())
}

fn load(m: &Load) -> Check {
    safe_int("load.id", m.id)?;
    slug("load.impl", &m.implementation)?;
    match &m.weights_dir {
        Some(dir) if !dir.starts_with('/') => fail("load.weights_dir", "must be an absolute path"),
        _ => Ok(()),
    }
}

fn loaded(m: &Loaded) -> Check {
    safe_int("loaded.id", m.id)?;
    safe_int("loaded.reply_to", m.reply_to)?;
    slug("loaded.impl", &m.implementation)
}

fn run(m: &Run) -> Check {
    safe_int("run.id", m.id)?;
    token("run.job", &m.job)?;
    slug("run.impl", &m.implementation)?;
    buffers("run.inputs", &m.inputs)?;
    buffers("run.outputs", &m.outputs)?;
    if let Some(seed) = m.seed {
        safe_int("run.seed", seed)?;
    }
    if let Some(r) = m.range {
        range(
            "run.range.count",
            r.count,
            1,
            MAX_FRAMES,
            "must be 1..=100000",
        )?;
    }
    if let Some(c) = m.chunk {
        if c.count == 0 {
            return fail("run.chunk.count", "must be at least 1");
        }
    }
    if let Some(q) = &m.sequence {
        token("run.sequence.clip", &q.clip)?;
        safe_int("run.sequence.frame", q.frame)?;
        match (q.state, q.warmup) {
            (StateMode::Recover, Some(w)) => {
                range("run.sequence.warmup", w, 1, 1024, "must be 1..=1024")?
            }
            (StateMode::Recover, None) => {
                return fail("run.sequence.warmup", "required for recover");
            }
            (_, Some(_)) => return fail("run.sequence.warmup", "only for recover"),
            _ => {}
        }
    }
    Ok(())
}

fn progress(m: &Progress) -> Check {
    safe_int("progress.id", m.id)?;
    safe_int("progress.reply_to", m.reply_to)?;
    token("progress.job", &m.job)?;
    if m.total == 0 {
        return fail("progress.total", "must be at least 1");
    }
    match &m.stage {
        Some(stage) => max_chars("progress.stage", stage, 64),
        None => Ok(()),
    }
}

fn partial(m: &Partial) -> Check {
    safe_int("partial.id", m.id)?;
    safe_int("partial.reply_to", m.reply_to)?;
    token("partial.job", &m.job)?;
    safe_int("partial.seq", m.seq)?;
    max_chars("partial.text", &m.text, 65536)
}

fn result(m: &RunResult) -> Check {
    safe_int("result.id", m.id)?;
    safe_int("result.reply_to", m.reply_to)?;
    token("result.job", &m.job)?;
    buffers("result.outputs", &m.outputs)?;
    if let Some(st) = m.state {
        safe_int("result.state.epoch", st.epoch)?;
        safe_int("result.state.frame", st.frame)?;
    }
    Ok(())
}

fn unload(m: &Unload) -> Check {
    safe_int("unload.id", m.id)?;
    slug("unload.impl", &m.implementation)
}

fn stats(m: &Stats) -> Check {
    safe_int("stats.id", m.id)?;
    if let Some(r) = m.reply_to {
        safe_int("stats.reply_to", r)?;
    }
    for r in &m.loaded {
        slug("stats.loaded.impl", &r.implementation)?;
    }
    Ok(())
}

fn error(m: &ErrorMessage) -> Check {
    safe_int("error.id", m.id)?;
    if let Some(r) = m.reply_to {
        safe_int("error.reply_to", r)?;
    }
    if let Some(job) = &m.job {
        token("error.job", job)?;
    }
    if let Some(sub) = &m.subcode {
        port("error.subcode", sub)?;
    }
    max_chars("error.message", &m.message, 2000)
}

/// Checks every constraint of the schema that the types do not enforce.
pub fn validate(message: &Message) -> Result<(), ValidationError> {
    match message {
        Message::Hello(m) => hello(m),
        Message::Caps(m) => caps(m),
        Message::Load(m) => load(m),
        Message::Loaded(m) => loaded(m),
        Message::Run(m) => run(m),
        Message::Progress(m) => progress(m),
        Message::Partial(m) => partial(m),
        Message::Result(m) => result(m),
        Message::Cancel(m) => {
            safe_int("cancel.id", m.id)?;
            token("cancel.job", &m.job)
        }
        Message::Unload(m) => unload(m),
        Message::Stats(m) => stats(m),
        Message::Error(m) => error(m),
        Message::Shutdown(m) => safe_int("shutdown.id", m.id),
    }
}

impl Buffer {
    /// Whether the buffer lies inside a shared-memory segment of
    /// `segment_len` bytes. The host checks this before mapping.
    pub fn fits(&self, segment_len: u64) -> bool {
        self.offset
            .checked_add(self.len)
            .is_some_and(|end| end <= segment_len)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codec::decode;

    fn frame(extra: &str) -> String {
        format!(
            r#"{{"type":"run","id":1,"job":"j","impl":"x","device":0,"inputs":{{"src":{{"shm":"/cfa4-ai-a","offset":0,"len":12,"kind":"frame"{extra}}}}},"outputs":{{}},"params":{{}},"tier":"final"}}"#
        )
    }

    fn field_of(line: &str) -> String {
        match decode(line.as_bytes()) {
            Err(crate::ProtocolError::Invalid(e)) => e.field,
            other => panic!("expected a validation error, got {other:?}"),
        }
    }

    #[test]
    fn frame_buffers_need_geometry_and_format() {
        assert_eq!(field_of(&frame("")), "run.inputs.src.width");
        assert_eq!(
            field_of(&frame(r#","width":2,"height":2,"stride":6"#)),
            "run.inputs.src.format"
        );
        assert!(
            decode(frame(r#","width":2,"height":2,"stride":6,"format":"rgb8""#).as_bytes()).is_ok()
        );
    }

    #[test]
    fn dimensions_are_bounded() {
        assert_eq!(
            field_of(&frame(
                r#","width":16385,"height":2,"stride":6,"format":"rgb8""#
            )),
            "run.inputs.src.width"
        );
        assert_eq!(
            field_of(&frame(
                r#","width":2,"height":0,"stride":6,"format":"rgb8""#
            )),
            "run.inputs.src.height"
        );
    }

    #[test]
    fn shared_memory_names_are_confined() {
        let run = frame(r#","width":2,"height":2,"stride":6,"format":"rgb8""#);
        for bad in ["/tmp/x", "/cfa4-ai-", "/cfa4-ai-../x", "cfa4-ai-a"] {
            let line = run.replace("/cfa4-ai-a", bad);
            assert_eq!(field_of(&line), "run.inputs.src.shm", "{bad}");
        }
    }

    #[test]
    fn port_names_and_ids_follow_their_patterns() {
        let run = frame(r#","width":2,"height":2,"stride":6,"format":"rgb8""#);
        assert_eq!(
            field_of(&run.replace("\"src\"", "\"Src\"")),
            "run.inputs.Src"
        );
        assert_eq!(
            field_of(&run.replace("\"impl\":\"x\"", "\"impl\":\"-x\"")),
            "run.impl"
        );
        assert_eq!(
            field_of(&run.replace("\"job\":\"j\"", "\"job\":\"j k\"")),
            "run.job"
        );
    }

    #[test]
    fn caps_limits_and_duplicates() {
        let caps = r#"{"type":"caps","id":0,"reply_to":0,"protocol":1,"worker":{"name":"w","version":"1"},"impls":["a"],"limits":{"max_jobs":1}}"#;
        assert!(decode(caps.as_bytes()).is_ok());
        assert_eq!(
            field_of(&caps.replace("[\"a\"]", "[\"a\",\"a\"]")),
            "caps.impls"
        );
        assert_eq!(
            field_of(&caps.replace("\"max_jobs\":1", "\"max_jobs\":65")),
            "caps.limits.max_jobs"
        );
        assert_eq!(
            field_of(&caps.replace("\"max_jobs\":1", "\"max_jobs\":1,\"max_buffer_bytes\":0")),
            "caps.limits.max_buffer_bytes"
        );
        assert_eq!(
            field_of(&caps.replace("}}", "},\"devices\":[0,0]}")),
            "caps.devices"
        );
    }

    #[test]
    fn caps_version_2_fields() {
        let v2 = r#"{"type":"caps","id":0,"reply_to":0,"protocol":2,"worker":{"name":"w","version":"1"},"impls":["a"],"limits":{"max_jobs":1},"features":["cancel","resume"]}"#;
        assert!(decode(v2.as_bytes()).is_ok());
        assert!(decode(v2.replace("\"protocol\":2", "\"protocol\":3").as_bytes()).is_ok());
        assert_eq!(
            field_of(&v2.replace("\"cancel\",\"resume\"", "\"cancel\",\"cancel\"")),
            "caps.features"
        );
        assert!(decode(v2.replace("\"resume\"", "\"teleport\"").as_bytes()).is_err());
        let v1 = v2.replace("\"protocol\":2", "\"protocol\":1");
        assert_eq!(field_of(&v1), "caps.features");
        let v1 = v1.replace(",\"features\":[\"cancel\",\"resume\"]", "");
        assert!(decode(v1.as_bytes()).is_ok());
    }

    #[test]
    fn version_4_features_and_sequence() {
        let caps = |p: u32, f: &str| {
            format!(
                r#"{{"type":"caps","id":0,"reply_to":0,"protocol":{p},"worker":{{"name":"w","version":"1"}},"impls":["a"],"limits":{{"max_jobs":1}},"features":["{f}"]}}"#
            )
        };
        assert!(decode(caps(4, "recurrent").as_bytes()).is_ok());
        assert!(
            decode(caps(3, "matte").as_bytes()).is_err(),
            "matte needs version 4"
        );
        let run = |seq: &str| {
            format!(
                r#"{{"type":"run","id":1,"job":"j","impl":"rvm","device":"cpu","inputs":{{}},"outputs":{{}},"params":{{}},"tier":"final","sequence":{seq}}}"#
            )
        };
        let ok = r#"{"clip":"c1","scope":"full","frame":10,"state":"continue"}"#;
        assert!(decode(run(ok).as_bytes()).is_ok());
        let rec = r#"{"clip":"c1","scope":"preview","frame":10,"state":"recover","warmup":8}"#;
        assert!(decode(run(rec).as_bytes()).is_ok());
        for bad in [
            r#"{"clip":"c1","scope":"full","frame":10,"state":"recover"}"#,
            r#"{"clip":"c1","scope":"full","frame":10,"state":"recover","warmup":0}"#,
            r#"{"clip":"c1","scope":"full","frame":10,"state":"reset","warmup":4}"#,
            r#"{"clip":"c1","scope":"full","frame":9007199254740992,"state":"reset"}"#,
            r#"{"clip":"c1","scope":"other","frame":1,"state":"reset"}"#,
        ] {
            assert!(decode(run(bad).as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn version_5_stream_partial_and_subcode() {
        let caps = |p: u32, f: &str| {
            format!(
                r#"{{"type":"caps","id":0,"reply_to":0,"protocol":{p},"worker":{{"name":"w","version":"1"}},"impls":["a"],"limits":{{"max_jobs":1}},"features":["{f}"]}}"#
            )
        };
        assert!(decode(caps(5, "stream").as_bytes()).is_ok());
        assert_eq!(
            field_of(&caps(4, "stream")),
            "caps.features",
            "stream needs version 5"
        );
        let partial = |extra: &str| {
            format!(
                r#"{{"type":"partial","id":3,"reply_to":2,"job":"j","seq":0,"text":"Szia"{extra}}}"#
            )
        };
        assert!(decode(partial("").as_bytes()).is_ok());
        assert!(decode(partial(r#","channel":"reasoning""#).as_bytes()).is_ok());
        assert!(decode(partial(r#","channel":"other""#).as_bytes()).is_err());
        assert!(decode(partial(r#","extra":1"#).as_bytes()).is_err());
        let long = "a".repeat(65537);
        assert_eq!(
            field_of(&partial("").replace("Szia", &long)),
            "partial.text"
        );
        assert!(decode(partial("").replace("\"seq\":0", "\"seq\":-1").as_bytes()).is_err());
        let error = |extra: &str| {
            format!(
                r#"{{"type":"error","id":4,"reply_to":2,"job":"j","code":"model_error","message":"m"{extra}}}"#
            )
        };
        assert!(decode(error(r#","subcode":"reasoning_exhausted""#).as_bytes()).is_ok());
        assert_eq!(
            field_of(&error(r#","subcode":"Bad-Code""#)),
            "error.subcode"
        );
    }

    #[test]
    fn paid_worker_fields_are_gone() {
        // Version 3 (owner decision 2026-11-08): CFA4 has no paid part, so the
        // licence-key watermark, the post-export step, the usage caps and the
        // limit_reached code are rejected in every protocol version.
        let caps = r#"{"type":"caps","id":0,"reply_to":0,"protocol":3,"worker":{"name":"w","version":"1"},"impls":["a"],"limits":{"max_jobs":1}}"#;
        assert!(decode(caps.as_bytes()).is_ok());
        for extra in [
            "\"max_jobs\":1,\"watermark_above_height\":1080",
            "\"max_jobs\":1,\"max_duration_s\":30",
            "\"max_jobs\":1,\"max_output_height\":1080",
        ] {
            assert!(decode(caps.replace("\"max_jobs\":1", extra).as_bytes()).is_err());
        }
        assert!(decode(caps.replace("}}", "},\"post_export\":\"a\"}").as_bytes()).is_err());
        let error = r#"{"type":"error","id":1,"reply_to":0,"job":"j","code":"limit_reached","message":"m","retryable":false}"#;
        assert!(decode(error.as_bytes()).is_err());
    }

    #[test]
    fn buffer_fits_checks_overflow() {
        let b = Buffer {
            shm: "/cfa4-ai-a".into(),
            offset: u64::MAX,
            len: 2,
            kind: BufferKind::Tensor,
            width: None,
            height: None,
            stride: None,
            frames: None,
            format: None,
            color: None,
            premultiplied: None,
        };
        assert!(!b.fits(u64::MAX));
        let b = Buffer { offset: 10, ..b };
        assert!(b.fits(12));
        assert!(!b.fits(11));
    }
}
