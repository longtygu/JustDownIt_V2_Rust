use std::sync::OnceLock;

use iced::alignment::Vertical;
use iced::font::Weight;
use iced::widget::{
    button, column, container, horizontal_space, image, mouse_area, progress_bar, row, scrollable,
    stack, text_input, Column, Rule,
};
use iced::{
    mouse, window, Background, Border, Color, ContentFit, Element, Length, Padding, Shadow,
};
use jdi_core::media::converter::ShrinkPreset;
use jdi_core::media::sponsorblock::SponsorBlockMode;
use jdi_core::models::{CategoryRuleType, DownloadPerformanceMode, PostCompletionAction};
use jdi_core::torrent::engine::{filter_torrent_files, TorrentFileFilter};
use jdi_core::updates::github_updater::UpdateTransferStage;

use crate::format::{
    extract_url_host, file_type_badge, format_bytes, format_duration_opt, format_eta,
    format_size_pair, format_speed, status_color, status_label, truncate_filename,
};
use crate::state::{JustDownItApp, LegalDocTab, Message, WindowKind};
use crate::theme::{
    mode_signature_color, mono_font, ui_bold, ui_medium, ui_regular, ui_semibold, ui_text as text,
    with_alpha, FONT_MD, FONT_SM, FONT_SUBTITLE, FONT_XS,
};
use crate::widgets::brand::{app_icon_handle, donate_qr_handle};
use crate::widgets::icons::{icon, IconKind};
use crate::widgets::speed_graph::telemetry_chart;
use crate::widgets::titlebar::themed_titlebar;
use crate::widgets::toggle::themed_toggle_label;

const APACHE_2_LICENSE_TEXT: &str = include_str!("../../../../LICENSE");
const NOTICE_TEXT: &str = include_str!("../../../../NOTICE");
const DISCLAIMER_TEXT: &str = include_str!("../../../../DISCLAIMER.md");
const PRIVACY_TEXT: &str = include_str!("../../../../PRIVACY.md");
const THIRD_PARTY_TEXT: &str = include_str!("../../../../THIRD_PARTY_NOTICES.md");

pub fn view<'a>(
    app: &'a JustDownItApp,
    window_id: window::Id,
    kind: &'a WindowKind,
) -> Element<'a, Message> {
    let p = app.palette;
    let title = app.title(window_id);

    let show_chrome = !matches!(kind, WindowKind::MiniWidget | WindowKind::DropZone);
    let body: Element<'a, Message> = match kind {
        WindowKind::AddDownload => view_add_download(app, window_id),
        WindowKind::BatchDownload => view_batch_download(app, window_id),
        WindowKind::MediaDownload => view_media_download(app, window_id),
        WindowKind::MediaConverter => view_media_converter(app, window_id),
        WindowKind::TorrentSelection => view_torrent_selection(app, window_id),
        WindowKind::BrowserDownloadPopup => view_browser_popup(app),
        WindowKind::RemoteZipPicker => view_remote_zip(app, window_id),
        WindowKind::RefreshAddress(_) => view_refresh_address(app, window_id),
        WindowKind::TaskDetails(id) => view_task_details(app, window_id, id),
        WindowKind::QueueManager => view_queue_manager(app, window_id),
        WindowKind::CategoryRules => view_category_rules(app, window_id),
        WindowKind::AppUpdate => view_app_update(app, window_id),
        WindowKind::Donate => view_donate(app, window_id),
        WindowKind::LegalNotice => view_legal_notice(app, window_id),
        WindowKind::PowerCountdown => view_power_countdown(app),
        WindowKind::MiniWidget => view_mini_widget(app, window_id),
        WindowKind::DropZone => view_drop_zone(app, window_id),
        WindowKind::Main | WindowKind::Settings => text("").into(),
    };

    if !show_chrome {
        return container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| p.surface_container())
            .into();
    }

    let titlebar = themed_titlebar(
        &p,
        title,
        false,
        false,
        None,
        Message::DragWindow(window_id),
        Message::MinimizeWindow(window_id),
        Message::MaximizeWindow(window_id),
        Message::WindowCloseRequested(window_id),
    );

    container(column![
        titlebar,
        Rule::horizontal(1).style(move |_| p.divider_rule()),
        container(body).padding(16).height(Length::Fill),
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| p.surface_container())
    .into()
}

