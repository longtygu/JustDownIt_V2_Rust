use std::path::PathBuf;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use jdi_core::traits::SecretProtector;
use jdi_core::{CoreError, Result};
use parking_lot::Mutex;
use rand::RngCore;

const DPAPI_V1_PREFIX: &str = "dpapi:v1:";
const SECRET_V2_PREFIX: &str = "secret:v2:";
#[cfg(windows)]
const DPAPI_ENTROPY: &[u8] = b"JustDownIt.DPAPI.v1";

pub struct OsSecretProtector {
    data_dir: PathBuf,
    key_lock: Mutex<()>,
}

impl OsSecretProtector {
    pub fn new(data_dir: PathBuf) -> Self {
        Self {
            data_dir,
            key_lock: Mutex::new(()),
        }
    }

    fn load_or_create_v2_key(&self) -> Result<[u8; 32]> {
        let _guard = self.key_lock.lock();
        let key_path = self.data_dir.join(".jdi_master.key");

        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if let Ok(entry) = keyring::Entry::new("JustDownItV2", "master-key-v2") {
            match entry.get_password() {
                Ok(encoded) => {
                    let bytes = BASE64.decode(encoded.trim()).map_err(|e| {
                        CoreError::Security(format!("invalid keyring master key encoding: {e}"))
                    })?;
                    if bytes.len() != 32 {
                        return Err(CoreError::Security(
                            "invalid keyring master key length".into(),
                        ));
                    }
                    let mut key = [0u8; 32];
                    key.copy_from_slice(&bytes);
                    return Ok(key);
                }
                Err(keyring::Error::NoEntry) => {
                    // Only create a new keyring master key when confirmed absent (`NoEntry`) AND
                    // no pre-existing fallback `.jdi_master.key` file is already in use.
                    if !key_path.exists() {
                        let mut key = [0u8; 32];
                        rand::thread_rng().fill_bytes(&mut key);
                        if entry.set_password(&BASE64.encode(key)).is_ok() {
                            return Ok(key);
                        }
                    }
                }
                Err(_) => {
                    // Transient keyring failure or headless system without SecretService daemon:
                    // NEVER call `entry.set_password` (which could overwrite an existing key).
                    // Fall through safely to `.jdi_master.key`.
                }
            }
        }

        // Fallback for headless Linux / environments without an active OS keyring daemon.
        if key_path.exists() {
            let encoded = std::fs::read_to_string(&key_path)?;
            let bytes = BASE64
                .decode(encoded.trim())
                .map_err(|e| CoreError::Security(format!("invalid master key encoding: {e}")))?;
            if bytes.len() != 32 {
                return Err(CoreError::Security("invalid master key file length".into()));
            }
            let mut key = [0u8; 32];
            key.copy_from_slice(&bytes);
            return Ok(key);
        }

        std::fs::create_dir_all(&self.data_dir)?;
        let mut key = [0u8; 32];
        rand::thread_rng().fill_bytes(&mut key);
        write_secret_file_0600(&key_path, BASE64.encode(key).as_bytes())?;
        Ok(key)
    }

    #[cfg_attr(windows, allow(dead_code))]
    fn protect_v2(&self, plaintext: &str) -> Result<String> {
        let mut key_bytes = self.load_or_create_v2_key()?;
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key_bytes));
        key_bytes.fill(0);
        let mut nonce_bytes = [0u8; 12];
        rand::thread_rng().fill_bytes(&mut nonce_bytes);
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_bytes())
            .map_err(|e| CoreError::Security(format!("aes-gcm encrypt failed: {e}")))?;

        let mut payload = Vec::with_capacity(12 + ciphertext.len());
        payload.extend_from_slice(&nonce_bytes);
        payload.extend_from_slice(&ciphertext);
        Ok(format!("{SECRET_V2_PREFIX}{}", BASE64.encode(payload)))
    }

    fn unprotect_v2(&self, encoded: &str) -> Result<Option<String>> {
        let Ok(payload) = BASE64.decode(encoded) else {
            return Ok(None);
        };
        if payload.len() <= 12 {
            return Ok(None);
        }
        let mut key_bytes = self.load_or_create_v2_key()?;
        let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key_bytes));
        key_bytes.fill(0);
        let (nonce_bytes, ciphertext) = payload.split_at(12);
        match cipher.decrypt(Nonce::from_slice(nonce_bytes), ciphertext) {
            Ok(plain) => Ok(String::from_utf8(plain).ok()),
            Err(_) => Ok(None),
        }
    }
}

fn write_secret_file_0600(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut opts = std::fs::OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(())
}

