use std::fs::File;
use std::path::Path;

use jdi_core::traits::PlatformFs;
use jdi_core::Result;

#[derive(Debug, Default, Clone, Copy)]
pub struct OsPlatformFs;

impl PlatformFs for OsPlatformFs {
    fn preallocate_sparse(&self, file: &File, total_bytes: u64) -> Result<()> {
        if total_bytes == 0 {
            return Ok(());
        }

        #[cfg(windows)]
        {
            const SPARSE_THRESHOLD_BYTES: u64 = 4 * 1024 * 1024;
            const NON_SPARSE_MAX_PREALLOC_BYTES: u64 = 64 * 1024 * 1024;

            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::Ioctl::FSCTL_SET_SPARSE;
            use windows_sys::Win32::System::IO::DeviceIoControl;

            let sparse_ok = if total_bytes >= SPARSE_THRESHOLD_BYTES {
                let handle = file.as_raw_handle();
                let mut bytes_returned: u32 = 0;
                // SAFETY: `handle` is a valid open Windows file handle borrowed from `file`.
                // `FSCTL_SET_SPARSE` requires no input/output buffer and returns 0 on non-NTFS volumes.
                unsafe {
                    DeviceIoControl(
                        handle,
                        FSCTL_SET_SPARSE,
                        std::ptr::null(),
                        0,
                        std::ptr::null_mut(),
                        0,
                        &mut bytes_returned,
                        std::ptr::null_mut(),
                    ) != 0
                }
            } else {
                false
            };

            // Only call `set_len` when sparse allocation succeeded or file is <= 64 MiB.
            // On FAT32/exFAT drives where FSCTL_SET_SPARSE is unsupported, calling `set_len`
            // on a multi-GB file would synchronously zero-fill the entire drive and stall startup.
            if sparse_ok || total_bytes <= NON_SPARSE_MAX_PREALLOC_BYTES {
                file.set_len(total_bytes)?;
            }
        }

        #[cfg(not(windows))]
        {
            file.set_len(total_bytes)?;
        }

        Ok(())
    }

    fn write_all_at(&self, file: &File, offset: u64, buf: &[u8]) -> Result<()> {
        #[cfg(windows)]
        {
            use jdi_core::CoreError;
            use std::os::windows::fs::FileExt;
            let (mut offset, mut buf) = (offset, buf);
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
            file.write_all_at(buf, offset)?;
            Ok(())
        }
    }

    fn read_exact_at(&self, file: &File, offset: u64, buf: &mut [u8]) -> Result<()> {
        #[cfg(windows)]
        {
            use jdi_core::CoreError;
            use std::os::windows::fs::FileExt;
            let (mut offset, mut buf) = (offset, buf);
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
