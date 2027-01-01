use chrono::Utc;
use jdi_core::models::{
    AuthType, DownloadItem, DownloadProtocol, DownloadStatus, PortableSettings,
};
use jdi_desktop::backend::DesktopBackend;
use jdi_desktop::format::{
    extract_url_host, file_type_badge, format_bytes, format_eta, format_size_pair, format_speed,
    format_speed_cell, protocol_label,
};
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
fn test_all_31_theme_presets_and_palette_builder_math() {
    assert_eq!(BUILT_IN_PRESETS.len(), 31);
    let os_count = BUILT_IN_PRESETS
        .iter()
        .filter(|p| p.category == "OS Skin")
        .count();
    let style_count = BUILT_IN_PRESETS
        .iter()
        .filter(|p| p.category == "Style")
        .count();
    assert_eq!(os_count, 15);
    assert_eq!(style_count, 16);

    let braun = AppearancePaletteBuilder::resolve_preset(Some("BraunTactile"));
    assert_eq!(braun.id, "BraunTactile");
    assert_eq!(braun.chrome_style, OsChromeStyle::BraunTactile);
    assert_eq!(braun.recommended_mode, "Light");
    assert_eq!(braun.accent_hex, "#F05819");
    assert!(braun.chrome_style.is_tactile_hardware());

    // Verify all 5 curated Bento/Glass dashboard presets (each supports both Dark & Light modes)
    let curated_expected = [
        ("IndigoBento", OsChromeStyle::IndigoBento, "Light", false),
        ("CyanOutline", OsChromeStyle::CyanOutline, "Light", false),
        ("PlumSunset", OsChromeStyle::PlumSunset, "Dark", true),
        (
            "ObsidianCobalt",
            OsChromeStyle::ObsidianCobalt,
            "Dark",
            false,
        ),
        ("OrchidSlate", OsChromeStyle::OrchidSlate, "Dark", false),
    ];
    for (id, expected_chrome, expected_mode, expects_left_traffic) in curated_expected {
        let preset = AppearancePaletteBuilder::resolve_preset(Some(id));
        assert_eq!(preset.id, id);
        assert_eq!(preset.category, "Style");
        assert_eq!(preset.chrome_style, expected_chrome);
        assert_eq!(preset.recommended_mode, expected_mode);
        assert!(preset.chrome_style.is_curated_bento());
        assert_eq!(
            preset.chrome_style.is_left_traffic_lights(),
            expects_left_traffic
        );

        let dark = AppearancePaletteBuilder::build(
            true,
            Some(preset.accent_hex),
            1.0,
            Some(preset.recommended_backdrop),
            1.0,
            0.0,
            0,
            Some(preset.id),
            None,
            None,
            None,
            preset.card_corner_radius,
            preset.button_corner_radius,
        );
        let light = AppearancePaletteBuilder::build(
            false,
            Some(preset.accent_hex),
            1.0,
            Some(preset.recommended_backdrop),
            1.0,
            0.0,
            0,
            Some(preset.id),
            None,
            None,
            None,
            preset.card_corner_radius,
            preset.button_corner_radius,
        );
        assert!(dark.is_dark);
        assert!(!light.is_dark);
        assert_ne!(dark.window_surface, light.window_surface);
        assert_ne!(dark.card_border, light.card_border);
        assert_eq!(dark.primary_button_fg(), iced::Color::WHITE);
        assert_eq!(light.primary_button_fg(), iced::Color::WHITE);
    }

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
    use jdi_desktop::i18n::lookup_exact;

    let mut loc = Localization::new("vi");
    assert_eq!(loc.effective(), Language::Vi);
    assert_eq!(loc.tr("Nav_AddUrl"), "Thêm URL");

    loc.set_language(Language::En);
    assert_eq!(loc.tr("Nav_AddUrl"), "Add URL");

    let concrete_langs = [
        Language::En,
        Language::Vi,
        Language::Ru,
        Language::Ja,
        Language::Ko,
        Language::Th,
        Language::De,
    ];
    let core_keys = [
        "Nav_AddUrl",
        "Nav_Settings",
        "Sidebar_Status",
        "Inspector_Title",
        "BrowserPopup_DownloadNow",
        "BrowserPopup_MinimizeToMain",
        "Settings_Tab_Appearance",
        "Settings_Diag_DetailedLog",
        "Tools_Section_Title",
        "Tray_Quit",
        "Donate_WindowTitle",
        "Glass_Ios26LiquidGlass",
        "Update_BtnDownloadNow",
        "About_Summary",
    ];
    for &lang in &concrete_langs {
        loc.set_language(lang);
        for &key in &core_keys {
            let exact = lookup_exact(lang, key)
                .unwrap_or_else(|| panic!("Missing i18n key '{key}' for {lang:?}"));
            assert!(!exact.trim().is_empty());
            assert_eq!(loc.tr(key), exact);
        }
    }

    // Verify Japanese, Korean, and Thai resolve to full-glyph fonts instead of Latin-only faces
    jdi_desktop::theme::set_active_font_family("Noto Sans");
    for &cjk_or_th in &[Language::Ja, Language::Ko, Language::Th] {
        jdi_desktop::theme::set_active_language(cjk_or_th);
        let f = jdi_desktop::theme::ui_regular();
        assert_ne!(f.family, iced::font::Family::Name("Noto Sans"));
    }
    jdi_desktop::theme::set_active_language(Language::En);
}

