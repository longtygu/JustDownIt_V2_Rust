use std::io::ErrorKind;

use jdi_core::{CoreError, Result};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

pub const DEFAULT_PIPE_NAME: &str = "JustDownItV2Pipe";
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

    let mut payload = Vec::with_capacity(len.min(64 * 1024));
    let mut remaining = len;
    let mut chunk = [0u8; 64 * 1024];
    while remaining > 0 {
        let to_read = remaining.min(chunk.len());
        reader.read_exact(&mut chunk[..to_read]).await?;
        payload.extend_from_slice(&chunk[..to_read]);
        remaining -= to_read;
    }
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
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;

    pub type LocalIpcStream = NamedPipeServer;
    pub type LocalIpcClientStream = NamedPipeClient;

    fn pipe_path(endpoint: &str) -> String {
        if endpoint.starts_with(r"\\.\pipe\") {
            endpoint.to_string()
        } else {
            format!(r"\\.\pipe\{endpoint}")
        }
    }

    /// Creates a Named Pipe instance restricted to the current-user Owner SID (`OW`)
    /// and rejecting remote SMB clients.
    fn create_owner_only_pipe(full_name: &str, first: bool) -> Result<NamedPipeServer> {
        // SDDL: Protected DACL granting Generic All only to Owner Rights (current user SID).
        let sddl: Vec<u16> = "D:P(A;;GA;;;OW)\0".encode_utf16().collect();
        let mut sd_ptr: *mut std::ffi::c_void = std::ptr::null_mut();

        // SAFETY: `sddl` is a valid NUL-terminated UTF-16 string; `sd_ptr` receives a LocalAlloc'd SD.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut sd_ptr,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || sd_ptr.is_null() {
            return Err(CoreError::Security(format!(
                "failed to build current-user pipe security descriptor: {}",
                std::io::Error::last_os_error()
            )));
        }

        let mut sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd_ptr,
            bInheritHandle: 0,
        };

        let mut opts = ServerOptions::new();
        opts.reject_remote_clients(true);
        if first {
            opts.first_pipe_instance(true);
        }

        // SAFETY: `sa` and `sd_ptr` stay alive for the synchronous `CreateNamedPipeW` call
        // inside `create_with_security_attributes_raw`, and `sd_ptr` is freed immediately after.
        let res = unsafe {
            opts.create_with_security_attributes_raw(
                full_name,
                (&mut sa as *mut SECURITY_ATTRIBUTES).cast(),
            )
        };
        unsafe {
            LocalFree(sd_ptr);
        }

        Ok(res?)
    }

    pub struct LocalIpcListener {
        full_name: String,
        next_server: Mutex<NamedPipeServer>,
    }

    impl LocalIpcListener {
        pub fn bind(endpoint: &str) -> Result<Self> {
            let full_name = pipe_path(endpoint);
            let server = create_owner_only_pipe(&full_name, true)?;
            Ok(Self {
                full_name,
                next_server: Mutex::new(server),
            })
        }

        pub async fn accept(&self) -> Result<LocalIpcStream> {
            let mut guard = self.next_server.lock().await;
            guard.connect().await?;
            let replacement = create_owner_only_pipe(&self.full_name, false)?;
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
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::path::PathBuf;

    use jdi_core::{CoreError, Result};
    use tokio::net::{UnixListener, UnixStream};

    pub type LocalIpcStream = UnixStream;
    pub type LocalIpcClientStream = UnixStream;

    fn current_uid() -> u32 {
        // SAFETY: `getuid()` is a standard POSIX syscall with no preconditions.
        unsafe { libc::getuid() }
    }

    fn socket_dir() -> PathBuf {
        let base = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(std::env::temp_dir);
        let uid = current_uid();
        // Short directory name keeps `sun_path` well under macOS's 104-byte limit.
        base.join(format!("jdi-{uid}"))
    }

    fn socket_path(endpoint: &str) -> PathBuf {
        socket_dir().join(format!("{endpoint}.sock"))
    }

    pub struct LocalIpcListener {
        path: PathBuf,
        listener: UnixListener,
    }

    impl LocalIpcListener {
        pub fn bind(endpoint: &str) -> Result<Self> {
            let dir = socket_dir();
            let uid = current_uid();
            if let Ok(meta) = std::fs::symlink_metadata(&dir) {
                if meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(CoreError::Security(format!(
                        "refusing non-directory or symlink IPC dir '{}'",
                        dir.display()
                    )));
                }
                if meta.uid() != uid {
                    return Err(CoreError::Security(format!(
                        "refusing IPC dir '{}' owned by uid {} (expected {uid})",
                        dir.display(),
                        meta.uid()
                    )));
                }
            } else {
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&dir)?;
            }
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;

            let path = dir.join(format!("{endpoint}.sock"));
            if std::fs::symlink_metadata(&path).is_ok() {
                // Never unlink and hijack a socket actively served by another live instance.
                if std::os::unix::net::UnixStream::connect(&path).is_ok() {
                    return Err(CoreError::Platform(format!(
                        "IPC socket '{}' is already actively bound by another instance",
                        path.display()
                    )));
                }
                let _ = std::fs::remove_file(&path);
            }
            let listener = UnixListener::bind(&path)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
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
