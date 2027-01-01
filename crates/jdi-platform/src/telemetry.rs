//! Cross-platform hardware specification discovery & live per-process Task Manager telemetry
//! for Windows, Linux, and macOS (zero external crate dependencies).

use std::sync::OnceLock;
use std::time::Instant;

/// Static hardware & runtime specification of the host machine (collected once and cached).
#[derive(Debug, Clone)]
pub struct SystemHardwareInfo {
    pub os_name: String,
    pub os_version: String,
    pub arch: String,
    pub cpu_model: String,
    pub logical_cores: usize,
    pub cpu_mhz: Option<u32>,
    pub total_ram_bytes: u64,
    pub gpu_name: String,
    pub pid: u32,
}

impl SystemHardwareInfo {
    /// Collects host hardware specifications once and caches the result for instant reuse.
    pub fn collect() -> Self {
        static CACHED: OnceLock<SystemHardwareInfo> = OnceLock::new();
        CACHED.get_or_init(collect_hardware_uncached).clone()
    }
}

/// Real-time resource utilization snapshot of JustDownIt V2 and host totals.
#[derive(Debug, Clone, Default)]
pub struct AppResourceSnapshot {
    pub app_cpu_pct: f32,
    pub system_cpu_pct: f32,
    pub app_ram_bytes: u64,
    pub app_commit_bytes: u64,
    pub system_ram_used_bytes: u64,
    pub system_ram_total_bytes: u64,
    pub disk_read_bps: f64,
    pub disk_write_bps: f64,
    pub handle_count: u32,
    pub thread_count: u32,
    pub uptime_secs: u64,
}

/// Stateful per-process telemetry sampler computing smooth CPU % and Disk I/O byte-rate deltas.
#[derive(Debug)]
pub struct AppTelemetrySampler {
    started_at: Instant,
    last_sample_at: Option<Instant>,
    last_app_cpu_ns: u64,
    last_sys_busy_ticks: u64,
    last_sys_total_ticks: u64,
    last_disk_read_bytes: u64,
    last_disk_write_bytes: u64,
    logical_cores: usize,
}

impl Default for AppTelemetrySampler {
    fn default() -> Self {
        Self::new()
    }
}

impl AppTelemetrySampler {
    pub fn new() -> Self {
        let cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
            .max(1);
        Self {
            started_at: Instant::now(),
            last_sample_at: None,
            last_app_cpu_ns: 0,
            last_sys_busy_ticks: 0,
            last_sys_total_ticks: 0,
            last_disk_read_bytes: 0,
            last_disk_write_bytes: 0,
            logical_cores: cores,
        }
    }