#[test]
fn test_format_helpers_and_headless_ui_filtering_state() {
    assert_eq!(format_bytes(1536), "1.5 KB");
    assert_eq!(format_bytes(2 * 1024 * 1024), "2.00 MB");
    assert_eq!(format_bytes(3 * 1024 * 1024 * 1024), "3.00 GB");
    assert_eq!(format_size_pair(0, -1), "0 B");
    assert_eq!(format_size_pair(0, 0), "0 B");
    assert_eq!(format_speed(2.0 * 1024.0 * 1024.0), "2.00 MB/s");
    assert_eq!(format_speed_cell(0.0), "—");
    assert_eq!(format_speed_cell(2.0 * 1024.0 * 1024.0), "2.00 MB/s");
    assert_eq!(
        extract_url_host("https://release-assets.githubusercontent.com/foo/bar.exe"),
        "release-assets.githubusercontent.com"
    );
    assert_eq!(protocol_label(DownloadProtocol::Http), "Http");
    assert_eq!(protocol_label(DownloadProtocol::Media), "Media");
    assert_eq!(protocol_label(DownloadProtocol::Torrent), "Torrent");
    assert_eq!(format_eta(Some(3661.0)), "1:01:01");
    assert_eq!(
        file_type_badge("movie.mp4", DownloadProtocol::Http).0,
        "MP4"
    );
    assert_eq!(
        file_type_badge("JustDownIt_Setup.exe", DownloadProtocol::Http).0,
        "EXE"
    );
    assert_eq!(
        file_type_badge("linux.iso", DownloadProtocol::Torrent).0,
        "TOR"
    );

    let mut app = JustDownItApp::new_headless(PortableSettings::default());
    assert!(!app.categories_expanded);
    assert!(app.segment_tray_expanded);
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
        make_item(
            "4",
            "queued.bin",
            "General",
            DownloadProtocol::Http,
            DownloadStatus::Queued,
            "main",
        ),
    ];

    let counts = app.sidebar_counts();
    assert_eq!(counts.all, 4);
    assert_eq!(counts.active, 1);
    assert_eq!(counts.completed, 1);
    assert_eq!(counts.queued, 1);
    assert_eq!(counts.media_all, 1);
    assert_eq!(counts.torrent_all, 1);
    assert_eq!(counts.torrent_seeding, 1);

    let _ = app.update(Message::SetSidebarFilter(SidebarFilter::Queued));
    assert_eq!(app.filtered_downloads().len(), 1);
    assert_eq!(app.filtered_downloads()[0].id, "4");

    // Inline Dynamic Segments tray toggles cleanly and falls back to stored chunks when idle.
    let _ = app.update(Message::ToggleSegmentTray);
    assert!(!app.segment_tray_expanded);
    let _ = app.update(Message::ToggleSegmentTray);
    assert!(app.segment_tray_expanded);
    let _ = app.update(Message::SelectDownload("3".into()));
    let _ = app.update(Message::ChunksLoaded(
        "3".into(),
        vec![jdi_core::models::ChunkSnapshot {
            chunk_index: 0,
            start_offset: 0,
            end_offset: 999,
            current_offset: 1000,
            state: jdi_core::models::ChunkState::Completed,
        }],
    ));
    assert_eq!(app.selected_chunks().len(), 1);
    assert_eq!(app.selected_chunks()[0].current_offset, 1000);

    // V1 Vietnamese localization checks
    let vi = Localization::new("vi");
    assert_eq!(vi.tr("Filter_All"), "Tất cả tác vụ");
    assert_eq!(vi.tr("Filter_Failed"), "Thất bại");
    assert_eq!(vi.tr("Filter_Queued"), "Đang chờ");
    assert_eq!(vi.tr("Mode_Single"), "Chọn 1");
    assert_eq!(vi.tr("Mode_Bulk"), "Chọn hàng loạt");
    assert_eq!(vi.tr("Inspector_CopyUrl"), "Sao chép link");
    assert_eq!(vi.tr("Donate_Tier_10k"), "Bánh mì");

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

    // Out-of-range input is clamped in draft_settings and normalized when saved (1..=48).
    let _ = app.update(Message::SettingsMaxConnChanged("99".into()));
    assert_eq!(app.draft_max_conn_text, "99");
    assert_eq!(app.draft_settings.default_max_connections, 48);

    let _ = app.update(Message::SettingsSave);
    assert_eq!(app.settings.default_max_connections, 48);
    assert_eq!(app.draft_max_conn_text, "48");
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

#[test]
fn test_ui_polish_filename_truncation_status_i18n_and_shadow_free_cards() {
    use jdi_desktop::format::{status_label, truncate_filename};

    // Short names are untouched; long names preserve their extension.
    assert_eq!(truncate_filename("short.zip", 44), "short.zip");
    let long_name = "COAST BREEZE - LUNA'S JOURNEY (EPISODE 73) DIRECTOR CUT.mp4";
    let truncated = truncate_filename(long_name, 44);
    assert!(truncated.chars().count() <= 44);
    assert!(truncated.ends_with(".mp4"));
    assert!(truncated.contains("..."));

    // Status pill localization in Vietnamese & English.
    let loc_vi = Localization::new("vi");
    assert_eq!(status_label(&loc_vi, DownloadStatus::Completed), "Hoàn tất");
    assert_eq!(
        status_label(&loc_vi, DownloadStatus::Downloading),
        "Đang tải"
    );
    let loc_en = Localization::new("en");
    assert_eq!(
        status_label(&loc_en, DownloadStatus::Completed),
        "Completed"
    );

    // Card containers stay shadow-free to avoid iced_wgpu 0.13 quad-shadow corruption.
    for preset in BUILT_IN_PRESETS {
        let s = PortableSettings {
            theme_preset: preset.id.to_string(),
            ..Default::default()
        };
        let pal = AppearancePaletteBuilder::from_settings(&s);
        let style = pal.card_container();
        assert_eq!(style.shadow.blur_radius, 0.0);
        let row_hover = pal.download_row_button(true, iced::widget::button::Status::Hovered);
        assert_ne!(
            row_hover.background,
            Some(iced::Background::Color(pal.accent)),
            "selected+hovered row must stay subtly tinted, never solid neon accent"
        );
        let _ = pal.pick_list_menu_style();
        let _ = pal.tooltip_container();
    }
}

#[test]
fn test_sdf_icons_settings_cancel_and_mini_widget_opt_in() {
    use jdi_desktop::i18n::Language;
    use jdi_desktop::state::WindowKind;
    use jdi_desktop::widgets::icons::{icon, IconKind};

    // Mini widget is opt-in by default so no ghost AlwaysOnTop popup appears unexpectedly.
    let defaults = PortableSettings::default();
    assert!(!defaults.enable_mini_widget);

    // Every analytic-SDF icon rasterizes and caches cleanly without fontdb or SVG dependencies.
    let all_icons = [
        IconKind::Minimize,
        IconKind::Maximize,
        IconKind::Close,
        IconKind::Plus,
        IconKind::Play,
        IconKind::Pause,
        IconKind::Stop,
        IconKind::Settings,
        IconKind::ChevronDown,
        IconKind::ChevronRight,
        IconKind::ChevronUp,
        IconKind::Info,
        IconKind::Folder,
        IconKind::Refresh,
        IconKind::Trash,
        IconKind::Heart,
        IconKind::Activity,
        IconKind::Layers,
        IconKind::Download,
        IconKind::CheckCircle,
        IconKind::AlertCircle,
        IconKind::Film,
        IconKind::Magnet,
        IconKind::Archive,
        IconKind::Swap,
        IconKind::Clock,
        IconKind::Tag,
        IconKind::Copy,
        IconKind::Palette,
        IconKind::Sparkle,
        IconKind::Plug,
        IconKind::Terminal,
        IconKind::Leaf,
        IconKind::Sliders,
        IconKind::Bolt,
        IconKind::Search,
    ];
    for kind in all_icons {
        let _elem: iced::Element<'_, Message> = icon(kind, 14.0, iced::Color::WHITE);
    }

    // Closing Settings without saving reverts unsaved language preview back to saved settings.
    let mut app = JustDownItApp::new_headless(PortableSettings {
        language: "en".to_string(),
        ..PortableSettings::default()
    });
    let settings_id = iced::window::Id::unique();
    app.windows.insert(settings_id, WindowKind::Settings);
    assert_eq!(app.loc.effective(), Language::En);
    let _ = app.update(Message::SettingsSelectLanguage(Language::Vi));
    assert_eq!(app.loc.effective(), Language::Vi);
    let _ = app.update(Message::WindowCloseRequested(settings_id));
    assert_eq!(app.loc.effective(), Language::En);
    assert_eq!(app.draft_settings.language, "en");
    let _ = app.update(Message::WindowClosed(settings_id));
    assert_eq!(app.loc.effective(), Language::En);
}

