use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Stdio;

use fs2::FileExt;
use jdi_core::{CoreError, Result};

pub struct SingleInstanceGuard {
    _lock_file: File,
    _path: PathBuf,
}

/// Enables Windows 10/11 Dark Mode for native Win32 popup menus (`TrackPopupMenu` used by the
/// system tray context menu) via undocumented-but-standard `uxtheme.dll` ordinals 135 & 136.
/// Gracefully no-ops on older Windows builds or if `uxtheme.dll` is unavailable.
#[cfg(windows)]
pub fn enable_win32_dark_mode_menus() {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    let dll: Vec<u16> = "uxtheme.dll\0".encode_utf16().collect();
    // SAFETY: Standard Win32 LoadLibraryW/GetProcAddress lookup for uxtheme dark-mode ordinals.
    unsafe {
        let hmod = LoadLibraryW(dll.as_ptr());
        if hmod.is_null() {
            return;
        }
        // Ordinal 135: SetPreferredAppMode(PreferredAppMode::ForceDark = 2)
        if let Some(proc) = GetProcAddress(hmod, 135usize as *const u8) {
            let set_mode: extern "system" fn(i32) -> i32 = std::mem::transmute(proc);
            let _ = set_mode(2);
        }
        // Ordinal 136: FlushMenuThemes()
        if let Some(proc) = GetProcAddress(hmod, 136usize as *const u8) {
            let flush: extern "system" fn() = std::mem::transmute(proc);
            flush();
        }
    }
}

/// Returns whether Windows OS Transparency Effects (`EnableTransparency`) is enabled in
/// Personalization settings. Always returns `true` on non-Windows platforms.
#[cfg(windows)]
pub fn is_windows_transparency_enabled() -> bool {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, REG_DWORD,
    };

    let subkey: Vec<u16> = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Themes\Personalize"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let val_name: Vec<u16> = "EnableTransparency"
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let mut hkey: HKEY = std::ptr::null_mut();
    // SAFETY: Valid NUL-terminated UTF-16 subkey & output handle pointer.
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) }
        != ERROR_SUCCESS
    {
        return true;
    }

    let mut data: u32 = 1;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut reg_type = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            (&mut data as *mut u32).cast::<u8>(),
            &mut size,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    if status == ERROR_SUCCESS && reg_type == REG_DWORD {
        data != 0
    } else {
        true
    }
}

#[cfg(not(windows))]
pub fn is_windows_transparency_enabled() -> bool {
    true
}

/// Applies guaranteed cross-renderer OS window translucency (`WS_EX_LAYERED` + `LWA_ALPHA`) plus
/// Windows 11 dark-mode/corner-preference attributes across all visible top-level windows owned by
/// this process.
///
/// Why `WS_EX_LAYERED` + `LWA_ALPHA` instead of `DwmExtendFrameIntoClientArea(-1)`:
/// - Both `softbuffer` (`Gdi::BitBlt`) and `wgpu-hal 0.19` DX12/GLES (`CompositeAlphaMode::Opaque`)
///   present opaque swapchains on Windows, so DWM blur behind the window is 100% occluded.
/// - Extending DWM margins on a `decorations: false` `winit` window causes Windows DWM to paint
///   ghost native caption bars/buttons (explicitly warned against by `winit`).
/// - `WS_EX_LAYERED` + `LWA_ALPHA` gives immediate, artifact-free real window translucency on
///   Windows 10 (even when `EnableTransparency = 0`) and Windows 11 across both `tiny-skia` & `wgpu`,
///   and is cleanly removed whenever `Solid` + `opacity >= 0.995`.
#[cfg(windows)]
pub fn apply_win32_window_glass(
    opacity: f32,
    material: &str,
    is_dark: bool,
    _blur_strength: i32,
    sharp_corners: bool,
) {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible,
        SetLayeredWindowAttributes, SetWindowLongPtrW, GWL_EXSTYLE, LWA_ALPHA, WS_EX_LAYERED,
    };

    type DwmSetWindowAttributeFn =
        extern "system" fn(HWND, u32, *const std::ffi::c_void, u32) -> i32;

    static DWM_SET_ATTR: std::sync::OnceLock<Option<DwmSetWindowAttributeFn>> =
        std::sync::OnceLock::new();

    struct GlassCtx {
        pid: u32,
        solid: bool,
        alpha: u8,
        is_dark: u32,
        corner_pref: u32,
        dwm_set_attr: Option<DwmSetWindowAttributeFn>,
    }

    let mat = material.trim().to_ascii_lowercase();
    let is_solid_mat = mat.is_empty() || mat == "none" || mat == "solid";
    let clamped_op = opacity.clamp(0.55, 1.0);
    let solid = is_solid_mat && clamped_op >= 0.995;
    let effective_op = if !is_solid_mat && clamped_op >= 0.995 {
        // Ensure picking a glass material always exhibits crisp translucency right away.
        0.90
    } else {
        clamped_op
    };
    let alpha = (effective_op * 255.0).round().clamp(140.0, 255.0) as u8;
    // DWMWA_WINDOW_CORNER_PREFERENCE: 1 = DWMWCP_DONOTROUND, 2 = DWMWCP_ROUND
    let corner_pref: u32 = if sharp_corners { 1 } else { 2 };

    let dwm_set_attr = *DWM_SET_ATTR.get_or_init(|| unsafe {
        let dll: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
        let hmod = LoadLibraryW(dll.as_ptr());
        if hmod.is_null() {
            None
        } else {
            GetProcAddress(hmod, c"DwmSetWindowAttribute".as_ptr().cast::<u8>())
                .map(|p| std::mem::transmute::<_, DwmSetWindowAttributeFn>(p))
        }
    });

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &*(lparam as *const GlassCtx);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid != ctx.pid || IsWindowVisible(hwnd) == 0 {
            return 1;
        }

        let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let has_layered = (ex_style as u32 & WS_EX_LAYERED) != 0;
        if ctx.solid {
            if has_layered {
                let _ = SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style & !(WS_EX_LAYERED as isize));
            }
        } else {
            if !has_layered {
                let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style | (WS_EX_LAYERED as isize));
            }
            let _ = SetLayeredWindowAttributes(hwnd, 0, ctx.alpha, LWA_ALPHA);
        }

        if let Some(set_attr) = ctx.dwm_set_attr {
            const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
            const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
            let _ = set_attr(
                hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                (&ctx.is_dark as *const u32).cast::<std::ffi::c_void>(),
                std::mem::size_of::<u32>() as u32,
            );
            let _ = set_attr(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&ctx.corner_pref as *const u32).cast::<std::ffi::c_void>(),
                std::mem::size_of::<u32>() as u32,
            );
        }
        1
    }

    let ctx = GlassCtx {
        pid: unsafe { GetCurrentProcessId() },
        solid,
        alpha,
        is_dark: u32::from(is_dark),
        corner_pref,
        dwm_set_attr,
    };
    // SAFETY: `ctx` lives on the stack for the full synchronous duration of `EnumWindows`.
    unsafe {
        let _ = EnumWindows(Some(enum_proc), (&ctx as *const GlassCtx) as LPARAM);
    }
}

