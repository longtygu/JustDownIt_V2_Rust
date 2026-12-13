use std::fs::File;
use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::models::ByteRange;
use crate::{CoreError, Result};

pub const DEFAULT_BLOCK_SIZE_BYTES: usize = 1_048_576; // 1 MiB

pub struct BlockIntegrityVerifier;

impl BlockIntegrityVerifier {
    pub async fn compute_block_hashes(path: &Path, block_size_bytes: usize) -> Result<Vec<String>> {
        let path = path.to_path_buf();
        let block_size = block_size_bytes.clamp(4096, 16 * 1024 * 1024);

        tokio::task::spawn_blocking(move || {
            let mut file = File::open(&path)?;
            let mut buf = vec![0u8; block_size];
            let mut hashes = Vec::new();

            loop {
                let n = read_block_full(&mut file, &mut buf)?;
                if n == 0 {
                    break;
                }
                let digest = Sha256::digest(&buf[..n]);
                hashes.push(hex::encode(digest));
            }
            Ok(hashes)
        })
        .await
        .map_err(|e| CoreError::Internal(format!("block hash join error: {e}")))?
    }

    pub async fn find_corrupt_ranges(
        path: &Path,
        expected_hashes: &[String],
        block_size_bytes: usize,
    ) -> Result<Vec<ByteRange>> {
        if expected_hashes.is_empty() {
            return Ok(Vec::new());
        }

        let path = path.to_path_buf();
        let expected: Vec<String> = expected_hashes
            .iter()
            .map(|h| h.trim().to_ascii_lowercase())
            .collect();
        let block_size = block_size_bytes.clamp(4096, 16 * 1024 * 1024);

        tokio::task::spawn_blocking(move || {
            let mut file = File::open(&path)?;
            let file_len = file.metadata()?.len() as i64;
            let mut buf = vec![0u8; block_size];
            let mut corrupt = Vec::new();

            for (i, exp) in expected.iter().enumerate() {
                let start = (i as i64) * (block_size as i64);
                let n = read_block_full(&mut file, &mut buf)?;
                if n == 0 {
                    let expected_end =
                        ((expected.len() as i64) * (block_size as i64) - 1).max(start);
                    corrupt.push(ByteRange::new(start, expected_end));
                    break;
                }
                let actual = hex::encode(Sha256::digest(&buf[..n]));
                if actual != *exp {
                    let end = (start + (n as i64) - 1).min(file_len - 1);
                    if end >= start {
                        corrupt.push(ByteRange::new(start, end));
                    }
                }
            }

            Ok(merge_ranges(corrupt))
        })
        .await
        .map_err(|e| CoreError::Internal(format!("corrupt range join error: {e}")))?
    }
}

fn read_block_full(file: &mut File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut total = 0;
    while total < buf.len() {
        let n = file.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

pub fn merge_ranges(mut ranges: Vec<ByteRange>) -> Vec<ByteRange> {
    if ranges.is_empty() {
        return ranges;
    }
    ranges.sort_by_key(|r| r.start_offset);
    let mut merged: Vec<ByteRange> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if let Some(last) = merged.last_mut() {
            if r.start_offset <= last.end_offset + 1 {
                last.end_offset = last.end_offset.max(r.end_offset);
                continue;
            }
        }
        merged.push(r);
    }
    merged
}
