use iced::alignment::Vertical;
use iced::widget::{
    button, canvas, checkbox, column, container, horizontal_space, progress_bar, row, scrollable,
    text, text_input, Column,
};
use iced::{window, Color, Element, Length};
use jdi_core::models::{DownloadPerformanceMode, DownloadStatus};

use crate::format::{
    file_type_badge, format_bytes, format_eta, format_size_pair, format_speed, protocol_label,
    status_color, status_label,
};
use crate::state::{CategoryKind, InspectorTab, JustDownItApp, Message, SidebarFilter, WindowKind};
use crate::theme::with_alpha;
use crate::widgets::segments_bar::CompactSegmentsProgram;
use crate::widgets::speed_graph::SpeedGraphProgram;
use crate::widgets::titlebar::themed_titlebar;

pub fn view(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;

    let update_banner = app
        .update_info
        .as_ref()
        .filter(|u| u.is_update_available)
        .map(|u| {
            (
                format!("Update v{} Available", u.latest_version),
                Message::OpenWindow(WindowKind::Settings),
            )
        });

    let titlebar = themed_titlebar(
        &p,
        app.loc.tr("App_Title").to_string(),
        true,
        true,
        update_banner,
        Message::DragWindow(window_id),
        Message::MinimizeWindow(window_id),
        Message::MaximizeWindow(window_id),
        Message::WindowCloseRequested(window_id),
    );

    let toolbar = build_toolbar(app);
    let sidebar = build_sidebar(app);
    let workspace = build_workspace(app);
    let statusbar = build_status_bar(app);

    let body = row![sidebar, workspace]
        .height(Length::Fill)
        .width(Length::Fill);

    let mut root = column![titlebar, toolbar];

    if let Some(banner) = &app.status_banner {
        let b_row = container(
            row![
                text(banner).size(12).color(p.text_primary),
                horizontal_space(),
                button(text("✕").size(11))
                    .padding([2, 8])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::DismissBanner)
            ]
            .align_y(Vertical::Center),
        )
        .padding([6, 14])
        .width(Length::Fill)
        .style(move |_| p.inner_card_container());
        root = root.push(b_row);
    }

    root = root.push(body).push(statusbar);

    container(root)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.surface_container())
        .into()
}

fn build_toolbar(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    let selected_id = app.selected_download_id.clone();
    let start_btn = button(text(format!("▶ {}", loc.tr("Nav_Start"))).size(12.5))
        .padding([6, 12])
        .style(move |_, st| p.colored_button(Color::from_rgb8(0x16, 0xA3, 0x4A), st))
        .on_press_maybe(selected_id.clone().map(Message::StartDownload));

    let pause_btn = button(text(format!("⏸ {}", loc.tr("Nav_Pause"))).size(12.5))
        .padding([6, 12])
        .style(move |_, st| p.colored_button(Color::from_rgb8(0xD9, 0x77, 0x06), st))
        .on_press_maybe(selected_id.map(Message::PauseDownload));

    let stop_all_btn = button(text(format!("■ {}", loc.tr("Nav_StopAll"))).size(12.5))
        .padding([6, 12])
        .style(move |_, st| p.colored_button(Color::from_rgb8(0xDC, 0x26, 0x26), st))
        .on_press(Message::StopAll);

    let search = text_input(loc.tr("Main_SearchPlaceholder"), &app.search_query)
        .on_input(Message::SearchChanged)
        .padding([6, 10])
        .size(13)
        .width(Length::Fill)
        .style(move |_, st| p.text_input_style(st));

    let bar = row![
        button(text(format!("＋ {}", loc.tr("Nav_AddUrl"))).size(12.5))
            .padding([6, 13])
            .style(move |_, st| p.primary_button(st))
            .on_press(Message::OpenWindow(WindowKind::AddDownload)),
        button(text(loc.tr("Nav_Batch")).size(12.5))
            .padding([6, 11])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::OpenWindow(WindowKind::BatchDownload)),
        start_btn,
        pause_btn,
        stop_all_btn,
        search,
        button(text(loc.tr("Nav_RemoteZip")).size(12))
            .padding([6, 10])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::OpenWindow(WindowKind::RemoteZipPicker)),
        button(text(loc.tr("Nav_Convert")).size(12))
            .padding([6, 10])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::OpenWindow(WindowKind::MediaConverter)),
        button(text(loc.tr("Nav_Queues")).size(12))
            .padding([6, 10])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::OpenWindow(WindowKind::QueueManager)),
        button(text(loc.tr("Nav_Rules")).size(12))
            .padding([6, 10])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::OpenWindow(WindowKind::CategoryRules)),
        button(text(format!("⚙ {}", loc.tr("Nav_Settings"))).size(12.5))
            .padding([6, 12])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::OpenWindow(WindowKind::Settings)),
    ]
    .spacing(7)
    .align_y(Vertical::Center)
    .width(Length::Fill);

    container(bar)
        .padding([8, 12])
        .width(Length::Fill)
        .style(move |_| p.panel_container())
        .into()
}

