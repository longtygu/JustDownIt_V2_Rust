use std::sync::Arc;

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{CoreError, Result};

const UNIT_BYTES: usize = 4096;

pub struct OwnedBackpressurePermit {
    _permit: OwnedSemaphorePermit,
}

pub struct DiskBackpressureController {
    semaphore: Arc<Semaphore>,
    max_units: u32,
    max_ram_mb: usize,
}

impl DiskBackpressureController {
    pub fn new(max_ram_mb: usize) -> Self {
        let clamped_mb = max_ram_mb.clamp(16, 1024);
        let max_bytes = clamped_mb * 1024 * 1024;
        let max_units = (max_bytes / UNIT_BYTES) as u32;
        Self {
            semaphore: Arc::new(Semaphore::new(max_units as usize)),
            max_units,
            max_ram_mb: clamped_mb,
        }
    }

    pub fn max_ram_mb(&self) -> usize {
        self.max_ram_mb
    }

    pub async fn acquire(&self, bytes: usize) -> Result<OwnedBackpressurePermit> {
        let units = bytes.div_ceil(UNIT_BYTES).max(1) as u32;
        let clamped = units.min(self.max_units);
        let permit = Arc::clone(&self.semaphore)
            .acquire_many_owned(clamped)
            .await
            .map_err(|_| CoreError::Canceled)?;
        Ok(OwnedBackpressurePermit { _permit: permit })
    }
}
