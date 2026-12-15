use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use fs2::FileExt;
use jdi_core::{CoreError, Result};

pub struct SingleInstanceGuard {
    _lock_file: File,
    _path: PathBuf,
}

impl SingleInstanceGuard {
    pub fn try_acquire(data_dir: &Path) -> Result<Option<Self>> {
        std::fs::create_dir_all(data_dir)?;
        let path = data_dir.join(".justdownit.lock");
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)?;

        match file.try_lock_exclusive() {
            Ok(()) => Ok(Some(Self {
                _lock_file: file,
                _path: path,
            })),
            Err(_) => Ok(None),
        }
    }
}

/// XML-escapes string values embedded inside macOS LaunchAgent `.plist` `<string>` elements.
pub fn escape_plist_xml(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Quotes and escapes an executable path for a FreeDesktop `.desktop` `Exec=` key
/// (escaping `\`, `"`, `$`, `` ` ``, and `%` -> `%%`).
pub fn escape_desktop_exec_arg(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            '`' => out.push_str("\\`"),
            '%' => out.push_str("%%"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

pub fn set_autostart(enable: bool, exe_path: &Path) -> Result<()> {
    let exe_str = exe_path.to_string_lossy();
    if exe_str.chars().any(char::is_control) {
        return Err(CoreError::InvalidArgument(
            "autostart executable path must not contain control characters".into(),
        ));
    }

    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY,
            HKEY_CURRENT_USER, KEY_SET_VALUE, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
        };

        let subkey: Vec<u16> = r"Software\Microsoft\Windows\CurrentVersion\Run"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let val_name: Vec<u16> = "JustDownItV2"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();

        if enable {
            let clean = exe_str.strip_prefix(r"\\?\").unwrap_or(&exe_str);
            if clean.contains('"') {
                return Err(CoreError::InvalidArgument(
                    "autostart executable path contains quote".into(),
                ));
            }
            let cmd = format!("\"{clean}\" --minimized");
            let cmd_w: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let mut hkey: HKEY = std::ptr::null_mut();

            // SAFETY: Valid NUL-terminated UTF-16 subkey under HKCU.
            let status = unsafe {
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    0,
                    std::ptr::null(),
                    REG_OPTION_NON_VOLATILE,
                    KEY_WRITE,
                    std::ptr::null(),
                    &mut hkey,
                    std::ptr::null_mut(),
                )
            };
            if status != ERROR_SUCCESS {
                return Err(CoreError::Platform(format!(
                    "RegCreateKeyExW Run key failed: error {status}"
                )));
            }
            let byte_len = (cmd_w.len() * std::mem::size_of::<u16>()) as u32;
            // SAFETY: `hkey` is a valid open handle and `cmd_w` is NUL-terminated UTF-16.
            let set_status = unsafe {
                RegSetValueExW(
                    hkey,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    cmd_w.as_ptr().cast::<u8>(),
                    byte_len,
                )
            };
            unsafe {
                RegCloseKey(hkey);
            }
            if set_status != ERROR_SUCCESS {
                return Err(CoreError::Platform(format!(
                    "RegSetValueExW JustDownItV2 failed: error {set_status}"
                )));
            }
        } else {
            let mut hkey: HKEY = std::ptr::null_mut();
            // SAFETY: Valid NUL-terminated UTF-16 subkey under HKCU.
            let open_status = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    subkey.as_ptr(),
                    0,
                    KEY_SET_VALUE,
                    &mut hkey,
                )
            };
            if open_status == ERROR_SUCCESS {
                // SAFETY: `hkey` and `val_name` are valid.
                let del_status = unsafe { RegDeleteValueW(hkey, val_name.as_ptr()) };
                unsafe {
                    RegCloseKey(hkey);
                }
                if del_status != ERROR_SUCCESS && del_status != ERROR_FILE_NOT_FOUND {
                    return Err(CoreError::Platform(format!(
                        "RegDeleteValueW JustDownItV2 failed: error {del_status}"
                    )));
                }
            }
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let dir = dirs::config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("autostart");
        let desktop_file = dir.join("justdownit-v2.desktop");
        if enable {
            std::fs::create_dir_all(&dir)?;
            let escaped_exe = escape_desktop_exec_arg(&exe_str);
            let contents = format!(
                "[Desktop Entry]\nType=Application\nName=JustDownIt V2\nExec={escaped_exe} --minimized\nX-GNOME-Autostart-enabled=true\n"
            );
            std::fs::write(&desktop_file, contents)?;
        } else if desktop_file.exists() {
            let _ = std::fs::remove_file(&desktop_file);
        }
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let dir = dirs::home_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("Library")
            .join("LaunchAgents");
        let plist = dir.join("com.justdownit.v2.plist");
        if enable {
            std::fs::create_dir_all(&dir)?;
            let escaped_exe = escape_plist_xml(&exe_str);
            let contents = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.justdownit.v2</string>
  <key>ProgramArguments</key>
  <array>
    <string>{escaped_exe}</string>
    <string>--minimized</string>
  </array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
"#
            );
            std::fs::write(&plist, contents)?;
        } else if plist.exists() {
            let _ = std::fs::remove_file(&plist);
        }
        Ok(())
    }
}

pub fn reveal_in_file_manager(path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;

        let raw = path.to_string_lossy();
        let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
        if clean.contains('"') || clean.chars().any(char::is_control) {
            return Err(CoreError::InvalidArgument(
                "invalid path for explorer reveal".into(),
            ));
        }
        // `explorer.exe` uses non-standard command-line parsing: `.arg("/select,C:\\My Dir\\a.zip")`
        // causes Rust to wrap the entire argument in quotes (`"/select,..."`), which Explorer ignores.
        // Passing `/select,"<path>"` via `raw_arg` selects files inside directories containing spaces.
        std::process::Command::new("explorer.exe")
            .raw_arg(format!("/select,\"{clean}\""))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg("--")
            .arg(path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "linux")]
    {
        let target = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        std::process::Command::new("xdg-open")
            .arg(target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(())
    }
}
