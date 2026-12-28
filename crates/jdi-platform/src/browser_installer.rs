use std::collections::HashSet;
use std::path::{Path, PathBuf};

use jdi_core::{CoreError, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub const NATIVE_HOST_NAME: &str = "com.justdownit.v2.nativehost";
pub const DEFAULT_FIREFOX_ADDON_ID: &str = "justdownit-v2@justdownit.local";
/// Deterministic Chromium Extension ID derived from JustDownIt V2's dedicated RSA-2048 manifest key
/// (completely isolated from V1's `lomdfpfjmjbepcoifmjbanlmkdojcgjh`).
pub const DEFAULT_DETERMINISTIC_EXTENSION_ID: &str = "hajcejabcijcgaaokimkgeklfadhgkbb";
const LEGACY_V1_EXTENSION_ID: &str = "lomdfpfjmjbepcoifmjbanlmkdojcgjh";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedBrowserInfo {
    pub id: String,
    pub name: String,
    pub executable_path: String,
    pub user_data_directory: Option<String>,
    pub is_chromium: bool,
    pub is_native_host_registered: bool,
    pub is_extension_loaded: bool,
    pub discovered_extension_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrowserAutoInstallResult {
    pub browsers: Vec<DetectedBrowserInfo>,
    pub registered_host_count: usize,
    pub extension_directory: String,
    pub effective_extension_id: String,
    pub allowed_extension_ids: Vec<String>,
    pub summary_message: String,
}

/// Validates a Chromium extension ID (strictly 32 ASCII letters in `a..=p`).
pub fn is_valid_chromium_extension_id(id: &str) -> bool {
    let trimmed = id.trim();
    trimmed.len() == 32
        && trimmed
            .bytes()
            .all(|b| matches!(b, b'a'..=b'p' | b'A'..=b'P'))
}

/// Validates a Firefox WebExtension ID (email-like `name@domain` or `{uuid}` without wildcards/control chars).
pub fn is_valid_firefox_addon_id(id: &str) -> bool {
    let trimmed = id.trim();
    if trimmed.is_empty()
        || trimmed.len() > 128
        || trimmed.contains(['*', '/', '\\', ' ', '\t'])
        || trimmed.chars().any(char::is_control)
    {
        return false;
    }
    trimmed.contains('@') || (trimmed.starts_with('{') && trimmed.ends_with('}'))
}

/// Builds a Chromium-compatible Native Messaging Host JSON manifest (`allowed_origins`).
pub fn build_chromium_manifest_json(
    native_host_path: &Path,
    extension_ids: &[String],
) -> Result<String> {
    let host_str = native_host_path.to_string_lossy().trim().to_string();
    if host_str.is_empty() {
        return Err(CoreError::InvalidArgument(
            "native_host_path cannot be empty".into(),
        ));
    }

    let mut seen = HashSet::new();
    let mut origins = Vec::new();
    for id in extension_ids {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !is_valid_chromium_extension_id(trimmed) {
            return Err(CoreError::InvalidArgument(format!(
                "invalid Chromium extension ID '{trimmed}' (expected 32 chars in a..p)"
            )));
        }
        let lower_id = trimmed.to_ascii_lowercase();
        let origin = format!("chrome-extension://{lower_id}/");
        if seen.insert(lower_id) {
            origins.push(origin);
        }
    }
    if origins.is_empty() {
        origins.push(format!(
            "chrome-extension://{DEFAULT_DETERMINISTIC_EXTENSION_ID}/"
        ));
    }

    let full_path =
        std::fs::canonicalize(native_host_path).unwrap_or_else(|_| native_host_path.to_path_buf());
    let manifest = json!({
        "name": NATIVE_HOST_NAME,
        "description": "JustDownIt Native Messaging Host",
        "path": strip_win_verbatim_prefix(&full_path),
        "type": "stdio",
        "allowed_origins": origins
    });

    Ok(serde_json::to_string_pretty(&manifest)?)
}

/// Builds a Firefox-compatible Native Messaging Host JSON manifest (`allowed_extensions`).
pub fn build_firefox_manifest_json(
    native_host_path: &Path,
    firefox_addon_id: &str,
) -> Result<String> {
    let host_str = native_host_path.to_string_lossy().trim().to_string();
    if host_str.is_empty() {
        return Err(CoreError::InvalidArgument(
            "native_host_path cannot be empty".into(),
        ));
    }
    let addon = firefox_addon_id.trim();
    if !is_valid_firefox_addon_id(addon) {
        return Err(CoreError::InvalidArgument(format!(
            "invalid Firefox addon ID '{addon}'"
        )));
    }

    let full_path =
        std::fs::canonicalize(native_host_path).unwrap_or_else(|_| native_host_path.to_path_buf());
    let manifest = json!({
        "name": NATIVE_HOST_NAME,
        "description": "JustDownIt Native Messaging Host",
        "path": strip_win_verbatim_prefix(&full_path),
        "type": "stdio",
        "allowed_extensions": [addon]
    });

    Ok(serde_json::to_string_pretty(&manifest)?)
}

/// Scans a Chromium `Preferences` or `Secure Preferences` JSON document for the JustDownIt V2 extension ID.
/// Never matches legacy V1 ("JustDownIt Browser Integration") so V1 and V2 coexist without collisions.
pub fn find_extension_id_in_preferences_json(root: &Value) -> Option<String> {
    let settings = root.get("extensions")?.get("settings")?.as_object()?;
    for (id, entry) in settings {
        if !is_valid_chromium_extension_id(id) || id.eq_ignore_ascii_case(LEGACY_V1_EXTENSION_ID) {
            continue;
        }
        if id.eq_ignore_ascii_case(DEFAULT_DETERMINISTIC_EXTENSION_ID) {
            return Some(id.to_ascii_lowercase());
        }
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let has_exact_v2_name = obj
            .get("manifest")
            .and_then(|m| m.get("name"))
            .and_then(Value::as_str)
            .is_some_and(|n| n.eq_ignore_ascii_case("JustDownIt V2 Browser Integration"));
        let has_staged_path = obj
            .get("path")
            .and_then(Value::as_str)
            .is_some_and(|p| p.to_ascii_lowercase().contains("justdownit"));
        if has_exact_v2_name && has_staged_path {
            return Some(id.to_ascii_lowercase());
        }
    }
    None
}

/// Scans Chromium `Default` and `Profile *` subdirectories under `user_data_dir` for the extension ID.
pub fn discover_extension_id_in_user_data(user_data_dir: &Path) -> Option<String> {
    if !user_data_dir.is_dir() {
        return None;
    }

    let mut profile_dirs = Vec::new();
    let default_dir = user_data_dir.join("Default");
    if default_dir.is_dir() {
        profile_dirs.push(default_dir);
    }
    if let Ok(entries) = std::fs::read_dir(user_data_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir()
                && p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("Profile "))
            {
                profile_dirs.push(p);
            }
        }
    }

    for profile in profile_dirs {
        for pref_name in ["Secure Preferences", "Preferences"] {
            let pref_path = profile.join(pref_name);
            let Ok(meta) = std::fs::metadata(&pref_path) else {
                continue;
            };
            if meta.len() == 0 || meta.len() > 16 * 1024 * 1024 {
                continue;
            }
            if let Ok(raw) = std::fs::read_to_string(&pref_path) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    if let Some(found) = find_extension_id_in_preferences_json(&val) {
                        return Some(found);
                    }
                }
            }
        }
    }
    None
}