#[test]
fn test_brand_assets_mode_toast_donate_tiers_and_tray_i18n() {
    use jdi_core::models::DownloadPerformanceMode;
    use jdi_desktop::widgets::brand::{app_icon_handle, app_window_icon, donate_qr_handle};

    // Embedded brand AppIcon and all 5 VietQR handles initialize cleanly.
    let _ = app_icon_handle();
    assert!(app_window_icon().is_some());
    for i in 0..5 {
        let _ = donate_qr_handle(i);
    }

    // Switching download mode spawns floating ModeToast (NOT layout-shifting status_banner)
    // using the configured duration from Settings.
    let mut app = JustDownItApp::new_headless(PortableSettings {
        language: "vi".to_string(),
        mode_toast_duration_ms: 3000,
        ..PortableSettings::default()
    });
    let _ = app.update(Message::SetPerformanceMode(DownloadPerformanceMode::Turbo));
    assert!(app.status_banner.is_none());
    let toast = app.mode_toast.as_ref().expect("mode toast should open");
    assert_eq!(toast.mode, DownloadPerformanceMode::Turbo);
    assert_eq!(toast.duration_ms, 3000);
    assert!(app.has_active_animation());

    // Changing toast duration preset in Settings updates draft & text buffer.
    let _ = app.update(Message::SettingsModeToastPreset(1500));
    assert_eq!(app.draft_settings.mode_toast_duration_ms, 1500);
    assert_eq!(app.draft_mode_toast_secs_text, "1.5");

    // Donate tier selection & copy feedback work cleanly.
    let _ = app.update(Message::DonateSelectTier(3));
    assert_eq!(app.donate_selected_tier, 3);
    let _ = app.update(Message::DonateCopyField("59182087777".into()));
    assert!(app
        .donate_copied_feedback
        .as_deref()
        .is_some_and(|s| s.contains("59182087777")));

    // Tray & About & Donate localization keys exist in Vietnamese.
    assert_eq!(app.loc.tr("Tray_ModeSubmenu"), "Chuyển nhanh chế độ tải");
    assert_eq!(app.loc.tr("Donate_Tier_500k"), "Ban phước ban lộc");
    assert_eq!(app.loc.tr("About_DonateBtn"), "Ủng hộ tác giả (Donate)");
}

#[test]
fn test_arial_font_glass_materials_layout_browser_tools_and_update_dialog() {
    use jdi_core::media::updater::ManagedToolId;
    use jdi_core::updates::github_updater::UpdateTransferStage;
    use jdi_desktop::theme::GlassMaterial;

    // 1. Default theme is BraunTactile (Light, #F05819) & default font is embedded Noto Sans.
    let def = PortableSettings::default();
    assert_eq!(def.theme_preset, "BraunTactile");
    assert_eq!(def.theme, "Light");
    assert_eq!(def.accent_color_hex, "#F05819");
    assert_eq!(def.font_family_name, "Noto Sans");
    let mut app = JustDownItApp::new_headless(def);
    assert_eq!(app.palette.font_family, "Noto Sans");
    assert_eq!(app.palette.chrome_style, OsChromeStyle::BraunTactile);

    let _ = app.update(Message::SettingsSelectFont("Verdana".into()));
    assert_eq!(app.draft_settings.font_family_name, "Verdana");
    assert_eq!(app.palette.font_family, "Verdana");

    // 2. Layout sliders & custom colors update palette live.
    let _ = app.update(Message::SettingsSidebarWidthChanged(280.0));
    let _ = app.update(Message::SettingsNavWidthChanged(260.0));
    let _ = app.update(Message::SettingsCardMaxWidthChanged(1200.0));
    let _ = app.update(Message::SettingsTabPaddingChanged(20.0));
    let _ = app.update(Message::SettingsCardPaddingChanged(18.0));
    let _ = app.update(Message::SettingsSurfaceColorChanged("#112233".into()));
    assert!((app.palette.sidebar_width - 280.0).abs() < 0.01);
    assert!((app.palette.settings_nav_width - 260.0).abs() < 0.01);
    assert!((app.palette.card_max_width - 1200.0).abs() < 0.01);
    assert!((app.palette.tab_padding_x - 20.0).abs() < 0.01);
    assert!((app.palette.card_padding - 18.0).abs() < 0.01);

    // 3. All 5 Glass Materials (Solid, Win7Aero, Win10Acrylic, Ios26LiquidGlass, MacOsTahoeGlass).
    for &mat in GlassMaterial::ALL {
        let _ = app.update(Message::SettingsSelectGlassMaterial(mat));
        assert_eq!(app.palette.glass_material, mat);
        assert_eq!(app.draft_settings.window_backdrop, mat.id());
        // Must remain shadow-free for iced_wgpu safety.
        assert_eq!(app.palette.card_container().shadow.blur_radius, 0.0);
    }

    // Reset restores BraunTactile, Noto Sans & Solid defaults.
    let _ = app.update(Message::SettingsResetAppearance);
    assert_eq!(app.draft_settings.theme_preset, "BraunTactile");
    assert_eq!(app.draft_settings.theme, "Light");
    assert_eq!(app.draft_settings.font_family_name, "Noto Sans");
    assert_eq!(app.palette.font_family, "Noto Sans");
    assert_eq!(app.palette.chrome_style, OsChromeStyle::BraunTactile);
    assert_eq!(app.palette.glass_material, GlassMaterial::Solid);

    // 4. Browser extension interception rules update cleanly.
    let _ = app.update(Message::SettingsExtMinSizeChanged("15".into()));
    let _ = app.update(Message::SettingsExtIgnoredChanged(
        "localhost, internal.lan".into(),
    ));
    assert_eq!(app.draft_settings.extension_intercept_min_size_mb, 15);
    assert_eq!(
        app.draft_settings.extension_ignored_domains,
        "localhost, internal.lan"
    );

    // 5. Companion tools catalog has 6 distinct tools.
    assert_eq!(ManagedToolId::ALL.len(), 6);

    // 6. AppUpdateUiState computes transfer progress cleanly.
    app.app_update_ui.stage = UpdateTransferStage::Downloading;
    app.app_update_ui.downloaded_bytes = 25_000_000;
    app.app_update_ui.total_bytes = 50_000_000;
    assert!((app.app_update_ui.progress_fraction() - 0.5).abs() < 0.001);
}