fn build_sidebar(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let counts = app.sidebar_counts();

    let nav_btn =
        |label: &'static str, count: usize, filter: SidebarFilter| -> Element<'_, Message> {
            let selected = app.sidebar_filter == filter;
            button(
                row![
                    text(label).size(12.5),
                    horizontal_space(),
                    container(text(count.to_string()).size(10.5).color(p.text_secondary))
                        .padding([1, 7])
                        .style(move |_| p.inner_card_container())
                ]
                .align_y(Vertical::Center),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(move |_, st| p.sidebar_item_button(selected, st))
            .on_press(Message::SetSidebarFilter(filter))
            .into()
        };

    let mut col = column![
        text(loc.tr("Sidebar_Status"))
            .size(10.5)
            .color(p.text_muted),
        nav_btn(loc.tr("Filter_All"), counts.all, SidebarFilter::All),
        nav_btn(
            loc.tr("Filter_Active"),
            counts.active,
            SidebarFilter::Active
        ),
        nav_btn(
            loc.tr("Filter_Paused"),
            counts.paused,
            SidebarFilter::Paused
        ),
        nav_btn(
            loc.tr("Filter_Completed"),
            counts.completed,
            SidebarFilter::Completed
        ),
        nav_btn(
            loc.tr("Filter_Failed"),
            counts.failed,
            SidebarFilter::Failed
        ),
        // Categories collapsible section
        button(
            row![
                text(format!(
                    "{} {}",
                    if app.categories_expanded {
                        "▾"
                    } else {
                        "▸"
                    },
                    loc.tr("Sidebar_Categories")
                ))
                .size(10.5)
                .color(p.text_muted),
                horizontal_space(),
            ]
            .align_y(Vertical::Center),
        )
        .width(Length::Fill)
        .padding([4, 4])
        .style(move |_, st| p.sidebar_item_button(false, st))
        .on_press(Message::ToggleCategoriesExpanded),
    ]
    .spacing(3);

    if app.categories_expanded {
        col = col
            .push(nav_btn(
                loc.tr("Filter_Video"),
                counts.video,
                SidebarFilter::Category(CategoryKind::Video),
            ))
            .push(nav_btn(
                loc.tr("Filter_Audio"),
                counts.audio,
                SidebarFilter::Category(CategoryKind::Audio),
            ))
            .push(nav_btn(
                loc.tr("Filter_Documents"),
                counts.documents,
                SidebarFilter::Category(CategoryKind::Documents),
            ))
            .push(nav_btn(
                loc.tr("Filter_Archives"),
                counts.archives,
                SidebarFilter::Category(CategoryKind::Archives),
            ))
            .push(nav_btn(
                loc.tr("Filter_Programs"),
                counts.programs,
                SidebarFilter::Category(CategoryKind::Programs),
            ))
            .push(nav_btn(
                loc.tr("Filter_General"),
                counts.general,
                SidebarFilter::Category(CategoryKind::General),
            ));
    }

    // Dedicated Media section
    col = col
        .push(
            row![
                text(loc.tr("Sidebar_Media")).size(10.5).color(p.text_muted),
                horizontal_space(),
                button(text("＋").size(11))
                    .padding([1, 7])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenWindow(WindowKind::MediaDownload)),
            ]
            .align_y(Vertical::Center),
        )
        .push(nav_btn(
            loc.tr("Filter_MediaAll"),
            counts.media_all,
            SidebarFilter::MediaAll,
        ));

    // Dedicated Torrent section
    col = col
        .push(
            row![
                text(loc.tr("Sidebar_Torrent"))
                    .size(10.5)
                    .color(p.text_muted),
                horizontal_space(),
                button(text("＋").size(11))
                    .padding([1, 7])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenWindow(WindowKind::TorrentSelection)),
            ]
            .align_y(Vertical::Center),
        )
        .push(nav_btn(
            loc.tr("Filter_TorrentAll"),
            counts.torrent_all,
            SidebarFilter::TorrentAll,
        ))
        .push(nav_btn(
            loc.tr("Filter_Seeding"),
            counts.torrent_seeding,
            SidebarFilter::TorrentSeeding,
        ));

    // Queue filter list
    col = col.push(
        text(loc.tr("Sidebar_Queues"))
            .size(10.5)
            .color(p.text_muted),
    );
    let all_q_selected = app.queue_filter_id.is_empty();
    col = col.push(
        button(text("All Queues").size(12))
            .width(Length::Fill)
            .padding([5, 8])
            .style(move |_, st| p.sidebar_item_button(all_q_selected, st))
            .on_press(Message::SetQueueFilter(String::new())),
    );
    for q in &app.queues {
        let sel = app.queue_filter_id == q.id;
        col = col.push(
            button(text(&q.name).size(12))
                .width(Length::Fill)
                .padding([5, 8])
                .style(move |_, st| p.sidebar_item_button(sel, st))
                .on_press(Message::SetQueueFilter(q.id.clone())),
        );
    }

    // Donate footer pill
    col = col.push(
        button(text(format!("♥ {}", loc.tr("Nav_Donate"))).size(11.5))
            .width(Length::Fill)
            .padding([6, 8])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::OpenWindow(WindowKind::Donate)),
    );

    let sidebar_w = (app.settings.sidebar_width as f32).clamp(190.0, 300.0);
    container(scrollable(col).style(move |_, st| p.scrollable_style(st)))
        .width(Length::Fixed(sidebar_w))
        .height(Length::Fill)
        .padding([10, 10])
        .style(move |_| p.panel_container())
        .into()
}

