use std::path::{Path, PathBuf};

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

        let in_macos_bundle = install_dir
            .to_string_lossy()
            .contains(".app/Contents/MacOS");
        let macos_portable_flag = in_macos_bundle
            && install_dir
                .ancestors()
                .nth(3)
                .map(|p| p.join("portable.flag").exists())
                .unwrap_or(false);

        if (!in_macos_bundle || macos_portable_flag) && is_directory_writable(&install_dir) {
            return Self {
                base_dir: install_dir.clone(),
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