#[test]
fn test_tool_transfer_mini_drawer_auto_hides_and_detailed_log_toggle() {
    use jdi_core::media::updater::{ManagedToolId, ToolDownloadProgress, ToolTransferStage};
    use jdi_desktop::state::ToolTransferUiState;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let mut app = JustDownItApp::new_headless(PortableSettings::default());

    // Simulate 5 tools downloading concurrently — EVERY tool must keep its own independent drawer!
    let five_tools = [
        ManagedToolId::YtDlp,
        ManagedToolId::Ffmpeg,
        ManagedToolId::Ffprobe,
        ManagedToolId::Deno,
        ManagedToolId::Aria2c,
    ];
    for &tool in &five_tools {
        let init =
            ToolDownloadProgress::initial(tool, ToolTransferStage::Downloading, "Downloading...");
        let mut ui = ToolTransferUiState::new(tool, init);
        for i in 1..=50 {
            ui.update(ToolDownloadProgress {
                tool_id: tool,
                stage: ToolTransferStage::Downloading,
                downloaded_bytes: i * 1024,
                total_bytes: 50 * 1024,
                speed_bps: (i as f64) * 1000.0,
                percent: (i as f32) * 2.0,
                message: "Downloading...".into(),
            });
        }
        assert_eq!(ui.speed_samples().len(), ToolTransferUiState::MAX_SAMPLES);
        app.active_tool_transfers.insert(tool, ui);
        app.tool_busy.insert(tool, "Downloading...".into());
        app.tool_cancel_flags
            .insert(tool, Arc::new(AtomicBool::new(false)));
    }
    assert_eq!(app.active_tool_transfers.len(), 5);

    // Finishing tool #1 MUST collapse ONLY tool #1 while tools #2..#5 stay open & untouched!
    let _ = app.update(Message::SettingsToolOpFinished(
        ManagedToolId::YtDlp,
        Ok("Installed yt-dlp".into()),
    ));
    assert!(!app
        .active_tool_transfers
        .contains_key(&ManagedToolId::YtDlp));
    assert_eq!(app.active_tool_transfers.len(), 4);
    assert!(!app.tool_busy.contains_key(&ManagedToolId::YtDlp));
    assert!(app.tool_busy.contains_key(&ManagedToolId::Ffmpeg));

    // Failing tool #2 MUST record an inline error for tool #2 only, while tools #3..#5 remain active.
    let _ = app.update(Message::SettingsToolOpFinished(
        ManagedToolId::Ffmpeg,
        Err("HTTP 503".into()),
    ));
    assert_eq!(
        app.tool_errors
            .get(&ManagedToolId::Ffmpeg)
            .map(String::as_str),
        Some("HTTP 503")
    );
    assert_eq!(app.active_tool_transfers.len(), 3);
    let _ = app.update(Message::SettingsToolDismissError(ManagedToolId::Ffmpeg));
    assert!(!app.tool_errors.contains_key(&ManagedToolId::Ffmpeg));

    // Cancelling tool #3 flips ONLY tool #3's cancel flag and clears cleanly without an error banner.
    let _ = app.update(Message::SettingsToolCancel(ManagedToolId::Deno));
    assert!(app
        .tool_cancel_flags
        .get(&ManagedToolId::Deno)
        .unwrap()
        .load(Ordering::Acquire));
    let _ = app.update(Message::SettingsToolOpFinished(
        ManagedToolId::Deno,
        Err("operation canceled".into()),
    ));
    assert!(!app.active_tool_transfers.contains_key(&ManagedToolId::Deno));
    assert!(!app.tool_errors.contains_key(&ManagedToolId::Deno));
    assert_eq!(app.active_tool_transfers.len(), 2);

    // Detailed activity log toggle updates settings and refreshes preview.
    let _ = app.update(Message::SettingsToggleDetailedLog(true));
    assert!(app.settings.enable_detailed_activity_log);
    assert!(app.draft_settings.enable_detailed_activity_log);
    assert!(app
        .activity_log_preview
        .contains("Detailed file activity logging enabled"));
    let _ = app.update(Message::SettingsToggleDetailedLog(false));
    assert!(!app.settings.enable_detailed_activity_log);
}

#[test]
fn test_browser_popup_live_progress_minimize_and_60fps_drawer_animations() {
    use jdi_desktop::state::BrowserPopupForm;
    use jdi_desktop::theme::{ease_out_expo, ease_out_quint, smooth_damp};
    use std::collections::{HashMap, VecDeque};

    // 1. Easing & smooth_damp math invariants
    assert_eq!(ease_out_expo(0.0), 0.0);
    assert_eq!(ease_out_expo(1.0), 1.0);
    assert!(ease_out_expo(0.5) > 0.9);
    assert_eq!(ease_out_quint(0.0), 0.0);
    assert_eq!(ease_out_quint(1.0), 1.0);
    let stepped = smooth_damp(0.0, 1.0, 16.0, 0.016);
    assert!(stepped > 0.15 && stepped < 0.40);
    assert_eq!(smooth_damp(0.999, 1.0, 16.0, 0.016), 1.0);

    // 2. Headless app drawer animations (categories, segment tray, sidebar view transition)
    let mut app = JustDownItApp::new_headless(PortableSettings::default());
    app.settings.enable_animations = true;
    assert!(!app.categories_expanded);
    assert_eq!(app.categories_anim_t, 0.0);

    let _ = app.update(Message::ToggleCategoriesExpanded);
    assert!(app.categories_expanded);
    assert!(app.has_active_animation());
    for _ in 0..80 {
        app.last_anim_tick = Some(std::time::Instant::now() - std::time::Duration::from_millis(16));
        let _ = app.update(Message::AnimTick);
    }
    assert!((app.categories_anim_t - 1.0).abs() < 0.01);

    // Switching sidebar filter updates instantaneously without triggering wasteful full-window repaints
    let _ = app.update(Message::SetSidebarFilter(SidebarFilter::Completed));
    assert_eq!(app.sidebar_filter, SidebarFilter::Completed);
    assert!(!app.has_active_animation());

    // 3. BrowserPopup: Phase 1 (Confirm) -> Phase 2 (Integrated Live Progress) -> Minimize to Main
    app.browser_popup = Some(BrowserPopupForm {
        url: "https://example.com/archive.zip".into(),
        filename: "archive.zip".into(),
        save_dir: "C:\\Downloads".into(),
        category: "Archives".into(),
        reported_size: 42_000_000,
        headers: HashMap::new(),
        cookies: None,
        active_download_id: None,
        starting: true,
        error: None,
        speed_samples: VecDeque::from(vec![0.0; 42]),
    });

    let _ = app.update(Message::BrowserPopupEnqueued(Ok((
        "dl-popup-1".into(),
        "archive.zip".into(),
    ))));
    let bp = app
        .browser_popup
        .as_ref()
        .expect("popup stays open in live progress mode");
    assert_eq!(bp.active_download_id.as_deref(), Some("dl-popup-1"));
    assert!(!bp.starting);
    assert_eq!(app.selected_download_id.as_deref(), Some("dl-popup-1"));

    // Minimize to Main closes popup state and keeps the task selected for Main Window
    let _ = app.update(Message::BrowserPopupMinimizeToMain);
    assert!(app.browser_popup.is_none());
    assert_eq!(app.selected_download_id.as_deref(), Some("dl-popup-1"));
}

