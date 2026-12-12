//! F7: the adapter's parsers must survive hostile input (random bytes, truncation, mutation of
//! valid replies) without panicking, and a flood must not grow memory without bound. A fixed-seed
//! xorshift generator keeps the run reproducible; this is a robustness test, not a coverage-guided
//! fuzzer (that remains open in the F7 report).

use cfa4_ai_runtime_api::*;
use cfa4_magnitude_adapter::parse_devices;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(n.max(1)).unwrap_or(1)).unwrap_or(0)
    }
    fn bytes(&mut self, max: usize) -> Vec<u8> {
        let n = self.below(max + 1);
        (0..n).map(|_| self.next().to_le_bytes()[0]).collect()
    }
}

const VALID_HARDWARE: &str = r#"{"physical_devices":[{"id":"host","kind":"cpu","executors":[{"id":"host-cpu","backend":"cpu","name":"Host CPU","availability":{"type":"available","stable_capacity_bytes":14338379776}}]}]}"#;

#[test]
fn parse_devices_never_panics_on_random_or_mutated_input() {
    let mut r = Rng(0x9E37_79B9_7F4A_7C15);
    for _ in 0..20_000 {
        let _ = parse_devices(&r.bytes(256));
    }
    let valid = VALID_HARDWARE.as_bytes();
    for _ in 0..20_000 {
        let mut m = valid.to_vec();
        for _ in 0..=r.below(4) {
            let i = r.below(m.len());
            if let Some(b) = m.get_mut(i) {
                *b = r.next().to_le_bytes()[0];
            }
        }
        if r.below(3) == 0 {
            m.truncate(r.below(valid.len()));
        }
        let _ = parse_devices(&m);
    }
    // deeply nested and huge-number shapes are refused or ignored, never fatal
    let deep = format!("{}1{}", "[".repeat(10_000), "]".repeat(10_000));
    let _ = parse_devices(deep.as_bytes());
    let _ = parse_devices(
        br#"{"physical_devices":[{"executors":[{"id":"x","backend":"cpu","name":"n","availability":{"type":"available","stable_capacity_bytes":1e999}}]}]}"#,
    );
}

#[test]
fn a_valid_reply_still_parses_after_the_hostile_runs() {
    assert_eq!(parse_devices(VALID_HARDWARE.as_bytes()).map(|d| d.len()).unwrap_or(0), 1);
    let _ = RuntimeError::Cancelled; // the error type is part of the public contract under test
}
