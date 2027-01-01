//! What the work log costs a command on the engine thread (CFA4-APP-CONTEXT-MODE-001, 7. fejezet,
//! 7.3 step 2): the same command load with the log off (A) and on (B), latency per command.
//!
//! ```text
//! cargo run --release -p cfa4-engine --example bench_ctx_log -- [--cmds N] [--runs R] [--fail-every K]
//! ```
//!
//! The load alternates A and B `R` times (the first pair is a warm-up and is dropped) and is made of
//! `ctx.stats` (always succeeds) and, every `K`-th command, a `ctx.get` of an unknown id (fails, so
//! the event log gets a distinct entry the work log copies). B nses the memory log: this measures
//! what the engine thread pays (collecting, redacting, building the entry, the channel hand-over); the
//! PostgreSQL writer thread is measured with `cfa4-cli serve --ctx-log` (7.3 step 2/5). Prints
//! the median and p95 per command in nanoseconds for each side, and the difference.

use std::time::Instant;

use cfa4_engine::Session;
use serde_json::json;

fn arg(args: &[String], name: &str, default: usize) -> usize {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(default)
}

/// Nanoseconds per command, sorted.
fn load(recording: bool, cmds: usize, fail_every: usize) -> Vec<u64> {
    let mut s = Session::default();
    s.set_ctx_recording(recording);
    let mut times = Vec::with_capacity(cmds);
    for i in 0..cmds {
        let t = Instant::now();
        if fail_every > 0 && i % fail_every == 0 {
            let _ = s.execute("ctx.get", json!({"id": format!("nincs-{i}")}));
        } else {
            let _ = s.execute("ctx.stats", json!({}));
        }
        times.push(u64::try_from(t.elapsed().as_nanos()).unwrap_or(u64::MAX));
    }
    times.sort_unstable();
    times
}

fn pct(sorted: &[u64], p: usize) -> u64 {
    sorted.get((sorted.len().saturating_sub(1) * p) / 100).copied().unwrap_or(0)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let cmds = arg(&args, "--cmds", 10_000).max(1);
    let runs = arg(&args, "--runs", 7).max(2);
    let fail_every = arg(&args, "--fail-every", 5);
    let (mut off, mut on) = (Vec::new(), Vec::new());
    for r in 0..runs {
        let (a, b) = (load(false, cmds, fail_every), load(true, cmds, fail_every));
        if r == 0 {
            continue; // warm-up
        }
        off.push((pct(&a, 50), pct(&a, 95)));
        on.push((pct(&b, 50), pct(&b, 95)));
    }
    let med = |v: &mut Vec<u64>| {
        v.sort_unstable();
        v.get(v.len() / 2).copied().unwrap_or(0)
    };
    let (a50, a95) = (med(&mut off.iter().map(|x| x.0).collect()), med(&mut off.iter().map(|x| x.1).collect()));
    let (b50, b95) = (med(&mut on.iter().map(|x| x.0).collect()), med(&mut on.iter().map(|x| x.1).collect()));
    println!("commands per run: {cmds}, runs kept: {}, every {fail_every}th fails (0 = never)", runs - 1);
    println!("A (log off): median {a50} ns, p95 {a95} ns");
    println!("B (log on, memory): median {b50} ns, p95 {b95} ns");
    println!("B - A: median {} ns, p95 {} ns", i128::from(b50) - i128::from(a50), i128::from(b95) - i128::from(a95));
}
