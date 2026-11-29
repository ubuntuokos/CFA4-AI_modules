//! A mock RAW adapter for tests and demos: synthesises a clip, needs no SDK and no media.
//!
//! Path form `mock://WxH/FPS/FRAMES`, e.g. `mock://64x32/24/10`. Settings: `bits` (8..=16,
//! default 12), and fault injection by frame index: `error_at`, `crash_at`, `hang_at`,
//! `garbage_at`, `huge_at`. Environment `CFA4_MOCK_VERSION` overrides the protocol version
//! it announces. Frame pixel (x, y, c) of frame i is `(7x + 13y + 101c + 17i) & max`.

use std::io::Write;

use cfa4_rawadapter::adapter::{Adapter, AdapterFault, serve};
use cfa4_rawadapter::protocol::{AdapterMsg, ClipInfo, FrameMsg, HostMsg, VERSION};

#[derive(Default)]
struct Mock {
    info: Option<ClipInfo>,
    error_at: Option<u64>,
    crash_at: Option<u64>,
    hang_at: Option<u64>,
    garbage_at: Option<u64>,
    huge_at: Option<u64>,
}

fn parse_path(p: &str) -> Option<(u32, u32, u32, u64)> {
    let rest = p.strip_prefix("mock://")?;
    let mut it = rest.split('/');
    let (w, h) = it.next()?.split_once('x')?;
    let fps = it.next()?.parse().ok()?;
    let frames = it.next()?.parse().ok()?;
    Some((w.parse().ok()?, h.parse().ok()?, fps, frames))
}

impl Adapter for Mock {
    fn name(&self) -> String {
        "cfa4 mock adapter".into()
    }
    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").into()
    }
    fn open(&mut self, path: &str, settings: &[(String, String)]) -> Result<ClipInfo, AdapterFault> {
        let (width, height, fps, frames) = parse_path(path).ok_or_else(|| AdapterFault::new(10, format!("not a mock path: {path}")))?;
        let get = |k: &str| settings.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str());
        let at = |k: &str| get(k).and_then(|v| v.parse::<u64>().ok());
        let bits = get("bits").and_then(|v| v.parse::<u8>().ok()).unwrap_or(12);
        self.error_at = at("error_at");
        self.crash_at = at("crash_at");
        self.hang_at = at("hang_at");
        self.garbage_at = at("garbage_at");
        self.huge_at = at("huge_at");
        let info = ClipInfo {
            width,
            height,
            bits,
            fps_num: fps,
            fps_den: 1,
            frames,
            timecode: Some("01:00:00:00".into()),
            reel: "A001".into(),
            clip: "mock".into(),
            colour: "mock linear".into(),
        };
        self.info = Some(info.clone());
        Ok(info)
    }
    fn frame(&mut self, index: u64, _proxy: bool) -> Result<FrameMsg, AdapterFault> {
        let info = self.info.clone().ok_or_else(|| AdapterFault::new(3, "no clip"))?;
        if Some(index) == self.error_at {
            return Err(AdapterFault::new(20, format!("cannot decode frame {index}")));
        }
        if Some(index) == self.crash_at {
            std::process::abort();
        }
        if Some(index) == self.garbage_at {
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(&[9, 0, 0, 0, 0x83, 1, 2, 3, 4, 5, 6, 7, 8]);
            let _ = out.flush();
            std::process::exit(0);
        }
        if Some(index) == self.huge_at {
            // a header that claims 3 GiB, then nothing
            let mut out = std::io::stdout().lock();
            let _ = out.write_all(&[0, 0, 0, 0xC0, 0x83]);
            let _ = out.flush();
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
        if Some(index) == self.hang_at {
            std::thread::sleep(std::time::Duration::from_secs(3600));
        }
        let max = (1u32 << info.bits) - 1;
        let mut samples = Vec::with_capacity(info.width as usize * info.height as usize * 3);
        for y in 0..info.height {
            for x in 0..info.width {
                for c in 0..3u32 {
                    samples.push(((x * 7 + y * 13 + c * 101 + index as u32 * 17) & max) as u16);
                }
            }
        }
        Ok(FrameMsg { index, width: info.width, height: info.height, bits: info.bits, samples })
    }
}

fn main() {
    let mut stdin = std::io::stdin().lock();
    let mut stdout = std::io::stdout().lock();
    if let Ok(v) = std::env::var("CFA4_MOCK_VERSION") {
        // announce another version: answer the Hello by hand and stop
        let _ = HostMsg::read(&mut stdin, 1 << 20);
        let version: u16 = v.parse().unwrap_or(VERSION + 1);
        let _ = AdapterMsg::HelloAck { version, name: "old".into(), adapter_version: "0".into() }.write(&mut stdout);
        return;
    }
    let _ = serve(&mut stdin, &mut stdout, &mut Mock::default());
}