impl SecretProtector for OsSecretProtector {
    fn is_protected(&self, value: &str) -> bool {
        value.starts_with(DPAPI_V1_PREFIX) || value.starts_with(SECRET_V2_PREFIX)
    }

    fn protect(&self, plaintext: &str) -> Result<String> {
        if plaintext.is_empty() || self.is_protected(plaintext) {
            return Ok(plaintext.to_string());
        }

        #[cfg(windows)]
        {
            let encrypted = dpapi_protect(plaintext.as_bytes())?;
            Ok(format!("{DPAPI_V1_PREFIX}{}", BASE64.encode(encrypted)))
        }
        #[cfg(not(windows))]
        {
            self.protect_v2(plaintext)
        }
    }

    fn unprotect(&self, stored: &str) -> Result<Option<String>> {
        if stored.is_empty() {
            return Ok(Some(String::new()));
        }

        if let Some(rest) = stored.strip_prefix(DPAPI_V1_PREFIX) {
            #[cfg(windows)]
            {
                let Ok(bytes) = BASE64.decode(rest) else {
                    return Ok(None);
                };
                return match dpapi_unprotect(&bytes) {
                    Ok(plain) => Ok(String::from_utf8(plain).ok()),
                    Err(_) => Ok(None),
                };
            }
            #[cfg(not(windows))]
            {
                let _ = rest;
                return Ok(None);
            }
        }

        if let Some(rest) = stored.strip_prefix(SECRET_V2_PREFIX) {
            return self.unprotect_v2(rest);
        }

        Ok(Some(stored.to_string()))
    }
}

#[cfg(windows)]
fn dpapi_protect(plaintext: &[u8]) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let data_in = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(plaintext.len())
            .map_err(|_| CoreError::Security("secret exceeds u32 length".into()))?,
        pbData: plaintext.as_ptr().cast_mut(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: DPAPI_ENTROPY.len() as u32,
        pbData: DPAPI_ENTROPY.as_ptr().cast_mut(),
    };
    let mut data_out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    // SAFETY: `data_in` and `entropy` point to valid byte slices for the duration of the call.
    // `CryptProtectData` does not mutate input buffers and allocates `data_out.pbData` via LocalAlloc.
    let ok = unsafe {
        CryptProtectData(
            &data_in,
            std::ptr::null(),
            &entropy,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut data_out,
        )
    };
    if ok == 0 || data_out.pbData.is_null() {
        return Err(CoreError::Security(format!(
            "CryptProtectData failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    // SAFETY: `data_out.pbData` is valid for `data_out.cbData` bytes and freed with `LocalFree`.
    // Zeroize the OS-allocated plaintext buffer before releasing it back to the Win32 heap.
    let out = unsafe {
        let slice = std::slice::from_raw_parts_mut(data_out.pbData, data_out.cbData as usize);
        let copied = slice.to_vec();
        for b in slice.iter_mut() {
            std::ptr::write_volatile(b, 0);
        }
        LocalFree(data_out.pbData.cast());
        copied
    };
    Ok(out)
}

#[cfg(windows)]
fn dpapi_unprotect(ciphertext: &[u8]) -> Result<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    let data_in = CRYPT_INTEGER_BLOB {
        cbData: u32::try_from(ciphertext.len())
            .map_err(|_| CoreError::Security("ciphertext exceeds u32 length".into()))?,
        pbData: ciphertext.as_ptr().cast_mut(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: DPAPI_ENTROPY.len() as u32,
        pbData: DPAPI_ENTROPY.as_ptr().cast_mut(),
    };
    let mut data_out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };

    // SAFETY: Input blobs reference valid immutable byte slices for the call duration.
    let ok = unsafe {
        CryptUnprotectData(
            &data_in,
            std::ptr::null_mut(),
            &entropy,
            std::ptr::null_mut(),
            std::ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut data_out,
        )
    };
    if ok == 0 || data_out.pbData.is_null() {
        return Err(CoreError::Security(format!(
            "CryptUnprotectData failed: {}",
            std::io::Error::last_os_error()
        )));
    }

    // SAFETY: `data_out.pbData` is valid for `data_out.cbData` bytes and freed with `LocalFree`.
    // Zeroize the OS-allocated plaintext buffer before releasing it back to the Win32 heap.
    let out = unsafe {
        let slice = std::slice::from_raw_parts_mut(data_out.pbData, data_out.cbData as usize);
        let copied = slice.to_vec();
        for b in slice.iter_mut() {
            std::ptr::write_volatile(b, 0);
        }
        LocalFree(data_out.pbData.cast());
        copied
    };
    Ok(out)
}