fn build_workspace(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    // 1. Single / Bulk selection mode strip
    let mut mode_strip = row![
        button(text(loc.tr("Mode_Single")).size(11.5))
            .padding([4, 10])
            .style(move |_, st| p.secondary_button(!app.bulk_mode, st))
            .on_press(Message::SetBulkMode(false)),
        button(text(loc.tr("Mode_Bulk")).size(11.5))
            .padding([4, 10])
            .style(move |_, st| p.secondary_button(app.bulk_mode, st))
            .on_press(Message::SetBulkMode(true)),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    if app.bulk_mode {
        mode_strip = mode_strip
            .push(
                button(text(loc.tr("Bulk_SelectAll")).size(11.5))
                    .padding([4, 9])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SelectAllFiltered),
            )
            .push(
                button(text(loc.tr("Bulk_Clear")).size(11.5))
                    .padding([4, 9])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::ClearSelection),
            )
            .push(
                text(format!("{} selected", app.checked_ids.len()))
                    .size(11.5)
                    .color(p.text_secondary),
            )
            .push(horizontal_space())
            .push(
                button(text(loc.tr("Bulk_Start")).size(11.5))
                    .padding([4, 10])
                    .style(move |_, st| p.colored_button(p.success, st))
                    .on_press(Message::BulkStart),
            )
            .push(
                button(text(loc.tr("Bulk_Pause")).size(11.5))
                    .padding([4, 10])
                    .style(move |_, st| p.colored_button(p.warning, st))
                    .on_press(Message::BulkPause),
            )
            .push(
                button(text(loc.tr("Bulk_Remove")).size(11.5))
                    .padding([4, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::BulkDelete(false)),
            )
            .push(
                button(text(loc.tr("Bulk_DeleteFiles")).size(11.5))
                    .padding([4, 10])
                    .style(move |_, st| p.colored_button(p.danger, st))
                    .on_press(Message::BulkDelete(true)),
            );
    }

    let strip_box = container(mode_strip)
        .padding([6, 12])
        .width(Length::Fill)
        .style(move |_| p.panel_container());

    // 2. Download table
    let filtered = app.filtered_downloads();
    let table_area: Element<'_, Message> = if filtered.is_empty() {
        container(
            column![
                text(loc.tr("Empty_Title")).size(18).color(p.text_primary),
                text(loc.tr("Empty_Subtitle"))
                    .size(13)
                    .color(p.text_secondary),
                row![
                    button(text(format!("＋ {}", loc.tr("Nav_AddUrl"))).size(13))
                        .padding([8, 16])
                        .style(move |_, st| p.primary_button(st))
                        .on_press(Message::OpenWindow(WindowKind::AddDownload)),
                    button(text(loc.tr("Sidebar_Media")).size(13))
                        .padding([8, 16])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::OpenWindow(WindowKind::MediaDownload)),
                    button(text(loc.tr("Sidebar_Torrent")).size(13))
                        .padding([8, 16])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::OpenWindow(WindowKind::TorrentSelection)),
                ]
                .spacing(10),
            ]
            .spacing(12)
            .align_x(iced::Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .center_x(Length::Fill)
        .center_y(Length::Fill)
        .into()
    } else {
        let header = container(
            row![
                text(loc.tr("Col_Type"))
                    .size(11)
                    .color(p.text_muted)
                    .width(Length::Fixed(52.0)),
                text(loc.tr("Col_Filename"))
                    .size(11)
                    .color(p.text_muted)
                    .width(Length::FillPortion(4)),
                text(loc.tr("Col_Size"))
                    .size(11)
                    .color(p.text_muted)
                    .width(Length::Fixed(130.0)),
                text(loc.tr("Col_Progress"))
                    .size(11)
                    .color(p.text_muted)
                    .width(Length::Fixed(128.0)),
                text(loc.tr("Col_Speed"))
                    .size(11)
                    .color(p.text_muted)
                    .width(Length::Fixed(84.0)),
                text(loc.tr("Col_Eta"))
                    .size(11)
                    .color(p.text_muted)
                    .width(Length::Fixed(58.0)),
                text(loc.tr("Col_Status"))
                    .size(11)
                    .color(p.text_muted)
                    .width(Length::Fixed(96.0)),
                text(loc.tr("Col_Actions"))
                    .size(11)
                    .color(p.text_muted)
                    .width(Length::Fixed(152.0)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        )
        .padding([6, 12])
        .width(Length::Fill)
        .style(move |_| p.inner_card_container());

        let mut list = Column::new().spacing(5).padding([6, 10]);
        for item in filtered {
            let live = app.live_snapshots.get(&item.id);
            let downloaded = live
                .map(|s| s.downloaded_bytes)
                .unwrap_or(item.downloaded_bytes);
            let total = live.map(|s| s.total_bytes).unwrap_or(item.total_bytes);
            let speed = live.map(|s| s.speed_bytes_per_second).unwrap_or(0.0);
            let eta = live.and_then(|s| s.estimated_remaining.map(|d| d.as_secs_f64()));
            let pct = if total > 0 {
                ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
            } else if item.status == DownloadStatus::Completed {
                100.0
            } else {
                0.0
            };

            let is_selected = app.selected_download_id.as_deref() == Some(item.id.as_str());
            let (badge_txt, badge_col) = file_type_badge(&item.filename, item.protocol);
            let st_col = status_color(item.status);
            let id_clone = item.id.clone();

            let mut row_content = row![].spacing(8).align_y(Vertical::Center);
            if app.bulk_mode {
                let checked = app.checked_ids.contains(&item.id);
                let id_chk = item.id.clone();
                row_content = row_content.push(
                    checkbox("", checked)
                        .style(move |_, st| p.checkbox_style(st))
                        .on_toggle(move |_| Message::ToggleRowChecked(id_chk.clone())),
                );
            }

            let badge = container(text(badge_txt).size(10).color(badge_col))
                .width(Length::Fixed(46.0))
                .padding([4, 6])
                .center_x(Length::Fixed(46.0))
                .style(move |_| p.badge_container(with_alpha(badge_col, 0.16), badge_col));

            let name_col = column![
                text(&item.filename).size(13).color(p.text_primary),
                text(format!(
                    "{} · {}",
                    item.category,
                    protocol_label(item.protocol)
                ))
                .size(10.5)
                .color(p.text_muted),
            ]
            .spacing(2)
            .width(Length::FillPortion(4));

            let progress_col = column![
                progress_bar(0.0..=100.0, pct)
                    .height(Length::Fixed(8.0))
                    .style(move |_| p.progress_bar_style()),
                text(format!("{pct:.1}%")).size(10).color(p.text_secondary),
            ]
            .spacing(2)
            .width(Length::Fixed(128.0));

            let status_pill = container(text(status_label(item.status)).size(10.5).color(st_col))
                .padding([3, 8])
                .width(Length::Fixed(96.0))
                .style(move |_| p.badge_container(with_alpha(st_col, 0.14), st_col));

            let is_running = matches!(
                item.status,
                DownloadStatus::Downloading | DownloadStatus::Probing
            );
            let toggle_btn = if is_running {
                button(text("⏸").size(11))
                    .padding([3, 7])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::PauseDownload(item.id.clone()))
            } else {
                button(text("▶").size(11))
                    .padding([3, 7])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::StartDownload(item.id.clone()))
            };

            let actions = row![
                toggle_btn,
                button(text("ℹ").size(11))
                    .padding([3, 7])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenWindow(WindowKind::TaskDetails(
                        item.id.clone()
                    ))),
                button(text("📂").size(11))
                    .padding([3, 7])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::RevealDownloadFolder(item.id.clone())),
                button(text("↻").size(11))
                    .padding([3, 7])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenWindow(WindowKind::RefreshAddress(
                        item.id.clone()
                    ))),
                button(text("✕").size(11))
                    .padding([3, 7])
                    .style(move |_, st| p.colored_button(p.danger, st))
                    .on_press(Message::DeleteDownload(item.id.clone(), false)),
            ]
            .spacing(3)
            .width(Length::Fixed(152.0));

            row_content = row_content
                .push(badge)
                .push(name_col)
                .push(
                    text(format_size_pair(downloaded, total))
                        .size(11.5)
                        .color(p.text_secondary)
                        .width(Length::Fixed(130.0)),
                )
                .push(progress_col)
                .push(
                    text(format_speed(speed))
                        .size(11.5)
                        .color(p.text_primary)
                        .width(Length::Fixed(84.0)),
                )
                .push(
                    text(format_eta(eta))
                        .size(11.5)
                        .color(p.text_secondary)
                        .width(Length::Fixed(58.0)),
                )
                .push(status_pill)
                .push(actions);

            let row_card = button(row_content)
                .width(Length::Fill)
                .padding([8, 10])
                .style(move |_, st| p.secondary_button(is_selected, st))
                .on_press(Message::SelectDownload(id_clone));

            list = list.push(row_card);
        }

        column![
            header,
            scrollable(list)
                .height(Length::Fill)
                .style(move |_, st| p.scrollable_style(st))
        ]
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
    };

    // 3. Collapsible Live Inspector (Throughput Speed Graph + Dynamic Segments + Connection Logs)
    let inspector = build_inspector(app);

    column![strip_box, table_area, inspector]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn build_inspector(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    let header = row![
        button(
            text(format!(
                "{} {}",
                if app.inspector_expanded { "▾" } else { "▸" },
                loc.tr("Inspector_Title")
            ))
            .size(12)
        )
        .padding([4, 8])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::ToggleInspectorExpanded),
        button(text(loc.tr("Inspector_TabOverview")).size(11.5))
            .padding([4, 10])
            .style(move |_, st| p.secondary_button(app.inspector_tab == InspectorTab::Overview, st))
            .on_press(Message::SetInspectorTab(InspectorTab::Overview)),
        button(text(loc.tr("Inspector_TabSegments")).size(11.5))
            .padding([4, 10])
            .style(move |_, st| p.secondary_button(app.inspector_tab == InspectorTab::Segments, st))
            .on_press(Message::SetInspectorTab(InspectorTab::Segments)),
        button(text(loc.tr("Inspector_TabLogs")).size(11.5))
            .padding([4, 10])
            .style(move |_, st| p.secondary_button(app.inspector_tab == InspectorTab::Logs, st))
            .on_press(Message::SetInspectorTab(InspectorTab::Logs)),
        horizontal_space(),
        button(
            text(if app.settings.compact_segment_view {
                loc.tr("Inspector_CompactView")
            } else {
                loc.tr("Inspector_DetailedView")
            })
            .size(11)
        )
        .padding([3, 9])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::ToggleCompactSegments),
    ]
    .spacing(6)
    .align_y(Vertical::Center);

    if !app.inspector_expanded {
        return container(header)
            .padding([6, 12])
            .width(Length::Fill)
            .style(move |_| p.panel_container())
            .into();
    }

    let body: Element<'_, Message> = match app.inspector_tab {
        InspectorTab::Overview => {
            let graph = container(
                column![
                    row![
                        text(loc.tr("Inspector_SpeedGraph"))
                            .size(11.5)
                            .color(p.text_secondary),
                        horizontal_space(),
                        text(format_speed(app.aggregate_speed_bps))
                            .size(12)
                            .color(p.accent),
                    ],
                    canvas(SpeedGraphProgram {
                        samples: app.speed_history.iter().copied().collect(),
                        stroke_color: p.progress_fill,
                        grid_color: with_alpha(p.card_border, 0.45),
                        bg_color: p.card_inner,
                    })
                    .width(Length::Fixed(310.0))
                    .height(Length::Fixed(86.0)),
                ]
                .spacing(6),
            )
            .padding(10)
            .style(move |_| p.card_container());

            let detail_panel: Element<'_, Message> = if let Some(sel) = app.selected_download() {
                container(
                    column![
                        row![
                            text(&sel.filename).size(13).color(p.text_primary),
                            horizontal_space(),
                            button(text("Preview").size(11))
                                .padding([3, 9])
                                .style(move |_, st| p.secondary_button(false, st))
                                .on_press(Message::PreviewDownload(sel.id.clone())),
                            button(text("SHA-256").size(11))
                                .padding([3, 9])
                                .style(move |_, st| p.secondary_button(false, st))
                                .on_press(Message::VerifyDownloadHash(sel.id.clone())),
                            button(text("Copy URL").size(11))
                                .padding([3, 9])
                                .style(move |_, st| p.primary_button(st))
                                .on_press(Message::CopyDownloadUrl(sel.id.clone())),
                        ]
                        .spacing(6)
                        .align_y(Vertical::Center),
                        text(format!(
                            "Size: {}   |   Category: {}   |   Queue: {}   |   Status: {}",
                            format_size_pair(sel.downloaded_bytes, sel.total_bytes),
                            sel.category,
                            sel.queue_id,
                            status_label(sel.status),
                        ))
                        .size(11.5)
                        .color(p.text_secondary),
                        text(format!("Path: {}", sel.final_path))
                            .size(11)
                            .color(p.text_muted),
                        text(format!("URL: {}", sel.url)).size(11).color(p.accent),
                    ]
                    .spacing(5),
                )
                .padding(10)
                .width(Length::Fill)
                .style(move |_| p.card_container())
                .into()
            } else {
                container(
                    text(loc.tr("Inspector_SelectFileHint"))
                        .size(12)
                        .color(p.text_secondary),
                )
                .padding(14)
                .width(Length::Fill)
                .height(Length::Fixed(116.0))
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .style(move |_| p.card_container())
                .into()
            };

            row![graph, detail_panel].spacing(10).into()
        }

        InspectorTab::Segments => {
            let chunks = app.selected_chunks();
            let total = app.selected_download().map(|d| d.total_bytes).unwrap_or(0);
            if chunks.is_empty() {
                container(
                    text("No active multi-segment workers for the selected download.")
                        .size(12)
                        .color(p.text_secondary),
                )
                .padding(16)
                .width(Length::Fill)
                .style(move |_| p.card_container())
                .into()
            } else if app.settings.compact_segment_view {
                container(
                    column![
                        text(format!(
                            "{} dynamic segments ({})",
                            chunks.len(),
                            format_bytes(total)
                        ))
                        .size(11.5)
                        .color(p.text_secondary),
                        canvas(CompactSegmentsProgram {
                            total_bytes: total,
                            chunks,
                            bg_color: p.card_inner,
                            active_color: p.progress_fill,
                            completed_color: p.success,
                            failed_color: p.danger,
                            border_color: p.card_border,
                        })
                        .width(Length::Fill)
                        .height(Length::Fixed(28.0)),
                    ]
                    .spacing(6),
                )
                .padding(10)
                .width(Length::Fill)
                .style(move |_| p.card_container())
                .into()
            } else {
                let mut cards = row![].spacing(6);
                for ch in chunks.iter().take(8) {
                    let len = (ch.end_offset - ch.start_offset + 1).max(1);
                    let done = (ch.current_offset - ch.start_offset).clamp(0, len);
                    let pct = ((done as f64 / len as f64) * 100.0) as f32;
                    cards = cards.push(
                        container(
                            column![
                                text(format!("Seg #{} ({:?})", ch.chunk_index, ch.state))
                                    .size(10.5)
                                    .color(p.text_primary),
                                progress_bar(0.0..=100.0, pct)
                                    .height(Length::Fixed(6.0))
                                    .style(move |_| p.progress_bar_style()),
                                text(format!("{pct:.0}% · {}", format_bytes(done)))
                                    .size(10)
                                    .color(p.text_muted),
                            ]
                            .spacing(3),
                        )
                        .padding(8)
                        .width(Length::Fixed(130.0))
                        .style(move |_| p.inner_card_container()),
                    );
                }
                container(scrollable(cards).style(move |_, st| p.scrollable_style(st)))
                    .padding(8)
                    .width(Length::Fill)
                    .style(move |_| p.card_container())
                    .into()
            }
        }

        InspectorTab::Logs => {
            let mut log_col = Column::new().spacing(2);
            if app.selected_logs.is_empty() {
                log_col = log_col.push(
                    text("No connection logs recorded yet for this task.")
                        .size(11.5)
                        .color(p.text_muted),
                );
            } else {
                for entry in app.selected_logs.iter().take(60) {
                    log_col = log_col.push(
                        text(format!(
                            "[{}] [{}] {}",
                            entry.timestamp.format("%H:%M:%S"),
                            entry.level,
                            entry.message
                        ))
                        .size(11)
                        .color(p.text_secondary),
                    );
                }
            }
            container(
                scrollable(log_col)
                    .height(Length::Fixed(108.0))
                    .style(move |_, st| p.scrollable_style(st)),
            )
            .padding(8)
            .width(Length::Fill)
            .style(move |_| p.card_container())
            .into()
        }
    };

    container(column![header, body].spacing(8))
        .padding([8, 12])
        .width(Length::Fill)
        .style(move |_| p.panel_container())
        .into()
}

