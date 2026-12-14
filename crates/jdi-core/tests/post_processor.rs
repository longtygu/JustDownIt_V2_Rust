use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::Utc;
use jdi_core::automation::post_processor::{
    split_command_template_argv, PostProcessOptions, PostProcessor, ProcessRunner,
};
use jdi_core::models::{
    AuthType, CustomPostProcessRule, DownloadItem, DownloadProtocol, DownloadStatus,
    PostCompletionAction, PostProcessActionType,
};
use parking_lot::Mutex;

struct MockRunner {
    invocations: Mutex<Vec<(String, Vec<String>)>>,
    exit_code: i32,
}

impl MockRunner {
    fn new(exit_code: i32) -> Self {
        Self {
            invocations: Mutex::new(Vec::new()),
            exit_code,
        }
    }
}

#[async_trait::async_trait]
impl ProcessRunner for MockRunner {
    async fn run(&self, program: &str, args: &[String]) -> jdi_core::Result<i32> {
        self.invocations
            .lock()
            .push((program.to_string(), args.to_vec()));
        Ok(self.exit_code)
    }
}

fn sample_item(path: &std::path::Path) -> DownloadItem {
    let now = Utc::now();
    DownloadItem {
        id: "dl-pp".to_string(),
        url: "https://example.com/file".to_string(),
        original_url: "https://example.com/file".to_string(),
        filename: path.file_name().unwrap().to_string_lossy().into_owned(),
        save_directory: path.parent().unwrap().to_string_lossy().into_owned(),
        final_path: path.to_string_lossy().into_owned(),
        temp_path: format!("{}.jdi.part", path.display()),
        protocol: DownloadProtocol::Http,
        status: DownloadStatus::Completed,
        category: "Archives".to_string(),
        queue_id: "main".to_string(),
        total_bytes: 100,
        downloaded_bytes: 100,
        supports_ranges: true,
        etag: None,
        last_modified: None,
        mime_type: None,
        headers_json: None,
        cookies_json: None,
        auth_type: AuthType::None,
        auth_payload: None,
        proxy_json: None,
        max_connections: 8,
        speed_limit_bps: 0,
        expected_hash_algo: None,
        expected_hash_value: None,
        actual_hash_value: None,
        hash_verified: None,
        media_format_id: None,
        torrent_info_hash: None,
        torrent_selected_files_json: None,
        share_ratio_limit: None,
        upload_limit_bps: 0,
        mirror_urls_json: None,
        sequential_mode: false,
        error_message: None,
        retry_count: 0,
        created_at: now,
        started_at: Some(now),
        completed_at: Some(now),
        updated_at: now,
    }
}

fn make_zip(path: &std::path::Path, entries: &[(&str, &[u8])]) {
    let f = std::fs::File::create(path).unwrap();
    let mut zw = zip::ZipWriter::new(f);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        zw.start_file(*name, opts).unwrap();
        zw.write_all(data).unwrap();
    }
    zw.finish().unwrap();
}

#[tokio::test]
async fn test_post_processor_extracts_valid_zip_and_auto_moves() {
    let dir = tempfile::tempdir().unwrap();
    let zip_path = dir.path().join("bundle.zip");
    make_zip(&zip_path, &[("folder/hello.txt", b"safe-content")]);

    let move_dir = dir.path().join("moved");
    let pp = PostProcessor::default();
    let item = sample_item(&zip_path);
    let res = pp
        .execute(
            &item,
            &PostProcessOptions {
                auto_extract_archives: true,
                scan_with_malware_scanner: false,
                auto_move_directory: Some(move_dir.to_string_lossy().into_owned()),
                completion_action: PostCompletionAction::None,
                ..Default::default()
            },
        )
        .await
        .unwrap();

    assert!(res.extracted);
    let moved_zip = PathBuf::from(res.final_path_after_move.unwrap());
    assert!(moved_zip.starts_with(&move_dir));
    assert!(moved_zip.exists());
    let extracted_file = PathBuf::from(res.extracted_directory.unwrap()).join("folder/hello.txt");
    assert_eq!(
        std::fs::read_to_string(extracted_file).unwrap(),
        "safe-content"
    );
}

