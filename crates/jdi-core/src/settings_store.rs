use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::io::AsyncWriteExt;

use crate::error::Result;
use crate::models::PortableSettings;
use crate::traits::SecretProtector;

pub struct PortableSettingsStore {
    config_path: PathBuf,
    secrets: Arc<dyn SecretProtector>,
}

impl PortableSettingsStore {
    pub fn new(config_path: PathBuf, secrets: Arc<dyn SecretProtector>) -> Self {
        Self {
            config_path,
            secrets,
        }
    }

    pub fn config_path(&self) -> &Path {
        &self.config_path
    }

    pub async fn load(&self) -> Result<PortableSettings> {
        if !tokio::fs::try_exists(&self.config_path).await? {
            return Ok(PortableSettings::default());
        }

        let raw = tokio::fs::read_to_string(&self.config_path).await?;
        if raw.trim().is_empty() {
            return Ok(PortableSettings::default());
        }

        let mut loaded: PortableSettings = serde_json::from_str(&raw)?;
        loaded.remote_web_api_key = self
            .secrets
            .unprotect(&loaded.remote_web_api_key)?
            .unwrap_or_default();
        loaded.debrid_api_key = self
            .secrets
            .unprotect(&loaded.debrid_api_key)?
            .unwrap_or_default();
        Ok(loaded)
    }

    pub async fn save(&self, settings: &PortableSettings) -> Result<()> {
        if let Some(parent) = self.config_path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent).await?;
            }
        }

        let mut sanitized = settings.clone();
        if !sanitized.remote_web_api_key.is_empty() {
            sanitized.remote_web_api_key = self.secrets.protect(&sanitized.remote_web_api_key)?;
        }
        if !sanitized.debrid_api_key.is_empty() {
            sanitized.debrid_api_key = self.secrets.protect(&sanitized.debrid_api_key)?;
        }

        let serialized = serde_json::to_string_pretty(&sanitized)?;
        let mut temp_os = self.config_path.as_os_str().to_os_string();
        temp_os.push(".tmp");
        let temp_path = PathBuf::from(temp_os);

        {
            let mut file = tokio::fs::File::create(&temp_path).await?;
            file.write_all(serialized.as_bytes()).await?;
            file.sync_all().await?;
        }

        tokio::fs::rename(&temp_path, &self.config_path).await?;
        Ok(())
    }
}
