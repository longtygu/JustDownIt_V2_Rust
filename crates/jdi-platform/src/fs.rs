use std::fs::File;
use std::path::Path;

use jdi_core::traits::PlatformFs;
use jdi_core::{CoreError, Result};

#[derive(Debug, Default, Clone, Copy)]
pub struct OsPlatformFs;

impl PlatformFs for OsPlatformFs {
    fn preallocate_sparse(&self, file: &File, total_bytes: u64) -> Result<()> {
        if total_bytes == 0 {
            return Ok(());
        }

        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
            use windows_sys::Win32::System::IO::DeviceIoControl;

            let handle = file.as_raw_handle();
            let mut bytes_returned: u32 = 0;
            // SAFETY: `handle` is a valid open Windows file handle borrowed from `file`.
            // `FSCTL_SET_SPARSE` requires no input/output buffer and fails harmlessly on non-NTFS volumes.
            let _ = unsafe {
                DeviceIoControl(
                    handle,
                    FSCTL_SET_SPARSE,
                    std::ptr::null(),
                    0,
                    std::ptr::null_mut(),
                    0,
                    &mut bytes_returned,
                    std::ptr::null_mut(),
                )
            };
        }

        file.set_len(total_bytes)?;
        Ok(())
    }

    fn write_all_at(&self, file: &File, mut offset: u64, mut buf: &[u8]) -> Result<()> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileExt;
            while !buf.is_empty() {
                let written = file.seek_write(buf, offset)?;
                if written == 0 {
                    return Err(CoreError::Io(std::io::Error::new(
                        std::io::ErrorKind::WriteZero,
                        "failed to write whole buffer at offset",
                    )));
                }
                offset += written as u64;
                buf = &buf[written..];
            }
            Ok(())
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            let _ = &mut offset;
            file.write_all_at(buf, offset)?;
            Ok(())
        }
    }

    fn read_exact_at(&self, file: &File, mut offset: u64, mut buf: &mut [u8]) -> Result<()> {
        #[cfg(windows)]
        {
            use std::os::windows::fs::FileExt;
            while !buf.is_empty() {
                let read = file.seek_read(buf, offset)?;
                if read == 0 {
                    return Err(CoreError::Io(std::io::Error::new(
                        std::io::ErrorKind::UnexpectedEof,
                        "unexpected EOF during positional read",
                    )));
                }
                offset += read as u64;
                buf = &mut buf[read..];
            }
            Ok(())
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::FileExt;
            let _ = &mut offset;
            file.read_exact_at(buf, offset)?;
            Ok(())
        }
    }

    fn free_disk_space_bytes(&self, path: &Path) -> Result<u64> {
        let probe = if path.exists() {
            path.to_path_buf()
        } else {
            path.parent()
                .filter(|p| p.exists())
                .map(Path::to_path_buf)
                .unwrap_or_else(|| Path::new(".").to_path_buf())
        };
        Ok(fs2::available_space(probe)?)
    }
}
