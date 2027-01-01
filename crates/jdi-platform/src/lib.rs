//! Cross-platform OS abstraction layer (Windows, Linux, macOS).
//! All `unsafe` OS FFI calls in JustDownIt V2 are strictly isolated in this crate.

pub mod browser_installer;
pub mod fs;
pub mod ipc;
pub mod os_integration;
pub mod paths;
pub mod power;
pub mod secrets;
pub mod telemetry;

use std::path::PathBuf;
use std::sync::Arc;

use jdi_core::traits::{PlatformFs, PlatformPower, PlatformServices, SecretProtector};

pub struct OsPlatformServices {
    secrets: Arc<dyn SecretProtector>,
    fs: Arc<dyn PlatformFs>,
    power: Arc<dyn PlatformPower>,
}

impl OsPlatformServices {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            secrets: Arc::new(secrets::OsSecretProtector::new(data_dir)),
            fs: Arc::new(fs::OsPlatformFs),
            power: Arc::new(power::OsPlatformPower),
        }
    }
}

impl PlatformServices for OsPlatformServices {
    fn secrets(&self) -> Arc<dyn SecretProtector> {
        Arc::clone(&self.secrets)
    }

    fn fs(&self) -> Arc<dyn PlatformFs> {
        Arc::clone(&self.fs)
    }

    fn power(&self) -> Arc<dyn PlatformPower> {
        Arc::clone(&self.power)
    }
}
