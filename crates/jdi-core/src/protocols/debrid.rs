use std::net::IpAddr;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

use crate::models::PortableSettings;
use crate::{CoreError, Result};

pub const SUPPORTED_PROVIDERS: &[&str] = &["RealDebrid", "AllDebrid", "Premiumize", "TorBox"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebridUnrestrictResult {
    pub direct_url: String,
    pub filename: Option<String>,
    pub file_size_bytes: Option<i64>,
    pub provider_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebridAccountInfo {
    pub is_valid: bool,
    pub provider_name: String,
    pub username: Option<String>,
    pub account_type: Option<String>,
    pub message: String,
}

/// Validates that a URL uses http(s) and does not point to loopback, private, link-local,
/// or unspecified internal addresses (preventing SSRF on both Debrid input and output URLs).
pub fn is_safe_public_http_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let clean_host = host.trim_matches(['[', ']']);
    if clean_host.is_empty() {
        return false;
    }
    let lower = clean_host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower == "metadata.google.internal"
        || lower == "instance-data"
    {
        return false;
    }
    if let Ok(ip) = clean_host.parse::<IpAddr>() {
        return !is_non_public_ip(ip);
    }
    true
}

/// Returns true for addresses that are always blocked (cloud metadata / link-local / unspecified /
/// broadcast / multicast), even on local or LAN downloads.
pub fn is_blocked_always_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.octets()[0] == 0
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_always_ip(IpAddr::V4(mapped));
            }
            let segs = v6.segments();
            let is_aws_ec2_meta = segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254];
            v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] & 0xffc0) == 0xfe80 // link-local fe80::/10
                || is_aws_ec2_meta
        }
    }
}

pub fn is_non_public_ip(ip: IpAddr) -> bool {
    if is_blocked_always_ip(ip) {
        return true;
    }
    match ip {
        IpAddr::V4(v4) => {
            let oct = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || (oct[0] == 100 && (oct[1] & 0b1100_0000) == 64) // CGNAT 100.64.0.0/10
                || (oct[0] == 198 && (oct[1] & 0xfe) == 18) // Benchmarking 198.18.0.0/15
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_non_public_ip(IpAddr::V4(mapped));
            }
            v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 // unique local fc00::/7
        }
    }
}

/// Validates a URL synchronously AND resolves DNS asynchronously (3s timeout) to ensure
/// every resolved IP address is strictly public (defeating DNS-rebinding SSRF).
pub async fn is_safe_public_http_url_async(url: &Url) -> bool {
    if !is_safe_public_http_url(url.as_str()) {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let clean_host = host.trim_matches(['[', ']']);
    if clean_host.parse::<IpAddr>().is_ok() {
        return true;
    }
    let port = url.port_or_known_default().unwrap_or(80);
    let Ok(Ok(addrs)) = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        tokio::net::lookup_host((clean_host, port)),
    )
    .await
    else {
        return false;
    };
    let mut saw_any = false;
    for addr in addrs {
        saw_any = true;
        if is_non_public_ip(addr.ip()) {
            return false;
        }
    }
    saw_any
}

fn sanitize_reqwest_error(e: reqwest::Error) -> CoreError {
    let status = e.status().map(|s| s.as_u16());
    let stripped_url = e.url().cloned();
    let mut msg = e.without_url().to_string();
    if let Some(mut stripped) = stripped_url {
        stripped.set_query(None);
        stripped.set_fragment(None);
        let _ = stripped.set_password(None);
        msg = format!("{msg} ({stripped})");
    }
    CoreError::Http {
        status,
        message: msg,
    }
}

pub struct DebridService {
    settings: PortableSettings,
    client: reqwest::Client,
    base_url_override: Option<String>,
}

