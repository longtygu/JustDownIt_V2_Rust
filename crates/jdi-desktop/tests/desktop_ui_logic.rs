use chrono::Utc;
use jdi_core::models::{
    AuthType, DownloadItem, DownloadProtocol, DownloadStatus, PortableSettings,
};
use jdi_desktop::backend::DesktopBackend;
use jdi_desktop::format::{file_type_badge, format_bytes, format_eta, format_speed};
use jdi_desktop::i18n::{Language, Localization};
use jdi_desktop::state::{
    CategoryKind, JustDownItApp, Message, SidebarFilter, ThemeCategoryFilter,
};
use jdi_desktop::theme::importer::ExternalThemeImporter;
use jdi_desktop::theme::{
    try_parse_hex, AppearancePaletteBuilder, OsChromeStyle, BUILT_IN_PRESETS,
};
use jdi_platform::paths::AppPaths;

fn make_item(
    id: &str,
    filename: &str,
    category: &str,
    protocol: DownloadProtocol,
    status: DownloadStatus,
    queue_id: &str,
) -> DownloadItem {
    let now = Utc::now();
    DownloadItem {
        id: id.into(),
        url: format!("https://cdn.example.com/{filename}"),
        original_url: format!("https://cdn.example.com/{filename}"),
        filename: filename.into(),
        save_directory: "/tmp/downloads".into(),
        final_path: format!("/tmp/downloads/{filename}"),
        temp_path: format!("/tmp/downloads/{filename}.jdi.part"),
        protocol,
        status,
        category: category.into(),
        queue_id: queue_id.into(),
        total_bytes: 10 * 1024 * 1024,
        downloaded_bytes: 5 * 1024 * 1024,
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
        started_at: None,
        completed_at: None,
        updated_at: now,
    }
}

#[test]
fn test_all_25_theme_presets_and_palette_builder_math() {
    assert_eq!(BUILT_IN_PRESETS.len(), 25);
    let os_count = BUILT_IN_PRESETS
        .iter()
        .filter(|p| p.category == "OS Skin")
        .count();
    let style_count = BUILT_IN_PRESETS
        .iter()
        .filter(|p| p.category == "Style")
        .count();
    assert_eq!(os_count, 15);
    assert_eq!(style_count, 10);

    for preset in BUILT_IN_PRESETS {
        let dark_pal = AppearancePaletteBuilder::build(
            true,
            Some(preset.accent_hex),
            1.0,
            Some(preset.recommended_backdrop),
            1.0,
            0.08,
            60,
            Some(preset.id),
            None,
            None,
            None,
            preset.card_corner_radius,
            preset.button_corner_radius,
        );
        let light_pal = AppearancePaletteBuilder::build(
            false,
            Some(preset.accent_hex),
            0.85,
            Some("Acrylic"),
            0.90,
            0.12,
            80,
            Some(preset.id),
            None,
            None,
            None,
            preset.card_corner_radius,
            preset.button_corner_radius,
        );
        assert_eq!(dark_pal.chrome_style, preset.chrome_style);
        assert!(light_pal.window_surface.a < 1.0);
        let _ = dark_pal.to_iced_theme();
    }

    assert!(OsChromeStyle::MacOsAqua.is_left_traffic_lights());
    assert!(OsChromeStyle::AppleLiquidGlass.is_left_traffic_lights());
    assert!(!OsChromeStyle::WinXP.is_left_traffic_lights());
    assert!(OsChromeStyle::Win98Classic.is_classic_os());
    assert!(try_parse_hex("#FF2563EB").is_some());
    assert!(try_parse_hex("#2563EB").is_some());
    assert!(try_parse_hex("invalid").is_none());
}