#[test]
fn test_cjk_thai_advanced_shaping_and_v1_settings_parity_controls() {
    use jdi_core::models::{DownloadPerformanceMode, PostProcessActionType};
    use jdi_desktop::theme::{needs_advanced_shaping, set_active_language};

    // 1. Complex-script & CJK/Thai shaping detection works even when active UI is English.
    set_active_language(Language::En);
    assert!(!needs_advanced_shaping("JustDownIt V2 — 12.50 MB/s"));
    assert!(needs_advanced_shaping("日本語 (Japanese)"));
    assert!(needs_advanced_shaping("한국어 (Korean)"));
    assert!(needs_advanced_shaping("ภาษาไทย (Thai)"));

    for lang in [Language::Ja, Language::Ko, Language::Th] {
        set_active_language(lang);
        assert!(needs_advanced_shaping("ASCII text in CJK/Thai mode"));
    }
    set_active_language(Language::En);

    // 2. V1 Settings parity controls (Engine & Tuning + Per-Site Rules + Post-Processing templates)
    let mut app = JustDownItApp::new_headless(PortableSettings::default());
    let _ = app.update(Message::SettingsTogglePerTypeFolders(true));
    assert!(app.draft_settings.enable_per_type_default_folders);

    let _ = app.update(Message::SettingsSetDraftPerformanceMode(
        DownloadPerformanceMode::Heavy24x7,
    ));
    assert_eq!(
        app.draft_settings.performance_mode,
        DownloadPerformanceMode::Heavy24x7
    );
    assert!(app.draft_settings.prevent_sleep_while_downloading);
    assert!(app.draft_settings.auto_reconnect_on_network_drop);

    let _ = app.update(Message::SettingsStepMinFreeDisk(128));
    assert_eq!(app.draft_settings.minimum_free_disk_space_mb, 640);
    let _ = app.update(Message::SettingsStepReadTimeout(5));
    assert_eq!(app.draft_settings.read_timeout_seconds, 25);

    // Per-Site Rules add, toggle, remove
    let _ = app.update(Message::SettingsSiteRuleDomainChanged("mega.nz".into()));
    let _ = app.update(Message::SettingsSiteRuleMaxConnChanged("8".into()));
    let _ = app.update(Message::SettingsSiteRuleSpeedLimitChanged("2048".into()));
    let _ = app.update(Message::SettingsSiteRuleSeqToggled(true));
    let _ = app.update(Message::SettingsAddSiteRule);
    assert_eq!(app.draft_settings.site_rules.len(), 1);
    assert_eq!(app.draft_settings.site_rules[0].domain_pattern, "mega.nz");
    assert_eq!(app.draft_settings.site_rules[0].max_connections, Some(8));
    assert_eq!(
        app.draft_settings.site_rules[0].speed_limit_bps,
        Some(2048 * 1024)
    );
    let sr_id = app.draft_settings.site_rules[0].id.clone();
    let _ = app.update(Message::SettingsToggleSiteRule(sr_id.clone()));
    assert!(!app.draft_settings.site_rules[0].is_enabled);
    let _ = app.update(Message::SettingsRemoveSiteRule(sr_id));
    assert!(app.draft_settings.site_rules.is_empty());

    // Post-Processing quick template + edit + save
    let _ = app.update(Message::SettingsPpApplyTemplate(0));
    assert_eq!(
        app.pp_rule_draft_action,
        PostProcessActionType::ConvertMedia
    );
    assert_eq!(app.pp_rule_draft_format, "mp3");
    let _ = app.update(Message::SettingsPpRuleOverwriteChanged(true));
    let _ = app.update(Message::SettingsAddPpRule);
    assert_eq!(app.draft_settings.custom_post_process_rules.len(), 1);
    assert!(app.draft_settings.custom_post_process_rules[0].overwrite_original);
}

#[test]
fn test_visible_rows_limit_windowing_and_filter_reset() {
    let mut app = JustDownItApp::new_headless(PortableSettings::default());
    assert_eq!(app.visible_rows_limit, 100);

    let _ = app.update(Message::LoadMoreDownloads);
    assert_eq!(app.visible_rows_limit, 200);

    let _ = app.update(Message::SearchChanged("ubuntu".to_string()));
    assert_eq!(app.visible_rows_limit, 100);

    let _ = app.update(Message::ShowAllDownloads);
    assert_eq!(app.visible_rows_limit, usize::MAX);

    let _ = app.update(Message::SetSidebarFilter(SidebarFilter::Completed));
    assert_eq!(app.visible_rows_limit, 100);
}

