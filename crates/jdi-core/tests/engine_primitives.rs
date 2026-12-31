use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use jdi_core::engine::backpressure::DiskBackpressureController;
use jdi_core::engine::bandwidth::TokenBucketBandwidthLimiter;
use jdi_core::engine::block_integrity::{BlockIntegrityVerifier, DEFAULT_BLOCK_SIZE_BYTES};
use jdi_core::engine::hash_verifier::HashVerifier;
use jdi_core::engine::segment_coordinator::{SegmentCoordinator, MIN_STEAL_THRESHOLD};
use jdi_core::engine::zero_merge_writer::ZeroMergeFileWriter;
use jdi_core::models::{ByteRange, ChunkState, DownloadChunk, HashAlgorithmType};
use jdi_core::text::{parse_content_disposition_filename, sanitize_filename};
use jdi_platform::fs::OsPlatformFs;

#[test]
fn test_filename_sanitizer_blocks_traversal_and_reserved_names() {
    assert_eq!(sanitize_filename("../../etc/passwd"), "passwd");
    assert_eq!(
        sanitize_filename(r"..\..\Windows\System32\cmd.exe"),
        "cmd.exe"
    );
    assert_ne!(sanitize_filename("CON.txt").to_uppercase(), "CON.TXT");
    assert_ne!(sanitize_filename("nul").to_uppercase(), "NUL");
    assert!(
        !sanitize_filename("a<b>c:d|e?f*g\0.bin").contains(['<', '>', ':', '|', '?', '*', '\0'])
    );
    assert_eq!(sanitize_filename("   ...  "), "download.bin");

    let cd =
        "attachment; filename=\"fallback.zip\"; filename*=UTF-8''T%E1%BB%87p%20t%E1%BA%A3i.zip";
    assert_eq!(
        parse_content_disposition_filename(cd).as_deref(),
        Some("Tệp tải.zip")
    );
}

#[test]
fn test_segment_coordinator_work_stealing_zero_overlap_zero_gaps() {
    let total: i64 = 10 * 1024 * 1024; // 10 MiB
    let initial = vec![DownloadChunk {
        download_id: "dl-1".to_string(),
        chunk_index: 0,
        start_offset: 0,
        end_offset: total - 1,
        current_offset: 0,
        state: ChunkState::Pending,
        updated_at: Utc::now(),
    }];

    let coord = SegmentCoordinator::new(initial);
    let lease0 = coord.try_acquire_next(0).expect("initial lease");
    assert_eq!(lease0.start_offset, 0);
    assert_eq!(lease0.end_offset(), total - 1);

    // Advance worker 0 slightly, then let workers 1, 2, 3 steal half of the largest active segment.
    coord.report_progress(lease0.chunk_index, 1024);
    let lease1 = coord.try_steal_work(1).expect("worker 1 steals");
    let lease2 = coord.try_steal_work(2).expect("worker 2 steals");
    let lease3 = coord.try_steal_work(3).expect("worker 3 steals");

    // Every lease must satisfy start <= end and collectively cover [0, total) with zero overlap.
    let mut leases = vec![lease0, lease1, lease2, lease3];
    leases.sort_by_key(|l| l.start_offset);

    let mut expected_next = 0i64;
    for l in &leases {
        assert_eq!(l.start_offset, expected_next);
        let end = l.end_offset();
        assert!(end >= l.start_offset);
        expected_next = end + 1;
    }
    assert_eq!(expected_next, total);

    // Verify work-stealing stops once remaining bytes <= MIN_STEAL_THRESHOLD.
    let tiny = vec![DownloadChunk {
        download_id: "dl-2".to_string(),
        chunk_index: 0,
        start_offset: 0,
        end_offset: MIN_STEAL_THRESHOLD - 1,
        current_offset: 0,
        state: ChunkState::Pending,
        updated_at: Utc::now(),
    }];
    let small_coord = SegmentCoordinator::new(tiny);
    let _l = small_coord.try_acquire_next(0).unwrap();
    assert!(small_coord.try_steal_work(1).is_none());
}