#[test]
fn test_external_theme_importer_json_base16_and_pywal() {
    // 1. JustDownIt JSON export -> re-import roundtrip
    let mut settings = PortableSettings {
        theme: "Light".into(),
        theme_preset: "MacOsAqua".into(),
        accent_color_hex: "#007AFF".into(),
        card_corner_radius: 12.0,
        ..Default::default()
    };
    let exported = ExternalThemeImporter::export_justdownit_json(&settings).unwrap();
    let imported = ExternalThemeImporter::parse_file_content("aqua.json", &exported).unwrap();
    assert_eq!(imported.theme_mode, "Light");
    assert_eq!(imported.theme_preset.as_deref(), Some("MacOsAqua"));
    assert_eq!(imported.accent_color_hex.as_deref(), Some("#007AFF"));

    // 2. Base16 YAML scheme (light background -> auto Light mode)
    let yaml = r#"
scheme: "Solarized Light"
base00: "FDF6E3"
base01: "EEE8D5"
base0B: "859900"
base0D: "268BD2" # accent
"#;
    let b16 = ExternalThemeImporter::parse_file_content("solar.yaml", yaml).unwrap();
    assert_eq!(b16.name, "Solarized Light");
    assert_eq!(b16.theme_mode, "Light");
    assert_eq!(b16.custom_surface_color_hex.as_deref(), Some("#FDF6E3"));
    assert_eq!(b16.accent_color_hex.as_deref(), Some("#268BD2"));

    // 3. pywal colors.json (dark background -> auto Dark mode)
    let pywal = r##"{
        "wallpaper": "/home/user/walls/cyber.png",
        "special": { "background": "#0f172a" },
        "colors": { "color2": "#22c55e", "color4": "#38bdf8" }
    }"##;
    let pw = ExternalThemeImporter::parse_file_content("colors.json", pywal).unwrap();
    assert_eq!(pw.name, "pywal (cyber)");
    assert_eq!(pw.theme_mode, "Dark");
    assert_eq!(pw.accent_color_hex.as_deref(), Some("#38BDF8"));

    pw.apply_to(&mut settings);
    assert_eq!(settings.theme, "Dark");
    assert_eq!(settings.accent_color_hex, "#38BDF8");
}

#[test]
fn test_localization_runtime_switching_across_all_languages() {
    let mut loc = Localization::new("vi");
    assert_eq!(loc.effective(), Language::Vi);
    assert_eq!(loc.tr("Nav_AddUrl"), "Thêm URL");

    loc.set_language(Language::En);
    assert_eq!(loc.tr("Nav_AddUrl"), "Add URL");

    for &lang in Language::ALL {
        loc.set_language(lang);
        assert!(!loc.tr("Nav_Settings").is_empty());
        // Missing keys in partial packs fall back cleanly to English.
        assert!(!loc.tr("Inspector_Title").is_empty());
    }
}

#[test]
fn test_format_helpers_and_headless_ui_filtering_state() {
    assert_eq!(format_bytes(1536), "1.5 KiB");
    assert_eq!(format_speed(2.0 * 1024.0 * 1024.0), "2.00 MB/s");
    assert_eq!(format_eta(Some(3661.0)), "1:01:01");
    assert_eq!(
        file_type_badge("movie.mp4", DownloadProtocol::Http).0,
        "VID"
    );
    assert_eq!(
        file_type_badge("linux.iso", DownloadProtocol::Torrent).0,
        "TOR"
    );

    let mut app = JustDownItApp::new_headless(PortableSettings::default());
    app.downloads = vec![
        make_item(
            "1",
            "ubuntu.iso",
            "Programs",
            DownloadProtocol::Torrent,
            DownloadStatus::Seeding,
            "main",
        ),
        make_item(
            "2",
            "trailer.mp4",
            "Video",
            DownloadProtocol::Media,
            DownloadStatus::Downloading,
            "main",
        ),
        make_item(
            "3",
            "archive.zip",
            "Archives",
            DownloadProtocol::Http,
            DownloadStatus::Completed,
            "night",
        ),
    ];

    let counts = app.sidebar_counts();
    assert_eq!(counts.all, 3);
    assert_eq!(counts.active, 1);
    assert_eq!(counts.completed, 1);
    assert_eq!(counts.media_all, 1);
    assert_eq!(counts.torrent_all, 1);
    assert_eq!(counts.torrent_seeding, 1);

    let _ = app.update(Message::SetSidebarFilter(SidebarFilter::Category(
        CategoryKind::Archives,
    )));
    assert_eq!(app.filtered_downloads().len(), 1);
    assert_eq!(app.filtered_downloads()[0].id, "3");

    let _ = app.update(Message::SetSidebarFilter(SidebarFilter::All));
    let _ = app.update(Message::SetQueueFilter("night".into()));
    assert_eq!(app.filtered_downloads().len(), 1);

    let _ = app.update(Message::SetQueueFilter(String::new()));
    let _ = app.update(Message::SearchChanged("trailer".into()));
    assert_eq!(app.filtered_downloads().len(), 1);
    assert_eq!(app.filtered_downloads()[0].id, "2");

    let _ = app.update(Message::SetThemeCategoryFilter(ThemeCategoryFilter::OsSkin));
    assert_eq!(app.filtered_presets().len(), 15);
}

