//! Messages and framing of protocol version 1.
//!
//! A message is `u32 length (LE, counting the type byte and the payload)`, `u8 type`, payload.
//! Integers are little endian; a string is `u16 length` and UTF-8 bytes (at most [`MAX_STRING`]).
//! Everything read is bounded: lengths are checked before any allocation grows, counts and
//! string sizes have limits, and a frame's payload must match its header exactly.

use std::io::{Read, Write};

/// The protocol version this crate speaks.
pub const VERSION: u16 = 1;
/// Longest string, in bytes.
pub const MAX_STRING: usize = 4096;
/// Most key / value pairs in an Open message.
pub const MAX_SETTINGS: usize = 256;
/// Default limit of one message, in bytes (a 8K RGB 16-bit frame is about 200 MB).
pub const DEFAULT_MAX_MESSAGE: usize = 1 << 30;
/// Largest picture side the host accepts.
pub const MAX_SIDE: u32 = 32768;

/// Why a message could not be read, written or understood.
#[derive(Debug, thiserror::Error)]
pub enum ProtocolError {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("the stream ended inside a message")]
    Truncated,
    #[error("message of {len} bytes over the limit of {max}")]
    TooLarge { len: u64, max: usize },
    #[error("unknown message type {0:#04x}")]
    UnknownType(u8),
    #[error("invalid message: {0}")]
    Invalid(&'static str),
}

pub type Result<T> = std::result::Result<T, ProtocolError>;

/// Messages from CFA4 to the adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HostMsg {
    /// First message: the version CFA4 speaks and a name for logs.
    Hello { version: u16, host: String },
    /// Open a clip with the clip settings (debayer quality, white balance, …) as key / value pairs.
    Open { path: String, settings: Vec<(String, String)> },
    /// Decode frame `index` (`proxy`: at reduced resolution if the adapter can).
    GetFrame { index: u64, proxy: bool },
    /// Close the clip and exit.
    Close,
}

/// What an opened clip is (the metadata CFA4 keeps; colour is a label until plan 11.3 maps it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClipInfo {
    pub width: u32,
    pub height: u32,
    /// Bits per sample of the frames (8 to 16).
    pub bits: u8,
    pub fps_num: u32,
    pub fps_den: u32,
    pub frames: u64,
    /// Start time code, as the camera wrote it.
    pub timecode: Option<String>,
    pub reel: String,
    pub clip: String,
    /// The camera's colour space and transfer, e.g. "BMDFilm Wide Gamut Gen5".
    pub colour: String,
}

/// One decoded frame: interleaved R, G, B samples of `bits` bits in 16-bit words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameMsg {
    pub index: u64,
    pub width: u32,
    pub height: u32,
    pub bits: u8,
    pub samples: Vec<u16>,
}

/// Messages from the adapter to CFA4.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AdapterMsg {
    HelloAck {
        version: u16,
        name: String,
        adapter_version: String,
    },
    Opened(ClipInfo),
    Frame(FrameMsg),
    /// A failure: `fatal` when the adapter cannot go on (it exits after sending it).
    Error {
        code: u16,
        message: String,
        fatal: bool,
    },
}

const T_HELLO: u8 = 0x01;
const T_OPEN: u8 = 0x02;
const T_GET_FRAME: u8 = 0x03;
const T_CLOSE: u8 = 0x04;
const T_HELLO_ACK: u8 = 0x81;
const T_OPENED: u8 = 0x82;
const T_FRAME: u8 = 0x83;
const T_ERROR: u8 = 0x8F;

/// Writes one framed message and flushes.
pub fn write_message(w: &mut (impl Write + ?Sized), kind: u8, payload: &[u8]) -> Result<()> {
    let len = u32::try_from(payload.len() + 1).map_err(|_| ProtocolError::TooLarge { len: payload.len() as u64 + 1, max: u32::MAX as usize })?;
    w.write_all(&len.to_le_bytes())?;
    w.write_all(&[kind])?;
    w.write_all(payload)?;
    w.flush()?;
    Ok(())
}