    /// Captures a fresh resource snapshot for the current process and host system.
    /// Designed to be called periodically (~1s) off the GUI thread.
    pub fn sample(&mut self) -> AppResourceSnapshot {
        let now = Instant::now();
        let raw = sample_platform_raw();

        let (app_cpu_pct, system_cpu_pct, disk_read_bps, disk_write_bps) = if let Some(prev_at) =
            self.last_sample_at
        {
            let dt_secs = now
                .saturating_duration_since(prev_at)
                .as_secs_f64()
                .max(0.05);
            let delta_app_ns = raw.app_cpu_ns.saturating_sub(self.last_app_cpu_ns);
            let denom_ns = dt_secs * 1_000_000_000.0 * (self.logical_cores as f64);
            let app_pct = if denom_ns > 0.0 {
                ((delta_app_ns as f64 / denom_ns) * 100.0).clamp(0.0, 100.0) as f32
            } else {
                0.0
            };

            let delta_sys_total = raw
                .sys_total_ticks
                .saturating_sub(self.last_sys_total_ticks);
            let delta_sys_busy = raw.sys_busy_ticks.saturating_sub(self.last_sys_busy_ticks);
            let sys_pct = if delta_sys_total > 0 {
                ((delta_sys_busy as f64 / delta_sys_total as f64) * 100.0).clamp(0.0, 100.0) as f32
            } else {
                0.0
            };

            let d_read = raw
                .disk_read_bytes
                .saturating_sub(self.last_disk_read_bytes) as f64
                / dt_secs;
            let d_write = raw
                .disk_write_bytes
                .saturating_sub(self.last_disk_write_bytes) as f64
                / dt_secs;

            (app_pct, sys_pct, d_read.max(0.0), d_write.max(0.0))
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };

        self.last_sample_at = Some(now);
        self.last_app_cpu_ns = raw.app_cpu_ns;
        self.last_sys_busy_ticks = raw.sys_busy_ticks;
        self.last_sys_total_ticks = raw.sys_total_ticks;
        self.last_disk_read_bytes = raw.disk_read_bytes;
        self.last_disk_write_bytes = raw.disk_write_bytes;

        AppResourceSnapshot {
            app_cpu_pct,
            system_cpu_pct,
            app_ram_bytes: raw.app_ram_bytes,
            app_commit_bytes: raw.app_commit_bytes,
            system_ram_used_bytes: raw.system_ram_used_bytes,
            system_ram_total_bytes: raw.system_ram_total_bytes,
            disk_read_bps,
            disk_write_bps,
            handle_count: raw.handle_count,
            thread_count: raw.thread_count,
            uptime_secs: self.started_at.elapsed().as_secs(),
        }
    }
}

#[derive(Debug, Default)]
struct RawPlatformCounters {
    app_cpu_ns: u64,
    sys_busy_ticks: u64,
    sys_total_ticks: u64,
    app_ram_bytes: u64,
    app_commit_bytes: u64,
    system_ram_used_bytes: u64,
    system_ram_total_bytes: u64,
    disk_read_bytes: u64,
    disk_write_bytes: u64,
    handle_count: u32,
    thread_count: u32,
}

// ============================= WINDOWS IMPLEMENTATION =============================

#[cfg(windows)]
fn collect_hardware_uncached() -> SystemHardwareInfo {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};

    let logical_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let (os_name, os_version) = read_windows_os_info();
    let cpu_model = read_hklm_string(
        r"HARDWARE\DESCRIPTION\System\CentralProcessor\0",
        "ProcessorNameString",
    )
    .map(|s| s.trim().to_string())
    .filter(|s| !s.is_empty())
    .unwrap_or_else(|| format!("x86_64 CPU ({logical_cores} threads)"));
    let cpu_mhz = read_hklm_dword(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "~MHz");

    let gpu_name = read_windows_gpu_name();

    let mut total_ram_bytes = 0u64;
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
        total_ram_bytes = mem.ullTotalPhys;
    }

    SystemHardwareInfo {
        os_name,
        os_version,
        arch: std::env::consts::ARCH.to_string(),
        cpu_model,
        logical_cores,
        cpu_mhz,
        total_ram_bytes,
        gpu_name,
        pid: std::process::id(),
    }
}

#[cfg(windows)]
fn read_windows_os_info() -> (String, String) {
    let subkey = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let raw_product =
        read_hklm_string(subkey, "ProductName").unwrap_or_else(|| "Windows".to_string());
    let build_str = read_hklm_string(subkey, "CurrentBuildNumber")
        .or_else(|| read_hklm_string(subkey, "CurrentBuild"))
        .unwrap_or_default();
    let build_num: u32 = build_str.trim().parse().unwrap_or(0);
    let display_ver = read_hklm_string(subkey, "DisplayVersion")
        .or_else(|| read_hklm_string(subkey, "ReleaseId"))
        .unwrap_or_default();
    let ubr = read_hklm_dword(subkey, "UBR");

    // Windows 11 keeps "Windows 10 ..." in ProductName registry value; normalize when build >= 22000.
    let os_name = if build_num >= 22000 && raw_product.contains("Windows 10") {
        raw_product.replace("Windows 10", "Windows 11")
    } else {
        raw_product
    };

    let os_version = match (display_ver.trim().is_empty(), build_num > 0, ubr) {
        (false, true, Some(u)) => format!("{display_ver} (Build {build_num}.{u})"),
        (false, true, None) => format!("{display_ver} (Build {build_num})"),
        (true, true, Some(u)) => format!("Build {build_num}.{u}"),
        (true, true, None) => format!("Build {build_num}"),
        (false, false, _) => display_ver,
        (true, false, _) => "NT".to_string(),
    };

    (os_name, os_version)
}

