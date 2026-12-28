use jdi_core::models::{PostCompletionAction, PowerSource};
use jdi_core::traits::PlatformPower;
use jdi_core::{CoreError, Result};

#[derive(Debug, Default, Clone, Copy)]
pub struct OsPlatformPower;

impl PlatformPower for OsPlatformPower {
    fn set_eco_mode(&self, enable: bool) -> Result<()> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Threading::{
                GetCurrentProcess, SetPriorityClass, BELOW_NORMAL_PRIORITY_CLASS,
                NORMAL_PRIORITY_CLASS,
            };

            // SAFETY: `GetCurrentProcess` returns a pseudo-handle that is always valid.
            // Intentionally avoid `PROCESS_POWER_THROTTLING_EXECUTION_SPEED` (Windows 11 Efficiency
            // Mode) on the interactive desktop GUI process, because pinning `tiny-skia` software
            // rendering and the winit event loop onto throttled E-cores causes severe UI lag and
            // perceived freezes when clicking controls.
            let proc = unsafe { GetCurrentProcess() };
            let priority = if enable {
                BELOW_NORMAL_PRIORITY_CLASS
            } else {
                NORMAL_PRIORITY_CLASS
            };
            // SAFETY: `proc` is the current process pseudo-handle and `priority` is a valid Win32 constant.
            let _ = unsafe { SetPriorityClass(proc, priority) };
            Ok(())
        }
        #[cfg(target_os = "linux")]
        {
            // Avoid irreversible nice +10 lock-in for unprivileged Linux processes (RLIMIT_NICE == 0);
            // only adjust process nice when running with root privileges so reverting back to 0 succeeds.
            // SAFETY: `geteuid()` has no preconditions; `setpriority` on pid 0 adjusts current process.
            unsafe {
                if libc::geteuid() == 0 {
                    let niceness = if enable { 10 } else { 0 };
                    let _ = libc::setpriority(libc::PRIO_PROCESS, 0, niceness);
                }
            }
            Ok(())
        }
        #[cfg(target_os = "macos")]
        {
            let prio = if enable { libc::PRIO_DARWIN_BG } else { 0 };
            // SAFETY: `setpriority` with `PRIO_DARWIN_PROCESS` and pid `0` toggles Darwin background QoS.
            let _ = unsafe { libc::setpriority(libc::PRIO_DARWIN_PROCESS, 0, prio) };
            Ok(())
        }
    }

    fn set_prevent_sleep(&self, enable: bool) -> Result<()> {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Power::{
                SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED,
            };
            let flags = if enable {
                ES_CONTINUOUS | ES_SYSTEM_REQUIRED
            } else {
                ES_CONTINUOUS
            };
            // SAFETY: `SetThreadExecutionState` takes a bitmask of Win32 execution state flags.
            let _ = unsafe { SetThreadExecutionState(flags) };
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = enable;
            Ok(())
        }
    }

    fn power_source(&self) -> PowerSource {
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
            let mut status = SYSTEM_POWER_STATUS {
                ACLineStatus: 255,
                BatteryFlag: 0,
                BatteryLifePercent: 255,
                SystemStatusFlag: 0,
                BatteryLifeTime: 0,
                BatteryFullLifeTime: 0,
            };
            // SAFETY: `status` is a valid stack-allocated `SYSTEM_POWER_STATUS`.
            let ok = unsafe { GetSystemPowerStatus(&mut status) };
            if ok == 0 {
                return PowerSource::Unknown;
            }
            match status.ACLineStatus {
                1 => PowerSource::Ac,
                0 => PowerSource::Battery,
                _ => PowerSource::Unknown,
            }
        }
        #[cfg(target_os = "linux")]
        {
            if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if let Ok(kind) = std::fs::read_to_string(p.join("type")) {
                        if kind.trim().eq_ignore_ascii_case("Mains") {
                            if let Ok(online) = std::fs::read_to_string(p.join("online")) {
                                return if online.trim() == "1" {
                                    PowerSource::Ac
                                } else {
                                    PowerSource::Battery
                                };
                            }
                        }
                    }
                }
            }
            PowerSource::Unknown
        }
        #[cfg(target_os = "macos")]
        {
            if let Ok(out) = std::process::Command::new("pmset")
                .args(["-g", "batt"])
                .output()
            {
                let text = String::from_utf8_lossy(&out.stdout);
                if text.contains("AC Power") {
                    return PowerSource::Ac;
                }
                if text.contains("Battery Power") {
                    return PowerSource::Battery;
                }
            }
            PowerSource::Unknown
        }
    }

    fn is_fullscreen_app_active(&self) -> bool {
        #[cfg(windows)]
        {
            use windows_sys::Win32::UI::Shell::{
                SHQueryUserNotificationState, QUNS_BUSY, QUNS_PRESENTATION_MODE,
                QUNS_RUNNING_D3D_FULL_SCREEN,
            };
            let mut state = 0i32;
            // SAFETY: `state` is a valid pointer to `QUERY_USER_NOTIFICATION_STATE` (`i32`).
            let hr = unsafe { SHQueryUserNotificationState(&mut state) };
            hr == 0
                && matches!(
                    state,
                    QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
                )
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    fn execute_power_action(&self, action: PostCompletionAction) -> Result<()> {
        match action {
            PostCompletionAction::None => Ok(()),
            PostCompletionAction::Shutdown => {
                #[cfg(windows)]
                let status = std::process::Command::new("shutdown")
                    .args(["/s", "/t", "0"])
                    .status()?;
                #[cfg(target_os = "linux")]
                let status = std::process::Command::new("systemctl")
                    .arg("poweroff")
                    .status()?;
                #[cfg(target_os = "macos")]
                let status = std::process::Command::new("osascript")
                    .args(["-e", "tell application \"System Events\" to shut down"])
                    .status()?;

                if status.success() {
                    Ok(())
                } else {
                    Err(CoreError::Platform(format!(
                        "shutdown command exited with {status}"
                    )))
                }
            }
            PostCompletionAction::Hibernate => {
                #[cfg(windows)]
                let status = std::process::Command::new("shutdown").arg("/h").status()?;
                #[cfg(target_os = "linux")]
                let status = std::process::Command::new("systemctl")
                    .arg("hibernate")
                    .status()?;
                #[cfg(target_os = "macos")]
                let status = std::process::Command::new("pmset")
                    .arg("sleepnow")
                    .status()?;

                if status.success() {
                    Ok(())
                } else {
                    Err(CoreError::Platform(format!(
                        "hibernate command exited with {status}"
                    )))
                }
            }
        }
    }
}
