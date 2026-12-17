use iced::alignment::Vertical;
use iced::widget::{
    button, checkbox, column, container, horizontal_space, pick_list, progress_bar, row,
    scrollable, text, text_input, Column,
};
use iced::{window, Element, Length};

use crate::i18n::Language;
use crate::state::{
    JustDownItApp, LegalDocTab, Message, SettingsTab, ThemeCategoryFilter, WindowKind,
};
use crate::theme::{AppearancePaletteBuilder, BUILT_IN_PRESETS};
use crate::widgets::titlebar::themed_titlebar;

pub fn view(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    let titlebar = themed_titlebar(
        &p,
        loc.tr("Settings_Title").to_string(),
        false,
        true,
        None,
        Message::DragWindow(window_id),
        Message::MinimizeWindow(window_id),
        Message::MaximizeWindow(window_id),
        Message::WindowCloseRequested(window_id),
    );

    let tabs = [
        (SettingsTab::General, loc.tr("Settings_Tab_General")),
        (SettingsTab::Appearance, loc.tr("Settings_Tab_Appearance")),
        (SettingsTab::Downloads, loc.tr("Settings_Tab_Downloads")),
        (
            SettingsTab::PostProcessing,
            loc.tr("Settings_Tab_PostProcessing"),
        ),
        (
            SettingsTab::Integrations,
            loc.tr("Settings_Tab_Integrations"),
        ),
        (SettingsTab::Updates, loc.tr("Settings_Tab_Updates")),
        (SettingsTab::Diagnostics, loc.tr("Settings_Tab_Diagnostics")),
        (SettingsTab::About, loc.tr("Settings_Tab_About")),
    ];

    let mut nav_col = Column::new().spacing(4);
    for (tab, label) in tabs {
        let active = app.settings_tab == tab;
        nav_col = nav_col.push(
            button(text(label).size(12.5))
                .width(Length::Fill)
                .padding([8, 10])
                .style(move |_, st| p.sidebar_item_button(active, st))
                .on_press(Message::SetSettingsTab(tab)),
        );
    }

    let left_rail = container(nav_col)
        .width(Length::Fixed(210.0))
        .height(Length::Fill)
        .padding(10)
        .style(move |_| p.card_container());

    let content: Element<'_, Message> = match app.settings_tab {
        SettingsTab::General => tab_general(app),
        SettingsTab::Appearance => tab_appearance(app),
        SettingsTab::Downloads => tab_downloads(app),
        SettingsTab::PostProcessing => tab_post_processing(app),
        SettingsTab::Integrations => tab_integrations(app),
        SettingsTab::Updates => tab_updates(app),
        SettingsTab::Diagnostics => tab_diagnostics(app),
        SettingsTab::About => tab_about(app),
    };

    let main_area = row![
        left_rail,
        scrollable(container(content).width(Length::Fill).padding([4, 8]))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_, st| p.scrollable_style(st)),
    ]
    .spacing(12)
    .padding(14)
    .height(Length::Fill);

    let footer = container(
        row![
            text("JustDownIt V2 — Settings")
                .size(11.5)
                .color(p.text_muted),
            horizontal_space(),
            button(text(loc.tr("Settings_Cancel")).size(12.5))
                .padding([7, 16])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(text(loc.tr("Settings_Save")).size(12.5))
                .padding([7, 18])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::SettingsSave),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .padding([10, 14])
    .width(Length::Fill)
    .style(move |_| p.panel_container());

    container(column![titlebar, main_area, footer])
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.surface_container())
        .into()
}