/// Stages/synchronizes the bundled MV3 browser extension into `<writable_data_dir>/extension-v2`
/// (isolated from V1's `extension` folder) so updates replace changed files cleanly.
pub fn ensure_extension_directory_synchronized(
    install_dir: &Path,
    writable_data_dir: &Path,
) -> Result<PathBuf> {
    let staged_dir = writable_data_dir.join("extension-v2");
    let source_dir = resolve_source_extension_dir(install_dir);

    if let Some(src) = source_dir {
        let same_dir = std::fs::canonicalize(&src)
            .ok()
            .zip(std::fs::canonicalize(&staged_dir).ok())
            .is_some_and(|(a, b)| a == b);
        if !same_dir {
            copy_dir_recursive(&src, &staged_dir)?;
            return Ok(staged_dir);
        }
    }

    if staged_dir.join("manifest.json").is_file() {
        return Ok(staged_dir);
    }

    Err(CoreError::NotFound(format!(
        "bundled browser extension not found near {} (expected manifest.json)",
        install_dir.display()
    )))
}

pub fn resolve_source_extension_dir(base_dir: &Path) -> Option<PathBuf> {
    let adjacent = base_dir.join("extension");
    if adjacent.join("manifest.json").is_file() {
        return Some(adjacent);
    }

    // macOS `.app/Contents/MacOS` -> `../Resources/extension`
    // Linux `/usr/bin` or AppImage `usr/bin` -> `../share/justdownit/extension`
    if let Some(parent) = base_dir.parent() {
        for rel in ["Resources/extension", "share/justdownit/extension"] {
            let cand = parent.join(rel);
            if cand.join("manifest.json").is_file() {
                return Some(cand);
            }
        }
    }

    #[cfg(unix)]
    {
        let system_share = Path::new("/usr/share/justdownit/extension");
        if system_share.join("manifest.json").is_file() {
            return Some(system_share.to_path_buf());
        }
    }

    let mut current = Some(base_dir);
    for _ in 0..6 {
        let dir = current?;
        let candidate = dir.join("extension");
        if candidate.join("manifest.json").is_file() {
            return Some(candidate);
        }
        current = dir.parent();
    }
    None
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let meta = std::fs::symlink_metadata(&src_path)?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if let Ok(dst_meta) = std::fs::symlink_metadata(&dst_path) {
                if dst_meta.file_type().is_symlink() {
                    return Err(CoreError::Security(format!(
                        "refusing to write through destination symlink '{}'",
                        dst_path.display()
                    )));
                }
            }
            copy_dir_recursive(&src_path, &dst_path)?;
        } else if meta.is_file() {
            if let Ok(dst_meta) = std::fs::symlink_metadata(&dst_path) {
                if dst_meta.file_type().is_symlink() {
                    std::fs::remove_file(&dst_path)?;
                } else if dst_meta.len() == meta.len()
                    && dst_meta.modified().ok() == meta.modified().ok()
                {
                    continue;
                }
            }
            std::fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// Returns the expected native host binary name for the current OS.
pub fn native_host_binary_name() -> &'static str {
    #[cfg(windows)]
    {
        "jdi-native-host.exe"
    }
    #[cfg(not(windows))]
    {
        "jdi-native-host"
    }
}

