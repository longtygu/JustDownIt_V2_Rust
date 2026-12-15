use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::error::Result;
use crate::models::PortableSettings;
use crate::traits::SecretProtector;

fn is_sensitive_header_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "authorization" | "proxy-authorization" | "cookie" | "set-cookie" | "x-api-key"
    )
}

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

        for rule in &mut loaded.site_rules {
            if let Some(proxy) = &mut rule.proxy {
                if let Some(pw) = proxy.password.take() {
                    proxy.password = self.secrets.unprotect(&pw)?;
                }
            }
            if let Some(headers) = &mut rule.custom_headers {
                for (k, v) in headers.iter_mut() {
                    if is_sensitive_header_name(k) || self.secrets.is_protected(v) {
                        *v = self.secrets.unprotect(v)?.unwrap_or_default();
                    }
                }
            }
        }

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
        for rule in &mut sanitized.site_rules {
            if let Some(proxy) = &mut rule.proxy {
                if let Some(pw) = &proxy.password {
                    if !pw.is_empty() {
                        proxy.password = Some(self.secrets.protect(pw)?);
                    }
                }
            }
            if let Some(headers) = &mut rule.custom_headers {
                for (k, v) in headers.iter_mut() {
                    if !v.is_empty() && is_sensitive_header_name(k) {
                        *v = self.secrets.protect(v)?;
                    }
                }
            }
        }

        let serialized = serde_json::to_string_pretty(&sanitized)?;
        let mut temp_os = self.config_path.as_os_str().to_os_string();
        temp_os.push(format!(".{}.tmp", Uuid::new_v4().simple()));
        let temp_path = PathBuf::from(temp_os);

        let write_res: Result<()> = async {
            let mut opts = tokio::fs::OpenOptions::new();
            opts.create_new(true).write(true);
            #[cfg(unix)]
            {
                opts.mode(0o600);
            }
            let mut file = opts.open(&temp_path).await?;
            file.write_all(serialized.as_bytes()).await?;
            file.sync_all().await?;
            Ok(())
        }
        .await;

        if let Err(e) = write_res {
            let _ = tokio::fs::remove_file(&temp_path).await;
            return Err(e);
        }

        if let Err(e) = tokio::fs::rename(&temp_path, &self.config_path).await {
            let _ = tokio::fs::remove_file(&temp_path).await;
            return Err(e.into());
        }
        Ok(())
    }
}