fn tab_general(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;

    container(
        column![
            text("General & Desktop Integration")
                .size(15)
                .color(p.text_primary),
            checkbox("Enable floating Taskbar Mini Widget", s.enable_mini_widget)
                .on_toggle(Message::SettingsToggleMiniWidget),
            checkbox("Enable always-on-top Drag & Drop Zone", s.enable_drop_zone)
                .on_toggle(Message::SettingsToggleDropZone),
            checkbox(
                "Prompt confirmation popup on browser download capture",
                s.prompt_on_browser_download
            )
            .on_toggle(Message::SettingsTogglePromptBrowser),
            checkbox(
                "Monitor clipboard automatically for URLs & magnet links",
                s.enable_clipboard_monitor
            )
            .on_toggle(Message::SettingsToggleClipboard),
            checkbox(
                "Show native OS toast notifications on completion",
                s.enable_toast_notifications
            )
            .on_toggle(Message::SettingsToggleToasts),
            checkbox(
                "Minimize to System Tray when closing main window",
                s.minimize_to_tray_on_close
            )
            .on_toggle(Message::SettingsToggleMinimizeTray),
            checkbox(
                "Launch JustDownIt V2 automatically on OS startup (--minimized)",
                s.start_with_windows
            )
            .on_toggle(Message::SettingsToggleAutostart),
            checkbox(
                "Automatically check GitHub Releases for updates on startup",
                s.auto_check_for_updates
            )
            .on_toggle(Message::SettingsToggleAutoUpdates),
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container())
    .into()
}

fn tab_appearance(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;
    let loc = &app.loc;

    let lang_card = container(
        row![
            column![
                text("Language / Ngôn ngữ").size(14).color(p.text_primary),
                text("Instant live switching across 7 languages without restart.")
                    .size(11.5)
                    .color(p.text_secondary),
            ]
            .spacing(3),
            horizontal_space(),
            pick_list(
                Language::ALL,
                Some(Language::from_code(&s.language)),
                Message::SettingsSelectLanguage
            )
            .width(Length::Fixed(240.0)),
        ]
        .align_y(Vertical::Center),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let renderer_card = container(
        column![
            text(loc.tr("Settings_Renderer_Title"))
                .size(14)
                .color(p.text_primary),
            checkbox(loc.tr("Settings_Renderer_Gpu"), s.enable_gpu_acceleration)
                .on_toggle(Message::SettingsToggleGpu),
        ]
        .spacing(8),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let filtered = app.filtered_presets();
    let active_preset = AppearancePaletteBuilder::resolve_preset(Some(&s.theme_preset));
    let preview_palette = AppearancePaletteBuilder::from_settings(s);

    let mut preset_list = Column::new().spacing(4);
    for preset in filtered {
        let selected = preset.id.eq_ignore_ascii_case(&s.theme_preset);
        preset_list = preset_list.push(
            button(
                row![
                    text(preset.picker_label()).size(12),
                    horizontal_space(),
                    text(preset.recommended_mode).size(10.5).color(p.text_muted),
                ]
                .align_y(Vertical::Center),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(move |_, st| p.sidebar_item_button(selected, st))
            .on_press(Message::SettingsSelectThemePreset(preset.id.to_string())),
        );
    }

    // Side-by-Side Live Preview card
    let live_preview = container(
        column![
            text("Live Theme & OS Chrome Preview")
                .size(12.5)
                .color(preview_palette.text_primary),
            container(
                row![
                    text(active_preset.display_name)
                        .size(11.5)
                        .color(preview_palette.title_bar_text),
                    horizontal_space(),
                    text(active_preset.chrome_style.chrome_badge_label())
                        .size(10)
                        .color(preview_palette.title_bar_text),
                ]
                .align_y(Vertical::Center)
            )
            .padding([6, 10])
            .width(Length::Fill)
            .style(move |_| iced::widget::container::Style {
                background: Some(iced::Background::Color(preview_palette.title_bar_start)),
                text_color: Some(preview_palette.title_bar_text),
                border: iced::Border {
                    color: preview_palette.card_border,
                    width: 1.0,
                    radius: preview_palette.card_radius.into(),
                },
                shadow: iced::Shadow::default(),
            }),
            text(active_preset.description)
                .size(11.5)
                .color(preview_palette.text_secondary),
            container(
                column![
                    text("ubuntu-24.04-desktop-amd64.iso — 72.4%")
                        .size(11.5)
                        .color(preview_palette.text_primary),
                    progress_bar(0.0..=100.0, 72.4)
                        .height(Length::Fixed(10.0))
                        .style(move |_| preview_palette.progress_bar_style()),
                ]
                .spacing(6),
            )
            .padding(10)
            .width(Length::Fill)
            .style(move |_| preview_palette.inner_card_container()),
            row![
                text("Mode:").size(12).color(p.text_secondary),
                button(text("Dark").size(11.5))
                    .padding([4, 12])
                    .style(move |_, st| {
                        p.secondary_button(!s.theme.eq_ignore_ascii_case("Light"), st)
                    })
                    .on_press(Message::SettingsSetThemeMode("Dark".into())),
                button(text("Light").size(11.5))
                    .padding([4, 12])
                    .style(move |_, st| {
                        p.secondary_button(s.theme.eq_ignore_ascii_case("Light"), st)
                    })
                    .on_press(Message::SettingsSetThemeMode("Light".into())),
                horizontal_space(),
                text("Accent:").size(11.5).color(p.text_secondary),
                text_input("#2563EB", &s.accent_color_hex)
                    .on_input(Message::SettingsAccentChanged)
                    .width(Length::Fixed(96.0))
                    .padding([4, 8])
                    .size(11.5)
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        ]
        .spacing(10),
    )
    .padding(12)
    .width(Length::FillPortion(5))
    .style(move |_| preview_palette.card_container());

    let studio_card = container(
        column![
            row![
                text(format!(
                    "Theme & OS Skin Studio ({} Built-in Presets)",
                    BUILT_IN_PRESETS.len()
                ))
                .size(14.5)
                .color(p.text_primary),
                horizontal_space(),
                button(text("Import (JSON / Base16 / pywal)").size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsImportTheme),
                button(text("Export JSON").size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsExportTheme),
                button(text(loc.tr("Settings_Reset")).size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsResetAppearance),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            row![
                button(text("All (25)").size(11.5))
                    .padding([4, 10])
                    .style(move |_, st| {
                        p.secondary_button(
                            app.theme_category_filter == ThemeCategoryFilter::All,
                            st,
                        )
                    })
                    .on_press(Message::SetThemeCategoryFilter(ThemeCategoryFilter::All)),
                button(text("OS Skins (15)").size(11.5))
                    .padding([4, 10])
                    .style(move |_, st| {
                        p.secondary_button(
                            app.theme_category_filter == ThemeCategoryFilter::OsSkin,
                            st,
                        )
                    })
                    .on_press(Message::SetThemeCategoryFilter(ThemeCategoryFilter::OsSkin)),
                button(text("Styles (10)").size(11.5))
                    .padding([4, 10])
                    .style(move |_, st| {
                        p.secondary_button(
                            app.theme_category_filter == ThemeCategoryFilter::Style,
                            st,
                        )
                    })
                    .on_press(Message::SetThemeCategoryFilter(ThemeCategoryFilter::Style)),
            ]
            .spacing(6),
            row![
                scrollable(preset_list)
                    .width(Length::FillPortion(4))
                    .height(Length::Fixed(270.0))
                    .style(move |_, st| p.scrollable_style(st)),
                live_preview,
            ]
            .spacing(12),
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![lang_card, studio_card, renderer_card]
        .spacing(12)
        .into()
}

fn tab_downloads(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;

    container(
        column![
            text("Downloads & Adaptive Engine")
                .size(15)
                .color(p.text_primary),
            row![
                text("Default Save Directory:")
                    .size(12)
                    .color(p.text_secondary)
                    .width(Length::Fixed(180.0)),
                text_input("Download directory", &s.default_download_directory)
                    .on_input(Message::SettingsDownloadDirChanged)
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
                button(text("Browse...").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsBrowseDownloadDir),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                text("Max Connections / File (1-32):")
                    .size(12)
                    .color(p.text_secondary)
                    .width(Length::Fixed(220.0)),
                text_input("16", &app.draft_max_conn_text)
                    .on_input(Message::SettingsMaxConnChanged)
                    .width(Length::Fixed(100.0))
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                text("Max Concurrent Downloads (1-16):")
                    .size(12)
                    .color(p.text_secondary)
                    .width(Length::Fixed(220.0)),
                text_input("3", &app.draft_max_concurrent_text)
                    .on_input(Message::SettingsMaxConcurrentChanged)
                    .width(Length::Fixed(100.0))
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                text("Global Speed Limit (KiB/s, 0=Unlimited):")
                    .size(12)
                    .color(p.text_secondary)
                    .width(Length::Fixed(220.0)),
                text_input("0", &app.draft_global_limit_text)
                    .on_input(Message::SettingsGlobalLimitChanged)
                    .width(Length::Fixed(120.0))
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                text("Disk Backpressure RAM Cap (MiB):")
                    .size(12)
                    .color(p.text_secondary)
                    .width(Length::Fixed(220.0)),
                text_input("128", &app.draft_ram_cap_text)
                    .on_input(Message::SettingsRamCapChanged)
                    .width(Length::Fixed(100.0))
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        ]
        .spacing(12),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container())
    .into()
}

fn tab_post_processing(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;

    let base_card = container(
        column![
            text("Post-Download Automation & Security")
                .size(15)
                .color(p.text_primary),
            checkbox(
                "Auto-extract archives (.zip, .7z, .tar.gz, .rar) with Zip-Slip & Zip-Bomb guard",
                s.auto_extract_archives
            )
            .style(move |_, st| p.checkbox_style(st))
            .on_toggle(Message::SettingsToggleAutoExtract),
            checkbox(
                "Scan completed downloads with OS antivirus (Defender / ClamAV)",
                s.scan_with_windows_defender
            )
            .style(move |_, st| p.checkbox_style(st))
            .on_toggle(Message::SettingsToggleVirusScan),
            checkbox(
                "Auto-convert downloaded media with FFmpeg",
                s.auto_convert_media
            )
            .style(move |_, st| p.checkbox_style(st))
            .on_toggle(Message::SettingsToggleAutoConvert),
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let mut rules_col = Column::new().spacing(6);
    if s.custom_post_process_rules.is_empty() {
        rules_col = rules_col.push(
            text("No custom domain rules configured yet. Example: domain 'youtube.com, tiktok.com' -> convert .webm to .mp4.")
                .size(11.5)
                .color(p.text_muted),
        );
    } else {
        for rule in &s.custom_post_process_rules {
            let id_toggle = rule.id.clone();
            let id_remove = rule.id.clone();
            rules_col = rules_col.push(
                container(
                    row![
                        checkbox("", rule.is_enabled)
                            .style(move |_, st| p.checkbox_style(st))
                            .on_toggle(move |_| Message::SettingsTogglePpRule(id_toggle.clone())),
                        column![
                            text(&rule.name).size(12).color(p.text_primary),
                            text(rule.summary_text()).size(11).color(p.text_secondary),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        button(text("Delete").size(11))
                            .padding([4, 9])
                            .style(move |_, st| p.colored_button(p.danger, st))
                            .on_press(Message::SettingsRemovePpRule(id_remove)),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                )
                .padding([6, 10])
                .width(Length::Fill)
                .style(move |_| p.inner_card_container()),
            );
        }
    }

    let domain_rules_card = container(
        column![
            text("Domain-Scoped Custom Post-Processing Rules (v0.3.1)")
                .size(14.5)
                .color(p.text_primary),
            row![
                text_input("Rule name (optional)", &app.pp_rule_draft_name)
                    .on_input(Message::SettingsPpRuleNameChanged)
                    .width(Length::FillPortion(2))
                    .padding([5, 8])
                    .style(move |_, st| p.text_input_style(st)),
                text_input(
                    "Domain (e.g. youtube.com, *.tiktok.com)",
                    &app.pp_rule_draft_domain
                )
                .on_input(Message::SettingsPpRuleDomainChanged)
                .width(Length::FillPortion(3))
                .padding([5, 8])
                .style(move |_, st| p.text_input_style(st)),
                text_input("Exts (.webm,.mkv)", &app.pp_rule_draft_exts)
                    .on_input(Message::SettingsPpRuleExtsChanged)
                    .width(Length::Fixed(110.0))
                    .padding([5, 8])
                    .style(move |_, st| p.text_input_style(st)),
                text_input("To (mp4/mp3)", &app.pp_rule_draft_format)
                    .on_input(Message::SettingsPpRuleFormatChanged)
                    .width(Length::Fixed(84.0))
                    .padding([5, 8])
                    .style(move |_, st| p.text_input_style(st)),
                button(text("+ Add").size(12))
                    .padding([5, 12])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::SettingsAddPpRule),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            rules_col,
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![base_card, domain_rules_card].spacing(12).into()
}

fn tab_integrations(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;

    let browser_card = container(
        column![
            text("Browser Extension & Native Messaging Host")
                .size(14.5)
                .color(p.text_primary),
            text("Registers com.justdownit.nativehost across Chrome, Edge, Brave, Vivaldi, Cốc Cốc & Firefox.")
                .size(11.5)
                .color(p.text_secondary),
            row![
                button(text("Auto-Detect & Install NativeHost").size(12.5))
                    .padding([7, 14])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::SettingsInstallBrowsers),
                text(&app.browser_install_summary)
                    .size(11.5)
                    .color(p.text_secondary),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let web_card = container(
        column![
            text("LAN Remote Web UI, Aria2 JSON-RPC & MCP Server")
                .size(14.5)
                .color(p.text_primary),
            checkbox(
                "Enable opt-in LAN Remote Web UI (http://0.0.0.0:17890)",
                s.remote_web_api_enabled
            )
            .on_toggle(Message::SettingsToggleRemoteWeb),
            row![
                text("Port:").size(12).color(p.text_secondary),
                text_input("17890", &app.draft_remote_port_text)
                    .on_input(Message::SettingsRemoteWebPortChanged)
                    .width(Length::Fixed(90.0))
                    .padding([5, 8])
                    .style(move |_, st| p.text_input_style(st)),
                button(text("Regenerate 256-bit API Key").size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsGenerateApiKey),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            text(if s.remote_web_api_key.is_empty() {
                "API Key: (not generated yet)".to_string()
            } else {
                format!(
                    "API Key: {}... (stored encrypted at rest)",
                    &s.remote_web_api_key[..s.remote_web_api_key.len().min(12)]
                )
            })
            .size(11.5)
            .color(p.text_muted),
            checkbox("Enable Aria2 JSON-RPC (/jsonrpc)", s.enable_aria2_rpc)
                .on_toggle(Message::SettingsToggleAria2),
            checkbox(
                "Enable Model Context Protocol Server (HTTP /mcp + Local Stdio MCP & CLI)",
                s.enable_mcp_server
            )
            .style(move |_, st| p.checkbox_style(st))
            .on_toggle(Message::SettingsToggleMcp),
            container(
                column![
                    row![
                        text("AI Agents (Stdio MCP) & Scriptable CLI (Zero Open Ports)")
                            .size(12.5)
                            .color(p.text_primary),
                        horizontal_space(),
                        button(text("Copy MCP JSON Config").size(11))
                            .padding([4, 10])
                            .style(move |_, st| p.secondary_button(false, st))
                            .on_press(Message::SettingsCopyMcpSnippet),
                    ]
                    .align_y(Vertical::Center),
                    text(format!(
                        "Helper binary: {}   |   CLI: jdi-native-host add <url> --wait | list | pause --all | limit 2M",
                        app.native_host_binary_path().display()
                    ))
                    .size(11)
                    .color(p.text_secondary),
                ]
                .spacing(4),
            )
            .padding(10)
            .width(Length::Fill)
            .style(move |_| p.inner_card_container()),
        ]
        .spacing(9),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let debrid_card = container(
        column![
            text("Debrid Cloud Resolver (Opt-In)")
                .size(14.5)
                .color(p.text_primary),
            checkbox("Enable Debrid resolver", s.enable_debrid)
                .on_toggle(Message::SettingsToggleDebrid),
            row![
                text("Provider:").size(12).color(p.text_secondary),
                text_input(
                    "RealDebrid / AllDebrid / Premiumize / TorBox",
                    &s.debrid_provider
                )
                .on_input(Message::SettingsDebridProviderChanged)
                .width(Length::Fixed(220.0))
                .padding([5, 8])
                .style(move |_, st| p.text_input_style(st)),
                text("API Key:").size(12).color(p.text_secondary),
                text_input("Encrypted at rest", &s.debrid_api_key)
                    .secure(true)
                    .on_input(Message::SettingsDebridKeyChanged)
                    .width(Length::Fill)
                    .padding([5, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        ]
        .spacing(9),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![browser_card, web_card, debrid_card]
        .spacing(12)
        .into()
}

fn tab_updates(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;

    let status_txt = app
        .update_info
        .as_ref()
        .map(|u| u.status_message.clone())
        .unwrap_or_else(|| format!("Current Version: v{}", env!("CARGO_PKG_VERSION")));

    let yt_status = app
        .backend
        .as_ref()
        .map(|b| b.tool_updater.yt_dlp_status().is_installed)
        .unwrap_or(false);
    let ff_status = app
        .backend
        .as_ref()
        .map(|b| b.tool_updater.ffmpeg_status().is_installed)
        .unwrap_or(false);

    container(
        column![
            text("Application & Media Tool Updates")
                .size(15)
                .color(p.text_primary),
            text(status_txt).size(12.5).color(p.text_secondary),
            row![
                button(text("Check GitHub Releases").size(12.5))
                    .padding([7, 14])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::SettingsCheckAppUpdate),
                button(text("Open GitHub Repo").size(12.5))
                    .padding([7, 14])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenExternalUrl(
                        "https://github.com/longtygu/JustDownIt_V2_Rust".into()
                    )),
            ]
            .spacing(8),
            text(format!(
                "yt-dlp: {}   |   FFmpeg: {}",
                if yt_status {
                    "Installed"
                } else {
                    "Not installed"
                },
                if ff_status {
                    "Installed"
                } else {
                    "Not installed"
                }
            ))
            .size(12.5)
            .color(p.text_primary),
            row![
                button(text("Download / Update yt-dlp (SHA-256 Verified)").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsUpdateYtDlp),
                button(text("Download / Update FFmpeg").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsUpdateFfmpeg),
            ]
            .spacing(8),
        ]
        .spacing(12),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container())
    .into()
}

fn tab_diagnostics(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;

    let base_dir = app.boot.paths.base_dir().display().to_string();
    let portable = app.boot.paths.is_portable_mode();

    container(
        column![
            text("Diagnostics & Storage Health")
                .size(15)
                .color(p.text_primary),
            text(format!("Data Directory: {base_dir}"))
                .size(12)
                .color(p.text_secondary),
            text(format!(
                "Storage Mode: {}   |   Renderer: {}",
                if portable {
                    "Portable"
                } else {
                    "User Local AppData / XDG"
                },
                if app.settings.enable_gpu_acceleration {
                    "GPU (wgpu)"
                } else {
                    "CPU (tiny-skia)"
                }
            ))
            .size(12)
            .color(p.text_secondary),
            row![
                button(text("Checkpoint SQLite WAL").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsCheckpointWal),
                button(text("Open Data Folder").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenExternalUrl(base_dir)),
            ]
            .spacing(8),
        ]
        .spacing(12),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container())
    .into()
}

fn tab_about(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let accepted = app.has_accepted_legal_notice();

    let about_card = container(
        column![
            text(format!("JustDownIt V2 — v{}", env!("CARGO_PKG_VERSION")))
                .size(18)
                .color(p.text_primary),
            text("Pure-Rust cross-platform high-speed download manager (Windows, Linux, macOS).")
                .size(12.5)
                .color(p.text_secondary),
            text("Engine: Tokio + Zero-Merge Sparse Disk I/O + Dynamic 512 KiB Work-Stealing + SQLite WAL + librqbit + yt-dlp + FFmpeg + iced.")
                .size(12)
                .color(p.text_muted),
            row![
                button(text("GitHub Repository").size(12.5))
                    .padding([7, 14])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::OpenExternalUrl(
                        "https://github.com/longtygu/JustDownIt_V2_Rust".into()
                    )),
                button(text("Support Project").size(12.5))
                    .padding([7, 14])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenWindow(WindowKind::Donate)),
            ]
            .spacing(8),
        ]
        .spacing(12),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let legal_card = container(
        column![
            text("Legal, License & Privacy Compliance")
                .size(15)
                .color(p.text_primary),
            text(format!(
                "Licensed under Apache License, Version 2.0  |  Copyright 2026 Longtygu  |  Terms Status: {}",
                if accepted { "Accepted (v1.0)" } else { "Pending Acceptance" }
            ))
            .size(12)
            .color(p.text_secondary),
            text("JustDownIt V2 is a neutral download utility (zero telemetry, no DRM circumvention). External tools (yt-dlp, FFmpeg) are downloaded optionally from official upstream releases.")
                .size(11.5)
                .color(p.text_muted),
            row![
                button(text("Review Legal Notice & Disclaimer").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::OpenLegalDoc(LegalDocTab::Disclaimer)),
                button(text("Apache-2.0 License").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenLegalDoc(LegalDocTab::ApacheLicense)),
                button(text("Privacy Policy").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenLegalDoc(LegalDocTab::Privacy)),
                button(text("NOTICE & 3rd-Party").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenLegalDoc(LegalDocTab::ThirdPartyNotice)),
            ]
            .spacing(8),
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![about_card, legal_card].spacing(12).into()
}