/// Resolves the `jdi-native-host` executable next to `install_dir` (or Cargo target dirs in dev).
pub fn resolve_native_host_binary(install_dir: &Path) -> Option<PathBuf> {
    let bin = native_host_binary_name();
    let adjacent = install_dir.join(bin);
    if adjacent.is_file() {
        return Some(adjacent);
    }
    // Check sibling Rust target dirs during local development.
    for rel in [
        format!("target/release/{bin}"),
        format!("target/debug/{bin}"),
    ] {
        let candidate = install_dir.join(rel);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Cross-platform Native Messaging Host installer supporting Windows (HKCU Registry),
/// Linux (`~/.config/<browser>/NativeMessagingHosts` & `~/.mozilla/native-messaging-hosts`),
/// and macOS (`~/Library/Application Support/.../NativeMessagingHosts`).
pub struct NativeMessagingInstaller {
    install_dir: PathBuf,
    writable_data_dir: PathBuf,
    native_host_override: Option<PathBuf>,
}

impl NativeMessagingInstaller {
    pub fn new(install_dir: PathBuf, writable_data_dir: PathBuf) -> Self {
        Self {
            install_dir,
            writable_data_dir,
            native_host_override: None,
        }
    }

    pub fn with_native_host_path(
        install_dir: PathBuf,
        writable_data_dir: PathBuf,
        native_host_path: PathBuf,
    ) -> Self {
        Self {
            install_dir,
            writable_data_dir,
            native_host_override: Some(native_host_path),
        }
    }

    pub fn detect_installed_browsers(&self) -> Vec<DetectedBrowserInfo> {
        platform_impl::detect_installed_browsers()
    }

    pub fn install_all(
        &self,
        extension_ids: &[String],
        firefox_addon_id: &str,
    ) -> Result<Vec<String>> {
        let resolved_host = self
            .native_host_override
            .clone()
            .or_else(|| resolve_native_host_binary(&self.install_dir))
            .ok_or_else(|| {
                CoreError::NotFound(format!(
                    "could not locate {} alongside {}",
                    native_host_binary_name(),
                    self.install_dir.display()
                ))
            })?;

        // Under Linux AppImage, `install_dir` lives inside an ephemeral `/tmp/.mount_*` FUSE dir.
        // Stage `jdi-native-host` into persistent `<writable_data_dir>/bin/` and record `$APPIMAGE`
        // so the browser can still launch JustDownIt V2 after the AppImage unmounts.
        #[cfg(target_os = "linux")]
        let host_path = if let Some(appimage_path) =
            std::env::var_os("APPIMAGE").filter(|v| !v.is_empty())
        {
            use std::os::unix::fs::PermissionsExt;
            let bin_dir = self.writable_data_dir.join("bin");
            std::fs::create_dir_all(&bin_dir)?;
            let persistent_host = bin_dir.join(native_host_binary_name());
            std::fs::copy(&resolved_host, &persistent_host)?;
            let _ =
                std::fs::set_permissions(&persistent_host, std::fs::Permissions::from_mode(0o755));
            let _ = std::fs::write(
                bin_dir.join(".jdi-desktop-path"),
                appimage_path.to_string_lossy().as_bytes(),
            );
            persistent_host
        } else {
            resolved_host
        };
        #[cfg(not(target_os = "linux"))]
        let host_path = resolved_host;

        let mut ids = vec![DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string()];
        ids.extend(extension_ids.iter().cloned());

        let chromium_json = build_chromium_manifest_json(&host_path, &ids)?;
        let firefox_json = build_firefox_manifest_json(&host_path, firefox_addon_id)?;

        platform_impl::install_manifests(&self.writable_data_dir, &chromium_json, &firefox_json)
    }

    pub fn auto_detect_and_install_all(
        &self,
        custom_extension_id: Option<&str>,
    ) -> Result<BrowserAutoInstallResult> {
        let ext_dir =
            ensure_extension_directory_synchronized(&self.install_dir, &self.writable_data_dir)?;
        let browsers = self.detect_installed_browsers();

        let mut ids = vec![DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string()];
        if let Some(custom) = custom_extension_id.map(str::trim).filter(|s| !s.is_empty()) {
            ids.push(custom.to_string());
        }
        for b in &browsers {
            if let Some(discovered) = &b.discovered_extension_id {
                ids.push(discovered.clone());
            }
        }

        let registered = self.install_all(&ids, DEFAULT_FIREFOX_ADDON_ID)?;
        let updated_browsers = self.detect_installed_browsers();
        let loaded_count = updated_browsers
            .iter()
            .filter(|b| b.is_extension_loaded)
            .count();

        let summary_message = if updated_browsers.is_empty() {
            format!(
                "Registered NativeHost ({} targets). Extension staged at {}.",
                registered.len(),
                ext_dir.display()
            )
        } else {
            let names: Vec<&str> = updated_browsers.iter().map(|b| b.name.as_str()).collect();
            format!(
                "Detected {} browser(s): {}. NativeHost registered ({} targets), {} extension(s) already active.",
                updated_browsers.len(),
                names.join(", "),
                registered.len(),
                loaded_count
            )
        };

        let effective_extension_id = custom_extension_id
            .map(str::trim)
            .filter(|s| is_valid_chromium_extension_id(s))
            .map(|s| s.to_ascii_lowercase())
            .or_else(|| {
                updated_browsers
                    .iter()
                    .find_map(|b| b.discovered_extension_id.clone())
            })
            .unwrap_or_else(|| DEFAULT_DETERMINISTIC_EXTENSION_ID.to_string());

        Ok(BrowserAutoInstallResult {
            browsers: updated_browsers,
            registered_host_count: registered.len(),
            extension_directory: ext_dir.to_string_lossy().into_owned(),
            effective_extension_id,
            allowed_extension_ids: ids,
            summary_message,
        })
    }

    pub fn uninstall_all(&self) -> Result<()> {
        platform_impl::uninstall_manifests(&self.writable_data_dir)
    }
}

pub fn strip_win_verbatim_prefix(path: &Path) -> String {
    let s = path.to_string_lossy();
    #[cfg(windows)]
    {
        if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{unc}");
        }
        if let Some(stripped) = s.strip_prefix(r"\\?\") {
            return stripped.to_string();
        }
    }
    s.into_owned()
}

#[cfg(windows)]
mod platform_impl {
    use std::path::{Path, PathBuf};

    use jdi_core::{CoreError, Result};
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE,
        REG_SZ,
    };

    use super::{discover_extension_id_in_user_data, DetectedBrowserInfo, NATIVE_HOST_NAME};

    struct WinBrowserSpec {
        id: &'static str,
        name: &'static str,
        reg_subkey: &'static str,
        is_chromium: bool,
        candidate_rel_paths: &'static [&'static str],
        user_data_rel: Option<&'static str>,
    }

    const CHROMIUM_REG_KEYS: &[&str] = &[
        r"Software\Google\Chrome\NativeMessagingHosts\com.justdownit.v2.nativehost",
        r"Software\Microsoft\Edge\NativeMessagingHosts\com.justdownit.v2.nativehost",
        r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.justdownit.v2.nativehost",
        r"Software\CocCoc\Browser\NativeMessagingHosts\com.justdownit.v2.nativehost",
        r"Software\Vivaldi\NativeMessagingHosts\com.justdownit.v2.nativehost",
    ];
    const FIREFOX_REG_KEY: &str =
        r"Software\Mozilla\NativeMessagingHosts\com.justdownit.v2.nativehost";

    const BROWSERS: &[WinBrowserSpec] = &[
        WinBrowserSpec {
            id: "chrome",
            name: "Google Chrome",
            reg_subkey: CHROMIUM_REG_KEYS[0],
            is_chromium: true,
            candidate_rel_paths: &[r"Google\Chrome\Application\chrome.exe"],
            user_data_rel: Some(r"Google\Chrome\User Data"),
        },
        WinBrowserSpec {
            id: "edge",
            name: "Microsoft Edge",
            reg_subkey: CHROMIUM_REG_KEYS[1],
            is_chromium: true,
            candidate_rel_paths: &[r"Microsoft\Edge\Application\msedge.exe"],
            user_data_rel: Some(r"Microsoft\Edge\User Data"),
        },
        WinBrowserSpec {
            id: "brave",
            name: "Brave",
            reg_subkey: CHROMIUM_REG_KEYS[2],
            is_chromium: true,
            candidate_rel_paths: &[r"BraveSoftware\Brave-Browser\Application\brave.exe"],
            user_data_rel: Some(r"BraveSoftware\Brave-Browser\User Data"),
        },
        WinBrowserSpec {
            id: "coccoc",
            name: "Cốc Cốc",
            reg_subkey: CHROMIUM_REG_KEYS[3],
            is_chromium: true,
            candidate_rel_paths: &[r"CocCoc\Browser\Application\browser.exe"],
            user_data_rel: Some(r"CocCoc\Browser\User Data"),
        },
        WinBrowserSpec {
            id: "vivaldi",
            name: "Vivaldi",
            reg_subkey: CHROMIUM_REG_KEYS[4],
            is_chromium: true,
            candidate_rel_paths: &[r"Vivaldi\Application\vivaldi.exe"],
            user_data_rel: Some(r"Vivaldi\User Data"),
        },
        WinBrowserSpec {
            id: "opera",
            name: "Opera",
            reg_subkey: CHROMIUM_REG_KEYS[0],
            is_chromium: true,
            candidate_rel_paths: &[r"Programs\Opera\opera.exe", r"Opera\opera.exe"],
            user_data_rel: None,
        },
        WinBrowserSpec {
            id: "firefox",
            name: "Mozilla Firefox",
            reg_subkey: FIREFOX_REG_KEY,
            is_chromium: false,
            candidate_rel_paths: &[r"Mozilla Firefox\firefox.exe"],
            user_data_rel: None,
        },
    ];

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn set_hkcu_default_string(subkey: &str, value: &str) -> Result<()> {
        let subkey_w = to_wide(subkey);
        let value_w = to_wide(value);
        let mut hkey: HKEY = std::ptr::null_mut();

        // SAFETY: Valid NUL-terminated UTF-16 subkey & output HKEY pointer.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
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
                "RegCreateKeyExW failed for HKCU\\{subkey}: error {status}"
            )));
        }

        let byte_len = (value_w.len() * std::mem::size_of::<u16>()) as u32;
        // SAFETY: `hkey` is a valid opened handle and `value_w` is NUL-terminated UTF-16.
        let set_status = unsafe {
            RegSetValueExW(
                hkey,
                std::ptr::null(),
                0,
                REG_SZ,
                value_w.as_ptr().cast::<u8>(),
                byte_len,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }

        if set_status != ERROR_SUCCESS {
            return Err(CoreError::Platform(format!(
                "RegSetValueExW failed for HKCU\\{subkey}: error {set_status}"
            )));
        }
        Ok(())
    }

    fn read_hkcu_default_string(subkey: &str) -> Option<String> {
        let subkey_w = to_wide(subkey);
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: Valid NUL-terminated UTF-16 subkey & output HKEY pointer.
        let status =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) };
        if status != ERROR_SUCCESS {
            return None;
        }

        let mut buf = vec![0u16; 1024];
        let mut byte_len = (buf.len() * std::mem::size_of::<u16>()) as u32;
        let mut reg_type = 0u32;
        // SAFETY: `hkey` is valid and `buf` holds `byte_len` bytes.
        let q = unsafe {
            RegQueryValueExW(
                hkey,
                std::ptr::null(),
                std::ptr::null_mut(),
                &mut reg_type,
                buf.as_mut_ptr().cast::<u8>(),
                &mut byte_len,
            )
        };
        unsafe {
            RegCloseKey(hkey);
        }
        if q != ERROR_SUCCESS || reg_type != REG_SZ {
            return None;
        }
        let u16_len = (byte_len as usize) / 2;
        let slice = &buf[..u16_len.min(buf.len())];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        Some(String::from_utf16_lossy(&slice[..end]))
    }

    fn delete_hkcu_subkey(subkey: &str) {
        let subkey_w = to_wide(subkey);
        // SAFETY: Valid NUL-terminated UTF-16 subkey under HKCU.
        unsafe {
            let _ = RegDeleteTreeW(HKEY_CURRENT_USER, subkey_w.as_ptr());
        }
    }

    fn is_registered(subkey: &str) -> bool {
        read_hkcu_default_string(subkey)
            .map(|p| Path::new(&p).is_file())
            .unwrap_or(false)
    }

    pub fn detect_installed_browsers() -> Vec<DetectedBrowserInfo> {
        let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(|k| std::env::var_os(k).map(PathBuf::from))
            .collect();
        let local_app_data = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);

        let mut detected = Vec::new();
        for spec in BROWSERS {
            let mut exe_found = None;
            'outer: for root in &roots {
                for rel in spec.candidate_rel_paths {
                    let cand = root.join(rel);
                    if cand.is_file() {
                        exe_found = Some(cand);
                        break 'outer;
                    }
                }
            }
            let Some(exe_path) = exe_found else {
                continue;
            };

            let user_data_dir = spec
                .user_data_rel
                .and_then(|rel| local_app_data.as_ref().map(|lad| lad.join(rel)))
                .filter(|p| p.is_dir());

            let discovered = if spec.is_chromium {
                user_data_dir
                    .as_deref()
                    .and_then(discover_extension_id_in_user_data)
            } else {
                None
            };

            detected.push(DetectedBrowserInfo {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                executable_path: exe_path.to_string_lossy().into_owned(),
                user_data_directory: user_data_dir.map(|p| p.to_string_lossy().into_owned()),
                is_chromium: spec.is_chromium,
                is_native_host_registered: is_registered(spec.reg_subkey),
                is_extension_loaded: discovered.is_some(),
                discovered_extension_id: discovered,
            });
        }
        detected
    }

    pub fn install_manifests(
        writable_data_dir: &Path,
        chromium_json: &str,
        firefox_json: &str,
    ) -> Result<Vec<String>> {
        std::fs::create_dir_all(writable_data_dir)?;
        let chromium_path = writable_data_dir.join(format!("{NATIVE_HOST_NAME}.chromium.json"));
        let firefox_path = writable_data_dir.join(format!("{NATIVE_HOST_NAME}.firefox.json"));

        std::fs::write(&chromium_path, chromium_json)?;
        std::fs::write(&firefox_path, firefox_json)?;

        let chromium_str = chromium_path.to_string_lossy().into_owned();
        let firefox_str = firefox_path.to_string_lossy().into_owned();

        let mut registered = Vec::new();
        for key in CHROMIUM_REG_KEYS {
            set_hkcu_default_string(key, &chromium_str)?;
            registered.push((*key).to_string());
        }
        set_hkcu_default_string(FIREFOX_REG_KEY, &firefox_str)?;
        registered.push(FIREFOX_REG_KEY.to_string());
        Ok(registered)
    }

    pub fn uninstall_manifests(writable_data_dir: &Path) -> Result<()> {
        for key in CHROMIUM_REG_KEYS {
            delete_hkcu_subkey(key);
        }
        delete_hkcu_subkey(FIREFOX_REG_KEY);
        let _ = std::fs::remove_file(
            writable_data_dir.join(format!("{NATIVE_HOST_NAME}.chromium.json")),
        );
        let _ = std::fs::remove_file(
            writable_data_dir.join(format!("{NATIVE_HOST_NAME}.firefox.json")),
        );
        Ok(())
    }
}