#[cfg(windows)]
fn read_windows_gpu_name() -> String {
    let base = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let mut fallback: Option<String> = None;
    for idx in 0..4 {
        let sub = format!("{base}\\{idx:04}");
        if let Some(desc) = read_hklm_string(&sub, "DriverDesc")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            let lower = desc.to_ascii_lowercase();
            if !lower.contains("basic display") && !lower.contains("basic render") {
                return desc;
            }
            if fallback.is_none() {
                fallback = Some(desc);
            }
        }
    }
    fallback.unwrap_or_else(|| "Integrated / Standard Display Adapter".to_string())
}

#[cfg(windows)]
fn read_hklm_string(subkey: &str, value_name: &str) -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ,
        REG_EXPAND_SZ, REG_SZ,
    };

    let sub_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let val_w: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut hkey: HKEY = std::ptr::null_mut();
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) }
        != ERROR_SUCCESS
    {
        return None;
    }

    let mut reg_type = 0u32;
    let mut byte_len = 0u32;
    let q1 = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            std::ptr::null_mut(),
            &mut byte_len,
        )
    };
    if q1 != ERROR_SUCCESS || byte_len == 0 || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) {
        unsafe {
            RegCloseKey(hkey);
        }
        return None;
    }

    let u16_len = (byte_len as usize).div_ceil(2);
    let mut buf = vec![0u16; u16_len];
    let q2 = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            std::ptr::null_mut(),
            &mut reg_type,
            buf.as_mut_ptr().cast::<u8>(),
            &mut byte_len,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    if q2 != ERROR_SUCCESS {
        return None;
    }
    while buf.last() == Some(&0) {
        buf.pop();
    }
    Some(String::from_utf16_lossy(&buf))
}

#[cfg(windows)]
fn read_hklm_dword(subkey: &str, value_name: &str) -> Option<u32> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD,
    };

    let sub_w: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
    let val_w: Vec<u16> = value_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut hkey: HKEY = std::ptr::null_mut();
    if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub_w.as_ptr(), 0, KEY_READ, &mut hkey) }
        != ERROR_SUCCESS
    {
        return None;
    }

    let mut data: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    let mut reg_type = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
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
        Some(data)
    } else {
        None
    }
}