/// Reads one framed message: its type and payload. `max` bounds the length, which is checked
/// before the payload is read (and the buffer grows only with data that arrives).
pub fn read_message(r: &mut impl Read, max: usize) -> Result<(u8, Vec<u8>)> {
    let mut head = [0u8; 4];
    read_exact(r, &mut head)?;
    let len = u64::from(u32::from_le_bytes(head));
    if len == 0 {
        return Err(ProtocolError::Invalid("empty message"));
    }
    if len > max as u64 {
        return Err(ProtocolError::TooLarge { len, max });
    }
    let mut buf = Vec::new();
    r.take(len).read_to_end(&mut buf)?;
    if buf.len() as u64 != len {
        return Err(ProtocolError::Truncated);
    }
    let kind = buf.remove(0);
    Ok((kind, buf))
}

fn read_exact(r: &mut impl Read, buf: &mut [u8]) -> Result<()> {
    r.read_exact(buf).map_err(|e| if e.kind() == std::io::ErrorKind::UnexpectedEof { ProtocolError::Truncated } else { e.into() })
}

/// A cursor over a payload that fails cleanly at the end.
struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Result<&[u8]> {
        if self.0.len() < n {
            return Err(ProtocolError::Truncated);
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().map_err(|_| ProtocolError::Truncated)?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().map_err(|_| ProtocolError::Truncated)?))
    }

    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().map_err(|_| ProtocolError::Truncated)?))
    }

    fn string(&mut self) -> Result<String> {
        let n = usize::from(self.u16()?);
        if n > MAX_STRING {
            return Err(ProtocolError::Invalid("string too long"));
        }
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| ProtocolError::Invalid("string is not UTF-8"))
    }

    fn finish(&self) -> Result<()> {
        if self.0.is_empty() { Ok(()) } else { Err(ProtocolError::Invalid("trailing bytes")) }
    }
}

