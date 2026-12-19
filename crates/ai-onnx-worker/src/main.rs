//! The `cfa4-ai-onnx-worker` process: the protocol on stdin/stdout, nothing else.

use std::io::{self, BufReader};

fn main() {
    let stdin = io::stdin();
    let mut out = io::stdout().lock();
    let code = cfa4_ai_onnx_worker::serve(BufReader::new(stdin.lock()), &mut out);
    std::process::exit(code);
}