#[test]
fn test_settings_numeric_inputs_allow_clearing_and_clamp_on_save() {
    let mut app = JustDownItApp::new_headless(PortableSettings::default());
    assert_eq!(app.draft_max_conn_text, "16");

    // Backspacing to empty string MUST be preserved in the raw text buffer instead of snapping back.
    let _ = app.update(Message::SettingsMaxConnChanged(String::new()));
    assert_eq!(app.draft_max_conn_text, "");
    assert_eq!(app.draft_settings.default_max_connections, 16);

    // Typing a new valid value updates both text buffer and clamped draft setting.
    let _ = app.update(Message::SettingsMaxConnChanged("8".into()));
    assert_eq!(app.draft_max_conn_text, "8");
    assert_eq!(app.draft_settings.default_max_connections, 8);

    // Out-of-range input is clamped in draft_settings and normalized when saved.
    let _ = app.update(Message::SettingsMaxConnChanged("99".into()));
    assert_eq!(app.draft_max_conn_text, "99");
    assert_eq!(app.draft_settings.default_max_connections, 32);

    let _ = app.update(Message::SettingsSave);
    assert_eq!(app.settings.default_max_connections, 32);
    assert_eq!(app.draft_max_conn_text, "32");
}

#[test]
fn test_v031_domain_pp_rules_converter_shrink_sponsorblock_and_mcp_snippet() {
    use jdi_core::media::converter::{MediaProbeSummary, ShrinkPreset, ShrinkVerdict};
    use jdi_core::media::sponsorblock::SponsorBlockMode;

    let mut app = JustDownItApp::new_headless(PortableSettings::default());

    // 1. Domain-scoped Post-Processing Rule add, toggle, remove
    let _ = app.update(Message::SettingsPpRuleDomainChanged(
        "youtube.com, *.tiktok.com".into(),
    ));
    let _ = app.update(Message::SettingsPpRuleExtsChanged(".webm".into()));
    let _ = app.update(Message::SettingsPpRuleFormatChanged("mp4".into()));
    let _ = app.update(Message::SettingsAddPpRule);
    assert_eq!(app.draft_settings.custom_post_process_rules.len(), 1);
    let rule_id = app.draft_settings.custom_post_process_rules[0].id.clone();
    assert_eq!(
        app.draft_settings.custom_post_process_rules[0].domain_pattern,
        "youtube.com, *.tiktok.com"
    );
    assert!(app.draft_settings.custom_post_process_rules[0].is_enabled);

    let _ = app.update(Message::SettingsTogglePpRule(rule_id.clone()));
    assert!(!app.draft_settings.custom_post_process_rules[0].is_enabled);
    let _ = app.update(Message::SettingsRemovePpRule(rule_id));
    assert!(app.draft_settings.custom_post_process_rules.is_empty());

    // 2. Converter Shrink-to-Size mode & live ShrinkPlan recomputation
    let _ = app.update(Message::ConverterProbed(Ok(MediaProbeSummary {
        file_path: "clip.mkv".into(),
        file_size_bytes: 50 * 1024 * 1024,
        duration_secs: Some(60.0),
        video_codec: Some("h264".into()),
        resolution: Some("1920x1080".into()),
        width: Some(1920),
        height: Some(1080),
        fps: Some(30.0),
        audio_codec: Some("aac".into()),
        audio_bitrate_kbps: Some(192),
        audio_sample_rate_hz: Some(48000),
        has_video: true,
        has_audio: true,
    })));
    let _ = app.update(Message::ConverterToggleShrinkMode(true));
    let _ = app.update(Message::ConverterShrinkPresetChanged(
        ShrinkPreset::Discord10Mb,
    ));
    assert_eq!(
        app.converter_form.shrink_plan.as_ref().unwrap().verdict,
        ShrinkVerdict::Ok
    );

    // 3. Media Audio format + SponsorBlock mode
    let _ = app.update(Message::MediaAudioOnlyToggled(true));
    let _ = app.update(Message::MediaAudioFormatChanged("flac".into()));
    let _ = app.update(Message::MediaSponsorBlockChanged(
        SponsorBlockMode::MarkChapters,
    ));
    assert!(app.media_form.audio_only);
    assert_eq!(app.media_form.audio_extract_format, "flac");
    assert_eq!(
        app.media_form.sponsorblock_mode,
        SponsorBlockMode::MarkChapters
    );

    // 4. Stdio MCP JSON snippet is valid JSON with `args: ["mcp"]`
    let snippet: serde_json::Value = serde_json::from_str(&app.mcp_stdio_config_snippet()).unwrap();
    assert_eq!(snippet["mcpServers"]["justdownit"]["args"][0], "mcp");
}