#[tokio::test]
async fn test_disk_backpressure_blocks_when_ram_cap_reached() {
    let bp = DiskBackpressureController::new(16); // 16 MiB cap
    let p1 = bp.acquire(16 * 1024 * 1024).await.unwrap();

    // Next 1 MiB must block because 16 MiB cap is full.
    let timed = tokio::time::timeout(Duration::from_millis(80), bp.acquire(1024 * 1024)).await;
    assert!(
        timed.is_err(),
        "acquire should block while RAM cap is exhausted"
    );

    drop(p1);
    let p2 = tokio::time::timeout(Duration::from_millis(200), bp.acquire(1024 * 1024))
        .await
        .expect("acquire should succeed once permit released")
        .unwrap();
    drop(p2);
}

#[tokio::test]
async fn test_zero_merge_writer_out_of_order_writes_and_atomic_finalize() {
    let dir = tempfile::tempdir().unwrap();
    let temp_path = dir.path().join("payload.bin.jdi.part");
    let final_path = dir.path().join("payload.bin");

    let mut expected = vec![0u8; 256 * 1024];
    for (i, b) in expected.iter_mut().enumerate() {
        *b = (i % 251) as u8;
    }

    let fs = Arc::new(OsPlatformFs);
    let bp = Arc::new(DiskBackpressureController::new(16));
    let writer = ZeroMergeFileWriter::open(
        temp_path.clone(),
        Some(expected.len() as u64),
        fs,
        bp,
        64 * 1024,
    )
    .unwrap();

    // Write second half before first half.
    writer
        .write_at(128 * 1024, &expected[128 * 1024..])
        .await
        .unwrap();
    writer.write_at(0, &expected[..128 * 1024]).await.unwrap();
    writer.finalize(&final_path).await.unwrap();

    assert!(!temp_path.exists());
    let actual = tokio::fs::read(&final_path).await.unwrap();
    assert_eq!(actual, expected);
}

#[tokio::test]
async fn test_block_integrity_verifier_pinpoints_and_merges_corrupt_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let file_path = dir.path().join("blocks.bin");
    let mut data = vec![0x42u8; 4 * DEFAULT_BLOCK_SIZE_BYTES];
    tokio::fs::write(&file_path, &data).await.unwrap();

    let good_hashes =
        BlockIntegrityVerifier::compute_block_hashes(&file_path, DEFAULT_BLOCK_SIZE_BYTES)
            .await
            .unwrap();
    assert_eq!(good_hashes.len(), 4);

    // Corrupt bytes in block 1 and block 2.
    data[DEFAULT_BLOCK_SIZE_BYTES + 10] ^= 0xFF;
    data[2 * DEFAULT_BLOCK_SIZE_BYTES + 50] ^= 0xFF;
    tokio::fs::write(&file_path, &data).await.unwrap();

    let corrupt = BlockIntegrityVerifier::find_corrupt_ranges(
        &file_path,
        &good_hashes,
        DEFAULT_BLOCK_SIZE_BYTES,
    )
    .await
    .unwrap();

    assert_eq!(
        corrupt,
        vec![ByteRange::new(
            DEFAULT_BLOCK_SIZE_BYTES as i64,
            (3 * DEFAULT_BLOCK_SIZE_BYTES - 1) as i64
        )]
    );
}

