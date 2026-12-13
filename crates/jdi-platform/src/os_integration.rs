use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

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

pub fn set_autostart(enable: bool, exe_path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let status = if enable {
            let value = format!("\"{}\" --minimized", exe_path.display());
            std::process::Command::new("reg")
                .args([
                    "add",
                    key,
                    "/v",
                    "JustDownItV2",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &value,
                    "/f",
                ])
                .status()?
        } else {
            std::process::Command::new("reg")
                .args(["delete", key, "/v", "JustDownItV2", "/f"])
                .status()?
        };
        if status.success() || !enable {
            Ok(())
        } else {
            Err(CoreError::Platform(format!(
                "failed to update Windows autostart registry: {status}"
            )))
        }
    }
    #[cfg(target_os = "linux")]
    {
        let dir = dirs::config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("autostart");
        let desktop_file = dir.join("justdownit-v2.desktop");
        if enable {
            std::fs::create_dir_all(&dir)?;
            let contents = format!(
                "[Desktop Entry]\nType=Application\nName=JustDownIt V2\nExec=\"{}\" --minimized\nX-GNOME-Autostart-enabled=true\n",
                exe_path.display()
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
            let contents = format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>com.justdownit.v2</string>
  <key>ProgramArguments</key>
  <array>
    <string>{}</string>
    <string>--minimized</string>
  </array>
  <key>RunAtLoad</key><true/>
</dict>
</plist>
"#,
                exe_path.display()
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
        std::process::Command::new("explorer.exe")
            .arg(format!("/select,{}", path.display()))
            .spawn()?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .args(["-R"])
            .arg(path)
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
        std::process::Command::new("xdg-open").arg(target).spawn()?;
        Ok(())
    }
}