#[cfg(target_os = "macos")]
mod platform_impl {
    use std::path::{Path, PathBuf};

    use jdi_core::{CoreError, Result};

    use super::{discover_extension_id_in_user_data, DetectedBrowserInfo, NATIVE_HOST_NAME};

    struct MacBrowserSpec {
        id: &'static str,
        name: &'static str,
        app_path: &'static str,
        user_data_rel: &'static str,
        nmh_rel: &'static str,
        is_chromium: bool,
    }

    const BROWSERS: &[MacBrowserSpec] = &[
        MacBrowserSpec {
            id: "chrome",
            name: "Google Chrome",
            app_path: "/Applications/Google Chrome.app",
            user_data_rel: "Library/Application Support/Google/Chrome",
            nmh_rel: "Library/Application Support/Google/Chrome/NativeMessagingHosts",
            is_chromium: true,
        },
        MacBrowserSpec {
            id: "chromium",
            name: "Chromium",
            app_path: "/Applications/Chromium.app",
            user_data_rel: "Library/Application Support/Chromium",
            nmh_rel: "Library/Application Support/Chromium/NativeMessagingHosts",
            is_chromium: true,
        },
        MacBrowserSpec {
            id: "edge",
            name: "Microsoft Edge",
            app_path: "/Applications/Microsoft Edge.app",
            user_data_rel: "Library/Application Support/Microsoft Edge",
            nmh_rel: "Library/Application Support/Microsoft Edge/NativeMessagingHosts",
            is_chromium: true,
        },
        MacBrowserSpec {
            id: "brave",
            name: "Brave",
            app_path: "/Applications/Brave Browser.app",
            user_data_rel: "Library/Application Support/BraveSoftware/Brave-Browser",
            nmh_rel: "Library/Application Support/BraveSoftware/Brave-Browser/NativeMessagingHosts",
            is_chromium: true,
        },
        MacBrowserSpec {
            id: "vivaldi",
            name: "Vivaldi",
            app_path: "/Applications/Vivaldi.app",
            user_data_rel: "Library/Application Support/Vivaldi",
            nmh_rel: "Library/Application Support/Vivaldi/NativeMessagingHosts",
            is_chromium: true,
        },
        MacBrowserSpec {
            id: "firefox",
            name: "Mozilla Firefox",
            app_path: "/Applications/Firefox.app",
            user_data_rel: "Library/Application Support/Firefox",
            nmh_rel: "Library/Application Support/Mozilla/NativeMessagingHosts",
            is_chromium: false,
        },
    ];