#[tokio::test]
async fn test_post_processor_blocks_zip_slip_traversal_and_zip_bomb() {
    let dir = tempfile::tempdir().unwrap();

    // 1. Zip-Slip traversal entry (`../../evil.txt`) must be rejected without writing outside dest.
    let slip_zip = dir.path().join("slip.zip");
    make_zip(&slip_zip, &[("../../evil.txt", b"pwned")]);
    let pp = PostProcessor::default();
    let res = pp
        .execute(
            &sample_item(&slip_zip),
            &PostProcessOptions {
                auto_extract_archives: true,
                ..Default::default()
            },
        )
        .await;
    assert!(res.is_err(), "Zip-Slip archive must be rejected");
    assert!(!dir.path().parent().unwrap().join("evil.txt").exists());

    // 2. High-ratio deflate Zip-Bomb exceeding configured max extracted bytes must be rejected.
    let bomb_zip = dir.path().join("bomb.zip");
    let zeros = vec![0u8; 4 * 1024 * 1024]; // 4 MiB of zeros compresses to ~4 KiB (>1000x ratio!)
    make_zip(&bomb_zip, &[("zeros.bin", &zeros)]);
    let pp_strict = PostProcessor::with_limits(512 * 1024, 100.0); // 512 KiB cap, 100x ratio cap
    let bomb_res = pp_strict
        .execute(
            &sample_item(&bomb_zip),
            &PostProcessOptions {
                auto_extract_archives: true,
                ..Default::default()
            },
        )
        .await;
    assert!(bomb_res.is_err(), "Zip-Bomb archive must be rejected");
}

#[tokio::test]
async fn test_post_processor_halts_on_malware_flag_and_runs_safe_argv_custom_rule() {
    let dir = tempfile::tempdir().unwrap();
    let sample = dir.path().join("file;rm -rf.mkv");
    std::fs::write(&sample, b"fake-video").unwrap();

    // 1. Malware scanner returning non-zero halts pipeline immediately.
    let flagged_runner = Arc::new(MockRunner::new(2));
    let pp_flag = PostProcessor::with_hooks(
        flagged_runner.clone(),
        Some(PathBuf::from("scanner-bin")),
        None,
    );
    let res = pp_flag
        .execute(
            &sample_item(&sample),
            &PostProcessOptions {
                scan_with_malware_scanner: true,
                auto_move_directory: Some(
                    dir.path()
                        .join("should-not-exist")
                        .to_string_lossy()
                        .into_owned(),
                ),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(res.virus_scan_executed);
    assert_eq!(res.virus_scan_clean, Some(false));
    assert!(!dir.path().join("should-not-exist").exists());

    // 2. RunCommand splits argv directly without shell interpolation (no cmd/sh injection).
    let argv =
        split_command_template_argv("mytool --input \"{file}\" --dir \"{dir}\"", &sample).unwrap();
    assert_eq!(argv[0], "mytool");
    assert_eq!(argv[1], "--input");
    assert_eq!(argv[2], sample.to_string_lossy());

    let ok_runner = Arc::new(MockRunner::new(0));
    let pp_ok = PostProcessor::with_hooks(ok_runner.clone(), None, None);
    let res2 = pp_ok
        .execute(
            &sample_item(&sample),
            &PostProcessOptions {
                custom_rules: vec![CustomPostProcessRule {
                    name: "Tag MKV".to_string(),
                    is_enabled: true,
                    source_extensions: ".mkv".to_string(),
                    action_type: PostProcessActionType::RunCommand,
                    command_template: "mytool --input \"{file}\"".to_string(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(res2.custom_rules_executed, 1);
    let calls = ok_runner.invocations.lock();
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "mytool");
    assert_eq!(calls[0].1, vec!["--input", &sample.to_string_lossy()]);
}