#[cfg(windows)]
fn filetime_to_u64(ft: windows_sys::Win32::Foundation::FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

#[cfg(windows)]
fn sample_platform_raw() -> RawPlatformCounters {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::ProcessStatus::{
        K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessHandleCount, GetProcessIoCounters, GetProcessTimes,
        GetSystemTimes, IO_COUNTERS,
    };

    let mut out = RawPlatformCounters::default();
    let hproc = unsafe { GetCurrentProcess() };

    // 1. Current process CPU time (100ns units -> ns)
    let mut creation: FILETIME = unsafe { std::mem::zeroed() };
    let mut exit_t: FILETIME = unsafe { std::mem::zeroed() };
    let mut kernel_t: FILETIME = unsafe { std::mem::zeroed() };
    let mut user_t: FILETIME = unsafe { std::mem::zeroed() };
    if unsafe {
        GetProcessTimes(
            hproc,
            &mut creation,
            &mut exit_t,
            &mut kernel_t,
            &mut user_t,
        )
    } != 0
    {
        let total_100ns = filetime_to_u64(kernel_t).saturating_add(filetime_to_u64(user_t));
        out.app_cpu_ns = total_100ns.saturating_mul(100);
    }

    // 2. System CPU time (kernel includes idle on Windows)
    let mut sys_idle: FILETIME = unsafe { std::mem::zeroed() };
    let mut sys_kernel: FILETIME = unsafe { std::mem::zeroed() };
    let mut sys_user: FILETIME = unsafe { std::mem::zeroed() };
    if unsafe { GetSystemTimes(&mut sys_idle, &mut sys_kernel, &mut sys_user) } != 0 {
        let idle = filetime_to_u64(sys_idle);
        let kernel = filetime_to_u64(sys_kernel);
        let user = filetime_to_u64(sys_user);
        let total = kernel.saturating_add(user);
        out.sys_total_ticks = total;
        out.sys_busy_ticks = total.saturating_sub(idle);
    }

    // 3. Process RAM (Working Set + Commit)
    let mut pmc: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    if unsafe { K32GetProcessMemoryInfo(hproc, &mut pmc, pmc.cb) } != 0 {
        out.app_ram_bytes = pmc.WorkingSetSize as u64;
        out.app_commit_bytes = pmc.PagefileUsage as u64;
    }

    // 4. System RAM
    let mut mem: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    mem.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    if unsafe { GlobalMemoryStatusEx(&mut mem) } != 0 {
        out.system_ram_total_bytes = mem.ullTotalPhys;
        out.system_ram_used_bytes = mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys);
    }

    // 5. Process Disk I/O counters
    let mut io: IO_COUNTERS = unsafe { std::mem::zeroed() };
    if unsafe { GetProcessIoCounters(hproc, &mut io) } != 0 {
        out.disk_read_bytes = io.ReadTransferCount;
        out.disk_write_bytes = io.WriteTransferCount;
    }

    // 6. Open OS handles
    let mut handles: u32 = 0;
    if unsafe { GetProcessHandleCount(hproc, &mut handles) } != 0 {
        out.handle_count = handles;
    }

    out
}

// ============================= LINUX IMPLEMENTATION =============================

#[cfg(target_os = "linux")]
fn collect_hardware_uncached() -> SystemHardwareInfo {
    let logical_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);

    let os_name = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|raw| {
            raw.lines().find_map(|l| {
                l.strip_prefix("PRETTY_NAME=")
                    .map(|v| v.trim().trim_matches('"').to_string())
            })
        })
        .unwrap_or_else(|| "Linux".to_string());

    let os_version = std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| format!("Kernel {}", s.trim()))
        .unwrap_or_else(|_| "Linux".to_string());

    let (cpu_model, cpu_mhz) = parse_linux_cpuinfo();
    let (total_ram_bytes, _) = parse_linux_meminfo();
    let gpu_name = detect_linux_gpu_name();

    SystemHardwareInfo {
        os_name,
        os_version,
        arch: std::env::consts::ARCH.to_string(),
        cpu_model,
        logical_cores,
        cpu_mhz,
        total_ram_bytes,
        gpu_name,
        pid: std::process::id(),
    }
}

#[cfg(target_os = "linux")]
fn parse_linux_cpuinfo() -> (String, Option<u32>) {
    let raw = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let mut model = None;
    let mut mhz = None;
    for line in raw.lines() {
        if model.is_none() && line.starts_with("model name") {
            if let Some((_, val)) = line.split_once(':') {
                let v = val.trim();
                if !v.is_empty() {
                    model = Some(v.to_string());
                }
            }
        } else if mhz.is_none() && line.starts_with("cpu MHz") {
            if let Some((_, val)) = line.split_once(':') {
                if let Ok(f) = val.trim().parse::<f64>() {
                    mhz = Some(f.round() as u32);
                }
            }
        }
        if model.is_some() && mhz.is_some() {
            break;
        }
    }
    (
        model.unwrap_or_else(|| format!("Linux CPU ({})", std::env::consts::ARCH)),
        mhz,
    )
}

