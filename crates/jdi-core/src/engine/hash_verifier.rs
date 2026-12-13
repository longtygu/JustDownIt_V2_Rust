use std::fs::File;
use std::io::Read;
use std::path::Path;

use md5::Md5;
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};
use subtle::ConstantTimeEq;

use crate::models::{HashAlgorithmType, HashVerificationResult};
use crate::{CoreError, Result};

pub struct HashVerifier;

impl HashVerifier {
    pub async fn compute(path: &Path, algorithm: HashAlgorithmType) -> Result<String> {
        let path = path.to_path_buf();
        tokio::task::spawn_blocking(move || {
            let mut file = File::open(&path)?;
            let mut buf = vec![0u8; 256 * 1024];

            match algorithm {
                HashAlgorithmType::Md5 => {
                    let mut h = Md5::new();
                    loop {
                        let n = file.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        h.update(&buf[..n]);
                    }
                    Ok(hex::encode(h.finalize()))
                }
                HashAlgorithmType::Sha1 => {
                    let mut h = Sha1::new();
                    loop {
                        let n = file.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        h.update(&buf[..n]);
                    }
                    Ok(hex::encode(h.finalize()))
                }
                HashAlgorithmType::Sha256 => {
                    let mut h = Sha256::new();
                    loop {
                        let n = file.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        h.update(&buf[..n]);
                    }
                    Ok(hex::encode(h.finalize()))
                }
                HashAlgorithmType::Sha512 => {
                    let mut h = Sha512::new();
                    loop {
                        let n = file.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        h.update(&buf[..n]);
                    }
                    Ok(hex::encode(h.finalize()))
                }
            }
        })
        .await
        .map_err(|e| CoreError::Internal(format!("hash task join error: {e}")))?
    }

    pub async fn verify(
        path: &Path,
        algorithm: HashAlgorithmType,
        expected_hash: &str,
    ) -> Result<HashVerificationResult> {
        let expected_norm = expected_hash.trim().to_ascii_lowercase();
        let actual = Self::compute(path, algorithm).await?;
        let is_match = actual.len() == expected_norm.len()
            && bool::from(actual.as_bytes().ct_eq(expected_norm.as_bytes()));

        Ok(HashVerificationResult {
            is_match,
            algorithm,
            expected_hash: expected_norm,
            actual_hash: actual,
        })
    }
}
