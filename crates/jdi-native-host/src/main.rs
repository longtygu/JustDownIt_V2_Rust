#![forbid(unsafe_code)]

use std::io;

use jdi_native_host::{run_stdio_loop, LocalIpcBridge, DEFAULT_PIPE_NAME};

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    let bridge = LocalIpcBridge::new(DEFAULT_PIPE_NAME, true);

    let _ = run_stdio_loop(&mut input, &mut output, &bridge);
}