#[tokio::test]
async fn test_hash_verifier_md5_sha1_sha256_sha512() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hello.txt");
    tokio::fs::write(&path, b"JustDownIt").await.unwrap();

    let md5 = HashVerifier::compute(&path, HashAlgorithmType::Md5)
        .await
        .unwrap();
    let sha1 = HashVerifier::compute(&path, HashAlgorithmType::Sha1)
        .await
        .unwrap();
    let sha256 = HashVerifier::compute(&path, HashAlgorithmType::Sha256)
        .await
        .unwrap();
    let sha512 = HashVerifier::compute(&path, HashAlgorithmType::Sha512)
        .await
        .unwrap();

    assert_eq!(md5.len(), 32);
    assert_eq!(sha1.len(), 40);
    assert_eq!(sha256.len(), 64);
    assert_eq!(sha512.len(), 128);

    let res = HashVerifier::verify(&path, HashAlgorithmType::Sha256, &sha256.to_uppercase())
        .await
        .unwrap();
    assert!(res.is_match);
}

#[tokio::test]
async fn test_bandwidth_limiter_throttles_burst() {
    let limiter = TokenBucketBandwidthLimiter::new(512 * 1024); // 512 KiB/s
    let start = Instant::now();
    // Consume 256 KiB in 4 x 64 KiB chunks.
    for _ in 0..4 {
        limiter.throttle("dl-1", 64 * 1024).await;
    }
    let elapsed = start.elapsed();
    // First burst uses initial bucket, subsequent refills must introduce real pacing.
    assert!(
        elapsed >= Duration::from_millis(120),
        "elapsed was {elapsed:?}"
    );
}

#[test]
fn test_filename_sanitizer_strips_bidi_trims_reserved_and_caps_utf8_bytes() {
    let bidi = "invoice\u{202E}gpj.exe";
    assert!(!sanitize_filename(bidi).contains('\u{202E}'));

    let reserved = sanitize_filename("CON .txt");
    assert!(
        reserved.starts_with('_'),
        "expected leading underscore for reserved stem, got {reserved}"
    );

    let long_vi = format!("{}.zip", "ệ".repeat(200));
    let sanitized = sanitize_filename(&long_vi);
    assert!(
        sanitized.len() <= 240,
        "UTF-8 byte length {} exceeds Unix NAME_MAX safety cap (240)",
        sanitized.len()
    );
    assert!(
        sanitized.ends_with(".zip"),
        "truncated filename must preserve .zip extension, got {sanitized}"
    );

    // Multi-byte UTF-8 without extension across all byte alignments must never panic.
    for extra in ["", "a", "ab", "abc"] {
        let no_ext = format!("{}{extra}", "ệ".repeat(120));
        let s = sanitize_filename(&no_ext);
        assert!(s.len() <= 240 && !s.is_empty());
    }

    let long_tar_gz = format!("{}.tar.gz", "a".repeat(260));
    let sanitized_tar = sanitize_filename(&long_tar_gz);
    assert!(sanitized_tar.len() <= 240);
    assert!(
        sanitized_tar.ends_with(".tar.gz"),
        "truncated filename must preserve compound .tar.gz extension, got {sanitized_tar}"
    );

    // Post-truncation Windows reserved stem bypass check: "CON" + 240 spaces + "x.txt"
    let sneaky_reserved = format!("CON{}x.txt", " ".repeat(240));
    let sanitized_reserved = sanitize_filename(&sneaky_reserved);
    let final_stem = sanitized_reserved.split('.').next().unwrap_or("");
    assert_ne!(
        final_stem.to_ascii_uppercase(),
        "CON",
        "post-truncation stem must never collapse back to Windows reserved device CON: got {sanitized_reserved}"
    );
}