    pub fn detect_installed_browsers() -> Vec<DetectedBrowserInfo> {
        let Some(home) = dirs::home_dir() else {
            return Vec::new();
        };
        let mut detected = Vec::new();
        for spec in BROWSERS {
            let app = PathBuf::from(spec.app_path);
            if !app.exists() {
                continue;
            }
            let ud = home.join(spec.user_data_rel);
            let manifest = home
                .join(spec.nmh_rel)
                .join(format!("{NATIVE_HOST_NAME}.json"));
            let discovered = if spec.is_chromium && ud.is_dir() {
                discover_extension_id_in_user_data(&ud)
            } else {
                None
            };
            detected.push(DetectedBrowserInfo {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                executable_path: spec.app_path.to_string(),
                user_data_directory: ud.is_dir().then(|| ud.to_string_lossy().into_owned()),
                is_chromium: spec.is_chromium,
                is_native_host_registered: manifest.is_file(),
                is_extension_loaded: discovered.is_some(),
                discovered_extension_id: discovered,
            });
        }
        detected
    }

    pub fn install_manifests(
        _writable_data_dir: &Path,
        chromium_json: &str,
        firefox_json: &str,
    ) -> Result<Vec<String>> {
        let home = dirs::home_dir()
            .ok_or_else(|| CoreError::Platform("cannot resolve macOS home directory".into()))?;
        let installed: Vec<&MacBrowserSpec> = BROWSERS
            .iter()
            .filter(|spec| {
                Path::new(spec.app_path).exists() || home.join(spec.user_data_rel).is_dir()
            })
            .collect();
        let targets: Vec<&MacBrowserSpec> = if installed.is_empty() {
            BROWSERS.iter().collect()
        } else {
            installed
        };

        let mut registered = Vec::new();
        for spec in targets {
            let dir = home.join(spec.nmh_rel);
            std::fs::create_dir_all(&dir)?;
            let target = dir.join(format!("{NATIVE_HOST_NAME}.json"));
            let body = if spec.is_chromium {
                chromium_json
            } else {
                firefox_json
            };
            std::fs::write(&target, body)?;
            registered.push(target.to_string_lossy().into_owned());
        }
        Ok(registered)
    }

