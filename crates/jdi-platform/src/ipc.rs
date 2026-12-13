use std::io::ErrorKind;

use jdi_core::{CoreError, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const DEFAULT_PIPE_NAME: &str = "JustDownItPipe";
pub const MAX_FRAME_BYTES: usize = 1_048_576;

pub async fn read_frame<R: AsyncRead + Unpin>(reader: &mut R) -> Result<Option<String>> {
    let mut header = [0u8; 4];
    match reader.read_exact(&mut header).await {
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(CoreError::Io(e)),
    }

    let len = u32::from_le_bytes(header) as usize;
    if len == 0 || len > MAX_FRAME_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "invalid IPC frame length: {len}"
        )));
    }

    let mut payload = vec![0u8; len];
    reader.read_exact(&mut payload).await?;
    let text = String::from_utf8(payload)
        .map_err(|e| CoreError::InvalidArgument(format!("invalid UTF-8 IPC frame: {e}")))?;
    Ok(Some(text))
}

pub async fn write_frame<W: AsyncWrite + Unpin>(writer: &mut W, json: &str) -> Result<()> {
    let bytes = json.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_FRAME_BYTES {
        return Err(CoreError::InvalidArgument(format!(
            "IPC frame length {} out of bounds (1..={MAX_FRAME_BYTES})",
            bytes.len()
        )));
    }
    let header = (bytes.len() as u32).to_le_bytes();
    writer.write_all(&header).await?;
    writer.write_all(bytes).await?;
    writer.flush().await?;
    Ok(())
}

#[cfg(windows)]
mod platform_ipc {
    use jdi_core::{CoreError, Result};
    use tokio::net::windows::named_pipe::{
        ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions,
    };
    use tokio::sync::Mutex;

    pub type LocalIpcStream = NamedPipeServer;
    pub type LocalIpcClientStream = NamedPipeClient;

    fn pipe_path(endpoint: &str) -> String {
        if endpoint.starts_with(r"\\.\pipe\") {
            endpoint.to_string()
        } else {
            format!(r"\\.\pipe\{endpoint}")
        }
    }

    pub struct LocalIpcListener {
        full_name: String,
        next_server: Mutex<NamedPipeServer>,
    }

    impl LocalIpcListener {
        pub fn bind(endpoint: &str) -> Result<Self> {
            let full_name = pipe_path(endpoint);
            let server = ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&full_name)?;
            Ok(Self {
                full_name,
                next_server: Mutex::new(server),
            })
        }

        pub async fn accept(&self) -> Result<LocalIpcStream> {
            let mut guard = self.next_server.lock().await;
            guard.connect().await?;
            let replacement = ServerOptions::new()
                .reject_remote_clients(true)
                .create(&self.full_name)?;
            let connected = std::mem::replace(&mut *guard, replacement);
            Ok(connected)
        }
    }

    pub struct LocalIpcClient;

    impl LocalIpcClient {
        pub async fn connect(endpoint: &str) -> Result<LocalIpcClientStream> {
            let full_name = pipe_path(endpoint);
            for attempt in 0..10 {
                match ClientOptions::new().open(&full_name) {
                    Ok(client) => return Ok(client),
                    Err(e) if attempt < 9 && e.raw_os_error() == Some(231) => {
                        // ERROR_PIPE_BUSY
                        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                    }
                    Err(e) => return Err(CoreError::Io(e)),
                }
            }
            Err(CoreError::Platform(format!(
                "timed out connecting to named pipe {full_name}"
            )))
        }
    }
}

#[cfg(unix)]
mod platform_ipc {
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;

    use jdi_core::Result;
    use tokio::net::{UnixListener, UnixStream};

    pub type LocalIpcStream = UnixStream;
    pub type LocalIpcClientStream = UnixStream;

    fn socket_path(endpoint: &str) -> PathBuf {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        // SAFETY: `getuid()` is a standard POSIX syscall with no preconditions.
        let uid = unsafe { libc::getuid() };
        base.join(format!("{endpoint}-{uid}.sock"))
    }

    pub struct LocalIpcListener {
        path: PathBuf,
        listener: UnixListener,
    }

    impl LocalIpcListener {
        pub fn bind(endpoint: &str) -> Result<Self> {
            let path = socket_path(endpoint);
            if path.exists() {
                let _ = std::fs::remove_file(&path);
            }
            let listener = UnixListener::bind(&path)?;
            let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
            Ok(Self { path, listener })
        }

        pub async fn accept(&self) -> Result<LocalIpcStream> {
            let (stream, _) = self.listener.accept().await?;
            Ok(stream)
        }
    }

    impl Drop for LocalIpcListener {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    pub struct LocalIpcClient;

    impl LocalIpcClient {
        pub async fn connect(endpoint: &str) -> Result<LocalIpcClientStream> {
            let path = socket_path(endpoint);
            let stream = UnixStream::connect(&path).await?;
            Ok(stream)
        }
    }
}

pub use platform_ipc::{LocalIpcClient, LocalIpcClientStream, LocalIpcListener, LocalIpcStream};