fn build_status_bar(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let cur_mode = app.settings.performance_mode;

    let modes = [
        (DownloadPerformanceMode::Eco, loc.tr("Perf_Eco")),
        (DownloadPerformanceMode::Balance, loc.tr("Perf_Balance")),
        (DownloadPerformanceMode::Turbo, loc.tr("Perf_Turbo")),
        (DownloadPerformanceMode::Heavy24x7, loc.tr("Perf_Heavy")),
        (DownloadPerformanceMode::Auto, loc.tr("Perf_Auto")),
    ];

    let mut switcher = row![].spacing(4).align_y(Vertical::Center);
    for (mode, label) in modes {
        let active = cur_mode == mode;
        switcher = switcher.push(
            button(text(label).size(11))
                .padding([4, 9])
                .style(move |_, st| p.secondary_button(active, st))
                .on_press(Message::SetPerformanceMode(mode)),
        );
    }

    let renderer_badge = if app.settings.enable_gpu_acceleration {
        "GPU (wgpu)"
    } else {
        "CPU (tiny-skia)"
    };

    container(
        row![
            text(loc.tr("Status_TotalSpeed"))
                .size(12)
                .color(p.text_secondary),
            text(format_speed(app.aggregate_speed_bps))
                .size(12)
                .color(p.text_primary),
            text(" | ").size(12).color(p.text_muted),
            text(loc.tr("Status_TasksLabel"))
                .size(12)
                .color(p.text_secondary),
            text(format!("{} / {}", app.active_count, app.downloads.len()))
                .size(12)
                .color(p.text_primary),
            text(format!("  ·  {renderer_badge}"))
                .size(11)
                .color(p.text_muted),
            horizontal_space(),
            switcher,
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding([6, 14])
    .width(Length::Fill)
    .style(move |_| p.panel_container())
    .into()
}