#[cfg(not(windows))]
pub fn apply_win32_window_glass(
    _opacity: f32,
    _material: &str,
    _is_dark: bool,
    _blur_strength: i32,
    _sharp_corners: bool,
) {
}

/// Returns the current Win32 thread ID so a dedicated tray message-loop thread can be
/// cleanly terminated via `post_win32_thread_quit`.
#[cfg(windows)]
pub fn current_win32_thread_id() -> u32 {
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    // SAFETY: `GetCurrentThreadId` has no preconditions and always succeeds.
    unsafe { GetCurrentThreadId() }
}

/// Posts `WM_QUIT` to a dedicated Win32 message-loop thread so `GetMessageW` exits immediately
/// and drops any Win32 tray icon / menu handles cleanly on app exit.
#[cfg(windows)]
pub fn post_win32_thread_quit(thread_id: u32) {
    if thread_id == 0 {
        return;
    }
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_QUIT};
    // SAFETY: Posting `WM_QUIT` to a valid thread ID owned by this process is safe.
    unsafe {
        let _ = PostThreadMessageW(thread_id, WM_QUIT, 0, 0);
    }
}

/// Restores and brings visible top-level windows owned by this process to the foreground
/// (used when re-opening Main Window from the system tray or single-instance IPC).
#[cfg(windows)]
pub fn bring_process_windows_to_front() {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SetForegroundWindow,
        ShowWindow, SW_RESTORE,
    };

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let target_pid = lparam as u32;
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid == target_pid && IsWindowVisible(hwnd) != 0 {
            if IsIconic(hwnd) != 0 {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
        1
    }

    // SAFETY: `pid` is passed by value in `LPARAM` and read read-only by `enum_proc`.
    unsafe {
        let pid = GetCurrentProcessId();
        let _ = EnumWindows(Some(enum_proc), pid as LPARAM);
    }
}

#[cfg(not(windows))]
pub fn bring_process_windows_to_front() {}

/// Runs a dedicated Win32 message loop for the current thread so Win32 tray icon context
/// menus (`TrackPopupMenu`) execute off the main GUI/winit thread without ever blocking UI redraws.
#[cfg(windows)]
pub fn run_win32_tray_message_loop() {
    run_win32_tray_message_loop_with_tick(|| {});
}

/// Runs the dedicated Win32 tray message loop while invoking `on_tick` periodically (250ms)
/// on the tray thread itself so HMENU labels, checkmarks, and tooltips update thread-safely.
#[cfg(windows)]
pub fn run_win32_tray_message_loop_with_tick<F: FnMut()>(mut on_tick: F) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, GetMessageW, KillTimer, SetTimer, TranslateMessage, MSG, WM_TIMER,
    };
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    // SAFETY: Thread-owned Win32 timer (250ms) wakes GetMessageW to sync tray labels/checkmarks.
    let timer_id = unsafe { SetTimer(std::ptr::null_mut(), 0, 250, None) };
    while unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) } > 0 {
        if msg.message == WM_TIMER {
            on_tick();
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    if timer_id != 0 {
        unsafe {
            KillTimer(std::ptr::null_mut(), timer_id);
        }
    }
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
