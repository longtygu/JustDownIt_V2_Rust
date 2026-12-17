#![forbid(unsafe_code)]

use std::io;

use jdi_native_host::cli::{is_cli_subcommand, run_cli};
use jdi_native_host::mcp_stdio::run_mcp_stdio;
use jdi_native_host::{run_stdio_loop, LocalIpcBridge, DEFAULT_PIPE_NAME};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bridge = LocalIpcBridge::new(DEFAULT_PIPE_NAME, true);

    if let Some(first) = args.first().map(String::as_str) {
        if first == "mcp" {
            let stdin = io::stdin();
            let stdout = io::stdout();
            let mut input = stdin.lock();
            let mut output = stdout.lock();
            if run_mcp_stdio(&mut input, &mut output, &bridge).is_err() {
                std::process::exit(1);
            }
            return;
        }
        if is_cli_subcommand(first) {
            let stdout = io::stdout();
            let mut output = stdout.lock();
            let code = run_cli(&args, &mut output, &bridge);
            std::process::exit(code);
        }
    }

    // Default: Chrome/Firefox Native Messaging 4-byte length-prefixed stdio loop.
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut input = stdin.lock();
    let mut output = stdout.lock();
    let _ = run_stdio_loop(&mut input, &mut output, &bridge);
}