fn put_string(out: &mut Vec<u8>, s: &str) -> Result<()> {
    if s.len() > MAX_STRING {
        return Err(ProtocolError::Invalid("string too long"));
    }
    out.extend_from_slice(&(s.len() as u16).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

impl HostMsg {
    /// Writes the message.
    pub fn write(&self, w: &mut (impl Write + ?Sized)) -> Result<()> {
        let mut p = Vec::new();
        let kind = match self {
            HostMsg::Hello { version, host } => {
                p.extend_from_slice(&version.to_le_bytes());
                put_string(&mut p, host)?;
                T_HELLO
            }
            HostMsg::Open { path, settings } => {
                if settings.len() > MAX_SETTINGS {
                    return Err(ProtocolError::Invalid("too many settings"));
                }
                put_string(&mut p, path)?;
                p.extend_from_slice(&(settings.len() as u16).to_le_bytes());
                for (k, v) in settings {
                    put_string(&mut p, k)?;
                    put_string(&mut p, v)?;
                }
                T_OPEN
            }
            HostMsg::GetFrame { index, proxy } => {
                p.extend_from_slice(&index.to_le_bytes());
                p.push(u8::from(*proxy));
                T_GET_FRAME
            }
            HostMsg::Close => T_CLOSE,
        };
        write_message(w, kind, &p)
    }

    /// Reads the next message.
    pub fn read(r: &mut impl Read, max: usize) -> Result<HostMsg> {
        let (kind, payload) = read_message(r, max)?;
        HostMsg::decode(kind, &payload)
    }

    pub fn decode(kind: u8, payload: &[u8]) -> Result<HostMsg> {
        let mut c = Reader(payload);
        let m = match kind {
            T_HELLO => HostMsg::Hello { version: c.u16()?, host: c.string()? },
            T_OPEN => {
                let path = c.string()?;
                let n = usize::from(c.u16()?);
                if n > MAX_SETTINGS {
                    return Err(ProtocolError::Invalid("too many settings"));
                }
                let mut settings = Vec::new();
                for _ in 0..n {
                    settings.push((c.string()?, c.string()?));
                }
                HostMsg::Open { path, settings }
            }
            T_GET_FRAME => HostMsg::GetFrame { index: c.u64()?, proxy: c.u8()? != 0 },
            T_CLOSE => HostMsg::Close,
            k => return Err(ProtocolError::UnknownType(k)),
        };
        c.finish()?;
        Ok(m)
    }
}

impl AdapterMsg {
    /// Writes the message.
    pub fn write(&self, w: &mut (impl Write + ?Sized)) -> Result<()> {
        let mut p = Vec::new();
        let kind = match self {
            AdapterMsg::HelloAck { version, name, adapter_version } => {
                p.extend_from_slice(&version.to_le_bytes());
                put_string(&mut p, name)?;
                put_string(&mut p, adapter_version)?;
                T_HELLO_ACK
            }
            AdapterMsg::Opened(i) => {
                p.extend_from_slice(&i.width.to_le_bytes());
                p.extend_from_slice(&i.height.to_le_bytes());
                p.push(i.bits);
                p.extend_from_slice(&i.fps_num.to_le_bytes());
                p.extend_from_slice(&i.fps_den.to_le_bytes());
                p.extend_from_slice(&i.frames.to_le_bytes());
                match &i.timecode {
                    Some(t) => {
                        p.push(1);
                        put_string(&mut p, t)?;
                    }
                    None => p.push(0),
                }
                put_string(&mut p, &i.reel)?;
                put_string(&mut p, &i.clip)?;
                put_string(&mut p, &i.colour)?;
                T_OPENED
            }
            AdapterMsg::Frame(f) => {
                if f.samples.len() as u64 != u64::from(f.width) * u64::from(f.height) * 3 {
                    return Err(ProtocolError::Invalid("frame samples do not match its size"));
                }
                p.reserve(17 + f.samples.len() * 2);
                p.extend_from_slice(&f.index.to_le_bytes());
                p.extend_from_slice(&f.width.to_le_bytes());
                p.extend_from_slice(&f.height.to_le_bytes());
                p.push(f.bits);
                for s in &f.samples {
                    p.extend_from_slice(&s.to_le_bytes());
                }
                T_FRAME
            }
            AdapterMsg::Error { code, message, fatal } => {
                p.extend_from_slice(&code.to_le_bytes());
                p.push(u8::from(*fatal));
                put_string(&mut p, message)?;
                T_ERROR
            }
        };
        write_message(w, kind, &p)
    }

    /// Reads the next message.
    pub fn read(r: &mut impl Read, max: usize) -> Result<AdapterMsg> {
        let (kind, payload) = read_message(r, max)?;
        AdapterMsg::decode(kind, &payload)
    }

    pub fn decode(kind: u8, payload: &[u8]) -> Result<AdapterMsg> {
        let mut c = Reader(payload);
        let m = match kind {
            T_HELLO_ACK => AdapterMsg::HelloAck { version: c.u16()?, name: c.string()?, adapter_version: c.string()? },
            T_OPENED => {
                let (width, height, bits) = (c.u32()?, c.u32()?, c.u8()?);
                let (fps_num, fps_den, frames) = (c.u32()?, c.u32()?, c.u64()?);
                let timecode = if c.u8()? != 0 { Some(c.string()?) } else { None };
                let info = ClipInfo { width, height, bits, fps_num, fps_den, frames, timecode, reel: c.string()?, clip: c.string()?, colour: c.string()? };
                check_info(&info)?;
                AdapterMsg::Opened(info)
            }
            T_FRAME => {
                let (index, width, height, bits) = (c.u64()?, c.u32()?, c.u32()?, c.u8()?);
                check_size(width, height, bits)?;
                let want = u64::from(width) * u64::from(height) * 6;
                if c.0.len() as u64 != want {
                    return Err(ProtocolError::Invalid("frame payload does not match its header"));
                }
                let samples = c.0.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
                c.0 = &[];
                AdapterMsg::Frame(FrameMsg { index, width, height, bits, samples })
            }
            T_ERROR => {
                let code = c.u16()?;
                let fatal = c.u8()? != 0;
                AdapterMsg::Error { code, fatal, message: c.string()? }
            }
            k => return Err(ProtocolError::UnknownType(k)),
        };
        c.finish()?;
        Ok(m)
    }
}

fn check_size(width: u32, height: u32, bits: u8) -> Result<()> {
    if width == 0 || height == 0 || width > MAX_SIDE || height > MAX_SIDE {
        return Err(ProtocolError::Invalid("picture size out of range"));
    }
    if !(8..=16).contains(&bits) {
        return Err(ProtocolError::Invalid("bit depth out of range"));
    }
    Ok(())
}

fn check_info(i: &ClipInfo) -> Result<()> {
    check_size(i.width, i.height, i.bits)?;
    if i.fps_num == 0 || i.fps_den == 0 {
        return Err(ProtocolError::Invalid("frame rate out of range"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info() -> ClipInfo {
        ClipInfo {
            width: 4,
            height: 2,
            bits: 12,
            fps_num: 24000,
            fps_den: 1001,
            frames: 10,
            timecode: Some("01:02:03:04".into()),
            reel: "A001".into(),
            clip: "A001_C002".into(),
            colour: "Wide Gamut Gen5".into(),
        }
    }

    #[test]
    fn every_message_round_trips() {
        let host = [
            HostMsg::Hello { version: VERSION, host: "cfa4".into() },
            HostMsg::Open { path: "/clips/a.braw".into(), settings: vec![("debayer".into(), "full".into()), ("wb".into(), "5600".into())] },
            HostMsg::Open { path: String::new(), settings: Vec::new() },
            HostMsg::GetFrame { index: u64::MAX, proxy: true },
            HostMsg::Close,
        ];
        for m in host {
            let mut b = Vec::new();
            m.write(&mut b).unwrap();
            assert_eq!(HostMsg::read(&mut b.as_slice(), DEFAULT_MAX_MESSAGE).unwrap(), m);
        }
        let adapter = [
            AdapterMsg::HelloAck { version: 1, name: "mock".into(), adapter_version: "0.1".into() },
            AdapterMsg::Opened(info()),
            AdapterMsg::Opened(ClipInfo { timecode: None, ..info() }),
            AdapterMsg::Frame(FrameMsg { index: 3, width: 2, height: 1, bits: 16, samples: vec![0, 1, 2, 65533, 65534, 65535] }),
            AdapterMsg::Error { code: 7, message: "no".into(), fatal: true },
        ];
        for m in adapter {
            let mut b = Vec::new();
            m.write(&mut b).unwrap();
            assert_eq!(AdapterMsg::read(&mut b.as_slice(), DEFAULT_MAX_MESSAGE).unwrap(), m);
        }
    }

    #[test]
    fn malformed_messages_are_errors() {
        let mut frame = Vec::new();
        AdapterMsg::Frame(FrameMsg { index: 0, width: 2, height: 2, bits: 12, samples: vec![0; 12] }).write(&mut frame).unwrap();
        // a payload one byte short
        let short = &frame[..frame.len() - 1];
        assert!(matches!(AdapterMsg::read(&mut &*short, DEFAULT_MAX_MESSAGE), Err(ProtocolError::Truncated)));
        // a length over the limit is refused before reading
        assert!(matches!(AdapterMsg::read(&mut &*frame, 8), Err(ProtocolError::TooLarge { .. })));
        // a huge claimed length with no data behind it
        let lie = [0xF0, 0xFF, 0xFF, 0xFF, 0x83];
        assert!(matches!(AdapterMsg::read(&mut &lie[..], DEFAULT_MAX_MESSAGE), Err(ProtocolError::TooLarge { .. } | ProtocolError::Truncated)));
        assert!(matches!(AdapterMsg::decode(0x55, &[]), Err(ProtocolError::UnknownType(0x55))));
        assert!(HostMsg::decode(T_CLOSE, &[0]).is_err(), "trailing byte");
        assert!(AdapterMsg::decode(T_FRAME, &[0; 17]).is_err(), "zero size");
        assert!(HostMsg::decode(T_HELLO, &[1, 0, 1, 0, 0xFF]).is_err(), "not UTF-8");
        let mut huge_string = vec![1, 0];
        huge_string.extend_from_slice(&(MAX_STRING as u16 + 1).to_le_bytes());
        huge_string.extend(vec![b'a'; MAX_STRING + 1]);
        assert!(HostMsg::decode(T_HELLO, &huge_string).is_err());
    }

    #[test]
    fn random_bytes_never_panic() {
        let mut x = 0x1234_5678u32;
        let mut next = move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x
        };
        for _ in 0..20_000 {
            let n = (next() % 64) as usize;
            let bytes: Vec<u8> = (0..n).map(|_| next() as u8).collect();
            let kind = next() as u8;
            let _ = HostMsg::decode(kind, &bytes);
            let _ = AdapterMsg::decode(kind, &bytes);
            let _ = read_message(&mut bytes.as_slice(), 1 << 16);
        }
    }
}
