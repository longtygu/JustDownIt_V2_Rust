#![forbid(unsafe_code)]

pub mod cli;
pub mod mcp_stdio;

use std::io::{self, ErrorKind, Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::json;

pub const DEFAULT_PIPE_NAME: &str = "JustDownItPipe";
pub const MAX_FRAME_BYTES: usize = 1_048_576;

/// Reads a single Chrome/Firefox Native Messaging 4-byte little-endian length-prefixed UTF-8 frame.
/// Retries `EINTR` cleanly and returns `Ok(None)` on clean EOF at a frame boundary.
pub fn read_frame<R: Read>(reader: &mut R) -> io::Result<Option<String>> {
    let mut header = [0u8; 4];
    let mut read_total = 0usize;
    while read_total < 4 {
        match reader.read(&mut header[read_total..]) {
            Ok(0) => {
                if read_total == 0 {
                    return Ok(None);
                }
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "incomplete native message frame header",
                ));
            }
            Ok(n) => read_total += n,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }

    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            format!("invalid native message length: {len}"),
        ));
    }

    let mut buf = Vec::with_capacity(len.min(64 * 1024));
    let mut remaining = len;
    let mut scratch = [0u8; 64 * 1024];
    while remaining > 0 {
        let to_read = remaining.min(scratch.len());
        match reader.read(&mut scratch[..to_read]) {
            Ok(0) => {
                return Err(io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "truncated native message frame payload",
                ));
            }
            Ok(n) => {
                buf.extend_from_slice(&scratch[..n]);
                remaining -= n;
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }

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
    let sock_path = unix_socket_path(endpoint)?;
    let deadline = Instant::now() + timeout;
    loop {
        match std::os::unix::net::UnixStream::connect(&sock_path) {
            Ok(s) => {
                let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
                let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
                return Some(s);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted
                ) && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => return None,
        }
    }
}

#[cfg(unix)]
fn cached_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    use std::sync::OnceLock;
    static UID: OnceLock<Option<u32>> = OnceLock::new();
    *UID.get_or_init(|| {
        if let Ok(meta) = std::fs::metadata("/proc/self") {
            return Some(meta.uid());
        }
        if let Ok(out) = Command::new("id")
            .arg("-u")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
        {
            if out.status.success() {
                if let Ok(parsed) = String::from_utf8_lossy(&out.stdout).trim().parse::<u32>() {
                    return Some(parsed);
                }
            }
        }
        std::env::var("UID")
            .ok()
            .and_then(|s| s.parse::<u32>().ok())
    })
}

#[cfg(unix)]
fn unix_socket_path(endpoint: &str) -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let uid = cached_uid()?;
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);

    // Must match `jdi-platform/src/ipc.rs` (`jdi-{uid}/{endpoint}.sock`).
    Some(
        base.join(format!("jdi-{uid}"))
            .join(format!("{endpoint}.sock")),
    )
}

fn spawn_detached_desktop(desktop_exe: &std::path::Path, work_dir: &std::path::Path) -> bool {
    // Detach stdio completely so the GUI process NEVER inherits the browser's
    // Native Messaging stdout/stdin pipes (which would corrupt framing and block EOF).
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_BREAKAWAY_FROM_JOB (0x01000000) prevents Chromium's Job Object from killing
        // jdi-desktop.exe when jdi-native-host.exe exits after chrome.runtime.sendNativeMessage.
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const DETACHED_PROCESS: u32 = 0x0000_0008;

        let try_breakaway = Command::new(desktop_exe)
            .arg("--minimized")
            .current_dir(work_dir)
            .creation_flags(CREATE_BREAKAWAY_FROM_JOB | CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if try_breakaway.is_ok() {
            return true;
        }
        Command::new(desktop_exe)
            .arg("--minimized")
            .current_dir(work_dir)
            .creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }
    #[cfg(not(windows))]
    {
        Command::new(desktop_exe)
            .arg("--minimized")
            .current_dir(work_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .is_ok()
    }
}

fn try_launch_desktop_minimized() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let Some(dir) = exe.parent() else {
        return false;
    };

    // Check optional AppImage / relocated launcher hint file written by NativeMessagingInstaller.
    let hint_file = dir.join(".jdi-desktop-path");
    if let Ok(raw) = std::fs::read_to_string(&hint_file) {
        let target = std::path::PathBuf::from(raw.trim());
        if target.is_file() {
            let work_dir = target.parent().unwrap_or(dir);
            if spawn_detached_desktop(&target, work_dir) {
                return true;
            }
        }
    }

    #[cfg(windows)]
    let candidates = ["JustDownIt.exe", "jdi-desktop.exe"];
    #[cfg(not(windows))]
    let candidates = ["JustDownIt V2", "JustDownIt", "justdownit", "jdi-desktop"];

    for name in candidates {
        let desktop_exe = dir.join(name);
        if desktop_exe.is_file() {
            return spawn_detached_desktop(&desktop_exe, dir);
        }
    }
    false
}