#[cfg(target_os = "linux")]
fn parse_linux_meminfo() -> (u64, u64) {
    let raw = std::fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let mut total_kb = 0u64;
    let mut avail_kb = 0u64;
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            avail_kb = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
        }
    }
    let total = total_kb.saturating_mul(1024);
    let avail = avail_kb.saturating_mul(1024);
    (total, total.saturating_sub(avail))
}

#[cfg(target_os = "linux")]
fn detect_linux_gpu_name() -> String {
    if let Ok(entries) = std::fs::read_dir("/sys/class/drm") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("card") && !name.contains('-') {
                let uevent_path = entry.path().join("device").join("uevent");
                if let Ok(raw) = std::fs::read_to_string(uevent_path) {
                    if let Some(drv) = raw
                        .lines()
                        .find_map(|l| l.strip_prefix("DRIVER=").map(str::trim))
                        .filter(|s| !s.is_empty())
                    {
                        return format!("DRM GPU ({drv})");
                    }
                }
            }
        }
    }
    "Integrated / Generic Linux GPU".to_string()
}

#[cfg(target_os = "linux")]
fn sample_platform_raw() -> RawPlatformCounters {
    let mut out = RawPlatformCounters::default();

    // 1. App CPU ticks & thread count from /proc/self/stat
    let ticks_per_sec = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
    if let Ok(stat) = std::fs::read_to_string("/proc/self/stat") {
        if let Some(rparen) = stat.rfind(')') {
            let fields: Vec<&str> = stat[rparen + 1..].split_whitespace().collect();
            // After comm: field[0]=state (3rd field), utime is 14th -> index 11, stime -> 12, num_threads -> 17
            let utime = fields
                .get(11)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let stime = fields
                .get(12)
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let threads = fields
                .get(17)
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            out.app_cpu_ns =
                utime.saturating_add(stime).saturating_mul(1_000_000_000) / ticks_per_sec;
            out.thread_count = threads;
        }
    }

    // 2. System CPU ticks from /proc/stat
    if let Ok(proc_stat) = std::fs::read_to_string("/proc/stat") {
        if let Some(cpu_line) = proc_stat.lines().find(|l| l.starts_with("cpu ")) {
            let vals: Vec<u64> = cpu_line
                .split_whitespace()
                .skip(1)
                .filter_map(|s| s.parse::<u64>().ok())
                .collect();
            let total: u64 = vals.iter().copied().sum();
            let idle = vals.get(3).copied().unwrap_or(0) + vals.get(4).copied().unwrap_or(0);
            out.sys_total_ticks = total;
            out.sys_busy_ticks = total.saturating_sub(idle);
        }
    }

    // 3. Process RAM from /proc/self/status
    if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                if let Some(kb) = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    out.app_ram_bytes = kb.saturating_mul(1024);
                }
            } else if let Some(rest) = line.strip_prefix("VmSize:") {
                if let Some(kb) = rest
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    out.app_commit_bytes = kb.saturating_mul(1024);
                }
            }
        }
    }

    // 4. System RAM
    let (sys_total, sys_used) = parse_linux_meminfo();
    out.system_ram_total_bytes = sys_total;
    out.system_ram_used_bytes = sys_used;

    // 5. Process Disk I/O from /proc/self/io
    if let Ok(io_txt) = std::fs::read_to_string("/proc/self/io") {
        for line in io_txt.lines() {
            if let Some(rest) = line.strip_prefix("read_bytes:") {
                out.disk_read_bytes = rest.trim().parse().unwrap_or(0);
            } else if let Some(rest) = line.strip_prefix("write_bytes:") {
                out.disk_write_bytes = rest.trim().parse().unwrap_or(0);
            }
        }
    }

    // 6. Open file descriptors
    if let Ok(rd) = std::fs::read_dir("/proc/self/fd") {
        out.handle_count = rd.count() as u32;
    }

    out
}

// ============================= MACOS IMPLEMENTATION =============================