#[test]
fn test_v105_upgrades_donate_update_chart_context_menu_fonts_and_mode_profiles() {
    use jdi_core::eco::eco_power::{compute_policy, PowerProfile};
    use jdi_core::models::DownloadPerformanceMode;
    use jdi_desktop::i18n::{lookup_exact, Language};
    use jdi_desktop::state::{performance_mode_index, SettingsTab, WindowKind};
    use jdi_desktop::theme::{FONT_PRESETS, NOTO_SANS_BOLD_TTF, NOTO_SANS_REGULAR_TTF};
    use jdi_desktop::widgets::speed_graph::continuous_grid_speed_graph;

    // 1. Embedded Noto Sans Regular & Bold TTFs are valid TrueType fonts & Vietnamese presets exist
    assert!(NOTO_SANS_REGULAR_TTF.starts_with(&[0x00, 0x01, 0x00, 0x00]));
    assert!(NOTO_SANS_BOLD_TTF.starts_with(&[0x00, 0x01, 0x00, 0x00]));
    assert_eq!(FONT_PRESETS[0], "Noto Sans");
    assert!(FONT_PRESETS.contains(&"Be Vietnam Pro"));
    assert!(FONT_PRESETS.contains(&"Inter"));
    assert!(FONT_PRESETS.contains(&"Open Sans"));
    assert!(FONT_PRESETS.contains(&"IBM Plex Sans"));
    assert!(FONT_PRESETS.contains(&"Plus Jakarta Sans"));
    assert!(FONT_PRESETS.contains(&"Lexend"));

    // 2. Donate tier switching never triggers tab_transition bounce
    let mut app = JustDownItApp::new_headless(PortableSettings::default());
    app.tab_transition_t = 1.0;
    let _ = app.update(Message::DonateSelectTier(2));
    assert_eq!(app.donate_selected_tier, 2);
    assert_eq!(app.tab_transition_t, 1.0);

    // 3. App Update routes inline into Settings -> Updates (no separate popup) + grid speed samples
    let _ = app.update(Message::SettingsOpenUpdateDialog);
    assert_eq!(app.settings_tab, SettingsTab::Updates);
    assert!(!app.windows.values().any(|k| *k == WindowKind::AppUpdate));
    for s in [120_000.0, 540_000.0, 1_800_000.0, 2_400_000.0] {
        app.app_update_ui.push_speed_sample(s);
    }
    assert_eq!(app.app_update_ui.speed_samples.len(), 4);
    let _chart: iced::Element<'_, Message> = continuous_grid_speed_graph(
        &app.app_update_ui.speed_samples,
        76.0,
        app.palette.accent_vivid,
        app.palette.card_border,
        app.palette.graph_bg,
    );

    // 4. Right-click context menu & smooth scroll dismissal
    app.downloads.push(make_item(
        "ctx-1",
        "dataset.tar.gz",
        "Archives",
        DownloadProtocol::Http,
        DownloadStatus::Paused,
        "main",
    ));
    let main_id = iced::window::Id::unique();
    let secondary_id = iced::window::Id::unique();
    app.windows.insert(main_id, WindowKind::Main);
    app.windows.insert(secondary_id, WindowKind::AddDownload);
    let _ = app.update(Message::MainWindowResized(
        main_id,
        iced::Size::new(1400.0, 900.0),
    ));
    let _ = app.update(Message::MainWindowResized(
        secondary_id,
        iced::Size::new(660.0, 580.0),
    ));
    assert_eq!(app.main_window_size, iced::Size::new(1400.0, 900.0));
    let _ = app.update(Message::CursorMoved(
        main_id,
        iced::Point::new(340.0, 220.0),
    ));
    let _ = app.update(Message::OpenRowContextMenu("ctx-1".into()));
    assert_eq!(app.selected_download_id.as_deref(), Some("ctx-1"));
    assert_eq!(
        app.context_menu.as_ref().map(|c| c.download_id.as_str()),
        Some("ctx-1")
    );
    let _ = app.update(Message::OpenWindow(WindowKind::TaskDetails("ctx-1".into())));
    assert!(app.context_menu.is_none());
    let _ = app.update(Message::OpenRowContextMenu("ctx-1".into()));
    // Spurious 0px viewport scroll right after right-click MUST NOT dismiss the context menu!
    let _ = app.update(Message::DownloadListScrolled(0.0));
    assert!(app.context_menu.is_some());
    // Real scroll AFTER opening grace window dismisses the context menu cleanly.
    if let Some(ctx) = &mut app.context_menu {
        ctx.opened_at = std::time::Instant::now() - std::time::Duration::from_millis(500);
    }
    let _ = app.update(Message::DownloadListScrolled(48.0));
    assert!(app.context_menu.is_none());
    assert!(app.last_list_scroll_at.is_some());

    // Verify IndigoBento uses crisp white text on solid accent selected badges
    let indigo_pal = AppearancePaletteBuilder::build(
        false,
        None,
        1.0,
        Some("None"),
        1.0,
        0.0,
        0,
        Some("IndigoBento"),
        None,
        None,
        None,
        14.0,
        10.0,
    );
    assert!(indigo_pal.sidebar_selected_uses_solid_accent());
    assert_eq!(
        indigo_pal.count_badge_container(true).text_color,
        Some(iced::Color::WHITE)
    );

    // Verify SettingsSave snaps mode_slide_pos when animations are disabled
    let mut anim_off_app = JustDownItApp::new_headless(PortableSettings {
        enable_animations: false,
        ..PortableSettings::default()
    });
    let _ = anim_off_app.update(Message::SettingsSetDraftPerformanceMode(
        DownloadPerformanceMode::Turbo,
    ));
    let _ = anim_off_app.update(Message::SettingsSave);
    assert_eq!(
        anim_off_app.mode_slide_pos,
        performance_mode_index(DownloadPerformanceMode::Turbo) as f32
    );

    // 5. Continuous sliding 5-mode pill & per-mode customizable Settings profiles
    assert_eq!(
        app.mode_slide_pos,
        performance_mode_index(DownloadPerformanceMode::Auto) as f32
    );
    let _ = app.update(Message::SetPerformanceMode(DownloadPerformanceMode::Eco));
    assert!(app.has_active_animation());
    let _ = app.update(Message::SettingsSetDraftPerformanceMode(
        DownloadPerformanceMode::Eco,
    ));
    let _ = app.update(Message::SettingsModeProfileStepConns(2));
    let _ = app.update(Message::SettingsModeProfileStepConcurrent(1));
    let _ = app.update(Message::SettingsModeProfileStepSpeedCap(1024));
    let eco_prof = app
        .draft_settings
        .performance_mode_profiles
        .profile(DownloadPerformanceMode::Eco);
    assert_eq!(eco_prof.max_connections, 8);
    assert_eq!(eco_prof.max_concurrent_downloads, 2);
    assert_eq!(eco_prof.speed_limit_kbps, 1024);

    // Verify eco_power::compute_policy honors the custom per-mode profile & Auto threshold
    let pol = compute_policy(
        &app.draft_settings,
        PowerProfile::Ac,
        false,
        1,
        false,
        16,
        100 * 1024 * 1024,
        1,
    );
    assert_eq!(pol.effective_mode, DownloadPerformanceMode::Eco);
    assert_eq!(pol.max_connections, 8);
    assert_eq!(pol.max_concurrent_files, 2);

    let _ = app.update(Message::SettingsResetModeProfiles);
    assert_eq!(
        app.draft_settings
            .performance_mode_profiles
            .profile(DownloadPerformanceMode::Eco)
            .max_connections,
        6
    );

    // 6. All 19 new v1.0.5 context menu & mode-config i18n keys exist across all 7 languages
    let new_keys = [
        "Ctx_RetryRestart",
        "Ctx_OpenFile",
        "Ctx_OpenFolder",
        "Ctx_CopyUrl",
        "Ctx_CopyFilename",
        "Ctx_RefreshAddress",
        "Ctx_Properties",
        "Ctx_RemoveFromList",
        "Ctx_DeleteWithFile",
        "ModeCfg_PanelTitle",
        "ModeCfg_Connections",
        "ModeCfg_Concurrent",
        "ModeCfg_SpeedCap",
        "ModeCfg_EcoQos",
        "ModeCfg_PreventSleep",
        "ModeCfg_AutoBattery",
        "ModeCfg_AutoMinimized",
        "ModeCfg_AutoTurboMb",
        "ModeCfg_ResetBtn",
    ];
    for lang in [
        Language::En,
        Language::Vi,
        Language::Ja,
        Language::Ko,
        Language::De,
        Language::Ru,
        Language::Th,
    ] {
        for key in new_keys {
            assert!(
                lookup_exact(lang, key).is_some(),
                "Missing v1.0.5 key '{key}' in {lang:?}"
            );
        }
    }
}