#[tokio::test]
async fn test_preview_server_supports_suffix_range_and_streams_over_4mib() {
    use jdi_core::engine::preview_server::HttpPartPreviewServer;

    let dir = tempfile::tempdir().unwrap();
    let part_path = dir.path().join("video.mp4.jdi.part");
    // 5 MiB file (> old 4 MiB truncation cap) with distinct tail marker ("MOOVATOM")
    let total_len: usize = 5 * 1024 * 1024;
    let mut payload = vec![0x33u8; total_len];
    payload[total_len - 8..].copy_from_slice(b"MOOVATOM");
    tokio::fs::write(&part_path, &payload).await.unwrap();

    let handle = HttpPartPreviewServer::start(part_path, total_len as u64)
        .await
        .unwrap();
    let client = reqwest::Client::new();

    // 1. Suffix range `bytes=-8` for MP4 moov atom at EOF.
    let suffix_resp = client
        .get(handle.url())
        .header("Range", "bytes=-8")
        .send()
        .await
        .unwrap();
    assert_eq!(suffix_resp.status(), reqwest::StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        suffix_resp
            .headers()
            .get("content-range")
            .unwrap()
            .to_str()
            .unwrap(),
        format!("bytes {}-{}/{total_len}", total_len - 8, total_len - 1)
    );
    assert_eq!(suffix_resp.bytes().await.unwrap().as_ref(), b"MOOVATOM");

    // 2. Non-Range GET must stream all 5 MiB without truncating at 4 MiB.
    let full_resp = client.get(handle.url()).send().await.unwrap();
    assert_eq!(full_resp.status(), reqwest::StatusCode::OK);
    let full_bytes = full_resp.bytes().await.unwrap();
    assert_eq!(full_bytes.len(), total_len);
    assert_eq!(&full_bytes[total_len - 8..], b"MOOVATOM");

    handle.shutdown().await;
}

#[tokio::test]
async fn test_bandwidth_limiter_enforces_rate_across_concurrent_workers() {
    let limiter = Arc::new(TokenBucketBandwidthLimiter::new(512 * 1024));
    let start = Instant::now();
    let mut handles = Vec::new();
    for _ in 0..4 {
        let l = Arc::clone(&limiter);
        handles.push(tokio::spawn(async move {
            l.throttle("dl-concurrent", 128 * 1024).await;
        }));
    }
    for h in handles {
        h.await.unwrap();
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed >= Duration::from_millis(650),
        "concurrent workers bypassed bandwidth limit: elapsed {elapsed:?}"
    );
}

#[test]
fn test_segment_coordinator_buffered_offset_prevents_steal_inside_unflushed_bytes() {
    let total: i64 = 4 * 1024 * 1024; // 4 MiB
    let initial = SegmentCoordinator::create_initial_chunks("dl-buf", total, 1, true, false);
    assert_eq!(initial.len(), 1);
    let coord = SegmentCoordinator::new(initial);

    let lease0 = coord.try_acquire_next(0).expect("worker 0 lease");
    // Worker 0 claims 3 MiB into RAM double buffer without flushing to disk yet (`current_offset` stays 0).
    let claimed_bytes = 3 * 1024 * 1024usize;
    let (accepted, write_off, reached_end) = coord
        .try_claim_bytes(lease0.chunk_index, claimed_bytes)
        .expect("claim bytes");
    assert_eq!(accepted, claimed_bytes);
    assert_eq!(write_off, 0);
    assert!(!reached_end);

    // Remaining unbuffered bytes = 1 MiB (> 512 KiB): worker 1 MUST steal strictly >= 3 MiB!
    let lease1 = coord
        .try_steal_work(1)
        .expect("worker 1 steals past buffered_offset");
    assert!(
        lease1.start_offset >= claimed_bytes as i64,
        "stolen start {} overlapped unflushed RAM bytes [0..{claimed_bytes})",
        lease1.start_offset
    );
    assert_eq!(lease0.end_offset() + 1, lease1.start_offset);
    assert_eq!(lease1.end_offset(), total - 1);
}

