use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOsKind {
    Windows,
    MacOs,
    Linux,
}

impl TargetOsKind {
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// Evaluates whether the application should operate in Portable Mode for `install_dir`.
/// - Windows: writable `install_dir` enables Portable Mode automatically for ZIP builds, UNLESS
///   an installer marker (`installed.flag`, `unins000.exe`, `unins000.dat`) is present (so per-user
///   Inno Setup installs under `%LOCALAPPDATA%\Programs\JustDownItV2` keep user data cleanly in
///   `%LOCALAPPDATA%\JustDownIt`).
/// - macOS: `.app/Contents/MacOS` requires `portable.flag` beside the `.app` bundle (and stores
///   mutable data in `<bundle_parent>/JustDownIt-Data`, never inside the signed `.app` bundle).
/// - Linux/Unix: requires `portable.flag` or `config.json` beside the binary so user-writable bin
///   dirs like `~/.local/bin` are never polluted.
pub fn evaluate_portable_mode(install_dir: &Path, is_writable: bool, os: TargetOsKind) -> bool {
    match os {
        TargetOsKind::Windows => {
            if !is_writable {
                return false;
            }
            let has_installer_marker = install_dir.join("installed.flag").exists()
                || install_dir.join("unins000.exe").exists()
                || install_dir.join("unins000.dat").exists();
            !has_installer_marker
        }
        TargetOsKind::MacOs => {
            let in_macos_bundle = install_dir
                .to_string_lossy()
                .replace('\\', "/")
                .contains(".app/Contents/MacOS");
            if in_macos_bundle {
                install_dir
                    .ancestors()
                    .nth(3)
                    .is_some_and(|p| p.join("portable.flag").exists() && is_directory_writable(p))
            } else {
                is_writable
                    && (install_dir.join("portable.flag").exists()
                        || install_dir.join("config.json").exists())
            }
        }
        TargetOsKind::Linux => {
            is_writable
                && (install_dir.join("portable.flag").exists()
                    || install_dir.join("config.json").exists())
        }
    }
}

/// Resolves the portable data directory when Portable Mode is active. On macOS `.app` bundles,
/// places mutable data in `<bundle_parent>/JustDownIt-Data` to preserve the `.app` code signature.
pub fn resolve_portable_base_dir(install_dir: &Path, os: TargetOsKind) -> PathBuf {
    if os == TargetOsKind::MacOs
        && install_dir
            .to_string_lossy()
            .replace('\\', "/")
            .contains(".app/Contents/MacOS")
    {
        if let Some(bundle_parent) = install_dir.ancestors().nth(3) {
            return bundle_parent.join("JustDownIt-Data");
        }
    }
    install_dir.to_path_buf()
}

#[derive(Debug, Clone)]
pub struct AppPaths {
    base_dir: PathBuf,
    install_dir: PathBuf,
    portable_mode: bool,
}

impl AppPaths {
    pub fn resolve(override_dir: Option<&Path>) -> Self {
        let install_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));

        if let Some(dir) = override_dir {
            let _ = std::fs::create_dir_all(dir);
            return Self {
                base_dir: dir.to_path_buf(),
                install_dir,
                portable_mode: true,
            };
        }

        let os = TargetOsKind::current();
        let writable = is_directory_writable(&install_dir);
        if evaluate_portable_mode(&install_dir, writable, os) {
            let base_dir = resolve_portable_base_dir(&install_dir, os);
            let _ = std::fs::create_dir_all(&base_dir);
            return Self {
                base_dir,
                install_dir,
                portable_mode: true,
            };
        }

        let user_data_dir = default_os_data_dir();
        let _ = std::fs::create_dir_all(&user_data_dir);
        Self {
            base_dir: user_data_dir,
            install_dir,
            portable_mode: false,
        }
    }

    pub fn is_portable_mode(&self) -> bool {
        self.portable_mode
    }

    pub fn install_dir(&self) -> &Path {
        &self.install_dir
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn config_file(&self) -> PathBuf {
        self.base_dir.join("config.json")
    }

    pub fn database_file(&self) -> PathBuf {
        self.base_dir.join("justdownit.db")
    }

    pub fn bin_dir(&self) -> PathBuf {
        self.base_dir.join("bin")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.base_dir.join("logs")
    }

    pub fn torrent_cache_dir(&self) -> PathBuf {
        self.base_dir.join("torrent-cache")
    }

    pub fn extension_dir(&self) -> PathBuf {
        self.base_dir.join("extension")
    }

    pub fn yt_dlp_path(&self) -> PathBuf {
        #[cfg(windows)]
        {
            self.bin_dir().join("yt-dlp.exe")
        }
        #[cfg(not(windows))]
        {
            self.bin_dir().join("yt-dlp")
        }
    }

    pub fn ffmpeg_path(&self) -> PathBuf {
        #[cfg(windows)]
        {
            self.bin_dir().join("ffmpeg.exe")
        }
        #[cfg(not(windows))]
        {
            self.bin_dir().join("ffmpeg")
        }
    }
}

fn default_os_data_dir() -> PathBuf {
    #[cfg(target_os = "linux")]
    let app_name = "justdownit";
    #[cfg(not(target_os = "linux"))]
    let app_name = "JustDownIt";

    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join(app_name)
}

pub fn is_directory_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe = dir.join(format!(
        ".jdi_write_probe_{}.tmp",
        uuid::Uuid::new_v4().simple()
    ));
    match std::fs::File::create(&probe) {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}