#[test]
fn test_v106_hotfix_context_menu_update_guard_task_details_and_audio_scanner() {
    use jdi_core::media::embedded_resolver::EmbeddedMediaStreamResolver;
    use jdi_core::media::parser::MediaFormatOption;
    use jdi_core::updates::github_updater::{AppUpdateInfo, UpdateTransferStage};
    use jdi_desktop::i18n::{lookup_exact, Language};
    use jdi_desktop::state::WindowKind;
    use jdi_desktop::widgets::speed_graph::waveform_progress_speed_graph;

    let mut app = JustDownItApp::new_headless(PortableSettings::default());

    // 1. Updater MUST refuse downloading when already on latest version (even when download_url is present)
    app.update_info = Some(AppUpdateInfo {
        current_version: "1.0.6".into(),
        latest_version: "1.0.6".into(),
        is_update_available: false,
        release_title: "JustDownIt V2 v1.0.6".into(),
        release_notes: "Notes".into(),
        published_at: "2027-01-01T00:00:00Z".into(),
        release_page_url: "https://github.com/longtygu/JustDownIt_V2_Rust/releases/tag/v1.0.6"
            .into(),
        download_url: Some("https://example.com/setup.exe".into()),
        asset_name: Some("setup.exe".into()),
        asset_size_bytes: 15_000_000,
        expected_sha256: None,
        status_message: "Up to date".into(),
    });
    let _ = app.update(Message::AppUpdateStartDownload);
    assert_eq!(app.app_update_ui.stage, UpdateTransferStage::Idle);
    assert!(!app.update_details_expanded);

    // Toggle update details drawer & render waveform progress chart
    let _ = app.update(Message::ToggleUpdateDetailsExpanded);
    assert!(app.update_details_expanded);
    let _wave: iced::Element<'_, Message> = waveform_progress_speed_graph(
        &[250_000.0, 900_000.0, 1_500_000.0],
        62.5,
        1.2,
        82.0,
        app.palette.accent_vivid,
        app.palette.card_border,
        app.palette.graph_bg,
    );

    // 2. Audio scanner discovers <a href="...mp3">, <enclosure url="...flac">, <audio src="...wav">, inline .opus
    let html = r#"
        <html><head><title>Podcast & Music Page</title></head><body>
            <a href="https://cdn.example.com/audio/episode01.mp3">Download MP3</a>
            <enclosure url="https://cdn.example.com/audio/master.flac" type="audio/flac" />
            <audio src="/tracks/voice_sample.wav"></audio>
            <script>var track = "https://cdn.example.com/audio/live_mix.opus?token=1";</script>
        </body></html>
    "#;
    let base = url::Url::parse("https://music.example.com/album").unwrap();
    let res = EmbeddedMediaStreamResolver::extract_from_html(html, &base);
    let urls: Vec<&str> = res
        .candidates
        .iter()
        .map(|c| c.stream_url.as_str())
        .collect();
    assert!(urls.iter().any(|u| u.ends_with("episode01.mp3")));
    assert!(urls.iter().any(|u| u.ends_with("master.flac")));
    assert!(urls.iter().any(|u| u.ends_with("voice_sample.wav")));
    assert!(urls.iter().any(|u| u.contains("live_mix.opus")));
    assert!(res.candidates.iter().all(|c| c.stream_kind == "audio"));

    let audio_fmt = MediaFormatOption {
        format_id: "direct-audio-1".into(),
        ext: "flac".into(),
        height: None,
        width: None,
        fps: None,
        vcodec: None,
        acodec: Some("flac".into()),
        dynamic_range: None,
        filesize_bytes: Some(24_000_000),
        display_label: "[AUDIO] FLAC · master.flac".into(),
        direct_url: Some("https://cdn.example.com/audio/master.flac".into()),
        audio_bitrate_kbps: Some(950),
    };
    assert!(audio_fmt.is_audio_only());

    // 3. Task Details state handles preview, SHA-256, and virus scan results cleanly
    let _ = app.update(Message::OpenWindow(WindowKind::TaskDetails("dl-42".into())));
    assert_eq!(app.task_details_state.download_id, "dl-42");
    let _ = app.update(Message::TaskDetailsSha256Finished(
        "dl-42".into(),
        Ok("a".repeat(64)),
    ));
    assert!(matches!(
        app.task_details_state.sha256_result,
        Some(Ok(ref h)) if h.len() == 64
    ));
    let _ = app.update(Message::TaskDetailsVirusFinished(
        "dl-42".into(),
        Ok((true, "Clean — 0 threats".into())),
    ));
    assert!(matches!(
        app.task_details_state.virus_result,
        Some(Ok((true, _)))
    ));

    // 4. All 29 new v1.0.6 i18n keys exist across all 7 languages
    let v106_keys = [
        "Update_AlreadyLatestBanner",
        "Update_NewAvailableBanner",
        "Update_BtnDownloadShort",
        "Update_BtnDetailsShort",
        "Details_LivePreviewTitle",
        "Details_PreviewAudioReady",
        "Details_PreviewVideoReady",
        "Details_BtnLiveStream",
        "Details_FileOnDisk",
        "Details_FilePending",
        "Details_FieldName",
        "Details_FieldDiskName",
        "Details_FieldSize",
        "Details_FieldType",
        "Details_FieldDate",
        "Details_FieldSource",
        "Details_FieldPath",
        "Details_FieldSha256",
        "Details_FieldVirus",
        "Details_ShaComputing",
        "Details_NotCheckedYet",
        "Details_VirusScanning",
        "Details_NotScannedYet",
        "Details_BtnOpenFile",
        "Details_BtnOpenLocation",
        "Details_BtnVirusScan",
        "Details_BtnCheckSha",
        "Details_BtnRemoveList",
        "Details_BtnDeleteDisk",
    ];
    for lang in [
        Language::En,
        Language::Vi,
        Language::Ja,
        Language::Ko,
        Language::De,
        Language::Ru,
        Language::Th,
    ] {
        for key in v106_keys {
            assert!(
                lookup_exact(lang, key).is_some(),
                "Missing v1.0.6 key '{key}' in {lang:?}"
            );
        }
    }
}