#[tokio::test]
async fn test_chunk_buffered_writer_ping_pong_out_of_order_and_flush_preserves_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let temp_path = dir.path().join("pingpong.bin.jdi.part");
    let final_path = dir.path().join("pingpong.bin");

    let total: usize = 1024 * 1024; // 1 MiB
    let expected: Vec<u8> = (0..total).map(|i| ((i * 37 + 13) % 256) as u8).collect();

    let fs = Arc::new(OsPlatformFs);
    let bp = Arc::new(DiskBackpressureController::new(16));
    let writer = Arc::new(
        ZeroMergeFileWriter::open(temp_path, Some(total as u64), fs, bp, 128 * 1024).unwrap(),
    );

    let chunks = SegmentCoordinator::create_initial_chunks("dl-pp", total as i64, 2, true, false);
    assert_eq!(chunks.len(), 2);
    let coord = Arc::new(SegmentCoordinator::new(chunks));

    let l0 = coord.try_acquire_next(0).unwrap();
    let l1 = coord.try_acquire_next(1).unwrap();

    // Two concurrent ping-pong writers writing in 64 KiB slices out of order.
    let mut bw0 = writer.create_buffered_writer(128 * 1024);
    let mut bw1 = writer.create_buffered_writer(128 * 1024);

    let mid = (l0.end_offset() + 1) as usize;
    let mut off1 = mid;
    while off1 < total {
        let end = (off1 + 65536).min(total);
        let (acc, wo, _) = coord.try_claim_bytes(l1.chunk_index, end - off1).unwrap();
        bw1.append(wo, &expected[off1..off1 + acc], &coord, l1.chunk_index)
            .await
            .unwrap();
        off1 += acc;
    }
    bw1.flush(&coord, l1.chunk_index).await.unwrap();
    coord.mark_completed(l1.chunk_index);

    let mut off0 = 0usize;
    while off0 < mid {
        let end = (off0 + 49152).min(mid);
        let (acc, wo, _) = coord.try_claim_bytes(l0.chunk_index, end - off0).unwrap();
        bw0.append(wo, &expected[off0..off0 + acc], &coord, l0.chunk_index)
            .await
            .unwrap();
        off0 += acc;
    }
    bw0.flush(&coord, l0.chunk_index).await.unwrap();
    coord.mark_completed(l0.chunk_index);

    assert!(coord.is_all_completed());
    assert_eq!(coord.downloaded_bytes(), total as i64);
    writer.finalize(&final_path).await.unwrap();
    let actual = tokio::fs::read(&final_path).await.unwrap();
    assert_eq!(actual, expected);
}

#[tokio::test]
async fn test_speed_tracker_rolling_window_decays_to_zero_when_stalled() {
    use jdi_core::engine::speed_tracker::SpeedTracker;

    let tracker = SpeedTracker::new();
    tracker.record_bytes(1024 * 1024); // 1 MiB
    let active_speed = tracker.current_speed_bps();
    assert!(
        active_speed > 100_000.0,
        "expected positive active rolling speed, got {active_speed}"
    );

    // Wait > 3.1s with zero incoming bytes -> rolling speed must decay cleanly to 0 B/s!
    tokio::time::sleep(Duration::from_millis(3200)).await;
    let stalled_speed = tracker.current_speed_bps();
    assert_eq!(
        stalled_speed, 0.0,
        "rolling window speed must decay to 0 when stalled, got {stalled_speed}"
    );
}

#[tokio::test]
async fn test_bandwidth_limiter_dual_limit_takes_max_not_sum() {
    use jdi_core::engine::bandwidth::TokenBucketBandwidthLimiter;
    use std::time::Instant;

    let limiter = TokenBucketBandwidthLimiter::new(100_000);
    limiter.set_download_limit("dl_dual", 100_000);

    // Exhaust initial 125ms burst budget (12.5 KB), then pace 50 KB more.
    let started = Instant::now();
    limiter.throttle("dl_dual", 12_500).await;
    limiter.throttle("dl_dual", 50_000).await;
    let elapsed = started.elapsed();

    // At 100 KB/s (max of global & per-download), 50 KB takes ~0.50s (NOT ~1.0s sum).
    assert!(
        elapsed.as_secs_f64() >= 0.35 && elapsed.as_secs_f64() < 0.85,
        "expected ~0.5s pacing (max, not sum), got {:?}",
        elapsed
    );
}