#[tokio::test]
async fn test_desktop_backend_initializes_and_shuts_down_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let paths = AppPaths::resolve(Some(dir.path()));
    let endpoint = format!("jdi_desk_{}", std::process::id());
    let (backend, settings) = DesktopBackend::initialize_with_ipc(paths, &endpoint, Some(0))
        .await
        .unwrap();

    assert!(backend.scheduler.is_running());
    assert!(backend.ipc_bridge.is_running().await);
    assert!(!settings.enable_gpu_acceleration); // Default CPU tiny-skia
    assert_eq!(backend.load_queues().await.len(), 2); // main + night

    backend.shutdown().await;
    assert!(!backend.scheduler.is_running());
    assert!(!backend.ipc_bridge.is_running().await);
}

#[test]
fn test_first_run_legal_notice_acceptance_and_doc_tab_switching() {
    use jdi_desktop::state::{LegalDocTab, LEGAL_NOTICE_VERSION};

    let mut app = JustDownItApp::new_headless(PortableSettings::default());
    assert!(!app.has_accepted_legal_notice());
    assert_eq!(app.legal_tab, LegalDocTab::Disclaimer);

    let _ = app.update(Message::LegalSelectTab(LegalDocTab::ApacheLicense));
    assert_eq!(app.legal_tab, LegalDocTab::ApacheLicense);

    let _ = app.update(Message::LegalSelectTab(LegalDocTab::ThirdPartyNotice));
    assert_eq!(app.legal_tab, LegalDocTab::ThirdPartyNotice);

    let _ = app.update(Message::LegalAccept);
    assert!(app.has_accepted_legal_notice());
    assert_eq!(
        app.settings.accepted_legal_notice_version,
        LEGAL_NOTICE_VERSION
    );
    assert_eq!(
        app.draft_settings.accepted_legal_notice_version,
        LEGAL_NOTICE_VERSION
    );
}