#[test]
fn test_v107_perf_monitor_chart_styles_media_bitrate_and_i18n_parity() {
    use jdi_core::media::parser::{MediaFormatOption, MediaInfo};
    use jdi_desktop::i18n::{lookup_exact, Language};
    use jdi_desktop::state::{
        is_wheel_scrolling_recently, last_cursor_position, record_cursor_position,
        record_wheel_scroll, DiagnosticsSubTab,
    };
    use jdi_desktop::widgets::speed_graph::{telemetry_chart, ChartStyle};
    use jdi_platform::telemetry::AppResourceSnapshot;

    let mut app = JustDownItApp::new_headless(PortableSettings::default());
    assert_eq!(app.settings.chart_style, "TaskManager");
    assert_eq!(app.active_chart_style(), ChartStyle::TaskManager);

    // 1. All 5 ChartStyle modes roundtrip & render cleanly into cached RGBA images
    let samples = [100_000.0, 500_000.0, 1_250_000.0, 900_000.0, 2_100_000.0];
    for &style in ChartStyle::ALL {
        assert_eq!(ChartStyle::from_id(style.id()), style);
        let _ = app.update(Message::SettingsSelectChartStyle(style));
        assert_eq!(app.draft_settings.chart_style, style.id());
        let _el: iced::Element<'_, Message> = telemetry_chart(
            &samples,
            None,
            80.0,
            style,
            app.palette.accent,
            app.palette.card_border,
            app.palette.graph_bg,
        );
    }

    // 2. Lock-free cursor & wheel tracking work without dispatching Iced messages
    record_cursor_position(iced::Point::new(345.5, 220.25));
    assert_eq!(
        last_cursor_position(),
        Some(iced::Point::new(345.5, 220.25))
    );
    record_wheel_scroll();
    assert!(is_wheel_scrolling_recently(1000));

    // 3. Diagnostics sub-tab switching & TelemetrySampled history update
    assert_eq!(app.diagnostics_sub_tab, DiagnosticsSubTab::Performance);
    let _ = app.update(Message::SetDiagnosticsSubTab(
        DiagnosticsSubTab::StorageLogs,
    ));
    assert_eq!(app.diagnostics_sub_tab, DiagnosticsSubTab::StorageLogs);
    let _ = app.update(Message::SetDiagnosticsSubTab(
        DiagnosticsSubTab::Performance,
    ));
    assert_eq!(app.diagnostics_sub_tab, DiagnosticsSubTab::Performance);
    let _ = app.update(Message::TelemetrySampled(AppResourceSnapshot {
        app_cpu_pct: 4.5,
        system_cpu_pct: 18.2,
        app_ram_bytes: 96 * 1024 * 1024,
        app_commit_bytes: 120 * 1024 * 1024,
        system_ram_used_bytes: 8 * 1024 * 1024 * 1024,
        system_ram_total_bytes: 16 * 1024 * 1024 * 1024,
        disk_read_bps: 1024.0,
        disk_write_bps: 4096.0,
        handle_count: 256,
        thread_count: 14,
        uptime_secs: 42,
    }));
    assert!((app.perf_cpu_history.back().copied().unwrap_or(0.0) - 4.5).abs() < 0.01);
    assert!((app.perf_ram_mb_history.back().copied().unwrap_or(0.0) - 96.0).abs() < 0.01);

    // 4. MediaProbed auto-selects max detected audio bitrate & allows entering higher custom bitrate
    let media_info = MediaInfo {
        source_url: "https://www.youtube.com/watch?v=demo107".into(),
        title: "Full Demo Track Name".into(),
        uploader: Some("Demo Author".into()),
        duration: Some(std::time::Duration::from_secs(185)),
        thumbnail_url: None,
        formats: vec![
            MediaFormatOption {
                format_id: "140".into(),
                ext: "m4a".into(),
                height: None,
                width: None,
                fps: None,
                vcodec: None,
                acodec: Some("aac".into()),
                dynamic_range: None,
                filesize_bytes: Some(3_000_000),
                display_label: "Audio · M4A".into(),
                direct_url: None,
                audio_bitrate_kbps: Some(128),
            },
            MediaFormatOption {
                format_id: "251".into(),
                ext: "webm".into(),
                height: None,
                width: None,
                fps: None,
                vcodec: None,
                acodec: Some("opus".into()),
                dynamic_range: None,
                filesize_bytes: Some(4_100_000),
                display_label: "Audio · OPUS".into(),
                direct_url: None,
                audio_bitrate_kbps: Some(160),
            },
        ],
        subtitles: Vec::new(),
        resolved_stream_url: None,
        resolved_referer: None,
        extractor: Some("YouTube".into()),
    };
    let _ = app.update(Message::MediaProbed(Ok(media_info)));
    assert_eq!(app.media_form.max_detected_audio_bitrate_kbps, Some(160));
    assert_eq!(app.media_form.audio_bitrate_text, "160");
    // User enters higher bitrate (320 > 160) -> allowed cleanly; UI triggers warning badge
    let _ = app.update(Message::MediaAudioBitrateChanged("320".into()));
    assert_eq!(app.media_form.audio_bitrate_text, "320");

    // 5. 100% i18n key parity across ALL 7 languages for all new v1.0.7 keys
    let v107_keys = [
        "Action_Pause",
        "Action_Resume",
        "Titlebar_UpdatePrefix",
        "Toolbar_SearchPlaceholder",
        "Update_Cancel",
        "Update_InstallNow",
        "Common_Clear",
        "Common_New",
        "Common_Unknown",
        "Dialog_Legal_Title",
        "Appearance_Chart_Title",
        "Appearance_Chart_LivePreview",
        "Chart_Style_TaskManager",
        "Chart_Style_TaskManager_Desc",
        "Chart_Style_SmoothWave",
        "Chart_Style_SmoothWave_Desc",
        "Chart_Style_BarHistogram",
        "Chart_Style_BarHistogram_Desc",
        "Chart_Style_MinimalLine",
        "Chart_Style_MinimalLine_Desc",
        "Chart_Style_Oscilloscope",
        "Chart_Style_Oscilloscope_Desc",
        "Diag_SubTab_Performance",
        "Diag_SubTab_StorageLogs",
        "Diag_Perf_SysSpecTitle",
        "Diag_Perf_AppResTitle",
        "Diag_Perf_CpuCard",
        "Diag_Perf_RamCard",
        "Diag_Perf_NetCard",
        "Diag_Perf_DiskCard",
        "Settings_About_LicenseLine",
        "Settings_About_DisclaimerNote",
        "Media_AudioOnly",
        "Media_AudioBitrateLabel",
        "Media_SourceMaxBitrate",
        "Media_BitrateNotGuaranteed",
        "Media_SaveLocationBtn",
        "Media_FormatsFoundSuffix",
        "Media_Col_Id",
        "Media_Col_Quality",
        "Media_Col_Format",
        "Media_Col_Size",
        "Media_LiveSpeed",
        "Media_BtnInspect",
        "Media_DownloadBtn",
        "Add_UrlLabel",
        "Batch_TemplateLabel",
        "Conv_ModeConvert",
        "Torrent_StartBtn",
        "RemoteZip_InspectBtn",
        "Refresh_SubmitBtn",
        "Queue_ConfigTitle",
        "Rule_EditorTitle",
        "Power_ExecuteNow",
        "DropZone_Hint",
        "Legal_AcceptBtn",
    ];
    for lang in [
        Language::En,
        Language::Vi,
        Language::Ja,
        Language::Ko,
        Language::De,
        Language::Ru,
        Language::Th,
    ] {
        for key in v107_keys {
            assert!(
                lookup_exact(lang, key).is_some(),
                "Missing v1.0.7 key '{key}' in {lang:?}"
            );
        }
    }
}