fn view_add_download(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let f = &app.add_form;

    let mut form = column![
        text(loc.tr("Add_UrlLabel"))
            .size(12)
            .color(p.text_secondary),
        text_input("https://example.com/file.zip", &f.url)
            .on_input(Message::AddUrlChanged)
            .padding([7, 10])
            .style(move |_, st| p.text_input_style(st)),
        row![
            column![
                text(loc.tr("Add_FilenameLabel"))
                    .size(11.5)
                    .color(p.text_secondary),
                text_input(loc.tr("Add_FilenamePlaceholder"), &f.filename)
                    .on_input(Message::AddFilenameChanged)
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(4)
            .width(Length::FillPortion(2)),
            column![
                text(loc.tr("Add_ConnsLabel"))
                    .size(11.5)
                    .color(p.text_secondary),
                text_input("16", &f.max_connections)
                    .on_input(Message::AddConnectionsChanged)
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(4)
            .width(Length::FillPortion(1)),
        ]
        .spacing(10),
        text(loc.tr("Add_SaveDirLabel"))
            .size(11.5)
            .color(p.text_secondary),
        row![
            text_input(loc.tr("Add_SaveDirPlaceholder"), &f.save_dir)
                .on_input(Message::AddSaveDirChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            button(
                row![
                    icon(IconKind::Folder, 12.5, Color::from_rgb8(0xFB, 0xBF, 0x24)),
                    text(loc.tr("Common_Browse")).size(12),
                ]
                .spacing(5)
                .align_y(Vertical::Center)
            )
            .padding([6, 12])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::AddBrowseDir),
        ]
        .spacing(8),
        row![
            column![
                text(loc.tr("Add_ShaLabel"))
                    .size(11.5)
                    .color(p.text_secondary),
                text_input(loc.tr("Add_ShaPlaceholder"), &f.expected_hash)
                    .on_input(Message::AddHashChanged)
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(4)
            .width(Length::Fill),
            column![
                text(loc.tr("Add_QueueLabel"))
                    .size(11.5)
                    .color(p.text_secondary),
                text_input("main", &f.queue_id)
                    .on_input(Message::AddQueueChanged)
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(4)
            .width(Length::Fixed(130.0)),
        ]
        .spacing(10),
        row![
            text_input(loc.tr("Add_RefererPlaceholder"), &f.referer)
                .on_input(Message::AddRefererChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input(loc.tr("Add_CookiePlaceholder"), &f.cookies)
                .on_input(Message::AddCookiesChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(8),
        row![
            text_input(loc.tr("Add_AuthUser"), &f.auth_user)
                .on_input(Message::AddAuthUserChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input(loc.tr("Add_AuthPass"), &f.auth_pass)
                .secure(true)
                .on_input(Message::AddAuthPassChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input(loc.tr("Add_ProxyHost"), &f.proxy_host)
                .on_input(Message::AddProxyHostChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input(loc.tr("Add_ProxyPort"), &f.proxy_port)
                .on_input(Message::AddProxyPortChanged)
                .padding([6, 8])
                .width(Length::Fixed(72.0))
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(6),
        text_input(loc.tr("Add_MirrorsPlaceholder"), &f.mirror_urls)
            .on_input(Message::AddMirrorsChanged)
            .padding([6, 8])
            .style(move |_, st| p.text_input_style(st)),
        row![
            themed_toggle_label(
                p,
                loc.tr("Add_SequentialToggle"),
                f.sequential_mode,
                Message::AddToggleSequential,
            ),
            themed_toggle_label(
                p,
                loc.tr("Add_TlsToggle"),
                f.use_tls_impersonation,
                Message::AddToggleTlsImpersonation,
            ),
        ]
        .spacing(16),
    ]
    .spacing(8);

    if let Some(err) = &f.error {
        form = form.push(text(err).size(12).color(p.danger));
    }

    let footer = row![
        horizontal_space(),
        button(
            text(loc.tr("Common_Cancel"))
                .font(ui_medium())
                .size(FONT_SM)
        )
        .padding([8, 16])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::WindowCloseRequested(window_id)),
        button(
            text(loc.tr("Common_AddPaused"))
                .font(ui_medium())
                .size(FONT_SM)
        )
        .padding([8, 16])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::AddSubmit(false)),
        button(
            text(loc.tr("Common_DownloadNow"))
                .font(ui_semibold())
                .size(FONT_MD)
        )
        .padding([8, 18])
        .style(move |_, st| p.primary_button(st))
        .on_press(Message::AddSubmit(true)),
    ]
    .spacing(8);

    column![
        scrollable(form)
            .height(Length::Fill)
            .style(move |_, st| p.scrollable_style(st)),
        footer,
    ]
    .spacing(10)
    .into()
}

fn view_batch_download(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let f = &app.batch_form;

    let mut preview = Column::new().spacing(2);
    for u in f.preview_urls.iter().take(40) {
        preview = preview.push(text(u).size(11).color(p.text_secondary));
    }

    column![
        text(loc.tr("Batch_TemplateLabel"))
            .size(12)
            .color(p.text_secondary),
        text_input("https://example.com/img_[001-020].jpg", &f.template)
            .on_input(Message::BatchTemplateChanged)
            .padding([7, 10])
            .style(move |_, st| p.text_input_style(st)),
        row![
            text_input(loc.tr("Add_SaveDirPlaceholder"), &f.save_dir)
                .on_input(Message::BatchSaveDirChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            button(
                row![
                    icon(IconKind::Folder, 12.5, Color::from_rgb8(0xFB, 0xBF, 0x24)),
                    text(loc.tr("Common_Browse")).size(12),
                ]
                .spacing(5)
                .align_y(Vertical::Center)
            )
            .padding([6, 12])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::BatchBrowseDir),
        ]
        .spacing(8),
        text(format!(
            "{} ({} URL):",
            loc.tr("Batch_PreviewLabel"),
            f.preview_urls.len()
        ))
        .size(12)
        .color(p.text_primary),
        container(
            scrollable(preview)
                .height(Length::Fill)
                .style(move |_, st| p.scrollable_style(st))
        )
        .padding(8)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.card_container()),
        row![
            horizontal_space(),
            button(text(loc.tr("Common_Cancel")).size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(
                text(format!(
                    "{} ({})",
                    loc.tr("Batch_EnqueueBtn"),
                    f.preview_urls.len()
                ))
                .size(12.5)
            )
            .padding([7, 16])
            .style(move |_, st| p.primary_button(st))
            .on_press(Message::BatchSubmit),
        ]
        .spacing(8),
    ]
    .spacing(10)
    .into()
}

fn view_media_download(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let f = &app.media_form;

    let entered_abr = f.audio_bitrate_text.trim().parse::<u32>().ok();
    let bitrate_unverified = match (entered_abr, f.max_detected_audio_bitrate_kbps) {
        (Some(val), Some(max_src)) => val > max_src,
        (Some(val), None) => val > 320,
        _ => false,
    };

    let mut controls_col = column![row![
        text_input(loc.tr("Media_FormatPlaceholder"), &f.format_id)
            .on_input(Message::MediaFormatChanged)
            .padding([6, 9])
            .width(Length::Fill)
            .style(move |_, st| p.text_input_style(st)),
        themed_toggle_label(
            p,
            loc.tr("Media_AudioOnly"),
            f.audio_only,
            Message::MediaAudioOnlyToggled,
        ),
    ]
    .spacing(10)
    .align_y(Vertical::Center),]
    .spacing(7);

    if f.audio_only {
        let mut af_row = row![text(loc.tr("Media_AudioFormatLabel"))
            .font(ui_medium())
            .size(11.5)
            .color(p.text_secondary)]
        .spacing(5)
        .align_y(Vertical::Center);
        for af in ["mp3", "m4a", "flac", "opus", "ogg", "wav"] {
            let active = f.audio_extract_format.eq_ignore_ascii_case(af);
            af_row = af_row.push(
                button(text(af.to_uppercase()).font(ui_semibold()).size(10.5))
                    .padding([3, 8])
                    .style(move |_, st| p.secondary_button(active, st))
                    .on_press(Message::MediaAudioFormatChanged(af.to_string())),
            );
        }
        controls_col = controls_col.push(af_row);

        let mut abr_row = row![
            text(loc.tr("Media_AudioBitrateLabel"))
                .font(ui_medium())
                .size(11.5)
                .color(p.text_secondary),
            text_input("192", &f.audio_bitrate_text)
                .on_input(Message::MediaAudioBitrateChanged)
                .font(mono_font(Weight::Semibold))
                .padding([4, 8])
                .width(Length::Fixed(66.0))
                .size(11.5)
                .style(move |_, st| p.text_input_style(st)),
            text("kbps").size(11.0).color(p.text_muted),
        ]
        .spacing(6)
        .align_y(Vertical::Center);

        for preset_kbps in ["128", "192", "256", "320"] {
            let active = f.audio_bitrate_text.trim() == preset_kbps;
            abr_row = abr_row.push(
                button(text(preset_kbps).font(mono_font(Weight::Normal)).size(10.5))
                    .padding([3, 7])
                    .style(move |_, st| p.secondary_button(active, st))
                    .on_press(Message::MediaAudioBitrateChanged(preset_kbps.to_string())),
            );
        }

        if let Some(max_src) = f.max_detected_audio_bitrate_kbps {
            abr_row = abr_row.push(
                text(format!(
                    "({}: {max_src} kbps)",
                    loc.tr("Media_SourceMaxBitrate")
                ))
                .size(10.5)
                .color(p.text_muted),
            );
        }

        if bitrate_unverified {
            abr_row = abr_row.push(
                container(
                    row![
                        icon(IconKind::AlertCircle, 12.0, p.warning),
                        text(loc.tr("Media_BitrateNotGuaranteed"))
                            .font(ui_semibold())
                            .size(10.8)
                            .color(p.warning)
                            .wrapping(iced::widget::text::Wrapping::None),
                    ]
                    .spacing(4)
                    .align_y(Vertical::Center),
                )
                .padding([3, 8])
                .style(move |_| p.badge_container(with_alpha(p.warning, 0.16), p.warning)),
            );
        }

        controls_col = controls_col.push(abr_row);
    }

    let sb_row = row![
        text(loc.tr("Media_SponsorBlockLabel"))
            .font(ui_medium())
            .size(11.5)
            .color(p.text_secondary),
        button(text(loc.tr("Media_SB_Off")).size(10.5))
            .padding([3, 9])
            .style(move |_, st| {
                p.secondary_button(f.sponsorblock_mode == SponsorBlockMode::Off, st)
            })
            .on_press(Message::MediaSponsorBlockChanged(SponsorBlockMode::Off)),
        button(text(loc.tr("Media_SB_Mark")).size(10.5))
            .padding([3, 9])
            .style(move |_, st| {
                p.secondary_button(f.sponsorblock_mode == SponsorBlockMode::MarkChapters, st)
            })
            .on_press(Message::MediaSponsorBlockChanged(
                SponsorBlockMode::MarkChapters,
            )),
        button(text(loc.tr("Media_SB_Remove")).size(10.5))
            .padding([3, 9])
            .style(move |_, st| {
                p.secondary_button(f.sponsorblock_mode == SponsorBlockMode::Remove, st)
            })
            .on_press(Message::MediaSponsorBlockChanged(SponsorBlockMode::Remove)),
    ]
    .spacing(6)
    .align_y(Vertical::Center);
    controls_col = controls_col.push(sb_row);

    // Save directory row with right-hand folder-icon "Vị trí lưu" button
    let save_dir_row = row![
        text_input(loc.tr("Media_SaveDirPlaceholder"), &f.save_dir)
            .on_input(Message::MediaSaveDirChanged)
            .padding([6, 9])
            .width(Length::Fill)
            .style(move |_, st| p.text_input_style(st)),
        button(
            row![
                icon(IconKind::Folder, 13.0, Color::from_rgb8(0xFB, 0xBF, 0x24)),
                text(loc.tr("Media_SaveLocationBtn"))
                    .font(ui_semibold())
                    .size(11.5)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Vertical::Center)
        )
        .padding([6, 12])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::MediaBrowseDir),
    ]
    .spacing(8)
    .align_y(Vertical::Center);

    // 2-SECTION FORMAT DISPLAY:
    // Section 1 (Top): Full media title + Line 2 (Author | Source | Duration | Formats found)
    // Section 2 (Bottom): Structured table (ID | Quality | Format | Size)
    let formats_section: Element<'_, Message> = if let Some(info) = &f.info {
        let author = info
            .uploader
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(loc.tr("Common_Unknown"));
        let source = info
            .extractor
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| extract_url_host(&info.source_url));
        let duration_txt = format_duration_opt(info.duration);
        let fmt_count_txt = format!(
            "{} {}",
            info.formats.len(),
            loc.tr("Media_FormatsFoundSuffix")
        );

        let top_meta_card = container(
            column![
                text(&info.title)
                    .font(ui_bold())
                    .size(14.0)
                    .color(p.text_primary),
                text(format!(
                    "{author}  |  {source}  |  {duration_txt}  |  {fmt_count_txt}"
                ))
                .font(ui_medium())
                .size(11.5)
                .color(p.accent_vivid),
            ]
            .spacing(4),
        )
        .padding([10, 12])
        .width(Length::Fill)
        .style(move |_| p.inner_card_container());

        const W_ID: f32 = 112.0;
        const W_EXT: f32 = 90.0;
        const W_SIZE: f32 = 96.0;

        let table_header = container(
            row![
                text(loc.tr("Media_Col_Id"))
                    .font(ui_semibold())
                    .size(10.5)
                    .color(p.text_muted)
                    .width(Length::Fixed(W_ID)),
                text(loc.tr("Media_Col_Quality"))
                    .font(ui_semibold())
                    .size(10.5)
                    .color(p.text_muted)
                    .width(Length::Fill),
                text(loc.tr("Media_Col_Format"))
                    .font(ui_semibold())
                    .size(10.5)
                    .color(p.text_muted)
                    .width(Length::Fixed(W_EXT)),
                text(loc.tr("Media_Col_Size"))
                    .font(ui_semibold())
                    .size(10.5)
                    .color(p.text_muted)
                    .width(Length::Fixed(W_SIZE)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(move |_| p.flat_panel(p.sidebar_bg));

        let mut rows_col = Column::new().spacing(3);
        for fmt in info.formats.iter().take(40) {
            let fid = fmt.format_id.clone();
            let active = f.format_id == fid;
            let is_aud = fmt.is_audio_only();
            let qual = if is_aud {
                format!("[AUDIO] {}", fmt.quality_label())
            } else {
                fmt.quality_label()
            };
            let ext_upper = fmt.ext.to_ascii_uppercase();
            let size_txt = fmt
                .filesize_bytes
                .filter(|&s| s > 0)
                .map(format_bytes)
                .unwrap_or_else(|| "—".to_string());
            let ext_color = if is_aud {
                Color::from_rgb8(0xC0, 0x84, 0xFC)
            } else {
                p.accent_vivid
            };

            rows_col = rows_col.push(
                button(
                    row![
                        text(&fmt.format_id)
                            .font(mono_font(Weight::Semibold))
                            .size(11.0)
                            .width(Length::Fixed(W_ID))
                            .wrapping(iced::widget::text::Wrapping::None),
                        text(qual)
                            .font(if active { ui_semibold() } else { ui_regular() })
                            .size(11.5)
                            .width(Length::Fill),
                        container(
                            text(ext_upper)
                                .font(mono_font(Weight::Bold))
                                .size(10.0)
                                .color(if active { Color::WHITE } else { ext_color })
                        )
                        .padding([2, 7])
                        .width(Length::Fixed(W_EXT))
                        .center_x(Length::Fixed(W_EXT))
                        .style(move |_| p.badge_container(
                            with_alpha(ext_color, if active { 0.35 } else { 0.14 }),
                            ext_color
                        )),
                        text(size_txt)
                            .font(mono_font(Weight::Normal))
                            .size(11.0)
                            .width(Length::Fixed(W_SIZE)),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                )
                .width(Length::Fill)
                .padding([5, 10])
                .style(move |_, st| p.sidebar_item_button(active, st))
                .on_press(Message::MediaFormatChanged(fid)),
            );
        }

        let bottom_table_card = container(
            column![
                table_header,
                Rule::horizontal(1).style(move |_| p.divider_rule()),
                scrollable(container(rows_col).padding([6, 6]))
                    .height(Length::Fill)
                    .width(Length::Fill)
                    .style(move |_, st| p.scrollable_style(st)),
            ]
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.card_container());

        column![top_meta_card, bottom_table_card]
            .spacing(8)
            .height(Length::Fill)
            .into()
    } else if let Some(err) = &f.error {
        container(text(err).size(12).color(p.danger))
            .padding(12)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| p.card_container())
            .into()
    } else {
        container(text(loc.tr("Media_EmptyHint")).size(12).color(p.text_muted))
            .padding(14)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| p.card_container())
            .into()
    };

    // Windows 10 Task Manager-styled continuous Live Media Speed chart (respects ChartStyle)
    let speed_samples: Vec<f64> = app.speed_history.iter().copied().collect();
    let live_speed_card = container(
        column![
            row![
                icon(IconKind::Activity, 12.5, p.accent_vivid),
                text(loc.tr("Media_LiveSpeed"))
                    .font(ui_semibold())
                    .size(11.5)
                    .color(p.text_secondary),
                horizontal_space(),
                text(format_speed(app.aggregate_speed_bps))
                    .font(mono_font(Weight::Bold))
                    .size(12.0)
                    .color(p.accent_vivid),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            telemetry_chart(
                &speed_samples,
                None,
                68.0,
                app.active_chart_style(),
                p.accent,
                with_alpha(p.card_border, 0.55),
                p.graph_bg,
            ),
        ]
        .spacing(5),
    )
    .padding([8, 10])
    .width(Length::Fill)
    .style(move |_| p.inner_card_container());

    column![
        row![
            text_input("https://www.youtube.com/watch?v=...", &f.url)
                .on_input(Message::MediaUrlChanged)
                .padding([7, 10])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            button(
                row![
                    icon(IconKind::Search, 12.5, p.text_primary),
                    text(if f.probing {
                        loc.tr("Media_BtnProbing")
                    } else {
                        loc.tr("Media_BtnInspect")
                    })
                    .font(ui_semibold())
                    .size(12),
                ]
                .spacing(6)
                .align_y(Vertical::Center)
            )
            .padding([7, 14])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::MediaProbe),
        ]
        .spacing(8),
        container(controls_col)
            .padding([9, 11])
            .width(Length::Fill)
            .style(move |_| p.inner_card_container()),
        save_dir_row,
        formats_section,
        live_speed_card,
        text(loc.tr("Media_LegalNotice"))
            .size(10.5)
            .color(p.text_muted),
        row![
            button(
                text(loc.tr("Media_MinimizeToMain"))
                    .font(ui_medium())
                    .size(11.5)
            )
            .padding([7, 12])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::MediaMinimizeToMain),
            horizontal_space(),
            button(text(loc.tr("Common_Cancel")).size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(
                row![
                    icon(IconKind::Download, 12.5, p.primary_button_fg()),
                    text(loc.tr("Media_DownloadBtn"))
                        .font(ui_semibold())
                        .size(12.5),
                ]
                .spacing(6)
                .align_y(Vertical::Center)
            )
            .padding([7, 16])
            .style(move |_, st| p.primary_button(st))
            .on_press(Message::MediaSubmit),
        ]
        .spacing(8),
    ]
    .spacing(8)
    .into()
}

fn view_media_converter(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let f = &app.converter_form;

    let mut list = Column::new().spacing(4);
    for path in &f.files {
        list = list.push(text(path).size(11.5).color(p.text_secondary));
    }

    let mode_row = row![
        container(
            row![
                button(
                    text(loc.tr("Conv_ModeConvert"))
                        .font(ui_semibold())
                        .size(11.5)
                )
                .padding([5, 12])
                .style(move |_, st| p.segmented_pill_button(!f.mode_shrink, p.accent, 6.0, st))
                .on_press(Message::ConverterToggleShrinkMode(false)),
                button(
                    text(loc.tr("Conv_ModeShrink"))
                        .font(ui_semibold())
                        .size(11.5)
                )
                .padding([5, 12])
                .style(move |_, st| p.segmented_pill_button(f.mode_shrink, p.accent, 6.0, st))
                .on_press(Message::ConverterToggleShrinkMode(true)),
            ]
            .spacing(2)
        )
        .padding(2)
        .style(move |_| p.segmented_track_container(8.0)),
        horizontal_space(),
        button(text(loc.tr("Common_Clear")).font(ui_medium()).size(FONT_XS))
            .padding([5, 11])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::ConverterClearFiles),
    ]
    .spacing(8)
    .align_y(Vertical::Center);

    let probe_banner: Element<'_, Message> = if let Some(pr) = &f.probe_summary {
        container(
            text(format!(
                "{}: {} · {} · Video: {} {} · Audio: {} {}kbps",
                loc.tr("Conv_ProbePrefix"),
                format_bytes(pr.file_size_bytes as i64),
                pr.duration_secs
                    .map(|d| format!("{d:.1}s"))
                    .unwrap_or_else(|| "?s".into()),
                pr.video_codec.as_deref().unwrap_or("none"),
                pr.resolution.as_deref().unwrap_or(""),
                pr.audio_codec.as_deref().unwrap_or("none"),
                pr.audio_bitrate_kbps.unwrap_or(0),
            ))
            .size(11)
            .color(p.text_secondary),
        )
        .padding([6, 10])
        .width(Length::Fill)
        .style(move |_| p.inner_card_container())
        .into()
    } else {
        text(loc.tr("Conv_EmptyHint"))
            .size(11)
            .color(p.text_muted)
            .into()
    };

    let mode_controls: Element<'_, Message> = if f.mode_shrink {
        let preset_row = row![
            text(loc.tr("Conv_LimitLabel"))
                .size(11.5)
                .color(p.text_secondary),
            button(text("10 MB").size(11))
                .padding([4, 9])
                .style(move |_, st| {
                    p.secondary_button(f.shrink_preset == ShrinkPreset::Discord10Mb, st)
                })
                .on_press(Message::ConverterShrinkPresetChanged(
                    ShrinkPreset::Discord10Mb,
                )),
            button(text("16 MB").size(11))
                .padding([4, 9])
                .style(move |_, st| {
                    p.secondary_button(f.shrink_preset == ShrinkPreset::WhatsApp16Mb, st)
                })
                .on_press(Message::ConverterShrinkPresetChanged(
                    ShrinkPreset::WhatsApp16Mb,
                )),
            button(text("25 MB").size(11))
                .padding([4, 9])
                .style(move |_, st| {
                    p.secondary_button(f.shrink_preset == ShrinkPreset::Email25Mb, st)
                })
                .on_press(Message::ConverterShrinkPresetChanged(
                    ShrinkPreset::Email25Mb,
                )),
            text(loc.tr("Conv_CustomMb"))
                .size(11.5)
                .color(p.text_secondary),
            text_input("10", &f.shrink_custom_mb_text)
                .on_input(Message::ConverterShrinkCustomMbChanged)
                .width(Length::Fixed(64.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(6)
        .align_y(Vertical::Center);

        let plan_text = f
            .shrink_plan
            .as_ref()
            .map(|pl| format!("{}: {}", loc.tr("Conv_ShrinkPlanPrefix"), pl.summary))
            .unwrap_or_else(|| loc.tr("Conv_ShrinkEmptyHint").into());
        column![preset_row, text(plan_text).size(11.5).color(p.accent),]
            .spacing(6)
            .into()
    } else {
        let fmts = [
            "mp4", "mkv", "webm", "gif", "mp3", "m4a", "flac", "opus", "wav",
        ];
        let mut fmt_row = row![text(loc.tr("Conv_FormatLabel"))
            .size(11.5)
            .color(p.text_secondary)]
        .spacing(5)
        .align_y(Vertical::Center);
        for fmt in fmts {
            let active = f.target_format.eq_ignore_ascii_case(fmt);
            fmt_row = fmt_row.push(
                button(text(fmt.to_uppercase()).size(10.5))
                    .padding([4, 7])
                    .style(move |_, st| p.secondary_button(active, st))
                    .on_press(Message::ConverterFormatChanged(fmt.to_string())),
            );
        }

        let adv_row = row![
            text(loc.tr("Conv_CodecLabel"))
                .size(11)
                .color(p.text_secondary),
            text_input("auto/copy/libx264", &f.video_codec)
                .on_input(Message::ConverterVideoCodecChanged)
                .width(Length::Fixed(100.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
            text("CRF:").size(11).color(p.text_secondary),
            text_input("23", &f.crf_text)
                .on_input(Message::ConverterCrfChanged)
                .width(Length::Fixed(44.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
            text(loc.tr("Conv_MaxHLabel"))
                .size(11)
                .color(p.text_secondary),
            text_input("1080", &f.max_height_text)
                .on_input(Message::ConverterMaxHeightChanged)
                .width(Length::Fixed(56.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
            text(loc.tr("Conv_AudioKbpsLabel"))
                .size(11)
                .color(p.text_secondary),
            text_input("192", &f.audio_bitrate_text)
                .on_input(Message::ConverterAudioBitrateChanged)
                .width(Length::Fixed(50.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(6)
        .align_y(Vertical::Center);

        let trim_row = row![
            text(loc.tr("Conv_TrimStart"))
                .size(11)
                .color(p.text_secondary),
            text_input("00:00:00", &f.trim_start)
                .on_input(Message::ConverterTrimStartChanged)
                .width(Length::Fixed(90.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
            text(loc.tr("Conv_TrimEnd"))
                .size(11)
                .color(p.text_secondary),
            text_input("00:01:30", &f.trim_end)
                .on_input(Message::ConverterTrimEndChanged)
                .width(Length::Fixed(90.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
            horizontal_space(),
            themed_toggle_label(
                p,
                loc.tr("Conv_ReplaceOriginal"),
                f.overwrite_original,
                Message::ConverterOverwriteToggled,
            ),
        ]
        .spacing(6)
        .align_y(Vertical::Center);

        column![fmt_row, adv_row, trim_row].spacing(6).into()
    };

    column![
        row![
            button(text(loc.tr("Conv_PickFilesBtn")).size(12))
                .padding([6, 12])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::ConverterPickFiles),
            text(format!(
                "{} {}",
                f.files.len(),
                loc.tr("Conv_FilesQueuedSuffix")
            ))
            .size(12)
            .color(p.text_secondary),
        ]
        .spacing(10)
        .align_y(Vertical::Center),
        mode_row,
        probe_banner,
        mode_controls,
        container(
            scrollable(list)
                .height(Length::Fill)
                .style(move |_, st| p.scrollable_style(st))
        )
        .padding(8)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.card_container()),
        text(&f.status).size(12).color(p.accent),
        row![
            horizontal_space(),
            button(text(loc.tr("Common_Close")).size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(
                text(if f.running {
                    loc.tr("Conv_Processing")
                } else if f.mode_shrink {
                    loc.tr("Conv_ShrinkNow")
                } else {
                    loc.tr("Conv_ConvertNow")
                })
                .size(12.5)
            )
            .padding([7, 16])
            .style(move |_, st| p.primary_button(st))
            .on_press(Message::ConverterRun),
        ]
        .spacing(8),
    ]
    .spacing(8)
    .into()
}

fn view_torrent_selection(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let f = &app.torrent_form;

    let filters = [
        (TorrentFileFilter::All, loc.tr("Filter_All")),
        (TorrentFileFilter::Video, loc.tr("Filter_Video")),
        (TorrentFileFilter::Audio, loc.tr("Filter_Audio")),
        (TorrentFileFilter::Archives, loc.tr("Filter_Archives")),
        (TorrentFileFilter::Documents, loc.tr("Filter_Documents")),
    ];
    let mut filter_row = row![].spacing(5).align_y(Vertical::Center);
    for (fl, lbl) in filters {
        let active = f.filter == Some(fl);
        filter_row = filter_row.push(
            button(text(lbl).size(11))
                .padding([4, 9])
                .style(move |_, st| p.secondary_button(active, st))
                .on_press(Message::TorrentFilterChanged(fl)),
        );
    }

    let mut files_col = Column::new().spacing(4);
    if let Some(meta) = &f.metadata {
        files_col = files_col.push(
            text(format!(
                "{} ({}) — {} {}",
                meta.name,
                format_bytes(meta.total_bytes as i64),
                meta.files.len(),
                loc.tr("Torrent_FilesSuffix")
            ))
            .size(12.5)
            .color(p.text_primary),
        );
        let visible = filter_torrent_files(
            &meta.files,
            &f.search_query,
            f.filter.unwrap_or(TorrentFileFilter::All),
        );
        for tf in visible {
            let checked = f.selected_indices.contains(&tf.index);
            let idx = tf.index;
            files_col = files_col.push(themed_toggle_label(
                p,
                format!("{} ({})", tf.path, format_bytes(tf.size_bytes as i64)),
                checked,
                move |_| Message::TorrentToggleFile(idx),
            ));
        }
    } else if let Some(err) = &f.error {
        files_col = files_col.push(text(err).size(12).color(p.danger));
    } else {
        files_col = files_col.push(
            text(loc.tr("Torrent_EmptyHint"))
                .size(12)
                .color(p.text_muted),
        );
    }

    column![
        row![
            text_input(loc.tr("Torrent_SourcePlaceholder"), &f.source)
                .on_input(Message::TorrentSourceChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            button(text(loc.tr("Torrent_PickBtn")).size(12))
                .padding([6, 10])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::TorrentPickFile),
            button(
                text(if f.loading {
                    loc.tr("Torrent_Loading")
                } else {
                    loc.tr("Media_BtnInspect")
                })
                .size(12)
            )
            .padding([6, 12])
            .style(move |_, st| p.primary_button(st))
            .on_press(Message::TorrentInspect),
        ]
        .spacing(6),
        row![
            text_input(loc.tr("Add_SaveDirPlaceholder"), &f.save_dir)
                .on_input(Message::TorrentSaveDirChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input(
                loc.tr("Torrent_ShareRatioPlaceholder"),
                &f.share_ratio_limit
            )
            .on_input(Message::TorrentShareRatioChanged)
            .padding([6, 8])
            .width(Length::Fixed(140.0))
            .style(move |_, st| p.text_input_style(st)),
            text_input(loc.tr("Torrent_UlLimitPlaceholder"), &f.upload_limit_kbps)
                .on_input(Message::TorrentUploadLimitChanged)
                .padding([6, 8])
                .width(Length::Fixed(90.0))
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(6),
        row![
            filter_row,
            horizontal_space(),
            text_input(loc.tr("Torrent_FilterPlaceholder"), &f.search_query)
                .on_input(Message::TorrentSearchChanged)
                .padding([4, 8])
                .width(Length::Fixed(180.0))
                .size(11.5)
                .style(move |_, st| p.text_input_style(st)),
        ]
        .align_y(Vertical::Center),
        container(
            scrollable(files_col)
                .height(Length::Fill)
                .style(move |_, st| p.scrollable_style(st))
        )
        .padding(10)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.card_container()),
        text(loc.tr("Torrent_LegalNotice"))
            .size(10.5)
            .color(p.text_muted),
        row![
            horizontal_space(),
            button(text(loc.tr("Common_Cancel")).size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(text(loc.tr("Torrent_StartBtn")).size(12.5))
                .padding([7, 16])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::TorrentSubmit),
        ]
        .spacing(8),
    ]
    .spacing(8)
    .into()
}

fn view_browser_popup(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let Some(bp) = &app.browser_popup else {
        return text(loc.tr("BrowserPopup_NonePending")).into();
    };

    let (badge_txt, badge_col) =
        file_type_badge(&bp.filename, jdi_core::models::DownloadProtocol::Http);
    let host = extract_url_host(&bp.url);

    // ===== PHASE 2: INTEGRATED LIVE PROGRESS TRACKER (no need to open Main Window) =====
    if let Some(dl_id) = &bp.active_download_id {
        let item_opt = app.downloads.iter().find(|d| d.id == *dl_id);
        let snap_opt = app.live_snapshots.get(dl_id);

        let filename = item_opt
            .map(|d| d.filename.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| bp.filename.clone());
        let save_path = item_opt
            .map(|d| {
                std::path::Path::new(&d.save_directory)
                    .join(&d.filename)
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                std::path::Path::new(&bp.save_dir)
                    .join(&filename)
                    .to_string_lossy()
                    .into_owned()
            });

        let status = snap_opt
            .map(|s| s.status)
            .or_else(|| item_opt.map(|d| d.status))
            .unwrap_or(jdi_core::models::DownloadStatus::Downloading);
        let downloaded = snap_opt
            .map(|s| s.downloaded_bytes)
            .or_else(|| item_opt.map(|d| d.downloaded_bytes))
            .unwrap_or(0);
        let total = snap_opt
            .map(|s| s.total_bytes)
            .or_else(|| item_opt.map(|d| d.total_bytes))
            .unwrap_or(bp.reported_size.max(0));
        let speed = snap_opt.map(|s| s.speed_bytes_per_second).unwrap_or(0.0);
        let eta = snap_opt.and_then(|s| s.estimated_remaining.map(|d| d.as_secs_f64()));
        let conns = snap_opt.map(|s| s.active_connections).unwrap_or(0);
        let pct: f32 = if status == jdi_core::models::DownloadStatus::Completed {
            100.0
        } else if total > 0 {
            ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
        } else {
            0.0
        };
        let err_msg = item_opt.and_then(|d| d.error_message.clone());

        let st_col = status_color(status);
        let st_lbl = status_label(loc, status);
        let samples: Vec<f64> = bp.speed_samples.iter().copied().collect();

        let badge = container(text(badge_txt).font(ui_bold()).size(10.5).color(badge_col))
            .width(Length::Fixed(42.0))
            .height(Length::Fixed(36.0))
            .center_x(Length::Fixed(42.0))
            .center_y(Length::Fixed(36.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(with_alpha(badge_col, 0.16))),
                text_color: Some(badge_col),
                border: Border {
                    color: with_alpha(badge_col, 0.45),
                    width: 1.0,
                    radius: 7.0.into(),
                },
                shadow: Shadow::default(),
            });

        let status_pill = container(
            row![
                container(horizontal_space())
                    .width(Length::Fixed(7.0))
                    .height(Length::Fixed(7.0))
                    .style(move |_| p.status_dot_container(st_col)),
                text(st_lbl).font(ui_semibold()).size(11.0).color(st_col),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([3, 10])
        .style(move |_| p.badge_container(with_alpha(st_col, 0.14), st_col));

        let header_card = container(
            row![
                badge,
                column![
                    text(truncate_filename(&filename, 50))
                        .font(ui_bold())
                        .size(13.5)
                        .color(p.text_primary),
                    text(format!("{}  ·  {}", host, bp.category))
                        .size(11.0)
                        .color(p.text_secondary),
                ]
                .spacing(3)
                .width(Length::Fill),
                column![
                    status_pill,
                    text(format!("{pct:.1}%"))
                        .font(mono_font(Weight::Bold))
                        .size(13.5)
                        .color(p.accent_vivid),
                ]
                .spacing(3)
                .align_x(iced::Alignment::End),
            ]
            .spacing(12)
            .align_y(Vertical::Center),
        )
        .padding([10, 12])
        .width(Length::Fill)
        .style(move |_| p.card_container());

        let stat_cell = |label: &'static str, value: String, val_color: Color| {
            container(
                column![
                    text(label).size(10.0).color(p.text_muted),
                    text(value)
                        .font(mono_font(Weight::Bold))
                        .size(11.5)
                        .color(val_color),
                ]
                .spacing(2),
            )
            .padding([6, 9])
            .width(Length::Fill)
            .style(move |_| p.inner_card_container())
        };

        let metrics_row = row![
            stat_cell(
                loc.tr("BrowserPopup_Downloaded"),
                format_size_pair(downloaded, total),
                p.text_primary,
            ),
            stat_cell(
                loc.tr("BrowserPopup_LiveSpeed"),
                if speed > 1.0 {
                    format_speed(speed)
                } else {
                    "—".to_string()
                },
                p.accent_vivid,
            ),
            stat_cell(
                loc.tr("BrowserPopup_Remaining"),
                format_eta(eta),
                p.text_primary,
            ),
            stat_cell(
                loc.tr("BrowserPopup_Connections"),
                conns.to_string(),
                p.text_secondary,
            ),
        ]
        .spacing(7);

        let graph_card = container(
            column![
                row![
                    icon(IconKind::Activity, 12.0, p.accent_vivid),
                    text(loc.tr("BrowserPopup_LiveSpeed"))
                        .font(ui_semibold())
                        .size(11.0)
                        .color(p.text_secondary),
                    horizontal_space(),
                    text(format_speed(speed))
                        .font(mono_font(Weight::Bold))
                        .size(11.5)
                        .color(p.accent_vivid),
                ]
                .spacing(6)
                .align_y(Vertical::Center),
                telemetry_chart(
                    &samples,
                    None,
                    72.0,
                    app.active_chart_style(),
                    p.progress_fill,
                    with_alpha(p.card_border, 0.60),
                    p.graph_bg,
                ),
                progress_bar(0.0..=100.0, pct)
                    .height(Length::Fixed(9.0))
                    .style(move |_| p.progress_bar_style()),
            ]
            .spacing(6),
        )
        .padding([9, 12])
        .width(Length::Fill)
        .style(move |_| p.card_container());

        let path_row = row![
            text(loc.tr("BrowserPopup_SavedPath"))
                .size(10.5)
                .color(p.text_muted),
            text(truncate_filename(&save_path, 62))
                .font(mono_font(Weight::Normal))
                .size(10.5)
                .color(p.text_secondary)
                .width(Length::Fill),
            button(icon(IconKind::Folder, 12.0, p.text_primary))
                .padding([4, 8])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::RevealDownloadFolder(dl_id.clone())),
        ]
        .spacing(6)
        .align_y(Vertical::Center);

        let mut content_col = column![header_card, metrics_row, graph_card, path_row].spacing(9);

        if let Some(err) = err_msg {
            content_col = content_col.push(
                container(
                    text(truncate_filename(&err, 120))
                        .size(11.0)
                        .color(p.danger),
                )
                .padding([6, 10])
                .width(Length::Fill)
                .style(move |_| p.badge_container(with_alpha(p.danger, 0.12), p.danger)),
            );
        }

        // Action bar: Left = Minimize to Main Window | Right = Live transfer controls
        let mut actions = row![
            button(
                row![
                    icon(IconKind::Minimize, 12.0, p.text_primary),
                    text(loc.tr("BrowserPopup_MinimizeToMain"))
                        .font(ui_semibold())
                        .size(11.5),
                ]
                .spacing(6)
                .align_y(Vertical::Center),
            )
            .padding([7, 12])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::BrowserPopupMinimizeToMain),
            horizontal_space(),
        ]
        .spacing(8)
        .align_y(Vertical::Center);

        match status {
            jdi_core::models::DownloadStatus::Completed => {
                actions = actions
                    .push(
                        button(
                            row![
                                icon(IconKind::Folder, 12.0, p.text_primary),
                                text(loc.tr("BrowserPopup_OpenFolder"))
                                    .font(ui_medium())
                                    .size(11.5),
                            ]
                            .spacing(5)
                            .align_y(Vertical::Center),
                        )
                        .padding([7, 12])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::RevealDownloadFolder(dl_id.clone())),
                    )
                    .push(
                        button(
                            row![
                                icon(IconKind::Play, 12.0, p.primary_button_fg()),
                                text(loc.tr("BrowserPopup_OpenFile"))
                                    .font(ui_semibold())
                                    .size(11.5),
                            ]
                            .spacing(5)
                            .align_y(Vertical::Center),
                        )
                        .padding([7, 14])
                        .style(move |_, st| p.primary_button(st))
                        .on_press(Message::OpenDownloadedFile(dl_id.clone())),
                    )
                    .push(
                        button(
                            text(loc.tr("BrowserPopup_Close"))
                                .font(ui_medium())
                                .size(11.5),
                        )
                        .padding([7, 12])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::BrowserPopupDismiss),
                    );
            }
            jdi_core::models::DownloadStatus::Paused
            | jdi_core::models::DownloadStatus::Failed
            | jdi_core::models::DownloadStatus::Canceled => {
                let resume_lbl = if status == jdi_core::models::DownloadStatus::Failed {
                    loc.tr("BrowserPopup_Retry")
                } else {
                    loc.tr("BrowserPopup_Resume")
                };
                actions = actions
                    .push(
                        button(
                            row![
                                icon(IconKind::Play, 12.0, Color::WHITE),
                                text(resume_lbl).font(ui_semibold()).size(11.5),
                            ]
                            .spacing(5)
                            .align_y(Vertical::Center),
                        )
                        .padding([7, 14])
                        .style(move |_, st| p.colored_button(p.success, st))
                        .on_press(Message::ResumeDownload(dl_id.clone())),
                    )
                    .push(
                        button(
                            text(loc.tr("BrowserPopup_Close"))
                                .font(ui_medium())
                                .size(11.5),
                        )
                        .padding([7, 12])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::BrowserPopupDismiss),
                    );
            }
            _ => {
                actions = actions
                    .push(
                        button(
                            row![
                                icon(IconKind::Pause, 12.0, Color::WHITE),
                                text(loc.tr("BrowserPopup_Pause"))
                                    .font(ui_semibold())
                                    .size(11.5),
                            ]
                            .spacing(5)
                            .align_y(Vertical::Center),
                        )
                        .padding([7, 14])
                        .style(move |_, st| p.colored_button(p.warning, st))
                        .on_press(Message::PauseDownload(dl_id.clone())),
                    )
                    .push(
                        button(
                            row![
                                icon(IconKind::Stop, 11.5, Color::WHITE),
                                text(loc.tr("BrowserPopup_Cancel"))
                                    .font(ui_semibold())
                                    .size(11.5),
                            ]
                            .spacing(5)
                            .align_y(Vertical::Center),
                        )
                        .padding([7, 12])
                        .style(move |_, st| p.colored_button(p.danger, st))
                        .on_press(Message::CancelDownload(dl_id.clone())),
                    );
            }
        }

        return column![content_col, horizontal_space(), actions]
            .spacing(10)
            .height(Length::Fill)
            .into();
    }

    // ===== PHASE 1: CAPTURED DOWNLOAD CONFIRMATION =====
    let badge = container(text(badge_txt).font(ui_bold()).size(11.0).color(badge_col))
        .width(Length::Fixed(46.0))
        .height(Length::Fixed(42.0))
        .center_x(Length::Fixed(46.0))
        .center_y(Length::Fixed(42.0))
        .style(move |_| container::Style {
            background: Some(Background::Color(with_alpha(badge_col, 0.16))),
            text_color: Some(badge_col),
            border: Border {
                color: with_alpha(badge_col, 0.48),
                width: 1.0,
                radius: 8.0.into(),
            },
            shadow: Shadow::default(),
        });

    let size_display = if bp.reported_size > 0 {
        format_bytes(bp.reported_size)
    } else {
        "—".to_string()
    };

    let summary_card = container(
        row![
            badge,
            column![
                text(truncate_filename(&bp.filename, 52))
                    .font(ui_bold())
                    .size(13.5)
                    .color(p.text_primary),
                row![
                    text(format!("{}: {}", loc.tr("BrowserPopup_Source"), host))
                        .size(11.0)
                        .color(p.text_secondary),
                    text("·").size(11.0).color(p.text_muted),
                    text(format!(
                        "{}: {}",
                        loc.tr("BrowserPopup_Category"),
                        bp.category
                    ))
                    .size(11.0)
                    .color(p.text_secondary),
                    text("·").size(11.0).color(p.text_muted),
                    text(format!("{}: {}", loc.tr("BrowserPopup_Size"), size_display))
                        .font(ui_semibold())
                        .size(11.0)
                        .color(p.accent_vivid),
                ]
                .spacing(6)
                .align_y(Vertical::Center),
            ]
            .spacing(4)
            .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Vertical::Center),
    )
    .padding([11, 13])
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let url_card = container(
        column![
            text(loc.tr("BrowserPopup_UrlLabel"))
                .font(ui_semibold())
                .size(11.0)
                .color(p.text_secondary),
            row![
                container(
                    text(truncate_filename(&bp.url, 68))
                        .font(mono_font(Weight::Normal))
                        .size(11.0)
                        .color(p.accent_vivid)
                )
                .padding([6, 10])
                .width(Length::Fill)
                .style(move |_| p.inner_card_container()),
                button(
                    row![
                        icon(IconKind::Copy, 11.5, p.text_primary),
                        text(loc.tr("BrowserPopup_CopyUrl"))
                            .font(ui_medium())
                            .size(11.0),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center),
                )
                .padding([6, 10])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::BrowserPopupCopyUrl),
            ]
            .spacing(7)
            .align_y(Vertical::Center),
        ]
        .spacing(5),
    )
    .padding([10, 12])
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let form_card = container(
        column![
            text(loc.tr("BrowserPopup_FilenameLabel"))
                .font(ui_semibold())
                .size(11.0)
                .color(p.text_secondary),
            text_input(loc.tr("BrowserPopup_FilenameLabel"), &bp.filename)
                .on_input(Message::BrowserPopupFilenameChanged)
                .padding([7, 10])
                .size(12.5)
                .style(move |_, st| p.text_input_style(st)),
            text(loc.tr("BrowserPopup_SaveDirLabel"))
                .font(ui_semibold())
                .size(11.0)
                .color(p.text_secondary),
            row![
                text_input(loc.tr("Add_SaveDirPlaceholder"), &bp.save_dir)
                    .on_input(Message::BrowserPopupSaveDirChanged)
                    .padding([7, 10])
                    .size(12.0)
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
                button(
                    row![
                        icon(IconKind::Folder, 12.0, p.text_primary),
                        text(loc.tr("BrowserPopup_Browse"))
                            .font(ui_medium())
                            .size(11.5),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center),
                )
                .padding([7, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::BrowserPopupBrowseDir),
            ]
            .spacing(7)
            .align_y(Vertical::Center),
        ]
        .spacing(6),
    )
    .padding([10, 12])
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let mut body = column![summary_card, url_card, form_card].spacing(9);

    if bp.starting {
        body = body.push(
            text(loc.tr("BrowserPopup_Starting"))
                .font(ui_semibold())
                .size(11.5)
                .color(p.accent_vivid),
        );
    } else if let Some(err) = &bp.error {
        body = body.push(
            container(text(err).size(11.0).color(p.danger))
                .padding([6, 10])
                .width(Length::Fill)
                .style(move |_| p.badge_container(with_alpha(p.danger, 0.12), p.danger)),
        );
    }

    let action_row = row![
        button(
            text(loc.tr("BrowserPopup_Ignore"))
                .font(ui_medium())
                .size(12.0)
        )
        .padding([8, 14])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::BrowserPopupDismiss),
        horizontal_space(),
        button(
            row![
                icon(IconKind::Clock, 12.0, p.text_primary),
                text(loc.tr("BrowserPopup_AddPaused"))
                    .font(ui_medium())
                    .size(12.0),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([8, 14])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::BrowserPopupAccept(false)),
        button(
            row![
                icon(IconKind::Download, 12.5, p.primary_button_fg()),
                text(loc.tr("BrowserPopup_DownloadNow"))
                    .font(ui_semibold())
                    .size(12.5),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([8, 18])
        .style(move |_, st| p.primary_button(st))
        .on_press(Message::BrowserPopupAccept(true)),
    ]
    .spacing(8)
    .align_y(Vertical::Center);

    column![body, horizontal_space(), action_row]
        .spacing(10)
        .height(Length::Fill)
        .into()
}

fn view_remote_zip(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let f = &app.remote_zip_form;

    let mut list = Column::new().spacing(4);
    for entry in &f.entries {
        if entry.is_directory {
            continue;
        }
        let ent = entry.clone();
        list = list.push(
            row![
                text(&entry.name).size(11.5).color(p.text_primary),
                horizontal_space(),
                text(format_bytes(entry.uncompressed_size as i64))
                    .size(11)
                    .color(p.text_muted),
                button(text(loc.tr("RemoteZip_ExtractFile")).size(11))
                    .padding([3, 9])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::RemoteZipExtract(ent)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        );
    }

    column![
        row![
            text_input("https://example.com/large-archive.zip", &f.url)
                .on_input(Message::RemoteZipUrlChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            button(
                text(if f.loading {
                    loc.tr("RemoteZip_Reading")
                } else {
                    loc.tr("RemoteZip_InspectBtn")
                })
                .size(12)
            )
            .padding([6, 12])
            .style(move |_, st| p.primary_button(st))
            .on_press(Message::RemoteZipInspect),
        ]
        .spacing(8),
        text_input(loc.tr("RemoteZip_OutDirPlaceholder"), &f.save_dir)
            .on_input(Message::RemoteZipSaveDirChanged)
            .padding([6, 8])
            .style(move |_, st| p.text_input_style(st)),
        text(&f.status).size(11.5).color(p.text_secondary),
        container(
            scrollable(list)
                .height(Length::Fill)
                .style(move |_, st| p.scrollable_style(st))
        )
        .padding(10)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.card_container()),
        row![
            horizontal_space(),
            button(text(loc.tr("Common_Close")).size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
        ],
    ]
    .spacing(8)
    .into()
}

fn view_refresh_address(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let f = &app.refresh_form;

    column![
        text(loc.tr("Refresh_Desc"))
            .size(12)
            .color(p.text_secondary),
        text_input("https://fresh-link.example.com/file.bin", &f.new_url)
            .on_input(Message::RefreshUrlChanged)
            .padding([7, 10])
            .style(move |_, st| p.text_input_style(st)),
        text_input(loc.tr("Refresh_CookiePlaceholder"), &f.cookies)
            .on_input(Message::RefreshCookiesChanged)
            .padding([7, 10])
            .style(move |_, st| p.text_input_style(st)),
        row![
            horizontal_space(),
            button(text(loc.tr("Common_Cancel")).size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(text(loc.tr("Refresh_SubmitBtn")).size(12.5))
                .padding([7, 16])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::RefreshSubmit),
        ]
        .spacing(8),
    ]
    .spacing(12)
    .into()
}

fn view_task_details<'a>(
    app: &'a JustDownItApp,
    window_id: window::Id,
    download_id: &str,
) -> Element<'a, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let Some(item) = app.downloads.iter().find(|d| d.id == download_id) else {
        return text(loc.tr("Details_TaskNotFound")).into();
    };
    let live = app.live_snapshots.get(&item.id);
    let display_status = live.map(|s| s.status).unwrap_or(item.status);
    let downloaded = live
        .map(|s| s.downloaded_bytes)
        .unwrap_or(item.downloaded_bytes);
    let total = live.map(|s| s.total_bytes).unwrap_or(item.total_bytes);
    let speed = live.map(|s| s.speed_bytes_per_second).unwrap_or(0.0);
    let pct = if total > 0 {
        ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
    } else if display_status == jdi_core::models::DownloadStatus::Completed {
        100.0
    } else {
        0.0
    };

    let (badge_txt, badge_col) = file_type_badge(&item.filename, item.protocol);
    let st_col = status_color(display_status);
    let inspect =
        (app.task_details_state.download_id == download_id).then_some(&app.task_details_state);

    let disk_path = if !item.final_path.trim().is_empty() {
        item.final_path.as_str()
    } else {
        item.temp_path.as_str()
    };
    let disk_filename = std::path::Path::new(disk_path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&item.filename);
    let ext_lower = std::path::Path::new(&item.filename)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let is_audio = matches!(
        ext_lower.as_str(),
        "mp3" | "m4a" | "flac" | "wav" | "aac" | "ogg" | "oga" | "opus" | "wma" | "aiff" | "weba"
    );
    let is_video = matches!(
        ext_lower.as_str(),
        "mp4" | "m4v" | "mkv" | "webm" | "mov" | "avi" | "flv" | "wmv" | "ts"
    );
    let host_txt = extract_url_host(&item.url);
    let created_txt = item
        .created_at
        .with_timezone(&chrono::Local)
        .format("%Y-%m-%d %H:%M:%S")
        .to_string();
    let completed_txt = item
        .completed_at
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        })
        .unwrap_or_else(|| "—".to_string());

    let size_summary = {
        let base = format_size_pair(downloaded, total);
        if let Some(actual) = inspect.and_then(|s| s.actual_disk_bytes) {
            format!(
                "{base}  ({} {} · {pct:.1}%)",
                format_bytes(actual as i64),
                loc.tr("Details_OnDiskSuffix")
            )
        } else {
            format!("{base}  ({pct:.1}%)")
        }
    };

    // 1. Inline Live Preview Box right inside the Task Details dialog
    let preview_body: Element<'a, Message> =
        if let Some(handle) = inspect.and_then(|s| s.image_preview.clone()) {
            container(
                image::Image::new(handle)
                    .width(Length::Fill)
                    .height(Length::Fixed(180.0))
                    .content_fit(ContentFit::Contain),
            )
            .width(Length::Fill)
            .height(Length::Fixed(188.0))
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
        } else if let Some(snippet) = inspect.and_then(|s| s.text_preview.as_deref()) {
            scrollable(
                container(
                    text(snippet)
                        .font(mono_font(Weight::Normal))
                        .size(11.0)
                        .color(p.text_primary),
                )
                .padding([6, 8]),
            )
            .height(Length::Fixed(148.0))
            .width(Length::Fill)
            .style(move |_, st| p.scrollable_style(st))
            .into()
        } else if is_audio || is_video {
            let media_accent = if is_audio {
                Color::from_rgb8(0xEC, 0x48, 0x99)
            } else {
                p.accent_vivid
            };
            let speed_samples: Vec<f64> = app.speed_history.iter().copied().collect();
            column![
                row![
                    container(icon(
                        if is_audio {
                            IconKind::Activity
                        } else {
                            IconKind::Film
                        },
                        22.0,
                        media_accent
                    ))
                    .width(Length::Fixed(44.0))
                    .height(Length::Fixed(44.0))
                    .center_x(Length::Fixed(44.0))
                    .center_y(Length::Fixed(44.0))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(with_alpha(media_accent, 0.16))),
                        text_color: None,
                        border: Border {
                            color: with_alpha(media_accent, 0.45),
                            width: 1.0,
                            radius: 10.0.into(),
                        },
                        shadow: Shadow::default(),
                    }),
                    column![
                        text(if is_audio {
                            loc.tr("Details_PreviewAudioReady")
                        } else {
                            loc.tr("Details_PreviewVideoReady")
                        })
                        .font(ui_semibold())
                        .size(FONT_SM)
                        .color(p.text_primary),
                        text(format!(
                            "{}  ·  {}  ·  {pct:.1}%",
                            badge_txt,
                            format_size_pair(downloaded, total)
                        ))
                        .size(11.0)
                        .color(p.text_secondary),
                    ]
                    .spacing(3)
                    .width(Length::Fill),
                    button(
                        row![
                            icon(IconKind::Play, 12.0, Color::WHITE),
                            text(loc.tr("Details_BtnLiveStream"))
                                .font(ui_semibold())
                                .size(11.5)
                                .color(Color::WHITE)
                                .wrapping(iced::widget::text::Wrapping::None),
                        ]
                        .spacing(6)
                        .align_y(Vertical::Center)
                    )
                    .padding([7, 13])
                    .style(move |_, st| p.colored_button(media_accent, st))
                    .on_press(Message::PreviewDownload(item.id.clone())),
                ]
                .spacing(10)
                .align_y(Vertical::Center),
                telemetry_chart(
                    &speed_samples,
                    None,
                    48.0,
                    app.active_chart_style(),
                    media_accent,
                    p.card_border,
                    p.card_inner,
                ),
            ]
            .spacing(8)
            .into()
        } else {
            let on_disk_ok = inspect.is_some_and(|s| s.file_exists);
            row![
                container(
                    column![
                        icon(IconKind::Download, 18.0, badge_col),
                        text(badge_txt).font(ui_bold()).size(9.5).color(badge_col),
                    ]
                    .spacing(2)
                    .align_x(iced::Alignment::Center),
                )
                .width(Length::Fixed(54.0))
                .height(Length::Fixed(54.0))
                .center_x(Length::Fixed(54.0))
                .center_y(Length::Fixed(54.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(with_alpha(badge_col, 0.16))),
                    text_color: None,
                    border: Border {
                        color: with_alpha(badge_col, 0.45),
                        width: 1.0,
                        radius: 10.0.into(),
                    },
                    shadow: Shadow::default(),
                }),
                column![
                    text(format!(
                        "{} · {} ({})",
                        item.category,
                        badge_txt,
                        if on_disk_ok {
                            loc.tr("Details_FileOnDisk")
                        } else {
                            loc.tr("Details_FilePending")
                        }
                    ))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.text_primary),
                    progress_bar(0.0..=100.0, pct)
                        .height(Length::Fixed(9.0))
                        .width(Length::Fill)
                        .style(move |_| p.progress_bar_style()),
                    text(format!(
                        "{}: {}   ·   {}: {:.1}%",
                        loc.tr("Col_Speed"),
                        format_speed(speed),
                        loc.tr("Col_Progress"),
                        pct
                    ))
                    .size(11.0)
                    .color(p.text_secondary),
                ]
                .spacing(5)
                .width(Length::Fill),
            ]
            .spacing(12)
            .align_y(Vertical::Center)
            .into()
        };

    let preview_card = container(
        column![
            row![
                icon(IconKind::Sparkle, 13.0, p.accent_vivid),
                text(loc.tr("Details_LivePreviewTitle"))
                    .font(ui_bold())
                    .size(11.5)
                    .color(p.text_primary),
                horizontal_space(),
                container(
                    text(badge_txt)
                        .font(ui_bold())
                        .size(10.0)
                        .color(badge_col)
                        .wrapping(iced::widget::text::Wrapping::None)
                )
                .padding([2, 8])
                .style(move |_| p.badge_container(with_alpha(badge_col, 0.16), badge_col)),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            preview_body,
        ]
        .spacing(8),
    )
    .padding(11)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // 2. Structured Metadata List Cells
    let info_cell = |label: &'static str,
                     value: String,
                     val_color: Color,
                     mono: bool,
                     copy_payload: Option<(&'static str, String)>|
     -> Element<'a, Message> {
        let mut hdr = row![
            text(label)
                .font(ui_semibold())
                .size(10.5)
                .color(p.text_muted),
            horizontal_space(),
        ]
        .align_y(Vertical::Center);
        if let Some((copy_lbl, payload)) = copy_payload {
            hdr = hdr.push(
                button(icon(IconKind::Copy, 11.0, p.text_secondary))
                    .padding([2, 6])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::CopyTextToClipboard(copy_lbl.to_string(), payload)),
            );
        }
        let val_el = if mono {
            text(value)
                .font(mono_font(Weight::Normal))
                .size(11.5)
                .color(val_color)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
        } else {
            text(value)
                .font(ui_medium())
                .size(12.0)
                .color(val_color)
                .wrapping(iced::widget::text::Wrapping::WordOrGlyph)
        };
        container(column![hdr, val_el].spacing(3))
            .padding([8, 10])
            .width(Length::Fill)
            .clip(true)
            .style(move |_| p.inner_card_container())
            .into()
    };

    let (sha_text, sha_col, sha_copy) = match inspect {
        Some(s) if s.sha256_computing => {
            (loc.tr("Details_ShaComputing").to_string(), p.warning, None)
        }
        Some(s) => match &s.sha256_result {
            Some(Ok(hash)) => (hash.clone(), p.success, Some(("SHA-256", hash.clone()))),
            Some(Err(e)) => (e.clone(), p.danger, None),
            None => {
                let stored = item
                    .actual_hash_value
                    .clone()
                    .or_else(|| item.expected_hash_value.clone());
                (
                    stored
                        .clone()
                        .unwrap_or_else(|| loc.tr("Details_NotCheckedYet").to_string()),
                    p.text_secondary,
                    stored.map(|h| ("SHA-256", h)),
                )
            }
        },
        None => (
            loc.tr("Details_NotCheckedYet").to_string(),
            p.text_secondary,
            None,
        ),
    };

    let (virus_text, virus_col) = match inspect {
        Some(s) if s.virus_scanning => (loc.tr("Details_VirusScanning").to_string(), p.warning),
        Some(s) => match &s.virus_result {
            Some(Ok((true, msg))) => (msg.clone(), p.success),
            Some(Ok((false, msg))) => (msg.clone(), p.danger),
            Some(Err(e)) => (e.clone(), p.warning),
            None => (
                loc.tr("Details_NotScannedYet").to_string(),
                p.text_secondary,
            ),
        },
        None => (
            loc.tr("Details_NotScannedYet").to_string(),
            p.text_secondary,
        ),
    };

    let metadata_list = column![
        row![
            info_cell(
                loc.tr("Details_FieldName"),
                item.filename.clone(),
                p.text_primary,
                false,
                Some(("Filename", item.filename.clone())),
            ),
            info_cell(
                loc.tr("Details_FieldDiskName"),
                disk_filename.to_string(),
                p.text_primary,
                true,
                None,
            ),
        ]
        .spacing(8),
        row![
            info_cell(
                loc.tr("Details_FieldSize"),
                size_summary,
                p.accent_vivid,
                false,
                None,
            ),
            info_cell(
                loc.tr("Details_FieldType"),
                format!("{} · {} ({:?})", badge_txt, item.category, item.protocol),
                p.text_primary,
                false,
                None,
            ),
        ]
        .spacing(8),
        row![
            info_cell(
                loc.tr("Details_FieldDate"),
                format!("{}  →  {}", created_txt, completed_txt),
                p.text_secondary,
                true,
                None,
            ),
            info_cell(
                loc.tr("Details_FieldSource"),
                format!("{}  ({})", host_txt, item.url),
                Color::from_rgb8(0x60, 0xA5, 0xFA),
                true,
                Some(("URL", item.url.clone())),
            ),
        ]
        .spacing(8),
        info_cell(
            loc.tr("Details_FieldPath"),
            disk_path.to_string(),
            p.text_secondary,
            true,
            Some(("Path", disk_path.to_string())),
        ),
        row![
            info_cell(
                loc.tr("Details_FieldSha256"),
                sha_text,
                sha_col,
                true,
                sha_copy
            ),
            info_cell(
                loc.tr("Details_FieldVirus"),
                virus_text,
                virus_col,
                false,
                None,
            ),
        ]
        .spacing(8),
    ]
    .spacing(8);

    // 3. Full Action Toolbar at Bottom
    let action_bar = row![
        button(
            row![
                icon(IconKind::CheckCircle, 12.0, Color::WHITE),
                text(loc.tr("Details_BtnOpenFile"))
                    .font(ui_semibold())
                    .size(11.5)
                    .color(Color::WHITE)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(5)
            .align_y(Vertical::Center)
        )
        .padding([7, 11])
        .style(move |_, st| p.primary_button(st))
        .on_press(Message::OpenDownloadedFile(item.id.clone())),
        button(
            row![
                icon(IconKind::Folder, 12.0, Color::from_rgb8(0xFB, 0xBF, 0x24)),
                text(loc.tr("Details_BtnOpenLocation"))
                    .font(ui_medium())
                    .size(11.5)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(5)
            .align_y(Vertical::Center)
        )
        .padding([7, 11])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::RevealDownloadFolder(item.id.clone())),
        button(
            row![
                icon(IconKind::Activity, 12.0, p.success),
                text(loc.tr("Details_BtnVirusScan"))
                    .font(ui_medium())
                    .size(11.5)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(5)
            .align_y(Vertical::Center)
        )
        .padding([7, 11])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::ScanDownloadVirus(item.id.clone())),
        button(
            row![
                icon(IconKind::Sparkle, 12.0, p.accent_vivid),
                text(loc.tr("Details_BtnCheckSha"))
                    .font(ui_medium())
                    .size(11.5)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(5)
            .align_y(Vertical::Center)
        )
        .padding([7, 11])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::VerifyDownloadHash(item.id.clone())),
        horizontal_space(),
        button(
            row![
                icon(IconKind::Trash, 12.0, p.warning),
                text(loc.tr("Details_BtnRemoveList"))
                    .font(ui_medium())
                    .size(11.5)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(5)
            .align_y(Vertical::Center)
        )
        .padding([7, 10])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::TaskDetailsDeleteAndClose(
            window_id,
            item.id.clone(),
            false
        )),
        button(
            row![
                icon(IconKind::Trash, 12.0, Color::WHITE),
                text(loc.tr("Details_BtnDeleteDisk"))
                    .font(ui_semibold())
                    .size(11.5)
                    .color(Color::WHITE)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(5)
            .align_y(Vertical::Center)
        )
        .padding([7, 10])
        .style(move |_, st| p.colored_button(p.danger, st))
        .on_press(Message::TaskDetailsDeleteAndClose(
            window_id,
            item.id.clone(),
            true
        )),
        button(
            text(loc.tr("Common_Close"))
                .font(ui_medium())
                .size(11.5)
                .wrapping(iced::widget::text::Wrapping::None)
        )
        .padding([7, 12])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::WindowCloseRequested(window_id)),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    column![
        row![
            text(&item.filename)
                .font(ui_bold())
                .size(FONT_SUBTITLE)
                .color(p.text_primary)
                .width(Length::Fill),
            container(
                row![
                    container(horizontal_space())
                        .width(Length::Fixed(7.0))
                        .height(Length::Fixed(7.0))
                        .style(move |_| p.status_dot_container(st_col)),
                    text(status_label(loc, display_status))
                        .font(ui_semibold())
                        .size(FONT_XS)
                        .color(p.text_primary)
                        .wrapping(iced::widget::text::Wrapping::None),
                ]
                .spacing(6)
                .align_y(Vertical::Center)
            )
            .padding([4, 10])
            .style(move |_| p.status_pill_container()),
        ]
        .spacing(10)
        .align_y(Vertical::Center),
        scrollable(column![preview_card, metadata_list].spacing(10))
            .height(Length::Fill)
            .width(Length::Fill)
            .style(move |_, st| p.scrollable_style(st)),
        Rule::horizontal(1).style(move |_| p.divider_rule()),
        action_bar,
    ]
    .spacing(10)
    .into()
}

fn view_queue_manager(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let f = &app.queue_form;

    let mut q_list = Column::new().spacing(4);
    for q in &app.queues {
        let qc = q.clone();
        q_list = q_list.push(
            row![
                button(
                    text(format!(
                        "{} ({} {})",
                        q.name,
                        loc.tr("Queue_MaxPrefix"),
                        q.max_concurrent
                    ))
                    .size(12)
                )
                .width(Length::Fill)
                .padding([6, 8])
                .style(move |_, st| p.sidebar_item_button(f.id == q.id, st))
                .on_press(Message::QueueSelectEdit(qc)),
                button(icon(IconKind::Trash, 12.0, Color::WHITE))
                    .padding([5, 8])
                    .style(move |_, st| p.colored_button(p.danger, st))
                    .on_press(Message::QueueDelete(q.id.clone())),
            ]
            .spacing(4),
        );
    }

    let post_actions = [
        (PostCompletionAction::None, loc.tr("Queue_PostNone")),
        (
            PostCompletionAction::Hibernate,
            loc.tr("Queue_PostHibernate"),
        ),
        (PostCompletionAction::Shutdown, loc.tr("Queue_PostShutdown")),
    ];
    let mut post_row = row![text(loc.tr("Queue_PostActionLabel"))
        .size(11.5)
        .color(p.text_secondary)]
    .spacing(6)
    .align_y(Vertical::Center);
    for (act, lbl) in post_actions {
        let active = f.post_action == act;
        post_row = post_row.push(
            button(text(lbl).size(11.5))
                .padding([4, 10])
                .style(move |_, st| p.secondary_button(active, st))
                .on_press(Message::QueuePostActionChanged(act)),
        );
    }

    let editor = container(
        column![
            text(loc.tr("Queue_ConfigTitle"))
                .size(14)
                .color(p.text_primary),
            text_input(loc.tr("Queue_NamePlaceholder"), &f.name)
                .on_input(Message::QueueNameChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            text_input(loc.tr("Queue_MaxConcurrentPlaceholder"), &f.max_concurrent)
                .on_input(Message::QueueMaxConcurrentChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            themed_toggle_label(
                p,
                loc.tr("Queue_ScheduleToggle"),
                f.schedule_enabled,
                Message::QueueScheduleToggled,
            ),
            row![
                text_input(loc.tr("Queue_StartTimePlaceholder"), &f.start_time)
                    .on_input(Message::QueueStartTimeChanged)
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
                text_input(loc.tr("Queue_StopTimePlaceholder"), &f.stop_time)
                    .on_input(Message::QueueStopTimeChanged)
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8),
            post_row,
            row![
                button(text(loc.tr("Common_New")).size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::QueueNew),
                button(text(loc.tr("Queue_SaveBtn")).size(12))
                    .padding([6, 14])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::QueueSave),
            ]
            .spacing(8),
        ]
        .spacing(10),
    )
    .padding(12)
    .width(Length::FillPortion(2))
    .style(move |_| p.card_container());

    column![
        row![
            container(scrollable(q_list).style(move |_, st| p.scrollable_style(st)))
                .padding(8)
                .width(Length::FillPortion(1))
                .height(Length::Fill)
                .style(move |_| p.card_container()),
            editor,
        ]
        .spacing(10)
        .height(Length::Fill),
        row![
            horizontal_space(),
            button(text(loc.tr("Common_Close")).size(12))
                .padding([6, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
        ],
    ]
    .spacing(10)
    .into()
}

fn view_category_rules(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let f = &app.rule_form;

    let mut list = Column::new().spacing(4);
    for r in &app.category_rules {
        let rc = r.clone();
        list = list.push(
            row![
                button(
                    text(format!(
                        "[P{}] {} ({})",
                        r.priority, r.category_name, r.pattern
                    ))
                    .size(11.5)
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(move |_, st| p.sidebar_item_button(f.id == r.id, st))
                .on_press(Message::RuleSelectEdit(rc)),
                button(icon(IconKind::Trash, 12.0, Color::WHITE))
                    .padding([4, 8])
                    .style(move |_, st| p.colored_button(p.danger, st))
                    .on_press(Message::RuleDelete(r.id.clone())),
            ]
            .spacing(4),
        );
    }

    let types = [
        (CategoryRuleType::Extension, loc.tr("Rule_TypeExtension")),
        (
            CategoryRuleType::RegexFilename,
            loc.tr("Rule_TypeRegexFile"),
        ),
        (
            CategoryRuleType::RegexDomain,
            loc.tr("Rule_TypeRegexDomain"),
        ),
    ];
    let mut type_row = row![].spacing(5).align_y(Vertical::Center);
    for (t, lbl) in types {
        let active = f.rule_type == t;
        type_row = type_row.push(
            button(text(lbl).size(11))
                .padding([4, 9])
                .style(move |_, st| p.secondary_button(active, st))
                .on_press(Message::RuleTypeChanged(t)),
        );
    }

    let editor = container(
        column![
            text(loc.tr("Rule_EditorTitle"))
                .size(13.5)
                .color(p.text_primary),
            text_input(loc.tr("Rule_CategoryPlaceholder"), &f.category_name)
                .on_input(Message::RuleCategoryChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            text_input(loc.tr("Rule_PatternPlaceholder"), &f.pattern)
                .on_input(Message::RulePatternChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            text_input(loc.tr("Rule_TargetDirPlaceholder"), &f.target_directory)
                .on_input(Message::RuleTargetDirChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            row![
                type_row,
                horizontal_space(),
                text_input(loc.tr("Rule_PriorityPlaceholder"), &f.priority)
                    .on_input(Message::RulePriorityChanged)
                    .width(Length::Fixed(80.0))
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                button(text(loc.tr("Common_New")).size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::RuleNew),
                button(text(loc.tr("Rule_SaveBtn")).size(11.5))
                    .padding([5, 12])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::RuleSave),
            ]
            .spacing(8),
            text(loc.tr("Rule_SimulatorTitle"))
                .size(13)
                .color(p.text_primary),
            row![
                text_input("sample.zip", &f.sim_filename)
                    .on_input(Message::RuleSimFilenameChanged)
                    .padding([5, 8])
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
                text_input("https://github.com/...", &f.sim_url)
                    .on_input(Message::RuleSimUrlChanged)
                    .padding([5, 8])
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
                button(text(loc.tr("Rule_TestBtn")).size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::RuleSimulate),
            ]
            .spacing(6),
            text(&f.sim_result).size(11.5).color(p.accent),
        ]
        .spacing(8),
    )
    .padding(12)
    .width(Length::FillPortion(2))
    .style(move |_| p.card_container());

    column![
        row![
            container(scrollable(list).style(move |_, st| p.scrollable_style(st)))
                .padding(8)
                .width(Length::FillPortion(1))
                .height(Length::Fill)
                .style(move |_| p.card_container()),
            editor,
        ]
        .spacing(10)
        .height(Length::Fill),
        row![
            horizontal_space(),
            button(text(loc.tr("Common_Close")).size(12))
                .padding([6, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
        ],
    ]
    .spacing(10)
    .into()
}

fn view_donate(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let crimson = Color::from_rgb8(0xFF, 0x3B, 0x5C);
    let selected_idx = app.donate_selected_tier.min(4);

    struct DonateTierSpec {
        title_key: &'static str,
        amount_display: &'static str,
        transfer_content: &'static str,
        icon_kind: IconKind,
    }

    const TIERS: [DonateTierSpec; 5] = [
        DonateTierSpec {
            title_key: "Donate_Tier_10k",
            amount_display: "10,000 đ",
            transfer_content: "mua cho long banh my",
            icon_kind: IconKind::Leaf,
        },
        DonateTierSpec {
            title_key: "Donate_Tier_50k",
            amount_display: "50,000 đ",
            transfer_content: "mua cho long coc tra sua",
            icon_kind: IconKind::Sparkle,
        },
        DonateTierSpec {
            title_key: "Donate_Tier_100k",
            amount_display: "100,000 đ",
            transfer_content: "mua cho long bat pho dac biet",
            icon_kind: IconKind::Bolt,
        },
        DonateTierSpec {
            title_key: "Donate_Tier_200k",
            amount_display: "200,000 đ",
            transfer_content: "mua cho long tien xang nua thang",
            icon_kind: IconKind::Activity,
        },
        DonateTierSpec {
            title_key: "Donate_Tier_500k",
            amount_display: "500,000 đ",
            transfer_content: "ban phuoc ban loc",
            icon_kind: IconKind::Heart,
        },
    ];

    let active_tier = &TIERS[selected_idx];

    let subtitle_banner = row![
        container(icon(IconKind::Heart, 14.0, crimson))
            .width(Length::Fixed(30.0))
            .height(Length::Fixed(30.0))
            .center_x(Length::Fixed(30.0))
            .center_y(Length::Fixed(30.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(with_alpha(crimson, 0.16))),
                text_color: None,
                border: Border {
                    color: with_alpha(crimson, 0.35),
                    width: 1.0,
                    radius: 8.0.into(),
                },
                shadow: Shadow::default(),
            }),
        text(loc.tr("Donate_Subtitle"))
            .size(FONT_SM)
            .color(p.text_secondary)
            .width(Length::Fill),
    ]
    .spacing(10)
    .align_y(Vertical::Center);

    // Left column: 5 selectable donate tiers (matching original DonateWindow.xaml)
    let mut tiers_col = Column::new().spacing(8).width(Length::Fill);
    for (idx, tier) in TIERS.iter().enumerate() {
        let is_sel = idx == selected_idx;
        let ic_col = if is_sel { crimson } else { p.text_secondary };
        let amt_col = if is_sel { crimson } else { p.text_secondary };

        let radio = container(if is_sel {
            icon(IconKind::CheckCircle, 14.0, Color::WHITE)
        } else {
            horizontal_space().into()
        })
        .width(Length::Fixed(20.0))
        .height(Length::Fixed(20.0))
        .center_x(Length::Fixed(20.0))
        .center_y(Length::Fixed(20.0))
        .style(move |_| container::Style {
            background: Some(Background::Color(if is_sel {
                crimson
            } else {
                Color::TRANSPARENT
            })),
            text_color: None,
            border: Border {
                color: if is_sel { crimson } else { p.card_border },
                width: 1.8,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        });

        let tier_btn = button(
            container(
                row![
                    container(icon(tier.icon_kind, 15.0, ic_col))
                        .width(Length::Fixed(32.0))
                        .height(Length::Fixed(32.0))
                        .center_x(Length::Fixed(32.0))
                        .center_y(Length::Fixed(32.0))
                        .style(move |_| container::Style {
                            background: Some(Background::Color(if is_sel {
                                with_alpha(crimson, 0.16)
                            } else {
                                p.card_inner
                            })),
                            text_color: None,
                            border: Border {
                                color: Color::TRANSPARENT,
                                width: 0.0,
                                radius: 9.0.into(),
                            },
                            shadow: Shadow::default(),
                        }),
                    text(loc.tr(tier.title_key))
                        .font(ui_semibold())
                        .size(13.0)
                        .color(p.text_primary)
                        .width(Length::Fill),
                    text(tier.amount_display)
                        .font(mono_font(Weight::Bold))
                        .size(12.5)
                        .color(amt_col),
                    radio,
                ]
                .spacing(10)
                .align_y(Vertical::Center),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_y(Vertical::Center),
        )
        .width(Length::Fill)
        .height(Length::Fixed(54.0))
        .padding([0, 14])
        .style(move |_, st| {
            let hovered = matches!(st, button::Status::Hovered);
            button::Style {
                background: Some(Background::Color(if is_sel {
                    with_alpha(crimson, 0.14)
                } else if hovered {
                    p.card_inner
                } else {
                    p.card
                })),
                text_color: p.text_primary,
                border: Border {
                    color: if is_sel {
                        crimson
                    } else if hovered {
                        with_alpha(crimson, 0.55)
                    } else {
                        p.card_border
                    },
                    width: 1.5,
                    radius: 12.0.into(),
                },
                shadow: Shadow::default(),
            }
        })
        .on_press(Message::DonateSelectTier(idx));

        tiers_col = tiers_col.push(tier_btn);
    }

    // Right column: Crisp white VietQR card showing the selected tier's QR code
    // Fixed outer height ensures switching tiers NEVER shifts window height or bounces layout.
    let qr_card = container(
        column![
            container(
                image::Image::new(donate_qr_handle(selected_idx))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(ContentFit::Contain),
            )
            .width(Length::Fill)
            .height(Length::Fixed(272.0))
            .padding(8)
            .style(move |_| container::Style {
                background: Some(Background::Color(Color::WHITE)),
                text_color: None,
                border: Border {
                    color: with_alpha(crimson, 0.55),
                    width: 1.5,
                    radius: 14.0.into(),
                },
                shadow: Shadow::default(),
            }),
            text(loc.tr("Donate_ScanHint"))
                .size(10.5)
                .color(p.text_muted),
        ]
        .spacing(6)
        .align_x(iced::Alignment::Center),
    )
    .width(Length::Fixed(238.0))
    .height(Length::Fixed(308.0));

    let top_grid = row![tiers_col, qr_card].spacing(18);

    // Bottom card: Bank details with inline Copy buttons (locked 38px row height prevents jitter)
    let bank_row = |label: &'static str,
                    value: &'static str,
                    mono: bool,
                    highlight: Option<Color>,
                    copyable: bool|
     -> Element<'_, Message> {
        let val_col = highlight.unwrap_or(p.text_primary);
        let val_text = if mono {
            text(value)
                .font(mono_font(Weight::Bold))
                .size(12.5)
                .color(val_col)
                .wrapping(iced::widget::text::Wrapping::None)
                .width(Length::Fill)
        } else {
            text(value)
                .font(ui_semibold())
                .size(12.5)
                .color(val_col)
                .wrapping(iced::widget::text::Wrapping::None)
                .width(Length::Fill)
        };
        let mut r = row![
            text(label)
                .size(FONT_SM)
                .color(p.text_secondary)
                .wrapping(iced::widget::text::Wrapping::None)
                .width(Length::Fixed(136.0)),
            val_text,
        ]
        .spacing(8)
        .align_y(Vertical::Center);
        if copyable {
            r = r.push(
                button(icon(IconKind::Copy, 13.0, p.text_primary))
                    .padding([5, 9])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::DonateCopyField(value.to_string())),
            );
        }
        container(r)
            .padding([0, 14])
            .height(Length::Fixed(38.0))
            .width(Length::Fill)
            .align_y(Vertical::Center)
            .into()
    };

    let bank_card = container(
        column![
            bank_row(loc.tr("Donate_BankLabel"), "VP Bank", false, None, false),
            Rule::horizontal(1).style(move |_| p.divider_rule()),
            bank_row(
                loc.tr("Donate_AccountNumberLabel"),
                "59182087777",
                true,
                None,
                true,
            ),
            Rule::horizontal(1).style(move |_| p.divider_rule()),
            bank_row(
                loc.tr("Donate_AccountHolderLabel"),
                "NGUYEN THANH LONG",
                false,
                None,
                true,
            ),
            Rule::horizontal(1).style(move |_| p.divider_rule()),
            bank_row(
                loc.tr("Donate_ContentLabel"),
                active_tier.transfer_content,
                true,
                Some(crimson),
                true,
            ),
        ]
        .spacing(0),
    )
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let star_btn = button(
        row![
            icon(IconKind::Star, 13.5, Color::WHITE),
            text(loc.tr("Donate_SendStarBtn"))
                .font(ui_bold())
                .size(12.0)
                .color(Color::WHITE),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding([7, 14])
    .style(move |_, st| p.colored_button(Color::from_rgb8(0xD9, 0x77, 0x06), st))
    .on_press(Message::OpenExternalUrl(
        "https://github.com/longtygu/JustDownIt_V2_Rust".into(),
    ));

    let github_btn = button(
        row![
            icon(IconKind::Terminal, 12.0, p.text_secondary),
            text(loc.tr("About_OpenGitHubBtn"))
                .font(ui_medium())
                .size(11.5),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding([7, 12])
    .style(move |_, st| p.secondary_button(false, st))
    .on_press(Message::OpenExternalUrl(
        "https://github.com/longtygu/JustDownIt_V2_Rust".into(),
    ));

    let copy_pill: Element<'_, Message> = if let Some(msg) = &app.donate_copied_feedback {
        container(
            text(msg)
                .font(ui_semibold())
                .size(11.0)
                .color(p.success)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .padding([4, 10])
        .style(move |_| p.badge_container(with_alpha(p.success, 0.14), p.success))
        .into()
    } else {
        horizontal_space().width(Length::Shrink).into()
    };

    let footer = container(
        row![
            star_btn,
            github_btn,
            copy_pill,
            horizontal_space(),
            button(
                text(loc.tr("Common_Close"))
                    .font(ui_semibold())
                    .size(FONT_MD)
            )
            .padding([7, 18])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::WindowCloseRequested(window_id)),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .height(Length::Fixed(36.0))
    .width(Length::Fill)
    .align_y(Vertical::Center);

    column![subtitle_banner, top_grid, bank_card, footer]
        .spacing(12)
        .into()
}

fn view_power_countdown(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let Some(pc) = &app.power_countdown else {
        return text(loc.tr("Power_NoneScheduled")).into();
    };
    let action_name = match pc.action {
        PostCompletionAction::None => loc.tr("Queue_PostNone"),
        PostCompletionAction::Hibernate => loc.tr("Queue_PostHibernate"),
        PostCompletionAction::Shutdown => loc.tr("Queue_PostShutdown"),
    };

    column![
        text(format!(
            "{} '{}'!",
            loc.tr("Power_QueueFinished"),
            pc.queue_name
        ))
        .size(15)
        .color(p.text_primary),
        text(format!(
            "{}: {} ({}s)",
            loc.tr("Power_ExecutingIn"),
            action_name,
            pc.seconds_remaining
        ))
        .size(13.5)
        .color(p.warning),
        progress_bar(0.0..=60.0, pc.seconds_remaining as f32)
            .height(Length::Fixed(10.0))
            .style(move |_| p.progress_bar_style()),
        row![
            horizontal_space(),
            button(text(loc.tr("Common_Cancel")).size(12.5))
                .padding([7, 16])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::PowerCancel),
            button(text(loc.tr("Power_ExecuteNow")).size(12.5))
                .padding([7, 16])
                .style(move |_, st| p.colored_button(p.danger, st))
                .on_press(Message::PowerExecuteNow),
        ]
        .spacing(8),
    ]
    .spacing(12)
    .into()
}

fn view_mini_widget(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let loc = &app.loc;
    let cur_mode = app.settings.performance_mode;

    // Dedicated sleek dark Taskbar Mini Menu / Widget with quick 5-mode switcher & synced language
    let dark_bg = Color::from_rgb8(0x10, 0x15, 0x20);
    let dark_inner = Color::from_rgb8(0x1A, 0x22, 0x33);
    let dark_border = Color::from_rgb8(0x2B, 0x37, 0x4E);
    let text_hi = Color::from_rgb8(0xF3, 0xF6, 0xFC);
    let text_dim = Color::from_rgb8(0x9C, 0xA8, 0xBA);
    let cyan = Color::from_rgb8(0x38, 0xBD, 0xF8);

    let dark_btn = move |st: button::Status| button::Style {
        background: Some(Background::Color(match st {
            button::Status::Hovered => Color::from_rgb8(0x27, 0x33, 0x4A),
            button::Status::Pressed => Color::from_rgb8(0x1F, 0x29, 0x3D),
            _ => dark_inner,
        })),
        text_color: text_hi,
        border: Border {
            color: dark_border,
            width: 1.0,
            radius: 6.0.into(),
        },
        shadow: Shadow::default(),
    };

    let modes = [
        (
            DownloadPerformanceMode::Eco,
            loc.tr("Perf_Eco"),
            IconKind::Leaf,
        ),
        (
            DownloadPerformanceMode::Balance,
            loc.tr("Perf_Balance"),
            IconKind::Sliders,
        ),
        (
            DownloadPerformanceMode::Turbo,
            loc.tr("Perf_Turbo"),
            IconKind::Bolt,
        ),
        (
            DownloadPerformanceMode::Heavy24x7,
            loc.tr("Perf_Heavy"),
            IconKind::Clock,
        ),
        (
            DownloadPerformanceMode::Auto,
            loc.tr("Perf_Auto"),
            IconKind::Sparkle,
        ),
    ];

    let mut mode_row = row![].spacing(3).align_y(Vertical::Center);
    for (mode, label, kind) in modes {
        let active = cur_mode == mode;
        let fill = mode_signature_color(mode);
        let ic_col = if active { Color::WHITE } else { text_dim };
        mode_row = mode_row.push(
            button(
                row![
                    icon(kind, 9.5, ic_col),
                    text(label)
                        .font(if active { ui_bold() } else { ui_medium() })
                        .size(9.5),
                ]
                .spacing(3)
                .align_y(Vertical::Center),
            )
            .padding([4, 6])
            .style(move |_, st| {
                let bg = if active {
                    fill
                } else if matches!(st, button::Status::Hovered) {
                    Color::from_rgb8(0x26, 0x31, 0x46)
                } else {
                    Color::TRANSPARENT
                };
                button::Style {
                    background: Some(Background::Color(bg)),
                    text_color: if active { Color::WHITE } else { text_dim },
                    border: Border {
                        color: if active {
                            with_alpha(Color::WHITE, 0.28)
                        } else {
                            Color::TRANSPARENT
                        },
                        width: if active { 1.0 } else { 0.0 },
                        radius: 6.0.into(),
                    },
                    shadow: Shadow::default(),
                }
            })
            .on_press(Message::SetPerformanceMode(mode)),
        );
    }

    // Use `mouse_area().on_press(DragWindow)` (fires on mouse DOWN, unlike `button` which fires
    // on mouse UP!) so the floating Mini Widget can be smoothly grabbed and moved anywhere on screen.
    let drag_handle = mouse_area(
        container(
            row![
                image::Image::new(app_icon_handle())
                    .width(Length::Fixed(16.0))
                    .height(Length::Fixed(16.0))
                    .content_fit(ContentFit::Contain),
                text("JustDownIt V2")
                    .font(ui_semibold())
                    .size(11.5)
                    .color(text_hi)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([4, 8])
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(dark_inner)),
            text_color: Some(text_hi),
            border: Border {
                color: dark_border,
                width: 1.0,
                radius: 6.0.into(),
            },
            shadow: Shadow::default(),
        }),
    )
    .interaction(mouse::Interaction::Grab)
    .on_press(Message::DragWindow(window_id));

    let speed_drag_strip = mouse_area(
        row![
            text(format_speed(app.aggregate_speed_bps))
                .font(ui_bold())
                .size(17.5)
                .color(cyan),
            horizontal_space(),
            text(format!(
                "{} {} / {}",
                loc.tr("Status_TasksLabel"),
                app.active_count,
                app.downloads.len()
            ))
            .font(ui_medium())
            .size(11.0)
            .color(text_dim),
        ]
        .align_y(Vertical::Center)
        .width(Length::Fill),
    )
    .interaction(mouse::Interaction::Grab)
    .on_press(Message::DragWindow(window_id));

    let card = column![
        row![
            drag_handle,
            button(icon(IconKind::Plus, 10.5, cyan))
                .padding([4, 7])
                .style(move |_, st| dark_btn(st))
                .on_press(Message::OpenWindow(WindowKind::AddDownload)),
            button(
                text(loc.tr("Tray_ShowMain"))
                    .font(ui_medium())
                    .size(10.0)
                    .wrapping(iced::widget::text::Wrapping::None)
            )
            .padding([3, 7])
            .style(move |_, st| dark_btn(st))
            .on_press(Message::OpenWindow(WindowKind::Main)),
            button(icon(IconKind::Close, 10.0, text_dim))
                .padding([4, 6])
                .style(move |_, st| dark_btn(st))
                .on_press(Message::WindowCloseRequested(window_id)),
        ]
        .spacing(4)
        .align_y(Vertical::Center),
        speed_drag_strip,
        container(mode_row)
            .padding(3)
            .width(Length::Fill)
            .style(move |_| container::Style {
                background: Some(Background::Color(dark_inner)),
                text_color: Some(text_hi),
                border: Border {
                    color: dark_border,
                    width: 1.0,
                    radius: 8.0.into(),
                },
                shadow: Shadow::default(),
            }),
    ]
    .spacing(8)
    .padding(10);

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(dark_bg)),
            text_color: Some(text_hi),
            border: Border {
                color: with_alpha(mode_signature_color(cur_mode), 0.55),
                width: 1.2,
                radius: 10.0.into(),
            },
            shadow: Shadow::default(),
        })
        .into()
}

fn view_drop_zone(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    let header_drag = mouse_area(
        container(
            row![
                icon(IconKind::Download, 12.0, p.accent),
                text(loc.tr("Widget_DropZone_Title"))
                    .font(ui_semibold())
                    .size(11.5)
                    .color(p.accent)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(5)
            .align_y(Vertical::Center),
        )
        .padding([3, 8])
        .width(Length::Fill)
        .style(move |_| p.inner_card_container()),
    )
    .interaction(mouse::Interaction::Grab)
    .on_press(Message::DragWindow(window_id));

    let body_drag = mouse_area(
        container(
            text(loc.tr("DropZone_Hint"))
                .size(11.5)
                .color(p.text_secondary),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill),
    )
    .interaction(mouse::Interaction::Grab)
    .on_press(Message::DragWindow(window_id));

    container(
        column![
            row![
                header_drag,
                button(icon(IconKind::Close, 10.0, p.text_primary))
                    .padding([4, 6])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::WindowCloseRequested(window_id)),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            body_drag,
            button(
                text(format!("+ {}", loc.tr("Nav_AddUrl")))
                    .font(ui_semibold())
                    .size(11.5)
            )
            .padding([5, 14])
            .style(move |_, st| p.primary_button(st))
            .on_press(Message::OpenWindow(WindowKind::AddDownload)),
        ]
        .spacing(8)
        .align_x(iced::Alignment::Center),
    )
    .padding(10)
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| p.card_container())
    .into()
}

fn view_legal_notice(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let accepted = app.has_accepted_legal_notice();

    let tab_btn = |label: &'static str, tab: LegalDocTab| {
        let active = app.legal_tab == tab;
        button(text(label).font(ui_semibold()).size(11.5))
            .padding([5, 12])
            .style(move |_, st| p.segmented_pill_button(active, p.accent, 6.0, st))
            .on_press(Message::LegalSelectTab(tab))
    };

    let tabs_row = container(
        row![
            tab_btn(loc.tr("Legal_Tab_Disclaimer"), LegalDocTab::Disclaimer),
            tab_btn(loc.tr("Settings_About_Apache"), LegalDocTab::ApacheLicense),
            tab_btn(loc.tr("Settings_About_Privacy"), LegalDocTab::Privacy),
            tab_btn(
                loc.tr("Settings_About_Notice"),
                LegalDocTab::ThirdPartyNotice
            ),
        ]
        .spacing(2),
    )
    .padding(2)
    .style(move |_| p.segmented_track_container(8.0));

    let body_text: &'static str = match app.legal_tab {
        LegalDocTab::Disclaimer => DISCLAIMER_TEXT,
        LegalDocTab::ApacheLicense => APACHE_2_LICENSE_TEXT,
        LegalDocTab::Privacy => PRIVACY_TEXT,
        LegalDocTab::ThirdPartyNotice => {
            static COMBINED: OnceLock<String> = OnceLock::new();
            COMBINED
                .get_or_init(|| {
                    format!("{NOTICE_TEXT}\n\n================================================================================\n\n{THIRD_PARTY_TEXT}")
                })
                .as_str()
        }
    };

    let header_note = if accepted {
        text(loc.tr("Legal_HeaderAccepted"))
            .size(11.5)
            .color(p.text_secondary)
    } else {
        text(loc.tr("Legal_HeaderPrompt")).size(12).color(p.accent)
    };

    let footer: Element<'_, Message> = if accepted {
        row![
            text(loc.tr("Settings_About_LicenseLine"))
                .size(11)
                .color(p.text_muted),
            horizontal_space(),
            button(text(loc.tr("Common_Close")).size(12.5))
                .padding([7, 16])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::WindowCloseRequested(window_id)),
        ]
        .align_y(Vertical::Center)
        .into()
    } else {
        row![
            text(loc.tr("Legal_RequiredOnce"))
                .size(11)
                .color(p.text_muted),
            horizontal_space(),
            button(text(loc.tr("Legal_DeclineBtn")).size(12))
                .padding([7, 14])
                .style(move |_, st| p.colored_button(p.danger, st))
                .on_press(Message::LegalDecline),
            button(text(loc.tr("Legal_AcceptBtn")).size(12.5))
                .padding([7, 18])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::LegalAccept),
        ]
        .spacing(8)
        .align_y(Vertical::Center)
        .into()
    };

    column![
        header_note,
        tabs_row,
        container(
            scrollable(
                container(
                    text(body_text)
                        .font(mono_font(Weight::Normal))
                        .size(11.5)
                        .color(p.text_primary)
                )
                .padding([6, 8]),
            )
            .height(Length::Fill)
            .style(move |_, st| p.scrollable_style(st)),
        )
        .padding(10)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.graph_container()),
        footer,
    ]
    .spacing(10)
    .into()
}

fn view_app_update(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let ui = &app.app_update_ui;

    let cur_ver = format!("v{}", env!("CARGO_PKG_VERSION"));
    let (
        latest_ver,
        title_txt,
        published_txt,
        asset_txt,
        sha_preview,
        notes_txt,
        is_avail,
        rel_url,
    ) = if let Some(info) = &app.update_info {
        let sha_short = info
            .expected_sha256
            .as_deref()
            .map(|s| {
                let prefix: String = s.chars().take(16).collect();
                format!("{prefix}...")
            })
            .unwrap_or_else(|| "—".to_string());
        let asset_label = match (&info.asset_name, info.asset_size_bytes) {
            (Some(name), sz) if sz > 0 => format!("{name} ({})", format_bytes(sz as i64)),
            (Some(name), _) => name.clone(),
            _ => "—".to_string(),
        };
        let notes = if info.release_notes.trim().is_empty() {
            loc.tr("Update_NoNotes").to_string()
        } else {
            info.release_notes.clone()
        };
        (
            format!("v{}", info.latest_version),
            if info.release_title.trim().is_empty() {
                format!("JustDownIt V2 v{}", info.latest_version)
            } else {
                info.release_title.clone()
            },
            if info.published_at.trim().is_empty() {
                "—".to_string()
            } else {
                info.published_at.chars().take(10).collect()
            },
            asset_label,
            sha_short,
            notes,
            info.is_update_available,
            info.release_page_url.clone(),
        )
    } else {
        (
            "—".to_string(),
            format!("JustDownIt V2 {cur_ver}"),
            "—".to_string(),
            "—".to_string(),
            "—".to_string(),
            loc.tr("Update_NoNotes").to_string(),
            false,
            "https://github.com/longtygu/JustDownIt_V2_Rust/releases".to_string(),
        )
    };

    // 1. TOP SECTION: Release Description & Changelog Card
    let release_desc_card = container(
        column![
            row![
                image::Image::new(app_icon_handle())
                    .width(Length::Fixed(34.0))
                    .height(Length::Fixed(34.0))
                    .content_fit(ContentFit::Contain),
                column![
                    row![
                        text(title_txt)
                            .font(ui_bold())
                            .size(p.sz(FONT_SUBTITLE))
                            .color(p.text_primary)
                            .width(Length::Fill),
                        container(
                            text(format!("{cur_ver} -> {latest_ver}"))
                                .font(ui_semibold())
                                .size(11.0)
                                .color(if is_avail { p.success } else { p.accent_vivid })
                                .wrapping(iced::widget::text::Wrapping::None)
                        )
                        .padding([3, 10])
                        .width(Length::Shrink)
                        .style(move |_| {
                            let c = if is_avail { p.success } else { p.accent };
                            p.badge_container(with_alpha(c, 0.16), c)
                        }),
                    ]
                    .spacing(10)
                    .align_y(Vertical::Center),
                    text(format!(
                        "{} {published_txt}   |   {} {asset_txt}   |   SHA-256: {sha_preview}",
                        loc.tr("Update_PublishedLabel"),
                        loc.tr("Update_AssetLabel")
                    ))
                    .font(ui_regular())
                    .size(11.0)
                    .color(p.text_secondary),
                ]
                .spacing(3)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            text(loc.tr("Update_ReleaseDesc"))
                .font(ui_semibold())
                .size(FONT_SM)
                .color(p.text_primary),
            container(
                scrollable(
                    container(
                        text(notes_txt)
                            .font(ui_regular())
                            .size(12.0)
                            .color(p.text_secondary)
                    )
                    .padding([4, 6])
                )
                .height(Length::Fixed(142.0))
                .style(move |_, st| p.scrollable_style(st))
            )
            .padding(8)
            .width(Length::Fill)
            .style(move |_| p.graph_container()),
        ]
        .spacing(8),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // 2. BOTTOM SECTION: Detailed Transfer Progress & Live Speed Table
    let (stage_label, stage_color) = match ui.stage {
        UpdateTransferStage::Idle => (loc.tr("Update_StageIdle"), p.text_secondary),
        UpdateTransferStage::Checking => (loc.tr("Update_StageChecking"), p.accent_vivid),
        UpdateTransferStage::Downloading => (loc.tr("Update_StageDownloading"), p.accent_vivid),
        UpdateTransferStage::VerifyingSha256 => (loc.tr("Update_StageVerifying"), p.warning),
        UpdateTransferStage::Completed => (loc.tr("Update_StageDone"), p.success),
        UpdateTransferStage::Cancelled => (loc.tr("Update_StageCancelled"), p.warning),
        UpdateTransferStage::Failed => (loc.tr("Update_StageFailed"), p.danger),
    };

    let pct = (ui.progress_fraction() * 100.0).clamp(0.0, 100.0);
    let speed_txt = if ui.speed_bps > 0.0 {
        format_speed(ui.speed_bps)
    } else {
        "0 B/s".to_string()
    };
    let transferred_txt = format_size_pair(ui.downloaded_bytes as i64, ui.total_bytes as i64);
    let eta_txt = match ui.eta_seconds {
        Some(secs) if secs > 0 => format!("{:02}:{:02}", secs / 60, secs % 60),
        Some(0) if ui.stage == UpdateTransferStage::Completed => "00:00".to_string(),
        _ => "—".to_string(),
    };
    let integrity_txt = if ui.sha256_verified {
        "Verified OK".to_string()
    } else if ui.stage == UpdateTransferStage::VerifyingSha256 {
        "Checking...".to_string()
    } else {
        "Pending".to_string()
    };
    let integrity_color = if ui.sha256_verified {
        p.success
    } else if ui.stage == UpdateTransferStage::VerifyingSha256 {
        p.warning
    } else {
        p.text_secondary
    };

    let metric_cell = |label: &'static str, value: String, color: Color| -> Element<'_, Message> {
        container(
            column![
                text(label)
                    .font(ui_regular())
                    .size(10.5)
                    .color(p.text_muted),
                text(value).font(ui_bold()).size(13.0).color(color),
            ]
            .spacing(3),
        )
        .padding([8, 10])
        .width(Length::Fill)
        .style(move |_| p.inner_card_container())
        .into()
    };

    let mut log_col = Column::new().spacing(3);
    if ui.logs.is_empty() {
        log_col = log_col.push(
            text(if ui.status_message.is_empty() {
                "Ready to check or download verified GitHub release."
            } else {
                ui.status_message.as_str()
            })
            .font(ui_regular())
            .size(11.0)
            .color(p.text_muted),
        );
    } else {
        for line in ui.logs.iter().rev() {
            log_col = log_col.push(
                text(line)
                    .font(mono_font(Weight::Normal))
                    .size(11.0)
                    .color(p.text_secondary),
            );
        }
    }

    let transfer_card = container(
        column![
            row![
                text(loc.tr("Update_ProgressTitle"))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.text_primary),
                horizontal_space(),
                container(
                    text(stage_label)
                        .font(ui_semibold())
                        .size(11.0)
                        .color(stage_color)
                )
                .padding([2, 9])
                .style(move |_| p.badge_container(with_alpha(stage_color, 0.16), stage_color)),
            ]
            .align_y(Vertical::Center),
            stack![
                telemetry_chart(
                    &ui.speed_samples,
                    None,
                    74.0,
                    app.active_chart_style(),
                    p.accent_vivid,
                    p.card_border,
                    p.graph_bg,
                ),
                container(
                    row![
                        container(
                            text(format!("{pct:.1}%"))
                                .font(ui_bold())
                                .size(11.5)
                                .color(Color::WHITE)
                                .wrapping(iced::widget::text::Wrapping::None)
                        )
                        .padding([2, 8])
                        .style(|_| container::Style {
                            background: Some(Background::Color(Color::from_rgba8(
                                15, 23, 42, 0.72
                            ))),
                            text_color: Some(Color::WHITE),
                            border: Border {
                                color: Color::TRANSPARENT,
                                width: 0.0,
                                radius: 5.0.into(),
                            },
                            shadow: Shadow::default(),
                        }),
                        horizontal_space(),
                        container(
                            text(speed_txt.clone())
                                .font(ui_bold())
                                .size(11.0)
                                .color(Color::from_rgb8(0x7D, 0xD3, 0xFC))
                                .wrapping(iced::widget::text::Wrapping::None)
                        )
                        .padding([2, 8])
                        .style(|_| container::Style {
                            background: Some(Background::Color(Color::from_rgba8(
                                15, 23, 42, 0.68
                            ))),
                            text_color: Some(Color::WHITE),
                            border: Border {
                                color: Color::TRANSPARENT,
                                width: 0.0,
                                radius: 5.0.into(),
                            },
                            shadow: Shadow::default(),
                        }),
                    ]
                    .align_y(Vertical::Center),
                )
                .padding([6, 8])
                .width(Length::Fill),
            ],
            row![
                metric_cell(loc.tr("Update_Speed"), speed_txt, p.accent_vivid),
                metric_cell(
                    loc.tr("Update_Transferred"),
                    transferred_txt,
                    p.text_primary
                ),
                metric_cell(loc.tr("Update_Eta"), eta_txt, p.text_primary),
                metric_cell(loc.tr("Update_Integrity"), integrity_txt, integrity_color),
            ]
            .spacing(8),
            text(loc.tr("Update_LogTitle"))
                .font(ui_semibold())
                .size(11.0)
                .color(p.text_muted),
            container(
                scrollable(log_col)
                    .height(Length::Fixed(72.0))
                    .style(move |_, st| p.scrollable_style(st))
            )
            .padding([6, 8])
            .width(Length::Fill)
            .style(move |_| p.graph_container()),
        ]
        .spacing(8),
    )
    .padding(14)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let is_busy = matches!(
        ui.stage,
        UpdateTransferStage::Checking
            | UpdateTransferStage::Downloading
            | UpdateTransferStage::VerifyingSha256
    );
    let primary_action: Element<'_, Message> = if ui.stage == UpdateTransferStage::Downloading {
        button(
            text(loc.tr("Update_BtnCancelDownload"))
                .font(ui_semibold())
                .size(FONT_SM)
                .color(Color::WHITE),
        )
        .padding([8, 16])
        .style(move |_, st| p.colored_button(p.danger, st))
        .on_press(Message::AppUpdateCancelDownload)
        .into()
    } else if ui.downloaded_path.is_some() {
        row![
            button(
                text(loc.tr("Update_BtnOpenFile"))
                    .font(ui_medium())
                    .size(FONT_SM)
            )
            .padding([8, 13])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::AppUpdateOpenDownloaded),
            button(
                row![
                    icon(IconKind::Download, 13.0, Color::WHITE),
                    text(loc.tr("Update_BtnInstallNow"))
                        .font(ui_semibold())
                        .size(FONT_SM)
                        .color(Color::WHITE),
                ]
                .spacing(6)
                .align_y(Vertical::Center)
            )
            .padding([8, 16])
            .style(move |_, st| p.colored_button(p.success, st))
            .on_press(Message::AppUpdateInstallNow),
        ]
        .spacing(8)
        .align_y(Vertical::Center)
        .into()
    } else {
        let mut dl_btn = button(
            row![
                icon(IconKind::Download, 13.0, Color::WHITE),
                text(loc.tr("Update_BtnDownloadNow"))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(Color::WHITE),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([8, 16])
        .style(move |_, st| p.primary_button(st));
        if is_avail && !is_busy {
            dl_btn = dl_btn.on_press(Message::AppUpdateStartDownload);
        }
        dl_btn.into()
    };

    let mut recheck_btn = button(
        text(loc.tr("Update_BtnRecheck"))
            .font(ui_medium())
            .size(FONT_SM),
    )
    .padding([8, 13])
    .style(move |_, st| p.secondary_button(false, st));
    if !is_busy {
        recheck_btn = recheck_btn.on_press(Message::SettingsCheckAppUpdate);
    }

    let footer = row![
        recheck_btn,
        button(
            text(loc.tr("About_OpenReleasesBtn"))
                .font(ui_medium())
                .size(FONT_SM)
        )
        .padding([8, 13])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::OpenExternalUrl(rel_url)),
        horizontal_space(),
        primary_action,
        button(text(loc.tr("Common_Close")).font(ui_medium()).size(FONT_SM))
            .padding([8, 14])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::WindowCloseRequested(window_id)),
    ]
    .spacing(8)
    .align_y(Vertical::Center);

    let scroll_body = scrollable(
        column![release_desc_card, transfer_card]
            .spacing(12)
            .padding(Padding {
                top: 0.0,
                right: 6.0,
                bottom: 4.0,
                left: 0.0,
            }),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_, st| p.scrollable_style(st));

    column![
        scroll_body,
        Rule::horizontal(1).style(move |_| p.divider_rule()),
        footer,
    ]
    .spacing(10)
    .height(Length::Fill)
    .into()
}