    pub fn uninstall_manifests(_writable_data_dir: &Path) -> Result<()> {
        let Some(home) = dirs::home_dir() else {
            return Ok(());
        };
        for spec in BROWSERS {
            let target = home
                .join(spec.nmh_rel)
                .join(format!("{NATIVE_HOST_NAME}.json"));
            let _ = std::fs::remove_file(target);
        }
        Ok(())
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform_impl {
    use std::path::{Path, PathBuf};

    use jdi_core::{CoreError, Result};

    use super::{discover_extension_id_in_user_data, DetectedBrowserInfo, NATIVE_HOST_NAME};

    struct LinuxBrowserSpec {
        id: &'static str,
        name: &'static str,
        bins: &'static [&'static str],
        user_data_rel: &'static str,
        nmh_rel: &'static str,
        is_chromium: bool,
    }

    const BROWSERS: &[LinuxBrowserSpec] = &[
        LinuxBrowserSpec {
            id: "chrome",
            name: "Google Chrome",
            bins: &["google-chrome", "google-chrome-stable"],
            user_data_rel: ".config/google-chrome",
            nmh_rel: ".config/google-chrome/NativeMessagingHosts",
            is_chromium: true,
        },
        LinuxBrowserSpec {
            id: "chromium",
            name: "Chromium",
            bins: &["chromium", "chromium-browser"],
            user_data_rel: ".config/chromium",
            nmh_rel: ".config/chromium/NativeMessagingHosts",
            is_chromium: true,
        },
        LinuxBrowserSpec {
            id: "edge",
            name: "Microsoft Edge",
            bins: &["microsoft-edge", "microsoft-edge-stable"],
            user_data_rel: ".config/microsoft-edge",
            nmh_rel: ".config/microsoft-edge/NativeMessagingHosts",
            is_chromium: true,
        },
        LinuxBrowserSpec {
            id: "brave",
            name: "Brave",
            bins: &["brave-browser", "brave"],
            user_data_rel: ".config/BraveSoftware/Brave-Browser",
            nmh_rel: ".config/BraveSoftware/Brave-Browser/NativeMessagingHosts",
            is_chromium: true,
        },
        LinuxBrowserSpec {
            id: "vivaldi",
            name: "Vivaldi",
            bins: &["vivaldi", "vivaldi-stable"],
            user_data_rel: ".config/vivaldi",
            nmh_rel: ".config/vivaldi/NativeMessagingHosts",
            is_chromium: true,
        },
        LinuxBrowserSpec {
            id: "firefox",
            name: "Mozilla Firefox",
            bins: &["firefox"],
            user_data_rel: ".mozilla/firefox",
            nmh_rel: ".mozilla/native-messaging-hosts",
            is_chromium: false,
        },
    ];

    fn find_on_path(names: &[&str]) -> Option<PathBuf> {
        let path_var = std::env::var_os("PATH")?;
        for dir in std::env::split_paths(&path_var) {
            for name in names {
                let cand = dir.join(name);
                if cand.is_file() {
                    return Some(cand);
                }
            }
        }
        None
    }

    pub fn detect_installed_browsers() -> Vec<DetectedBrowserInfo> {
        let Some(home) = dirs::home_dir() else {
            return Vec::new();
        };
        let mut detected = Vec::new();
        for spec in BROWSERS {
            let Some(exe) = find_on_path(spec.bins) else {
                continue;
            };
            let ud = home.join(spec.user_data_rel);
            let manifest = home
                .join(spec.nmh_rel)
                .join(format!("{NATIVE_HOST_NAME}.json"));
            let discovered = if spec.is_chromium && ud.is_dir() {
                discover_extension_id_in_user_data(&ud)
            } else {
                None
            };
            detected.push(DetectedBrowserInfo {
                id: spec.id.to_string(),
                name: spec.name.to_string(),
                executable_path: exe.to_string_lossy().into_owned(),
                user_data_directory: ud.is_dir().then(|| ud.to_string_lossy().into_owned()),
                is_chromium: spec.is_chromium,
                is_native_host_registered: manifest.is_file(),
                is_extension_loaded: discovered.is_some(),
                discovered_extension_id: discovered,
            });
        }
        detected
    }

    pub fn install_manifests(
        _writable_data_dir: &Path,
        chromium_json: &str,
        firefox_json: &str,
    ) -> Result<Vec<String>> {
        let home = dirs::home_dir()
            .ok_or_else(|| CoreError::Platform("cannot resolve Linux home directory".into()))?;
        let installed: Vec<&LinuxBrowserSpec> = BROWSERS
            .iter()
            .filter(|spec| {
                find_on_path(spec.bins).is_some() || home.join(spec.user_data_rel).is_dir()
            })
            .collect();
        let targets: Vec<&LinuxBrowserSpec> = if installed.is_empty() {
            BROWSERS.iter().collect()
        } else {
            installed
        };

        let mut registered = Vec::new();
        for spec in targets {
            let dir = home.join(spec.nmh_rel);
            std::fs::create_dir_all(&dir)?;
            let target = dir.join(format!("{NATIVE_HOST_NAME}.json"));
            let body = if spec.is_chromium {
                chromium_json
            } else {
                firefox_json
            };
            std::fs::write(&target, body)?;
            registered.push(target.to_string_lossy().into_owned());
        }
        Ok(registered)
    }

    pub fn uninstall_manifests(_writable_data_dir: &Path) -> Result<()> {
        let Some(home) = dirs::home_dir() else {
            return Ok(());
        };
        for spec in BROWSERS {
            let target = home
                .join(spec.nmh_rel)
                .join(format!("{NATIVE_HOST_NAME}.json"));
            let _ = std::fs::remove_file(target);
        }
        Ok(())
    }
}
