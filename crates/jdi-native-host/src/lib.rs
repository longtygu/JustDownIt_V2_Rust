#![forbid(unsafe_code)]

use std::io::{self, ErrorKind, Read, Write};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::json;

pub const DEFAULT_PIPE_NAME: &str = "JustDownItPipe";
pub const MAX_FRAME_BYTES: usize = 1_048_576;

/// Reads a single Chrome/Firefox Native Messaging 4-byte little-endian length-prefixed UTF-8 frame.
/// Returns `Ok(None)` on clean EOF at a frame boundary.
pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<Option<String>> {
    let mut header = [0u8; 4];
    let mut read_total = 0usize;
    while read_total < 4 {
        match reader.read(&mut header[read_total..])? {
            0 => {
                if read_total == 0 {
                    return Ok(None);
                }
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "incomplete native message frame header",
                ));
            }
            n => read_total += n,
        }
    }

    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("invalid native message length: {len}"),
        ));
    }

    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf)?;
    String::from_utf8(buf).map(Some).map_err(|e| {
        io::Error::new(
            ErrorKind::InvalidData,
            format!("invalid UTF-8 native message: {e}"),
        )
    })
}

/// Writes a single 4-byte little-endian length-prefixed UTF-8 frame and flushes immediately.
pub fn write_frame<W: Write>(writer: &mut W, json_payload: &str) -> io::Result<()> {
    let bytes = json_payload.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            format!("native message length {} out of bounds", bytes.len()),
        ));
    }
    let header = (bytes.len() as u32).to_le_bytes();
    writer.write_all(&header)?;
    writer.write_all(bytes)?;
    writer.flush()
}

/// Synchronous bridge forwarding browser Native Messaging requests to the desktop local IPC server.
/// Uses zero async runtime or heavy crates so the binary stays < 2 MB and boots in < 5 ms.
pub struct LocalIpcBridge {
    endpoint: String,
    auto_launch_desktop: bool,
}

impl LocalIpcBridge {
    pub fn new(endpoint: impl Into<String>, auto_launch_desktop: bool) -> Self {
        let ep = endpoint.into();
        Self {
            endpoint: if ep.trim().is_empty() {
                DEFAULT_PIPE_NAME.to_string()
            } else {
                ep
            },
            auto_launch_desktop,
        }
    }

    pub fn send_and_receive(&self, request_json: &str) -> String {
        let is_ping = serde_json::from_str::<serde_json::Value>(request_json)
            .ok()
            .and_then(|v| v.get("type").and_then(|t| t.as_str()).map(str::to_owned))
            .is_some_and(|t| t.eq_ignore_ascii_case("ping"));

        let mut stream = try_connect_ipc(&self.endpoint, Duration::from_millis(300));
        if stream.is_none()
            && !is_ping
            && self.auto_launch_desktop
            && try_launch_desktop_minimized()
        {
            let deadline = Instant::now() + Duration::from_secs(5);
            while stream.is_none() && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(150));
                stream = try_connect_ipc(&self.endpoint, Duration::from_millis(250));
            }
        }

        let Some(mut conn) = stream else {
            return json!({
                "type": "error",
                "code": "PIPE_UNAVAILABLE",
                "message": "JustDownIt Desktop application could not be reached."
            })
            .to_string();
        };

        if let Err(e) = write_frame(&mut conn, request_json) {
            return json!({
                "type": "error",
                "code": "IPC_WRITE_FAILED",
                "message": e.to_string()
            })
            .to_string();
        }

        match read_frame(&mut conn) {
            Ok(Some(resp)) => resp,
            Ok(None) => json!({
                "type": "error",
                "code": "EMPTY_RESPONSE",
                "message": "Desktop IPC server closed the connection without a response."
            })
            .to_string(),
            Err(e) => json!({
                "type": "error",
                "code": "IPC_READ_FAILED",
                "message": e.to_string()
            })
            .to_string(),
        }
    }
}

/// Processes a stream of Native Messaging frames from `input` to `output` until EOF.
pub fn run_stdio_loop<R: Read, W: Write>(
    input: &mut R,
    output: &mut W,
    bridge: &LocalIpcBridge,
) -> io::Result<()> {
    while let Some(frame) = read_frame(input)? {
        let response = bridge.send_and_receive(&frame);
        write_frame(output, &response)?;
    }
    Ok(())
}

#[cfg(windows)]
fn try_connect_ipc(endpoint: &str, timeout: Duration) -> Option<std::fs::File> {
    let full_name = if endpoint.starts_with(r"\\.\pipe\") {
        endpoint.to_string()
    } else {
        format!(r"\\.\pipe\{endpoint}")
    };
    let deadline = Instant::now() + timeout;
    loop {
        match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&full_name)
        {
            Ok(f) => return Some(f),
            Err(e) if e.raw_os_error() == Some(231) && Instant::now() < deadline => {
                // ERROR_PIPE_BUSY: wait briefly for next server instance.
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
}

#[cfg(unix)]
fn try_connect_ipc(endpoint: &str, timeout: Duration) -> Option<std::os::unix::net::UnixStream> {
    let sock_path = unix_socket_path(endpoint);
    let deadline = Instant::now() + timeout;
    loop {
        match std::os::unix::net::UnixStream::connect(&sock_path) {
            Ok(s) => {
                let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
                return Some(s);
            }
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
}

#[cfg(unix)]
fn unix_socket_path(endpoint: &str) -> std::path::PathBuf {
    use std::os::unix::fs::MetadataExt;
    use std::path::PathBuf;
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);

    // Resolve current process UID cleanly without `unsafe` (matches `libc::getuid()` in jdi-platform).
    let uid = std::fs::metadata("/proc/self")
        .map(|m| m.uid())
        .ok()
        .or_else(|| {
            std::env::var("UID")
                .ok()
                .and_then(|s| s.parse::<u32>().ok())
        })
        .or_else(|| {
            let probe = base.join(format!(".jdi_uid_probe_{}", std::process::id()));
            let _ = std::fs::File::create(&probe);
            let res = std::fs::metadata(&probe).map(|m| m.uid()).ok();
            let _ = std::fs::remove_file(&probe);
            res
        })
        .unwrap_or(0);

    base.join(format!("justdownit-ipc-{uid}"))
        .join(format!("{endpoint}.sock"))
}

fn try_launch_desktop_minimized() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent() else {
        return false;
    };

    #[cfg(windows)]
    let candidates = ["JustDownIt.exe", "jdi-desktop.exe"];
    #[cfg(not(windows))]
    let candidates = ["JustDownIt", "jdi-desktop"];

    for name in candidates {
        let desktop_exe = dir.join(name);
        if desktop_exe.is_file() {
            return Command::new(&desktop_exe)
                .arg("--minimized")
                .current_dir(dir)
                .spawn()
                .is_ok();
        }
    }
    false
}