#[cfg(target_os = "macos")]
fn sysctl_string(name: &str) -> Option<String> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut size: libc::size_t = 0;
    let rc1 = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc1 != 0 || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size];
    let rc2 = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            buf.as_mut_ptr().cast::<libc::c_void>(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc2 != 0 {
        return None;
    }
    while buf.last() == Some(&0) {
        buf.pop();
    }
    String::from_utf8(buf).ok()
}

#[cfg(target_os = "macos")]
fn sysctl_u64(name: &str) -> Option<u64> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut val: u64 = 0;
    let mut size = std::mem::size_of::<u64>() as libc::size_t;
    let rc = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            (&mut val as *mut u64).cast::<libc::c_void>(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 {
        Some(val)
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn collect_hardware_uncached() -> SystemHardwareInfo {
    let logical_cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let os_version = sysctl_string("kern.osproductversion").unwrap_or_else(|| "macOS".to_string());
    let cpu_model = sysctl_string("machdep.cpu.brand_string")
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("Apple Silicon / macOS CPU ({})", std::env::consts::ARCH));
    let total_ram_bytes = sysctl_u64("hw.memsize").unwrap_or(0);
    let cpu_mhz = sysctl_u64("hw.cpufrequency").map(|hz| (hz / 1_000_000) as u32);

    SystemHardwareInfo {
        os_name: "macOS".to_string(),
        os_version,
        arch: std::env::consts::ARCH.to_string(),
        cpu_model,
        logical_cores,
        cpu_mhz,
        total_ram_bytes,
        gpu_name: "Apple Metal GPU".to_string(),
        pid: std::process::id(),
    }
}

#[cfg(target_os = "macos")]
fn sample_platform_raw() -> RawPlatformCounters {
    let mut out = RawPlatformCounters::default();

    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) } == 0 {
        let user_ns = (ru.ru_utime.tv_sec as u64)
            .saturating_mul(1_000_000_000)
            .saturating_add((ru.ru_utime.tv_usec as u64).saturating_mul(1_000));
        let sys_ns = (ru.ru_stime.tv_sec as u64)
            .saturating_mul(1_000_000_000)
            .saturating_add((ru.ru_stime.tv_usec as u64).saturating_mul(1_000));
        out.app_cpu_ns = user_ns.saturating_add(sys_ns);
        // On macOS, ru_maxrss is in bytes (fallback if `ps` unavailable)
        out.app_ram_bytes = ru.ru_maxrss.max(0) as u64;
    }

    out.system_ram_total_bytes = sysctl_u64("hw.memsize").unwrap_or(0);

    // Live RSS (KB) & thread count via standard macOS `ps` (runs off-thread in spawn_blocking)
    let pid = std::process::id().to_string();
    if let Ok(output) = std::process::Command::new("ps")
        .args(["-o", "rss=,vsz=", "-p", &pid])
        .output()
    {
        if output.status.success() {
            let txt = String::from_utf8_lossy(&output.stdout);
            let mut parts = txt.split_whitespace();
            if let Some(rss_kb) = parts.next().and_then(|s| s.parse::<u64>().ok()) {
                out.app_ram_bytes = rss_kb.saturating_mul(1024);
            }
            if let Some(vsz_kb) = parts.next().and_then(|s| s.parse::<u64>().ok()) {
                out.app_commit_bytes = vsz_kb.saturating_mul(1024);
            }
        }
    }

    out
}

// ============================= GENERIC FALLBACK =============================

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn collect_hardware_uncached() -> SystemHardwareInfo {
    SystemHardwareInfo {
        os_name: std::env::consts::OS.to_string(),
        os_version: "Unknown".to_string(),
        arch: std::env::consts::ARCH.to_string(),
        cpu_model: format!("CPU ({})", std::env::consts::ARCH),
        logical_cores: std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1),
        cpu_mhz: None,
        total_ram_bytes: 0,
        gpu_name: "Generic GPU".to_string(),
        pid: std::process::id(),
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn sample_platform_raw() -> RawPlatformCounters {
    RawPlatformCounters::default()
}
