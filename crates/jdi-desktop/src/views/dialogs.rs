use iced::alignment::Vertical;
use iced::widget::{
    button, canvas, checkbox, column, container, horizontal_space, progress_bar, row, scrollable,
    text, text_input, Column,
};
use iced::{window, Element, Length};
use jdi_core::media::converter::ShrinkPreset;
use jdi_core::media::sponsorblock::SponsorBlockMode;
use jdi_core::models::{CategoryRuleType, PostCompletionAction};
use jdi_core::torrent::engine::{filter_torrent_files, TorrentFileFilter};

use crate::format::{format_bytes, format_size_pair, format_speed, status_label};
use crate::state::{JustDownItApp, LegalDocTab, Message, WindowKind};
use crate::widgets::speed_graph::SpeedGraphProgram;
use crate::widgets::titlebar::themed_titlebar;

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
        container(body).padding(14).height(Length::Fill)
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| p.surface_container())
    .into()
}

fn view_add_download(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let f = &app.add_form;

    let mut form = column![
        text("Download URL (HTTP / HTTPS / FTP / SFTP / Magnet)")
            .size(12)
            .color(p.text_secondary),
        text_input("https://example.com/file.zip", &f.url)
            .on_input(Message::AddUrlChanged)
            .padding([7, 10])
            .style(move |_, st| p.text_input_style(st)),
        row![
            column![
                text("Filename (optional)")
                    .size(11.5)
                    .color(p.text_secondary),
                text_input("Auto-detect from server", &f.filename)
                    .on_input(Message::AddFilenameChanged)
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(4)
            .width(Length::FillPortion(2)),
            column![
                text("Connections (1-32)")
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
        text("Save Directory").size(11.5).color(p.text_secondary),
        row![
            text_input("Directory", &f.save_dir)
                .on_input(Message::AddSaveDirChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            button(text("Browse...").size(12))
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::AddBrowseDir),
        ]
        .spacing(8),
        row![
            column![
                text("Expected SHA-256 (optional)")
                    .size(11.5)
                    .color(p.text_secondary),
                text_input("64-char hex digest", &f.expected_hash)
                    .on_input(Message::AddHashChanged)
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(4)
            .width(Length::Fill),
            column![
                text("Queue ID").size(11.5).color(p.text_secondary),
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
            text_input("Referer (optional)", &f.referer)
                .on_input(Message::AddRefererChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input("Cookie header (optional)", &f.cookies)
                .on_input(Message::AddCookiesChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(8),
        row![
            text_input("Auth User", &f.auth_user)
                .on_input(Message::AddAuthUserChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input("Auth Password", &f.auth_pass)
                .secure(true)
                .on_input(Message::AddAuthPassChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input("Proxy Host", &f.proxy_host)
                .on_input(Message::AddProxyHostChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input("Port", &f.proxy_port)
                .on_input(Message::AddProxyPortChanged)
                .padding([6, 8])
                .width(Length::Fixed(72.0))
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(6),
        text_input(
            "Mirror URLs (optional, newline/space separated)",
            &f.mirror_urls
        )
        .on_input(Message::AddMirrorsChanged)
        .padding([6, 8])
        .style(move |_, st| p.text_input_style(st)),
        row![
            checkbox("Sequential mode (media preview)", f.sequential_mode)
                .on_toggle(Message::AddToggleSequential),
            checkbox(
                "TLS Impersonation (curl-impersonate)",
                f.use_tls_impersonation
            )
            .on_toggle(Message::AddToggleTlsImpersonation),
        ]
        .spacing(16),
    ]
    .spacing(8);

    if let Some(err) = &f.error {
        form = form.push(text(err).size(12).color(p.danger));
    }

    let footer = row![
        horizontal_space(),
        button(text(app.loc.tr("Common_Cancel")).size(12))
            .padding([7, 14])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::WindowCloseRequested(window_id)),
        button(text(app.loc.tr("Common_AddPaused")).size(12))
            .padding([7, 14])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::AddSubmit(false)),
        button(text(app.loc.tr("Common_DownloadNow")).size(12.5))
            .padding([7, 16])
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
    let f = &app.batch_form;

    let mut preview = Column::new().spacing(2);
    for u in f.preview_urls.iter().take(40) {
        preview = preview.push(text(u).size(11).color(p.text_secondary));
    }

    column![
        text("Wildcard Template (e.g. https://cdn.example.com/ep_[01-12].mp4 or [a-z])")
            .size(12)
            .color(p.text_secondary),
        text_input("https://example.com/img_[001-020].jpg", &f.template)
            .on_input(Message::BatchTemplateChanged)
            .padding([7, 10])
            .style(move |_, st| p.text_input_style(st)),
        row![
            text_input("Save directory", &f.save_dir)
                .on_input(Message::BatchSaveDirChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            button(text("Browse...").size(12))
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::BatchBrowseDir),
        ]
        .spacing(8),
        text(format!("Expanded preview ({} URLs):", f.preview_urls.len()))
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
            button(text("Cancel").size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(text(format!("Enqueue {} Downloads", f.preview_urls.len())).size(12.5))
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
    let f = &app.media_form;

    let mut info_col = Column::new().spacing(4);
    if let Some(info) = &f.info {
        info_col = info_col
            .push(text(&info.title).size(13.5).color(p.text_primary))
            .push(
                text(format!(
                    "Uploader: {}   |   Formats: {}",
                    info.uploader.as_deref().unwrap_or("Unknown"),
                    info.formats.len()
                ))
                .size(11.5)
                .color(p.text_secondary),
            );
        for fmt in info.formats.iter().take(15) {
            let fid = fmt.format_id.clone();
            let active = f.format_id == fid;
            info_col = info_col.push(
                button(
                    text(format!(
                        "[{}] {} ({})",
                        fmt.format_id,
                        fmt.display_label,
                        fmt.filesize_bytes
                            .map(format_bytes)
                            .unwrap_or_else(|| "?".into())
                    ))
                    .size(11.5),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(move |_, st| p.sidebar_item_button(active, st))
                .on_press(Message::MediaFormatChanged(fid)),
            );
        }
    } else if let Some(err) = &f.error {
        info_col = info_col.push(text(err).size(12).color(p.danger));
    } else {
        info_col = info_col.push(
            text(
                "Paste a YouTube, TikTok, Vimeo, Bilibili, HLS/DASH URL and click Inspect Formats.",
            )
            .size(12)
            .color(p.text_muted),
        );
    }

    let mut controls_col = column![row![
        text_input("Format ID (e.g. bestvideo+bestaudio/best)", &f.format_id)
            .on_input(Message::MediaFormatChanged)
            .padding([6, 8])
            .width(Length::Fill)
            .style(move |_, st| p.text_input_style(st)),
        checkbox("Audio Only", f.audio_only)
            .style(move |_, st| p.checkbox_style(st))
            .on_toggle(Message::MediaAudioOnlyToggled),
    ]
    .spacing(10)
    .align_y(Vertical::Center),]
    .spacing(6);

    if f.audio_only {
        let mut af_row = row![text("Audio Format:").size(11.5).color(p.text_secondary)]
            .spacing(5)
            .align_y(Vertical::Center);
        for af in ["mp3", "m4a", "flac", "opus", "ogg", "wav"] {
            let active = f.audio_extract_format.eq_ignore_ascii_case(af);
            af_row = af_row.push(
                button(text(af.to_uppercase()).size(10.5))
                    .padding([3, 8])
                    .style(move |_, st| p.secondary_button(active, st))
                    .on_press(Message::MediaAudioFormatChanged(af.to_string())),
            );
        }
        controls_col = controls_col.push(af_row);
    }

    let sb_row = row![
            text("SponsorBlock:").size(11.5).color(p.text_secondary),
            button(text(SponsorBlockMode::Off.label()).size(10.5))
                .padding([3, 8])
                .style(move |_, st| p
                    .secondary_button(f.sponsorblock_mode == SponsorBlockMode::Off, st))
                .on_press(Message::MediaSponsorBlockChanged(SponsorBlockMode::Off)),
            button(text(SponsorBlockMode::MarkChapters.label()).size(10.5))
                .padding([3, 8])
                .style(move |_, st| {
                    p.secondary_button(f.sponsorblock_mode == SponsorBlockMode::MarkChapters, st)
                })
                .on_press(Message::MediaSponsorBlockChanged(
                    SponsorBlockMode::MarkChapters,
                )),
            button(text(SponsorBlockMode::Remove.label()).size(10.5))
                .padding([3, 8])
                .style(move |_, st| {
                    p.secondary_button(f.sponsorblock_mode == SponsorBlockMode::Remove, st)
                })
                .on_press(Message::MediaSponsorBlockChanged(SponsorBlockMode::Remove)),
        ]
    .spacing(6)
    .align_y(Vertical::Center);
    controls_col = controls_col.push(sb_row);

    let live_speed_card = container(
        column![
            row![
                text("Live Media Speed").size(11).color(p.text_secondary),
                horizontal_space(),
                text(format_speed(app.aggregate_speed_bps))
                    .size(11.5)
                    .color(p.accent),
            ],
            canvas(SpeedGraphProgram {
                samples: app.speed_history.iter().copied().collect(),
                stroke_color: p.accent,
                grid_color: p.card_border,
                bg_color: p.card_inner,
            })
            .width(Length::Fill)
            .height(Length::Fixed(42.0)),
        ]
        .spacing(4),
    )
    .padding(8)
    .width(Length::Fill)
    .style(move |_| p.inner_card_container());

    column![
        row![
            text_input("https://www.youtube.com/watch?v=...", &f.url)
                .on_input(Message::MediaUrlChanged)
                .padding([7, 10])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            button(text(if f.probing { "Probing..." } else { "Inspect" }).size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::MediaProbe),
        ]
        .spacing(8),
        controls_col,
        text_input("Save Directory", &f.save_dir)
            .on_input(Message::MediaSaveDirChanged)
            .padding([6, 8])
            .style(move |_, st| p.text_input_style(st)),
        container(
            scrollable(info_col)
                .height(Length::Fill)
                .style(move |_, st| p.scrollable_style(st))
        )
        .padding(10)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.card_container()),
        live_speed_card,
        text("Legal Notice: Only download media you own or have permission to access (no DRM circumvention).")
            .size(10.5)
            .color(p.text_muted),
        row![
            button(text("Minimize to Main").size(11.5))
                .padding([7, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::MediaMinimizeToMain),
            horizontal_space(),
            button(text("Cancel").size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(text("Download Media").size(12.5))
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
    let f = &app.converter_form;

    let mut list = Column::new().spacing(4);
    for path in &f.files {
        list = list.push(text(path).size(11.5).color(p.text_secondary));
    }

    let mode_row = row![
        button(text("Convert Format (FFmpeg)").size(11.5))
            .padding([5, 12])
            .style(move |_, st| p.secondary_button(!f.mode_shrink, st))
            .on_press(Message::ConverterToggleShrinkMode(false)),
        button(text("Shrink to Target Size (2-Pass)").size(11.5))
            .padding([5, 12])
            .style(move |_, st| p.secondary_button(f.mode_shrink, st))
            .on_press(Message::ConverterToggleShrinkMode(true)),
        horizontal_space(),
        button(text("Clear").size(11))
            .padding([4, 10])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::ConverterClearFiles),
    ]
    .spacing(8)
    .align_y(Vertical::Center);

    let probe_banner: Element<'_, Message> = if let Some(pr) = &f.probe_summary {
        container(
            text(format!(
                "Probe: {} · {} · Video: {} {} · Audio: {} {}kbps",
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
        text("Pick video/audio files to inspect metadata and convert or shrink.")
            .size(11)
            .color(p.text_muted)
            .into()
    };

    let mode_controls: Element<'_, Message> = if f.mode_shrink {
        let preset_row = row![
            text("Target Limit:").size(12).color(p.text_secondary),
            button(text("Discord 10 MB").size(11))
                .padding([4, 9])
                .style(move |_, st| {
                    p.secondary_button(f.shrink_preset == ShrinkPreset::Discord10Mb, st)
                })
                .on_press(Message::ConverterShrinkPresetChanged(
                    ShrinkPreset::Discord10Mb,
                )),
            button(text("WhatsApp 16 MB").size(11))
                .padding([4, 9])
                .style(move |_, st| {
                    p.secondary_button(f.shrink_preset == ShrinkPreset::WhatsApp16Mb, st)
                })
                .on_press(Message::ConverterShrinkPresetChanged(
                    ShrinkPreset::WhatsApp16Mb,
                )),
            button(text("Email 25 MB").size(11))
                .padding([4, 9])
                .style(move |_, st| {
                    p.secondary_button(f.shrink_preset == ShrinkPreset::Email25Mb, st)
                })
                .on_press(Message::ConverterShrinkPresetChanged(
                    ShrinkPreset::Email25Mb,
                )),
            text("Custom MB:").size(11.5).color(p.text_secondary),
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
            .map(|pl| format!("Shrink Plan: {}", pl.summary))
            .unwrap_or_else(|| {
                "Select a file to compute 2-pass target bitrate & quality grade.".into()
            });
        column![preset_row, text(plan_text).size(11.5).color(p.accent),]
            .spacing(6)
            .into()
    } else {
        let fmts = [
            "mp4", "mkv", "webm", "gif", "mp3", "m4a", "flac", "opus", "wav",
        ];
        let mut fmt_row = row![text("Format:").size(11.5).color(p.text_secondary)]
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
            text("Codec:").size(11).color(p.text_secondary),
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
            text("Max H:").size(11).color(p.text_secondary),
            text_input("1080", &f.max_height_text)
                .on_input(Message::ConverterMaxHeightChanged)
                .width(Length::Fixed(56.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
            text("Audio kbps:").size(11).color(p.text_secondary),
            text_input("192", &f.audio_bitrate_text)
                .on_input(Message::ConverterAudioBitrateChanged)
                .width(Length::Fixed(50.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(6)
        .align_y(Vertical::Center);

        let trim_row = row![
            text("Trim Start:").size(11).color(p.text_secondary),
            text_input("00:00:00", &f.trim_start)
                .on_input(Message::ConverterTrimStartChanged)
                .width(Length::Fixed(90.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
            text("Trim End:").size(11).color(p.text_secondary),
            text_input("00:01:30", &f.trim_end)
                .on_input(Message::ConverterTrimEndChanged)
                .width(Length::Fixed(90.0))
                .padding([4, 6])
                .style(move |_, st| p.text_input_style(st)),
            horizontal_space(),
            checkbox("Replace original", f.overwrite_original)
                .style(move |_, st| p.checkbox_style(st))
                .on_toggle(Message::ConverterOverwriteToggled),
        ]
        .spacing(6)
        .align_y(Vertical::Center);

        column![fmt_row, adv_row, trim_row].spacing(6).into()
    };

    column![
        row![
            button(text("+ Pick Media Files").size(12))
                .padding([6, 12])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::ConverterPickFiles),
            text(format!("{} file(s) queued", f.files.len()))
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
            button(text("Close").size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(
                text(if f.running {
                    "Processing..."
                } else if f.mode_shrink {
                    "Shrink Now"
                } else {
                    "Convert Now"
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
    let f = &app.torrent_form;

    let filters = [
        (TorrentFileFilter::All, "All"),
        (TorrentFileFilter::Video, "Video"),
        (TorrentFileFilter::Audio, "Audio"),
        (TorrentFileFilter::Archives, "Archives"),
        (TorrentFileFilter::Documents, "Docs"),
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
                "{} ({}) — {} files",
                meta.name,
                format_bytes(meta.total_bytes as i64),
                meta.files.len()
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
            files_col = files_col.push(
                checkbox(
                    format!("{} ({})", tf.path, format_bytes(tf.size_bytes as i64)),
                    checked,
                )
                .on_toggle(move |_| Message::TorrentToggleFile(idx)),
            );
        }
    } else if let Some(err) = &f.error {
        files_col = files_col.push(text(err).size(12).color(p.danger));
    } else {
        files_col = files_col.push(
            text(
                "Paste a magnet:? URI or pick a .torrent file, then click Inspect to select files.",
            )
            .size(12)
            .color(p.text_muted),
        );
    }

    column![
        row![
            text_input("magnet:?xt=urn:btih:... or .torrent path", &f.source)
                .on_input(Message::TorrentSourceChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            button(text("Pick .torrent").size(12))
                .padding([6, 10])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::TorrentPickFile),
            button(text(if f.loading { "Loading..." } else { "Inspect" }).size(12))
                .padding([6, 12])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::TorrentInspect),
        ]
        .spacing(6),
        row![
            text_input("Save directory", &f.save_dir)
                .on_input(Message::TorrentSaveDirChanged)
                .padding([6, 8])
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
            text_input("Share Ratio (e.g. 1.0)", &f.share_ratio_limit)
                .on_input(Message::TorrentShareRatioChanged)
                .padding([6, 8])
                .width(Length::Fixed(140.0))
                .style(move |_, st| p.text_input_style(st)),
            text_input("UL KiB/s", &f.upload_limit_kbps)
                .on_input(Message::TorrentUploadLimitChanged)
                .padding([6, 8])
                .width(Length::Fixed(90.0))
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(6),
        row![
            filter_row,
            horizontal_space(),
            text_input("Filter files...", &f.search_query)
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
        text(
            "Legal Notice: Use BitTorrent strictly for authorized, legal, or open-source content."
        )
        .size(10.5)
        .color(p.text_muted),
        row![
            horizontal_space(),
            button(text("Cancel").size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(text("Start Torrent").size(12.5))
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
    let Some(bp) = &app.browser_popup else {
        return text("No pending browser download.").into();
    };

    column![
        text(format!(
            "Category: {}   |   Size: {}",
            bp.category,
            format_bytes(bp.reported_size)
        ))
        .size(12)
        .color(p.text_secondary),
        text(&bp.url).size(11).color(p.accent),
        text("Filename:").size(11.5).color(p.text_secondary),
        text_input("Filename", &bp.filename)
            .on_input(Message::BrowserPopupFilenameChanged)
            .padding([6, 8])
            .style(move |_, st| p.text_input_style(st)),
        text("Save Directory:").size(11.5).color(p.text_secondary),
        text_input("Directory", &bp.save_dir)
            .on_input(Message::BrowserPopupSaveDirChanged)
            .padding([6, 8])
            .style(move |_, st| p.text_input_style(st)),
        row![
            horizontal_space(),
            button(text("Ignore").size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::BrowserPopupDismiss),
            button(text("Add Paused").size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::BrowserPopupAccept(false)),
            button(text("Download Now").size(12.5))
                .padding([7, 16])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::BrowserPopupAccept(true)),
        ]
        .spacing(8),
    ]
    .spacing(9)
    .into()
}

fn view_remote_zip(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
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
                button(text("Extract File").size(11))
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
                    "Reading..."
                } else {
                    "Inspect ZIP"
                })
                .size(12)
            )
            .padding([6, 12])
            .style(move |_, st| p.primary_button(st))
            .on_press(Message::RemoteZipInspect),
        ]
        .spacing(8),
        text_input("Extract output folder", &f.save_dir)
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
            button(text("Close").size(12))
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
    let f = &app.refresh_form;

    column![
        text("Paste the fresh download URL (for expired 403/410 links) to resume seamlessly from existing chunks:")
            .size(12)
            .color(p.text_secondary),
        text_input("https://fresh-link.example.com/file.bin", &f.new_url)
            .on_input(Message::RefreshUrlChanged)
            .padding([7, 10])
            .style(move |_, st| p.text_input_style(st)),
        text_input("Updated Cookie header (optional)", &f.cookies)
            .on_input(Message::RefreshCookiesChanged)
            .padding([7, 10])
            .style(move |_, st| p.text_input_style(st)),
        row![
            horizontal_space(),
            button(text("Cancel").size(12))
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
            button(text("Refresh & Resume").size(12.5))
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
    let Some(item) = app.downloads.iter().find(|d| d.id == download_id) else {
        return text("Download task not found.").into();
    };
    let live = app.live_snapshots.get(&item.id);
    let pct = if item.total_bytes > 0 {
        ((item.downloaded_bytes as f64 / item.total_bytes as f64) * 100.0).clamp(0.0, 100.0) as f32
    } else {
        0.0
    };

    column![
        text(&item.filename).size(15.5).color(p.text_primary),
        text(format!(
            "Status: {}   |   Size: {}   |   Speed: {}",
            status_label(item.status),
            format_size_pair(item.downloaded_bytes, item.total_bytes),
            format_speed(live.map(|s| s.speed_bytes_per_second).unwrap_or(0.0))
        ))
        .size(12)
        .color(p.text_secondary),
        progress_bar(0.0..=100.0, pct)
            .height(Length::Fixed(12.0))
            .style(move |_| p.progress_bar_style()),
        text(format!("URL: {}", item.url))
            .size(11.5)
            .color(p.accent),
        text(format!("Final Path: {}", item.final_path))
            .size(11.5)
            .color(p.text_secondary),
        text(format!("Temp Part: {}", item.temp_path))
            .size(11.5)
            .color(p.text_muted),
        row![
            button(text("Preview While Downloading").size(12))
                .padding([6, 12])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::PreviewDownload(item.id.clone())),
            button(text("Open File").size(12))
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::OpenDownloadedFile(item.id.clone())),
            button(text("Reveal Folder").size(12))
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::RevealDownloadFolder(item.id.clone())),
            button(text("Verify SHA-256").size(12))
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::VerifyDownloadHash(item.id.clone())),
            horizontal_space(),
            button(text("Close").size(12))
                .padding([6, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
        ]
        .spacing(8),
    ]
    .spacing(12)
    .into()
}

fn view_queue_manager(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let f = &app.queue_form;

    let mut q_list = Column::new().spacing(4);
    for q in &app.queues {
        let qc = q.clone();
        q_list = q_list.push(
            row![
                button(text(format!("{} (max {})", q.name, q.max_concurrent)).size(12))
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(move |_, st| p.sidebar_item_button(f.id == q.id, st))
                    .on_press(Message::QueueSelectEdit(qc)),
                button(text("✕").size(11))
                    .padding([5, 8])
                    .style(move |_, st| p.colored_button(p.danger, st))
                    .on_press(Message::QueueDelete(q.id.clone())),
            ]
            .spacing(4),
        );
    }

    let post_actions = [
        (PostCompletionAction::None, "None"),
        (PostCompletionAction::Hibernate, "Hibernate"),
        (PostCompletionAction::Shutdown, "Shutdown"),
    ];
    let mut post_row = row![text("Post Action:").size(11.5).color(p.text_secondary)]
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
            text("Queue Configuration").size(14).color(p.text_primary),
            text_input("Queue name", &f.name)
                .on_input(Message::QueueNameChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            text_input("Max concurrent", &f.max_concurrent)
                .on_input(Message::QueueMaxConcurrentChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            checkbox("Enable scheduled time window", f.schedule_enabled)
                .on_toggle(Message::QueueScheduleToggled),
            row![
                text_input("Start (HH:MM)", &f.start_time)
                    .on_input(Message::QueueStartTimeChanged)
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
                text_input("Stop (HH:MM)", &f.stop_time)
                    .on_input(Message::QueueStopTimeChanged)
                    .padding([6, 8])
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8),
            post_row,
            row![
                button(text("+ New").size(12))
                    .padding([6, 12])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::QueueNew),
                button(text("Save Queue").size(12))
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
            button(text("Close").size(12))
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
                button(text("✕").size(11))
                    .padding([4, 8])
                    .style(move |_, st| p.colored_button(p.danger, st))
                    .on_press(Message::RuleDelete(r.id.clone())),
            ]
            .spacing(4),
        );
    }

    let types = [
        (CategoryRuleType::Extension, "Extension"),
        (CategoryRuleType::RegexFilename, "Regex Filename"),
        (CategoryRuleType::RegexDomain, "Regex Domain"),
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
            text("Rule Editor").size(13.5).color(p.text_primary),
            text_input("Category Name", &f.category_name)
                .on_input(Message::RuleCategoryChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            text_input("Pattern (e.g. .zip,.7z or .*github\\.com)", &f.pattern)
                .on_input(Message::RulePatternChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            text_input("Target Directory", &f.target_directory)
                .on_input(Message::RuleTargetDirChanged)
                .padding([6, 8])
                .style(move |_, st| p.text_input_style(st)),
            row![
                type_row,
                horizontal_space(),
                text_input("Priority", &f.priority)
                    .on_input(Message::RulePriorityChanged)
                    .width(Length::Fixed(80.0))
                    .padding([6, 8])
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                button(text("+ New").size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::RuleNew),
                button(text("Save Rule").size(11.5))
                    .padding([5, 12])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::RuleSave),
            ]
            .spacing(8),
            text("Live Rule Simulator").size(13).color(p.text_primary),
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
                button(text("Test").size(11.5))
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
            button(text("Close").size(12))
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

    column![
        text("Support JustDownIt V2 (Open Source — MIT)")
            .size(16)
            .color(p.text_primary),
        text("JustDownIt V2 is 100% free, ad-free, open-source Rust software built for Windows, Linux, and macOS.")
            .size(12.5)
            .color(p.text_secondary),
        text("Star the repository, report issues, or contribute improvements on GitHub:")
            .size(12)
            .color(p.text_muted),
        row![
            button(text("Star on GitHub").size(12.5))
                .padding([8, 16])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::OpenExternalUrl(
                    "https://github.com/longtygu/JustDownIt_V2_Rust".into()
                )),
            horizontal_space(),
            button(text("Close").size(12))
                .padding([8, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
        ]
        .spacing(8),
    ]
    .spacing(14)
    .into()
}

fn view_power_countdown(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let Some(pc) = &app.power_countdown else {
        return text("No scheduled power action.").into();
    };

    column![
        text(format!("Queue '{}' completed!", pc.queue_name))
            .size(15)
            .color(p.text_primary),
        text(format!(
            "Executing {:?} in {} second(s)...",
            pc.action, pc.seconds_remaining
        ))
        .size(13.5)
        .color(p.warning),
        progress_bar(0.0..=60.0, pc.seconds_remaining as f32)
            .height(Length::Fixed(10.0))
            .style(move |_| p.progress_bar_style()),
        row![
            horizontal_space(),
            button(text("Cancel").size(12.5))
                .padding([7, 16])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::PowerCancel),
            button(text("Execute Now").size(12.5))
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
    let p = app.palette;

    let card = column![
        row![
            button(text("JustDownIt V2").size(11).color(p.accent))
                .padding([2, 6])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::DragWindow(window_id)),
            horizontal_space(),
            button(text("Main").size(10.5))
                .padding([2, 6])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::OpenWindow(WindowKind::Main)),
            button(text("✕").size(10.5))
                .padding([2, 6])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::WindowCloseRequested(window_id)),
        ]
        .spacing(4)
        .align_y(Vertical::Center),
        row![
            text(format_speed(app.aggregate_speed_bps))
                .size(16)
                .color(p.text_primary),
            horizontal_space(),
            text(format!("{} active", app.active_count))
                .size(11.5)
                .color(p.text_secondary),
        ]
        .align_y(Vertical::Center),
    ]
    .spacing(8)
    .padding(10);

    container(card)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.card_container())
        .into()
}

fn view_drop_zone(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;

    container(
        column![
            row![
                button(text("Drop Zone").size(11).color(p.accent))
                    .padding([2, 6])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::DragWindow(window_id)),
                horizontal_space(),
                button(text("✕").size(10.5))
                    .padding([2, 6])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::WindowCloseRequested(window_id)),
            ],
            text("Drop .torrent, media, or theme files here")
                .size(11.5)
                .color(p.text_secondary),
            button(text("+ Add URL").size(11.5))
                .padding([5, 12])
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
    let accepted = app.has_accepted_legal_notice();

    let tab_btn = |label: &'static str, tab: LegalDocTab| {
        let active = app.legal_tab == tab;
        button(text(label).size(11.5))
            .padding([5, 11])
            .style(move |_, st| p.secondary_button(active, st))
            .on_press(Message::LegalSelectTab(tab))
    };

    let tabs_row = row![
        tab_btn("Disclaimer & Terms", LegalDocTab::Disclaimer),
        tab_btn("Apache-2.0 License", LegalDocTab::ApacheLicense),
        tab_btn("Privacy Policy", LegalDocTab::Privacy),
        tab_btn("NOTICE & Third-Party", LegalDocTab::ThirdPartyNotice),
    ]
    .spacing(6);

    let body_text = match app.legal_tab {
        LegalDocTab::Disclaimer => DISCLAIMER_TEXT.to_string(),
        LegalDocTab::ApacheLicense => APACHE_2_LICENSE_TEXT.to_string(),
        LegalDocTab::Privacy => PRIVACY_TEXT.to_string(),
        LegalDocTab::ThirdPartyNotice => {
            format!("{NOTICE_TEXT}\n\n================================================================================\n\n{THIRD_PARTY_TEXT}")
        }
    };

    let header_note = if accepted {
        text("You have accepted the JustDownIt V2 Legal Notice & Apache-2.0 Terms (v1.0). You may review any document below at any time.")
            .size(11.5)
            .color(p.text_secondary)
    } else {
        text("Before using JustDownIt V2, please review and accept the Legal Disclaimer, Privacy Policy, and Apache License 2.0 terms below.")
            .size(12)
            .color(p.accent)
    };

    let footer: Element<'_, Message> = if accepted {
        row![
            text("License: Apache-2.0  |  Copyright 2026 Longtygu")
                .size(11)
                .color(p.text_muted),
            horizontal_space(),
            button(text("Close").size(12.5))
                .padding([7, 16])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::WindowCloseRequested(window_id)),
        ]
        .align_y(Vertical::Center)
        .into()
    } else {
        row![
            text("Required once on first launch")
                .size(11)
                .color(p.text_muted),
            horizontal_space(),
            button(text("Decline & Exit").size(12))
                .padding([7, 14])
                .style(move |_, st| p.colored_button(p.danger, st))
                .on_press(Message::LegalDecline),
            button(text("I Understand & Accept").size(12.5))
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
            scrollable(container(text(body_text).size(11.5).color(p.text_primary)).padding([4, 6]))
                .height(Length::Fill)
                .style(move |_, st| p.scrollable_style(st))
        )
        .padding(10)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.card_container()),
        footer,
    ]
    .spacing(10)
    .into()
}