impl DebridService {
    pub fn new(settings: PortableSettings) -> Self {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(25))
            .user_agent("JustDownIt/1.0.5")
            .build()
            .expect("reqwest client");
        Self {
            settings,
            client,
            base_url_override: None,
        }
    }

    pub fn with_base_url_override(settings: PortableSettings, base_url: String) -> Self {
        let mut svc = Self::new(settings);
        svc.base_url_override = Some(base_url.trim_end_matches('/').to_string());
        svc
    }

    pub fn is_configured(&self) -> bool {
        self.settings.enable_debrid && !self.settings.debrid_api_key.trim().is_empty()
    }

    pub fn active_provider_name(&self) -> &str {
        let p = self.settings.debrid_provider.trim();
        if p.is_empty() {
            "RealDebrid"
        } else {
            p
        }
    }

    fn endpoint(&self, default_origin: &str, path: &str) -> String {
        let base = self
            .base_url_override
            .as_deref()
            .unwrap_or(default_origin)
            .trim_end_matches('/');
        format!("{base}{path}")
    }

    pub async fn verify_account(&self, provider: &str, api_key: &str) -> Result<DebridAccountInfo> {
        let norm = if provider.trim().is_empty() {
            "RealDebrid"
        } else {
            provider.trim()
        };
        let key = api_key.trim();
        if key.is_empty() {
            return Ok(DebridAccountInfo {
                is_valid: false,
                provider_name: norm.to_string(),
                username: None,
                account_type: None,
                message: "API key is empty.".to_string(),
            });
        }

        match norm.to_ascii_uppercase().as_str() {
            "REALDEBRID" | "REAL-DEBRID" => {
                let url = self.endpoint("https://api.real-debrid.com", "/rest/1.0/user");
                let resp = self
                    .client
                    .get(url)
                    .bearer_auth(key)
                    .send()
                    .await
                    .map_err(sanitize_reqwest_error)?;
                if !resp.status().is_success() {
                    return Ok(DebridAccountInfo {
                        is_valid: false,
                        provider_name: "RealDebrid".to_string(),
                        username: None,
                        account_type: None,
                        message: format!("HTTP {}", resp.status()),
                    });
                }
                let val: Value = resp.json().await.map_err(sanitize_reqwest_error)?;
                Ok(DebridAccountInfo {
                    is_valid: true,
                    provider_name: "RealDebrid".to_string(),
                    username: val
                        .get("username")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    account_type: val
                        .get("type")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    message: "Connected".to_string(),
                })
            }
            "ALLDEBRID" | "ALL-DEBRID" => {
                let url = self.endpoint("https://api.alldebrid.com", "/v4/user?agent=JustDownIt");
                let resp = self
                    .client
                    .get(url)
                    .bearer_auth(key)
                    .send()
                    .await
                    .map_err(sanitize_reqwest_error)?;
                if !resp.status().is_success() {
                    return Ok(DebridAccountInfo {
                        is_valid: false,
                        provider_name: "AllDebrid".to_string(),
                        username: None,
                        account_type: None,
                        message: format!("HTTP {}", resp.status()),
                    });
                }
                let val: Value = resp.json().await.map_err(sanitize_reqwest_error)?;
                let ok = val.get("status").and_then(Value::as_str) == Some("success");
                let user = val.get("data").and_then(|d| d.get("user"));
                Ok(DebridAccountInfo {
                    is_valid: ok,
                    provider_name: "AllDebrid".to_string(),
                    username: user
                        .and_then(|u| u.get("username"))
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    account_type: user
                        .and_then(|u| u.get("isPremium"))
                        .and_then(Value::as_bool)
                        .map(|p| if p { "premium" } else { "free" }.to_string()),
                    message: if ok {
                        "Connected".to_string()
                    } else {
                        "Authentication failed".to_string()
                    },
                })
            }
            "PREMIUMIZE" => {
                let url = self.endpoint("https://www.premiumize.me", "/api/account/info");
                let resp = self
                    .client
                    .get(url)
                    .query(&[("apikey", key)])
                    .send()
                    .await
                    .map_err(sanitize_reqwest_error)?;
                if !resp.status().is_success() {
                    return Ok(DebridAccountInfo {
                        is_valid: false,
                        provider_name: "Premiumize".to_string(),
                        username: None,
                        account_type: None,
                        message: format!("HTTP {}", resp.status()),
                    });
                }
                let val: Value = resp.json().await.map_err(sanitize_reqwest_error)?;
                let ok = val.get("status").and_then(Value::as_str) == Some("success");
                Ok(DebridAccountInfo {
                    is_valid: ok,
                    provider_name: "Premiumize".to_string(),
                    username: val
                        .get("customer_id")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    account_type: Some("premium".to_string()),
                    message: if ok {
                        "Connected".to_string()
                    } else {
                        "Authentication failed".to_string()
                    },
                })
            }
            "TORBOX" => {
                let url = self.endpoint("https://api.torbox.app", "/v1/api/user/me");
                let resp = self
                    .client
                    .get(url)
                    .bearer_auth(key)
                    .send()
                    .await
                    .map_err(sanitize_reqwest_error)?;
                if !resp.status().is_success() {
                    return Ok(DebridAccountInfo {
                        is_valid: false,
                        provider_name: "TorBox".to_string(),
                        username: None,
                        account_type: None,
                        message: format!("HTTP {}", resp.status()),
                    });
                }
                let val: Value = resp.json().await.map_err(sanitize_reqwest_error)?;
                let ok = val.get("success").and_then(Value::as_bool) == Some(true);
                let data = val.get("data");
                Ok(DebridAccountInfo {
                    is_valid: ok,
                    provider_name: "TorBox".to_string(),
                    username: data
                        .and_then(|d| d.get("email"))
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    account_type: data
                        .and_then(|d| d.get("plan"))
                        .and_then(Value::as_i64)
                        .map(|p| format!("plan-{p}")),
                    message: if ok {
                        "Connected".to_string()
                    } else {
                        "Authentication failed".to_string()
                    },
                })
            }
            _ => Ok(DebridAccountInfo {
                is_valid: false,
                provider_name: norm.to_string(),
                username: None,
                account_type: None,
                message: format!("Unsupported Debrid provider '{norm}'"),
            }),
        }
    }

    pub async fn unrestrict_link(&self, raw_url: &str) -> Result<Option<DebridUnrestrictResult>> {
        if !self.is_configured() || !is_safe_public_http_url(raw_url) {
            return Ok(None);
        }
        let parsed = Url::parse(raw_url.trim())
            .map_err(|e| CoreError::InvalidArgument(format!("invalid URL: {e}")))?;

        let key = self.settings.debrid_api_key.trim();
        let provider = self.active_provider_name();

        let result = match provider.to_ascii_uppercase().as_str() {
            "REALDEBRID" | "REAL-DEBRID" => {
                let url = self.endpoint("https://api.real-debrid.com", "/rest/1.0/unrestrict/link");
                let resp = self
                    .client
                    .post(url)
                    .bearer_auth(key)
                    .form(&[("link", parsed.as_str())])
                    .send()
                    .await
                    .map_err(sanitize_reqwest_error)?;
                if !resp.status().is_success() {
                    return Ok(None);
                }
                let val: Value = resp.json().await.map_err(sanitize_reqwest_error)?;
                let Some(direct) = val.get("download").and_then(Value::as_str) else {
                    return Ok(None);
                };
                Some(DebridUnrestrictResult {
                    direct_url: direct.to_string(),
                    filename: val
                        .get("filename")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    file_size_bytes: val.get("filesize").and_then(Value::as_i64),
                    provider_name: "RealDebrid".to_string(),
                })
            }
            "ALLDEBRID" | "ALL-DEBRID" => {
                let url = self.endpoint("https://api.alldebrid.com", "/v4/link/unlock");
                let resp = self
                    .client
                    .get(url)
                    .bearer_auth(key)
                    .query(&[("agent", "JustDownIt"), ("link", parsed.as_str())])
                    .send()
                    .await
                    .map_err(sanitize_reqwest_error)?;
                if !resp.status().is_success() {
                    return Ok(None);
                }
                let val: Value = resp.json().await.map_err(sanitize_reqwest_error)?;
                let data = val.get("data");
                let Some(direct) = data.and_then(|d| d.get("link")).and_then(Value::as_str) else {
                    return Ok(None);
                };
                Some(DebridUnrestrictResult {
                    direct_url: direct.to_string(),
                    filename: data
                        .and_then(|d| d.get("filename"))
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    file_size_bytes: data.and_then(|d| d.get("filesize")).and_then(Value::as_i64),
                    provider_name: "AllDebrid".to_string(),
                })
            }
            "PREMIUMIZE" => {
                let url = self.endpoint("https://www.premiumize.me", "/api/transfer/directdl");
                let resp = self
                    .client
                    .post(url)
                    .form(&[("apikey", key), ("src", parsed.as_str())])
                    .send()
                    .await
                    .map_err(sanitize_reqwest_error)?;
                if !resp.status().is_success() {
                    return Ok(None);
                }
                let val: Value = resp.json().await.map_err(sanitize_reqwest_error)?;
                let Some(direct) = val.get("location").and_then(Value::as_str) else {
                    return Ok(None);
                };
                Some(DebridUnrestrictResult {
                    direct_url: direct.to_string(),
                    filename: val
                        .get("filename")
                        .and_then(Value::as_str)
                        .map(ToOwned::to_owned),
                    file_size_bytes: val.get("filesize").and_then(Value::as_i64),
                    provider_name: "Premiumize".to_string(),
                })
            }
            "TORBOX" => {
                let url =
                    self.endpoint("https://api.torbox.app", "/v1/api/webdl/createwebdownload");
                let resp = self
                    .client
                    .post(url)
                    .bearer_auth(key)
                    .form(&[("link", parsed.as_str())])
                    .send()
                    .await
                    .map_err(sanitize_reqwest_error)?;
                if !resp.status().is_success() {
                    return Ok(None);
                }
                let val: Value = resp.json().await.map_err(sanitize_reqwest_error)?;
                let Some(direct) = val
                    .get("data")
                    .and_then(|d| d.get("download_url"))
                    .and_then(Value::as_str)
                else {
                    return Ok(None);
                };
                Some(DebridUnrestrictResult {
                    direct_url: direct.to_string(),
                    filename: None,
                    file_size_bytes: None,
                    provider_name: "TorBox".to_string(),
                })
            }
            _ => None,
        };

        // Guard against malicious/compromised providers redirecting to internal/non-HTTP URLs.
        match result {
            Some(res) if is_safe_public_http_url(&res.direct_url) => Ok(Some(res)),
            Some(_) => Err(CoreError::Security(
                "Debrid provider returned non-public or non-HTTP direct URL".into(),
            )),
            None => Ok(None),
        }
    }
}
