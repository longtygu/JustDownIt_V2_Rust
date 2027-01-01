use iced::alignment::Vertical;
use iced::font::Weight;
use iced::widget::{
    button, column, container, horizontal_space, mouse_area, pick_list, progress_bar, row,
    scrollable, stack, text_input, tooltip, vertical_space, Column, Row, Rule,
};
use iced::{window, Background, Border, Color, Element, Length, Padding, Shadow};
use jdi_core::models::{ChunkState, DownloadPerformanceMode, DownloadProtocol, DownloadStatus};

use crate::format::{
    extract_url_host, file_type_badge, format_eta, format_size_pair, format_speed,
    format_speed_cell, protocol_label, status_color, status_label, truncate_filename,
};
use crate::state::{CategoryKind, InspectorTab, JustDownItApp, Message, SidebarFilter, WindowKind};
use crate::theme::{
    ease_out_expo, mix, mode_signature_color, mono_font, ui_bold, ui_medium, ui_regular,
    ui_semibold, ui_shaping, ui_text as text, with_alpha, AppearancePalette, FONT_MD, FONT_SM,
    FONT_SUBTITLE, FONT_XS,
};
use crate::widgets::icons::{icon, IconKind};
use crate::widgets::segments_bar::compact_segments_bar;
use crate::widgets::speed_graph::telemetry_chart;
use crate::widgets::titlebar::themed_titlebar;
use crate::widgets::toggle::themed_toggle;

fn with_tooltip<'a>(
    p: AppearancePalette,
    content: impl Into<Element<'a, Message>>,
    tip: &'static str,
) -> Element<'a, Message> {
    tooltip(
        content,
        container(
            text(tip)
                .size(FONT_XS)
                .color(Color::from_rgb8(0xF8, 0xFA, 0xFC)),
        )
        .padding([4, 9])
        .style(move |_| p.tooltip_container()),
        tooltip::Position::Top,
    )
    .gap(6)
    .into()
}

fn h_divider<'a>(p: AppearancePalette) -> Element<'a, Message> {
    Rule::horizontal(1).style(move |_| p.divider_rule()).into()
}

fn v_divider<'a>(p: AppearancePalette, height: f32) -> Element<'a, Message> {
    container(Rule::vertical(1).style(move |_| p.divider_rule()))
        .height(Length::Fixed(height))
        .padding([0, 2])
        .into()
}

fn status_dot<'a>(p: AppearancePalette, col: Color, size: f32) -> Element<'a, Message> {
    container(horizontal_space())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_| p.status_dot_container(col))
        .into()
}

fn file_type_icon_kind(badge_txt: &str, protocol: DownloadProtocol) -> IconKind {
    if protocol == DownloadProtocol::Torrent {
        return IconKind::Magnet;
    }
    match badge_txt {
        "MP4" | "MKV" | "WEBM" | "AVI" | "MOV" | "FLV" | "VID" | "MED" => IconKind::Film,
        "MP3" | "FLAC" | "WAV" | "M4A" | "AUD" => IconKind::Activity,
        "ZIP" | "RAR" | "7Z" | "ARC" => IconKind::Archive,
        "EXE" | "MSI" | "ISO" | "APP" => IconKind::Layers,
        "PDF" | "DOC" => IconKind::Terminal,
        _ => IconKind::Download,
    }
}

pub fn view(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;

    let update_banner = app
        .update_info
        .as_ref()
        .filter(|u| u.is_update_available)
        .map(|u| {
            (
                format!(
                    "{} v{}",
                    app.loc.tr("Titlebar_UpdatePrefix"),
                    u.latest_version
                ),
                Message::SettingsOpenUpdateDialog,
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

    let body = row![
        sidebar,
        Rule::vertical(1).style(move |_| p.divider_rule()),
        workspace,
    ]
    .height(Length::Fill)
    .width(Length::Fill);

    let mut root = column![titlebar, h_divider(p), toolbar, h_divider(p)];

    if let Some(banner) = &app.status_banner {
        let b_row = container(
            row![
                status_dot(p, p.accent_vivid, 7.0),
                text(banner).size(FONT_SM).color(p.text_primary),
                horizontal_space(),
                button(icon(IconKind::Close, 10.0, p.text_secondary))
                    .padding([4, 7])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::DismissBanner),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        )
        .padding([6, 14])
        .width(Length::Fill)
        .style(move |_| p.flat_panel(p.card_inner));
        root = root.push(b_row).push(h_divider(p));
    }

    root = root.push(body).push(h_divider(p)).push(statusbar);

    let base_view: Element<'_, Message> = container(root)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| p.surface_container())
        .into();

    let mut layers = stack![base_view];
    if let Some(toast) = &app.mode_toast {
        layers = layers.push(build_mode_toast_overlay(app, toast));
    }
    if let Some(ctx) = &app.context_menu {
        if let Some(overlay) = build_row_context_menu_overlay(app, ctx) {
            layers = layers.push(overlay);
        }
    }

    layers.into()
}

fn build_row_context_menu_overlay<'a>(
    app: &'a JustDownItApp,
    ctx: &'a crate::state::DownloadContextMenu,
) -> Option<Element<'a, Message>> {
    let item = app.downloads.iter().find(|d| d.id == ctx.download_id)?;
    let p = app.palette;
    let loc = &app.loc;
    let live = app.live_snapshots.get(&item.id);
    let st = live.map(|s| s.status).unwrap_or(item.status);
    let is_active = matches!(
        st,
        DownloadStatus::Downloading
            | DownloadStatus::Probing
            | DownloadStatus::Verifying
            | DownloadStatus::PostProcessing
            | DownloadStatus::Seeding
    );
    let is_completed = st == DownloadStatus::Completed;

    let menu_w = 236.0_f32;
    let menu_h = 388.0_f32;
    let max_x = (app.main_window_size.width - menu_w - 12.0).max(8.0);
    let max_y = (app.main_window_size.height - menu_h - 12.0).max(40.0);
    let x = ctx.position.x.clamp(8.0, max_x);
    let y = ctx.position.y.clamp(40.0, max_y);

    let menu_item = |ic: IconKind,
                     ic_col: Color,
                     label: &'static str,
                     txt_col: Color,
                     msg: Message|
     -> Element<'a, Message> {
        button(
            row![
                icon(ic, 13.0, ic_col),
                text(label)
                    .font(ui_medium())
                    .size(12.0)
                    .color(txt_col)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(9)
            .align_y(Vertical::Center),
        )
        .width(Length::Fill)
        .padding([6, 10])
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: if hovered {
                    Some(Background::Color(mix(
                        p.card,
                        p.accent,
                        if p.is_dark { 0.24 } else { 0.14 },
                    )))
                } else {
                    None
                },
                text_color: txt_col,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 6.0.into(),
                },
                shadow: Shadow::default(),
            }
        })
        .on_press(msg)
        .into()
    };

    let id = item.id.clone();
    let header_name = truncate_filename(&item.filename, 26);

    let mut items = Column::new().spacing(2);
    items = items.push(
        container(
            text(header_name)
                .font(ui_bold())
                .size(11.0)
                .color(p.text_muted)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .padding([4, 10]),
    );
    items = items.push(h_divider(p));

    if is_active {
        items = items.push(menu_item(
            IconKind::Pause,
            p.warning,
            loc.tr("Action_Pause"),
            p.text_primary,
            Message::PauseDownload(id.clone()),
        ));
    } else if !is_completed {
        items = items.push(menu_item(
            IconKind::Play,
            p.success,
            loc.tr("Action_Resume"),
            p.text_primary,
            Message::ResumeDownload(id.clone()),
        ));
    }

    if !is_completed {
        items = items.push(menu_item(
            IconKind::Refresh,
            p.accent_vivid,
            loc.tr("Ctx_RetryRestart"),
            p.text_primary,
            Message::RestartDownload(id.clone()),
        ));
        items = items.push(h_divider(p));
    }

    if is_completed {
        items = items.push(menu_item(
            IconKind::CheckCircle,
            p.success,
            loc.tr("Ctx_OpenFile"),
            p.text_primary,
            Message::OpenDownloadedFile(id.clone()),
        ));
    }
    items = items.push(menu_item(
        IconKind::Folder,
        Color::from_rgb8(0xFB, 0xBF, 0x24),
        loc.tr("Ctx_OpenFolder"),
        p.text_primary,
        Message::RevealDownloadFolder(id.clone()),
    ));
    items = items.push(menu_item(
        IconKind::Copy,
        p.text_secondary,
        loc.tr("Ctx_CopyUrl"),
        p.text_primary,
        Message::CopyDownloadUrl(id.clone()),
    ));
    items = items.push(menu_item(
        IconKind::Copy,
        p.text_secondary,
        loc.tr("Ctx_CopyFilename"),
        p.text_primary,
        Message::CopyDownloadFilename(id.clone()),
    ));

    items = items.push(h_divider(p));

    items = items.push(menu_item(
        IconKind::Plug,
        p.accent_vivid,
        loc.tr("Ctx_RefreshAddress"),
        p.text_primary,
        Message::OpenWindow(WindowKind::RefreshAddress(id.clone())),
    ));
    items = items.push(menu_item(
        IconKind::Info,
        p.text_secondary,
        loc.tr("Ctx_Properties"),
        p.text_primary,
        Message::OpenWindow(WindowKind::TaskDetails(id.clone())),
    ));

    items = items.push(h_divider(p));

    items = items.push(menu_item(
        IconKind::Trash,
        p.warning,
        loc.tr("Ctx_RemoveFromList"),
        p.text_primary,
        Message::DeleteDownload(id.clone(), false),
    ));
    items = items.push(menu_item(
        IconKind::Trash,
        p.danger,
        loc.tr("Ctx_DeleteWithFile"),
        p.danger,
        Message::DeleteDownload(id, true),
    ));

    let menu_card = container(items)
        .width(Length::Fixed(menu_w))
        .padding(6)
        .style(move |_| container::Style {
            background: Some(Background::Color(p.card)),
            text_color: Some(p.text_primary),
            border: Border {
                color: with_alpha(p.accent, 0.55),
                width: 1.25,
                radius: 10.0.into(),
            },
            shadow: Shadow::default(),
        });

    // Absorb left AND right clicks inside the menu card so mouse events never leak through
    // to the dismiss backdrop or download rows underneath.
    let menu_card_guard = mouse_area(menu_card)
        .on_press(Message::Noop)
        .on_right_press(Message::Noop);

    let backdrop = mouse_area(
        container(horizontal_space())
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .on_press(Message::CloseContextMenu);

    let positioned = container(menu_card_guard)
        .padding(Padding {
            top: y,
            right: 0.0,
            bottom: 0.0,
            left: x,
        })
        .width(Length::Fill)
        .height(Length::Fill);

    Some(stack![backdrop, positioned].into())
}

fn build_mode_toast_overlay<'a>(
    app: &'a JustDownItApp,
    toast: &crate::state::ModeToastState,
) -> Element<'a, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let vis = toast.visibility_t();
    let rem = toast.remaining_fraction();
    let sig_col = mode_signature_color(toast.mode);

    let (mode_name, mode_desc, mode_icon) = match toast.mode {
        DownloadPerformanceMode::Eco => {
            (loc.tr("Perf_Eco"), loc.tr("Mode_Eco_Desc"), IconKind::Leaf)
        }
        DownloadPerformanceMode::Balance => (
            loc.tr("Perf_Balance"),
            loc.tr("Mode_Balance_Desc"),
            IconKind::Sliders,
        ),
        DownloadPerformanceMode::Turbo => (
            loc.tr("Perf_Turbo"),
            loc.tr("Mode_Turbo_Desc"),
            IconKind::Bolt,
        ),
        DownloadPerformanceMode::Heavy24x7 => (
            loc.tr("Perf_Heavy"),
            loc.tr("Mode_Heavy_Desc"),
            IconKind::Clock,
        ),
        DownloadPerformanceMode::Auto => (
            loc.tr("Perf_Auto"),
            loc.tr("Mode_Auto_Desc"),
            IconKind::Sparkle,
        ),
    };

    let slide_offset = ((1.0 - ease_out_expo(vis)) * 26.0).max(0.0);
    let bg_col = with_alpha(
        if p.is_dark {
            Color::from_rgb8(0x13, 0x19, 0x26)
        } else {
            Color::from_rgb8(0x18, 0x20, 0x2F)
        },
        0.96 * vis,
    );
    let border_col = with_alpha(sig_col, (0.65 + 0.35 * vis) * vis);
    let badge_bg = with_alpha(sig_col, 0.22 * vis);
    let title_col = with_alpha(Color::WHITE, vis);
    let sub_col = with_alpha(Color::from_rgb8(0xCB, 0xD5, 0xE1), vis);

    let pct_val = (rem * 100.0).clamp(0.0, 100.0);
    let countdown_bar = progress_bar(0.0..=100.0, pct_val)
        .height(Length::Fixed(3.5))
        .style(move |_| iced::widget::progress_bar::Style {
            background: Background::Color(with_alpha(Color::WHITE, 0.10 * vis)),
            bar: Background::Color(with_alpha(sig_col, vis)),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 2.0.into(),
            },
        });

    let card = button(
        column![
            row![
                container(icon(mode_icon, 16.0, with_alpha(Color::WHITE, vis)))
                    .width(Length::Fixed(34.0))
                    .height(Length::Fixed(34.0))
                    .center_x(Length::Fixed(34.0))
                    .center_y(Length::Fixed(34.0))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(badge_bg)),
                        text_color: None,
                        border: Border {
                            color: with_alpha(sig_col, 0.70 * vis),
                            width: 1.2,
                            radius: 10.0.into(),
                        },
                        shadow: Shadow::default(),
                    }),
                column![
                    row![
                        text(loc.tr("Mode_Toast_Title"))
                            .font(ui_medium())
                            .size(10.5)
                            .color(sub_col),
                        horizontal_space(),
                        container(
                            text(mode_name)
                                .font(ui_bold())
                                .size(11.0)
                                .color(with_alpha(Color::WHITE, vis))
                        )
                        .padding([2, 8])
                        .style(move |_| container::Style {
                            background: Some(Background::Color(with_alpha(sig_col, 0.90 * vis))),
                            text_color: None,
                            border: Border {
                                color: with_alpha(Color::WHITE, 0.25 * vis),
                                width: 1.0,
                                radius: 999.0.into(),
                            },
                            shadow: Shadow::default(),
                        }),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                    text(mode_desc).size(11.5).color(title_col),
                ]
                .spacing(4)
                .width(Length::Fill),
            ]
            .spacing(12)
            .align_y(Vertical::Center),
            countdown_bar,
        ]
        .spacing(8),
    )
    .width(Length::Fixed(376.0))
    .padding([11, 14])
    .style(move |_, _| iced::widget::button::Style {
        background: Some(Background::Color(bg_col)),
        text_color: title_col,
        border: Border {
            color: border_col,
            width: 1.5,
            radius: 12.0.into(),
        },
        shadow: Shadow::default(),
    })
    .on_press(Message::DismissModeToast);

    container(
        column![vertical_space(), row![horizontal_space(), card],]
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .padding(Padding {
        top: 0.0,
        right: 18.0,
        bottom: (54.0 - slide_offset).max(20.0),
        left: 0.0,
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

fn build_toolbar(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    let selected_id = app.selected_download_id.clone();
    let has_sel = selected_id.is_some();
    let action_icon_col = if has_sel {
        Color::WHITE
    } else {
        with_alpha(Color::WHITE, 0.65)
    };
    let primary_fg = p.primary_button_fg();

    let add_btn = button(
        row![
            icon(IconKind::Plus, 13.0, primary_fg),
            text(loc.tr("Nav_AddUrl")).font(ui_semibold()).size(FONT_MD),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding([8, 14])
    .style(move |_, st| p.primary_button(st))
    .on_press(Message::OpenWindow(WindowKind::AddDownload));

    let batch_btn = button(
        row![
            icon(IconKind::Layers, 13.0, p.text_primary),
            text(loc.tr("Nav_Batch")).font(ui_medium()).size(FONT_MD),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding([8, 12])
    .style(move |_, st| p.secondary_button(false, st))
    .on_press(Message::OpenWindow(WindowKind::BatchDownload));

    let start_btn = button(
        row![
            icon(IconKind::Play, 11.5, action_icon_col),
            text(loc.tr("Nav_Start")).font(ui_semibold()).size(FONT_MD),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding([8, 13])
    .style(move |_, st| p.colored_button(Color::from_rgb8(0x16, 0xA3, 0x4A), st))
    .on_press_maybe(selected_id.clone().map(Message::StartDownload));

    let pause_btn = button(
        row![
            icon(IconKind::Pause, 11.5, action_icon_col),
            text(loc.tr("Nav_Pause")).font(ui_semibold()).size(FONT_MD),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding([8, 13])
    .style(move |_, st| p.colored_button(Color::from_rgb8(0xEA, 0x58, 0x0C), st))
    .on_press_maybe(selected_id.map(Message::PauseDownload));

    let stop_all_btn = button(
        row![
            icon(IconKind::Stop, 11.0, Color::WHITE),
            text(loc.tr("Nav_StopAll"))
                .font(ui_semibold())
                .size(FONT_MD),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding([8, 13])
    .style(move |_, st| p.colored_button(Color::from_rgb8(0xDC, 0x26, 0x26), st))
    .on_press(Message::StopAll);

    // Center expanding search box (exact V1 layout)
    let search = container(
        row![
            text_input(loc.tr("Main_SearchPlaceholder"), &app.search_query)
                .on_input(Message::SearchChanged)
                .padding([5, 6])
                .size(FONT_SM)
                .width(Length::Fill)
                .style(move |_, st| {
                    let mut s = p.text_input_style(st);
                    s.background = Background::Color(Color::TRANSPARENT);
                    s.border.width = 0.0;
                    s
                }),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
    )
    .padding(Padding {
        top: 2.0,
        right: 10.0,
        bottom: 2.0,
        left: 8.0,
    })
    .width(Length::Fill)
    .clip(true)
    .style(move |_| p.inner_card_container());

    let util_btn = |kind: IconKind,
                    tint: Color,
                    label: &'static str,
                    win: WindowKind|
     -> Element<'_, Message> {
        button(
            row![
                icon(kind, 13.5, tint),
                text(label).font(ui_medium()).size(FONT_MD),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([8, 11])
        .style(move |_, st| p.secondary_button(false, st))
        .on_press(Message::OpenWindow(win))
        .into()
    };

    // Exact V1 4-button right cluster (Convert, Queues, Rules, Settings)
    let bar = row![
        add_btn,
        batch_btn,
        v_divider(p, 22.0),
        start_btn,
        pause_btn,
        stop_all_btn,
        container(search)
            .padding([0, 6])
            .width(Length::Fill)
            .clip(true),
        v_divider(p, 22.0),
        util_btn(
            IconKind::Swap,
            Color::from_rgb8(0xC0, 0x84, 0xFC),
            loc.tr("Nav_Convert"),
            WindowKind::MediaConverter
        ),
        util_btn(
            IconKind::Clock,
            p.text_primary,
            loc.tr("Nav_Queues"),
            WindowKind::QueueManager
        ),
        util_btn(
            IconKind::Tag,
            p.text_primary,
            loc.tr("Nav_Rules"),
            WindowKind::CategoryRules
        ),
        util_btn(
            IconKind::Settings,
            p.text_primary,
            loc.tr("Nav_Settings"),
            WindowKind::Settings
        ),
    ]
    .spacing(7)
    .align_y(Vertical::Center)
    .width(Length::Fill);

    container(bar)
        .padding([10, 14])
        .width(Length::Fill)
        .style(move |_| p.flat_panel(p.toolbar_bg))
        .into()
}

fn build_sidebar(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let counts = app.sidebar_counts();

    let nav_btn = |kind: IconKind,
                   icon_col: Color,
                   label: &'static str,
                   count: usize,
                   filter: SidebarFilter|
     -> Element<'_, Message> {
        let selected = app.sidebar_filter == filter;
        let on_solid = selected && p.sidebar_selected_uses_solid_accent();
        let label_font = if selected { ui_semibold() } else { ui_medium() };
        let badge_text_col = if on_solid {
            Color::WHITE
        } else if selected {
            p.accent_vivid
        } else {
            p.text_secondary
        };
        let active_icon_col = if on_solid {
            Color::WHITE
        } else if selected {
            p.text_primary
        } else {
            icon_col
        };
        button(
            row![
                icon(kind, 14.0, active_icon_col),
                text(label).font(label_font).size(FONT_SM),
                horizontal_space(),
                container(
                    text(count.to_string())
                        .font(ui_semibold())
                        .size(10.0)
                        .color(badge_text_col)
                )
                .padding([2, 7])
                .style(move |_| p.count_badge_container(selected)),
            ]
            .spacing(9)
            .align_y(Vertical::Center),
        )
        .width(Length::Fill)
        .padding([7, 10])
        .style(move |_, st| p.sidebar_item_button(selected, st))
        .on_press(Message::SetSidebarFilter(filter))
        .into()
    };

    let section_header = |title: &'static str, top_pad: f32| -> Element<'_, Message> {
        container(text(title).font(ui_bold()).size(10.5).color(p.text_muted))
            .padding(Padding {
                top: top_pad,
                right: 4.0,
                bottom: 4.0,
                left: 8.0,
            })
            .into()
    };

    // Exact V1 status filter list (6 items including Queued / Đang chờ)
    let mut col = column![
        section_header(loc.tr("Sidebar_Status"), 2.0),
        nav_btn(
            IconKind::Layers,
            p.text_secondary,
            loc.tr("Filter_All"),
            counts.all,
            SidebarFilter::All
        ),
        nav_btn(
            IconKind::Download,
            p.text_secondary,
            loc.tr("Filter_Active"),
            counts.active,
            SidebarFilter::Active
        ),
        nav_btn(
            IconKind::Pause,
            p.text_secondary,
            loc.tr("Filter_Paused"),
            counts.paused,
            SidebarFilter::Paused
        ),
        nav_btn(
            IconKind::CheckCircle,
            p.text_secondary,
            loc.tr("Filter_Completed"),
            counts.completed,
            SidebarFilter::Completed
        ),
        nav_btn(
            IconKind::AlertCircle,
            p.text_secondary,
            loc.tr("Filter_Failed"),
            counts.failed,
            SidebarFilter::Failed
        ),
        nav_btn(
            IconKind::Clock,
            p.text_secondary,
            loc.tr("Filter_Queued"),
            counts.queued,
            SidebarFilter::Queued
        ),
        // Categories collapsible section (right-aligned chevron like V1)
        container(
            button(
                row![
                    text(loc.tr("Sidebar_Categories"))
                        .font(ui_bold())
                        .size(10.5)
                        .color(p.text_muted),
                    horizontal_space(),
                    icon(
                        if app.categories_expanded {
                            IconKind::ChevronUp
                        } else {
                            IconKind::ChevronDown
                        },
                        11.0,
                        p.text_secondary,
                    ),
                ]
                .spacing(6)
                .align_y(Vertical::Center),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(move |_, st| p.sidebar_item_button(false, st))
            .on_press(Message::ToggleCategoriesExpanded),
        )
        .padding(Padding {
            top: 10.0,
            right: 0.0,
            bottom: 2.0,
            left: 0.0,
        }),
    ]
    .spacing(2);

    if app.categories_anim_t > 0.005 {
        let cat_progress = app.categories_anim_t.clamp(0.0, 1.0);
        let cat_h = (206.0 * cat_progress).max(1.0);
        let cat_items = column![
            nav_btn(
                IconKind::Film,
                Color::from_rgb8(0x60, 0xA5, 0xFA),
                loc.tr("Filter_Video"),
                counts.video,
                SidebarFilter::Category(CategoryKind::Video),
            ),
            nav_btn(
                IconKind::Activity,
                Color::from_rgb8(0xC0, 0x84, 0xFC),
                loc.tr("Filter_Audio"),
                counts.audio,
                SidebarFilter::Category(CategoryKind::Audio),
            ),
            nav_btn(
                IconKind::Terminal,
                Color::from_rgb8(0x94, 0xA3, 0xB8),
                loc.tr("Filter_Documents"),
                counts.documents,
                SidebarFilter::Category(CategoryKind::Documents),
            ),
            nav_btn(
                IconKind::Archive,
                Color::from_rgb8(0xFB, 0xBF, 0x24),
                loc.tr("Filter_Archives"),
                counts.archives,
                SidebarFilter::Category(CategoryKind::Archives),
            ),
            nav_btn(
                IconKind::Sliders,
                Color::from_rgb8(0x34, 0xD3, 0x99),
                loc.tr("Filter_Programs"),
                counts.programs,
                SidebarFilter::Category(CategoryKind::Programs),
            ),
            nav_btn(
                IconKind::Folder,
                p.text_secondary,
                loc.tr("Filter_General"),
                counts.general,
                SidebarFilter::Category(CategoryKind::General),
            ),
        ]
        .spacing(2);
        let cat_box = if cat_progress >= 0.994 {
            container(cat_items).width(Length::Fill)
        } else {
            container(cat_items)
                .width(Length::Fill)
                .height(Length::Fixed(cat_h))
                .clip(true)
        };
        col = col.push(cat_box);
    }

    // Dedicated Media section (exact V1 header + square '+' button)
    col = col
        .push(
            container(
                row![
                    text(loc.tr("Sidebar_Media"))
                        .font(ui_bold())
                        .size(10.5)
                        .color(p.text_muted),
                    horizontal_space(),
                    with_tooltip(
                        p,
                        button(icon(IconKind::Plus, 10.5, p.text_primary))
                            .padding([4, 7])
                            .style(move |_, st| p.secondary_button(false, st))
                            .on_press(Message::OpenWindow(WindowKind::MediaDownload)),
                        loc.tr("Tooltip_AddMedia"),
                    ),
                ]
                .align_y(Vertical::Center),
            )
            .padding(Padding {
                top: 10.0,
                right: 2.0,
                bottom: 4.0,
                left: 8.0,
            }),
        )
        .push(nav_btn(
            IconKind::Film,
            p.text_secondary,
            loc.tr("Filter_MediaAll"),
            counts.media_all,
            SidebarFilter::MediaAll,
        ));

    // Dedicated Torrent section (exact V1 header + square '+' button)
    col = col
        .push(
            container(
                row![
                    text(loc.tr("Sidebar_Torrent"))
                        .font(ui_bold())
                        .size(10.5)
                        .color(p.text_muted),
                    horizontal_space(),
                    with_tooltip(
                        p,
                        button(icon(IconKind::Plus, 10.5, p.text_primary))
                            .padding([4, 7])
                            .style(move |_, st| p.secondary_button(false, st))
                            .on_press(Message::OpenWindow(WindowKind::TorrentSelection)),
                        loc.tr("Tooltip_AddTorrent"),
                    ),
                ]
                .align_y(Vertical::Center),
            )
            .padding(Padding {
                top: 10.0,
                right: 2.0,
                bottom: 4.0,
                left: 8.0,
            }),
        )
        .push(nav_btn(
            IconKind::Magnet,
            p.text_secondary,
            loc.tr("Filter_TorrentAll"),
            counts.torrent_all,
            SidebarFilter::TorrentAll,
        ));

    if counts.torrent_seeding > 0 {
        col = col.push(nav_btn(
            IconKind::Sparkle,
            p.success,
            loc.tr("Filter_Seeding"),
            counts.torrent_seeding,
            SidebarFilter::TorrentSeeding,
        ));
    }

    // Queue dropdown selector (exact V1 ComboBox matching screenshot)
    let all_queues_label = loc.tr("Queue_All").to_string();
    let mut queue_options = vec![all_queues_label.clone()];
    for q in &app.queues {
        queue_options.push(q.name.clone());
    }
    let selected_queue_label = if app.queue_filter_id.is_empty() {
        all_queues_label.clone()
    } else {
        app.queues
            .iter()
            .find(|q| q.id == app.queue_filter_id)
            .map(|q| q.name.clone())
            .unwrap_or_else(|| all_queues_label.clone())
    };
    let queue_map: Vec<(String, String)> = app
        .queues
        .iter()
        .map(|q| (q.name.clone(), q.id.clone()))
        .collect();

    col = col
        .push(section_header(loc.tr("Sidebar_Queues"), 12.0))
        .push(
            container(
                pick_list(queue_options, Some(selected_queue_label), move |chosen| {
                    if chosen == all_queues_label {
                        Message::SetQueueFilter(String::new())
                    } else {
                        let qid = queue_map
                            .iter()
                            .find(|(name, _)| *name == chosen)
                            .map(|(_, id)| id.clone())
                            .unwrap_or_default();
                        Message::SetQueueFilter(qid)
                    }
                })
                .font(ui_regular())
                .text_shaping(ui_shaping())
                .padding([7, 10])
                .text_size(FONT_SM)
                .width(Length::Fill)
                .style(move |_, st| p.pick_list_style(st))
                .menu_style(move |_| p.pick_list_menu_style()),
            )
            .padding([0, 2]),
        );

    // Compact bottom utility row (Remote ZIP + Donate)
    let bottom_actions = container(
        row![
            button(
                row![
                    icon(IconKind::Archive, 12.5, p.accent_vivid),
                    text(loc.tr("Nav_RemoteZip")).font(ui_medium()).size(11.5),
                ]
                .spacing(5)
                .align_y(Vertical::Center),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::OpenWindow(WindowKind::RemoteZipPicker)),
            button(
                row![
                    icon(IconKind::Heart, 12.5, Color::from_rgb8(0xF4, 0x3F, 0x5E)),
                    text(loc.tr("Nav_Donate")).font(ui_semibold()).size(11.5),
                ]
                .spacing(5)
                .align_y(Vertical::Center),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::OpenWindow(WindowKind::Donate)),
        ]
        .spacing(6),
    )
    .padding(Padding {
        top: 8.0,
        right: 10.0,
        bottom: 10.0,
        left: 10.0,
    });

    let sidebar_w = p.sidebar_width.clamp(190.0, 340.0);
    let inner = column![
        scrollable(container(col).padding([8, 10]))
            .height(Length::Fill)
            .style(move |_, st| p.scrollable_style(st)),
        h_divider(p),
        bottom_actions,
    ]
    .height(Length::Fill);

    container(inner)
        .width(Length::Fixed(sidebar_w))
        .height(Length::Fill)
        .style(move |_| p.flat_panel(p.sidebar_bg))
        .into()
}

fn build_inline_segments_tray<'a>(
    app: &'a JustDownItApp,
    item_id: &str,
    pct: f32,
) -> Element<'a, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let chunks = app.selected_chunks();
    let total_chunks = chunks.len();
    let completed_chunks = chunks
        .iter()
        .filter(|c| c.state == ChunkState::Completed)
        .count();
    let summary_txt = format!("{completed_chunks} / {total_chunks}");
    let _ = item_id;

    let mut tray_col = Column::new().spacing(6);

    if app.segment_tray_anim_t > 0.01 {
        let mut inner_tray = Column::new().spacing(6);
        // Locked 2-column header matching V1 RowDetailsTemplate
        let header = row![
            icon(IconKind::Activity, 13.5, p.accent_vivid),
            text(loc.tr("Inspector_TabSegments"))
                .font(ui_semibold())
                .size(12.0)
                .color(p.text_primary),
            container(
                text(summary_txt.clone())
                    .font(ui_semibold())
                    .size(10.5)
                    .color(p.accent_vivid)
            )
            .padding([2, 8])
            .style(move |_| p.count_badge_container(true)),
            horizontal_space(),
            button(
                row![
                    icon(IconKind::Layers, 12.0, p.text_primary),
                    text(if app.settings.compact_segment_view {
                        loc.tr("Inspector_CompactView")
                    } else {
                        loc.tr("Inspector_DetailedView")
                    })
                    .font(ui_semibold())
                    .size(11.5),
                ]
                .spacing(6)
                .align_y(Vertical::Center),
            )
            .padding([5, 11])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::ToggleCompactSegments),
        ]
        .spacing(8)
        .align_y(Vertical::Center);

        inner_tray = inner_tray.push(header);

        let full_tray_h: f32 = if chunks.is_empty() {
            inner_tray = inner_tray.push(
                text(loc.tr("Inspector_NoSegments"))
                    .size(11.5)
                    .color(p.text_secondary),
            );
            58.0
        } else if app.settings.compact_segment_view {
            let bar = stack![
                compact_segments_bar(
                    &chunks,
                    24.0,
                    p.badge_bg,
                    p.progress_fill,
                    p.success,
                    p.danger,
                    p.card_border,
                ),
                container(
                    container(
                        text(format!("{pct:.1}%"))
                            .font(ui_bold())
                            .size(10.5)
                            .color(Color::WHITE)
                    )
                    .padding([1, 7])
                    .style(|_| container::Style {
                        background: Some(Background::Color(Color::from_rgba8(0, 0, 0, 0.45))),
                        text_color: Some(Color::WHITE),
                        border: Border {
                            color: Color::TRANSPARENT,
                            width: 0.0,
                            radius: 4.0.into(),
                        },
                        shadow: Shadow::default(),
                    })
                )
                .width(Length::Fill)
                .height(Length::Fixed(24.0))
                .center_x(Length::Fill)
                .center_y(Length::Fixed(24.0)),
            ];
            inner_tray = inner_tray.push(bar);
            66.0
        } else {
            // Exact V1 8-column uniform grid of segment mini-cards (#1 100% ... #8 100%)
            let rows_count = chunks.chunks(8).take(4).count().max(1);
            let mut grid = Column::new().spacing(4);
            for row_slice in chunks.chunks(8).take(4) {
                let mut r = Row::new().spacing(5).width(Length::Fill);
                for ch in row_slice {
                    let len = (ch.end_offset - ch.start_offset + 1).max(1);
                    let done = (ch.current_offset - ch.start_offset).clamp(0, len);
                    let cpct = if ch.state == ChunkState::Completed {
                        100.0
                    } else {
                        ((done as f64 / len as f64) * 100.0).clamp(0.0, 100.0) as f32
                    };
                    let fill_col = match ch.state {
                        ChunkState::Completed => Color::from_rgb8(0x22, 0xC5, 0x5E),
                        ChunkState::Failed => p.danger,
                        ChunkState::Active => p.progress_fill,
                        ChunkState::Pending => p.text_muted,
                    };
                    let seg_bar = progress_bar(0.0..=100.0, cpct)
                        .height(Length::Fixed(6.0))
                        .style(move |_| iced::widget::progress_bar::Style {
                            background: Background::Color(with_alpha(p.window_surface, 0.75)),
                            bar: Background::Color(fill_col),
                            border: Border {
                                color: Color::TRANSPARENT,
                                width: 0.0,
                                radius: 3.0.into(),
                            },
                        });
                    let card = container(
                        column![
                            row![
                                text(format!("#{}", ch.chunk_index + 1))
                                    .font(ui_semibold())
                                    .size(10.0)
                                    .color(p.text_primary),
                                horizontal_space(),
                                text(format!("{cpct:.0}%"))
                                    .font(ui_regular())
                                    .size(10.0)
                                    .color(p.text_secondary),
                            ]
                            .align_y(Vertical::Center),
                            seg_bar,
                        ]
                        .spacing(4),
                    )
                    .padding([5, 7])
                    .width(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(p.badge_bg)),
                        text_color: None,
                        border: Border {
                            color: p.card_border,
                            width: 1.0,
                            radius: 5.0.into(),
                        },
                        shadow: Shadow::default(),
                    });
                    r = r.push(card);
                }
                // Pad incomplete last row so all cards stay uniform width
                for _ in row_slice.len()..8 {
                    r = r.push(horizontal_space().width(Length::Fill));
                }
                grid = grid.push(r);
            }
            inner_tray = inner_tray.push(grid);
            36.0 + (rows_count as f32) * 38.0
        };

        let anim_h = (full_tray_h * app.segment_tray_anim_t.clamp(0.0, 1.0)).max(1.0);
        let animated_inner = if app.segment_tray_anim_t >= 0.994 {
            container(inner_tray).width(Length::Fill)
        } else {
            container(inner_tray)
                .width(Length::Fill)
                .height(Length::Fixed(anim_h))
                .clip(true)
        };
        tray_col = tray_col.push(animated_inner);
    }

    // Centered slim pull-handle pill (^ when expanded, v Phân đoạn động · X / Y when collapsed)
    let handle_content: Element<'_, Message> = if app.segment_tray_expanded {
        icon(IconKind::ChevronUp, 10.0, p.text_secondary)
    } else {
        row![
            icon(IconKind::ChevronDown, 10.0, p.text_secondary),
            text(loc.tr("Inspector_TabSegments"))
                .font(ui_semibold())
                .size(10.5)
                .color(p.text_secondary),
            text("·").size(10.5).color(p.text_muted),
            text(summary_txt)
                .font(ui_semibold())
                .size(10.5)
                .color(p.accent_vivid),
        ]
        .spacing(5)
        .align_y(Vertical::Center)
        .into()
    };

    let pull_handle = container(
        button(handle_content)
            .padding(if app.segment_tray_expanded {
                [2, 16]
            } else {
                [3, 14]
            })
            .style(move |_, st| p.v1_tray_handle_button(st))
            .on_press(Message::ToggleSegmentTray),
    )
    .width(Length::Fill)
    .center_x(Length::Fill);

    tray_col = tray_col.push(pull_handle);

    container(tray_col)
        .padding(Padding {
            top: 8.0,
            right: 16.0,
            bottom: 6.0,
            left: 16.0,
        })
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(p.graph_bg)),
            text_color: None,
            border: Border {
                color: p.card_border,
                width: 0.0,
                radius: 0.0.into(),
            },
            shadow: Shadow::default(),
        })
        .into()
}

fn build_workspace(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    // 1. Exact V1 Selection Mode Capsule ([ ▶ Chọn 1 | ☑ Chọn hàng loạt ])
    let mode_capsule = container(
        row![
            button(
                row![
                    icon(
                        IconKind::Play,
                        10.0,
                        if !app.bulk_mode {
                            p.primary_button_fg()
                        } else {
                            p.text_secondary
                        }
                    ),
                    text(loc.tr("Mode_Single")).font(ui_semibold()).size(11.5),
                ]
                .spacing(6)
                .align_y(Vertical::Center)
            )
            .padding([5, 13])
            .style(move |_, st| p.segmented_pill_button(!app.bulk_mode, p.accent, 6.0, st))
            .on_press(Message::SetBulkMode(false)),
            button(
                row![
                    icon(
                        IconKind::CheckCircle,
                        11.5,
                        if app.bulk_mode {
                            p.primary_button_fg()
                        } else {
                            p.text_secondary
                        }
                    ),
                    text(loc.tr("Mode_Bulk")).font(ui_semibold()).size(11.5),
                ]
                .spacing(6)
                .align_y(Vertical::Center)
            )
            .padding([5, 13])
            .style(move |_, st| p.segmented_pill_button(app.bulk_mode, p.accent, 6.0, st))
            .on_press(Message::SetBulkMode(true)),
        ]
        .spacing(2)
        .align_y(Vertical::Center),
    )
    .padding(3)
    .style(move |_| p.segmented_track_container(8.0));

    let mut mode_strip = row![mode_capsule].spacing(8).align_y(Vertical::Center);

    if app.bulk_mode {
        mode_strip = mode_strip
            .push(
                container(
                    text(format!(
                        "{} {}",
                        app.checked_ids.len(),
                        loc.tr("Bulk_SelectedSuffix")
                    ))
                    .font(ui_semibold())
                    .size(11.5)
                    .color(p.accent_vivid),
                )
                .padding([3, 10])
                .style(move |_| p.count_badge_container(true)),
            )
            .push(
                button(text(loc.tr("Bulk_SelectAll")).font(ui_medium()).size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SelectAllFiltered),
            )
            .push(
                button(text(loc.tr("Bulk_Clear")).font(ui_medium()).size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::ClearSelection),
            )
            .push(horizontal_space())
            .push(
                button(
                    row![
                        icon(IconKind::Play, 10.5, Color::WHITE),
                        text(loc.tr("Bulk_Start")).font(ui_semibold()).size(11.5),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center),
                )
                .padding([5, 10])
                .style(move |_, st| p.colored_button(Color::from_rgb8(0x16, 0xA3, 0x4A), st))
                .on_press(Message::BulkStart),
            )
            .push(
                button(
                    row![
                        icon(IconKind::Pause, 10.5, Color::WHITE),
                        text(loc.tr("Bulk_Pause")).font(ui_semibold()).size(11.5),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center),
                )
                .padding([5, 10])
                .style(move |_, st| p.colored_button(Color::from_rgb8(0xEA, 0x58, 0x0C), st))
                .on_press(Message::BulkPause),
            )
            .push(
                button(text(loc.tr("Bulk_Remove")).font(ui_medium()).size(11.5))
                    .padding([5, 10])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::BulkDelete(false)),
            )
            .push(
                button(
                    row![
                        icon(IconKind::Trash, 10.5, Color::WHITE),
                        text(loc.tr("Bulk_DeleteFiles"))
                            .font(ui_semibold())
                            .size(11.5),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center),
                )
                .padding([5, 10])
                .style(move |_, st| p.colored_button(Color::from_rgb8(0xDC, 0x26, 0x26), st))
                .on_press(Message::BulkDelete(true)),
            );
    }

    let strip_box = container(mode_strip)
        .padding([7, 14])
        .width(Length::Fill)
        .style(move |_| p.flat_panel(p.toolbar_bg));

    // 2. Exact V1 Flat DataGrid Table
    let filtered = app.filtered_downloads();
    let table_area: Element<'_, Message> = if filtered.is_empty() {
        let hero_circle = container(icon(IconKind::Download, 24.0, p.accent_vivid))
            .width(Length::Fixed(54.0))
            .height(Length::Fixed(54.0))
            .center_x(Length::Fixed(54.0))
            .center_y(Length::Fixed(54.0))
            .style(move |_| p.badge_container(with_alpha(p.accent, 0.16), p.accent));

        let welcome_card = container(
            column![
                hero_circle,
                text(loc.tr("Empty_Title"))
                    .font(ui_semibold())
                    .size(FONT_SUBTITLE)
                    .color(p.text_primary),
                text(loc.tr("Empty_Subtitle"))
                    .size(FONT_SM)
                    .color(p.text_secondary),
                row![
                    button(
                        row![
                            icon(IconKind::Plus, 12.5, p.primary_button_fg()),
                            text(loc.tr("Nav_AddUrl")).font(ui_semibold()).size(FONT_MD),
                        ]
                        .spacing(6)
                        .align_y(Vertical::Center)
                    )
                    .padding([8, 16])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::OpenWindow(WindowKind::AddDownload)),
                    button(
                        row![
                            icon(IconKind::Film, 12.5, Color::from_rgb8(0xF4, 0x3F, 0x5E)),
                            text(loc.tr("Sidebar_Media"))
                                .font(ui_medium())
                                .size(FONT_MD),
                        ]
                        .spacing(6)
                        .align_y(Vertical::Center)
                    )
                    .padding([8, 14])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenWindow(WindowKind::MediaDownload)),
                    button(
                        row![
                            icon(IconKind::Magnet, 12.5, Color::from_rgb8(0xA7, 0x8B, 0xFA)),
                            text(loc.tr("Sidebar_Torrent"))
                                .font(ui_medium())
                                .size(FONT_MD),
                        ]
                        .spacing(6)
                        .align_y(Vertical::Center)
                    )
                    .padding([8, 14])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenWindow(WindowKind::TorrentSelection)),
                ]
                .spacing(10),
            ]
            .spacing(12)
            .align_x(iced::Alignment::Center),
        )
        .padding([28, 32])
        .max_width(480)
        .style(move |_| p.card_container());

        container(welcome_card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
    } else {
        // Exact V1 8-column DataGrid geometry
        const COL_GAP: f32 = 12.0;
        const W_CHECK: f32 = 26.0;
        const W_TYPE: f32 = 46.0;
        const W_SIZE: f32 = 148.0;
        const W_PROG: f32 = 146.0;
        const W_SPEED: f32 = 82.0;
        const W_ETA: f32 = 64.0;
        const W_CONNS: f32 = 48.0;
        const W_STATUS: f32 = 114.0;

        let mut header_row = row![].spacing(COL_GAP).align_y(Vertical::Center);
        if app.bulk_mode {
            header_row = header_row.push(horizontal_space().width(Length::Fixed(W_CHECK)));
        }
        header_row = header_row
            .push(
                text(loc.tr("Col_Type"))
                    .font(ui_medium())
                    .size(FONT_XS)
                    .color(p.text_secondary)
                    .width(Length::Fixed(W_TYPE)),
            )
            .push(
                text(loc.tr("Col_Filename"))
                    .font(ui_medium())
                    .size(FONT_XS)
                    .color(p.text_secondary)
                    .width(Length::Fill),
            )
            .push(
                text(loc.tr("Col_Size"))
                    .font(ui_medium())
                    .size(FONT_XS)
                    .color(p.text_secondary)
                    .width(Length::Fixed(W_SIZE)),
            )
            .push(
                text(loc.tr("Col_Progress"))
                    .font(ui_medium())
                    .size(FONT_XS)
                    .color(p.text_secondary)
                    .width(Length::Fixed(W_PROG)),
            )
            .push(
                text(loc.tr("Col_Speed"))
                    .font(ui_medium())
                    .size(FONT_XS)
                    .color(p.text_secondary)
                    .width(Length::Fixed(W_SPEED)),
            )
            .push(
                text(loc.tr("Col_Eta"))
                    .font(ui_medium())
                    .size(FONT_XS)
                    .color(p.text_secondary)
                    .width(Length::Fixed(W_ETA)),
            )
            .push(
                text(loc.tr("Col_Connections"))
                    .font(ui_medium())
                    .size(FONT_XS)
                    .color(p.text_secondary)
                    .width(Length::Fixed(W_CONNS)),
            )
            .push(
                text(loc.tr("Col_Status"))
                    .font(ui_medium())
                    .size(FONT_XS)
                    .color(p.text_secondary)
                    .width(Length::Fixed(W_STATUS)),
            );

        let header = container(header_row)
            .padding([8, 16])
            .width(Length::Fill)
            .style(move |_| p.flat_panel(p.sidebar_bg));

        let mut list = Column::new().spacing(0);
        let total_filtered = filtered.len();
        let render_count = total_filtered.min(app.visible_rows_limit);
        for item in filtered.iter().take(render_count) {
            let live = app.live_snapshots.get(&item.id);
            let display_status = live.map(|s| s.status).unwrap_or(item.status);
            let downloaded = live
                .map(|s| s.downloaded_bytes)
                .unwrap_or(item.downloaded_bytes);
            let total = live.map(|s| s.total_bytes).unwrap_or(item.total_bytes);
            let speed = live.map(|s| s.speed_bytes_per_second).unwrap_or(0.0);
            let eta = live.and_then(|s| s.estimated_remaining.map(|d| d.as_secs_f64()));
            let conns = live.map(|s| s.active_connections).unwrap_or(0);
            let pct = if total > 0 {
                ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
            } else if display_status == DownloadStatus::Completed {
                100.0
            } else {
                0.0
            };

            let is_selected = app.selected_download_id.as_deref() == Some(item.id.as_str());
            let (badge_txt, badge_col) = file_type_badge(&item.filename, item.protocol);
            let badge_icon = file_type_icon_kind(badge_txt, item.protocol);
            let st_col = status_color(display_status);
            let id_clone = item.id.clone();

            let mut row_content = row![].spacing(COL_GAP).align_y(Vertical::Center);
            if app.bulk_mode {
                let checked = app.checked_ids.contains(&item.id);
                let id_chk = item.id.clone();
                row_content = row_content.push(
                    container(themed_toggle(p, checked, move |_| {
                        Message::ToggleRowChecked(id_chk.clone())
                    }))
                    .width(Length::Fixed(W_CHECK + 20.0))
                    .center_x(Length::Fixed(W_CHECK + 20.0)),
                );
            }

            // V1 42x30 rounded square file-type badge (icon on top, extension label underneath)
            let badge = container(
                column![
                    icon(badge_icon, 13.0, badge_col),
                    text(badge_txt)
                        .font(ui_bold())
                        .size(8.5)
                        .color(p.text_secondary),
                ]
                .spacing(1)
                .align_x(iced::Alignment::Center),
            )
            .width(Length::Fixed(W_TYPE))
            .height(Length::Fixed(31.0))
            .center_x(Length::Fixed(W_TYPE))
            .center_y(Length::Fixed(31.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(with_alpha(badge_col, 0.16))),
                text_color: Some(badge_col),
                border: Border {
                    color: with_alpha(badge_col, 0.34),
                    width: 1.0,
                    radius: 6.0.into(),
                },
                shadow: Shadow::default(),
            });

            let display_name = truncate_filename(&item.filename, 38);
            let name_col = column![
                text(display_name)
                    .font(ui_semibold())
                    .size(13.0)
                    .color(p.text_primary),
                text(format!(
                    "{} · {}",
                    item.category,
                    protocol_label(item.protocol)
                ))
                .size(10.5)
                .color(p.text_muted),
            ]
            .spacing(2)
            .width(Length::Fill);

            // V1 18px-tall Progress Bar with centered dark translucent % badge
            let progress_cell = container(stack![
                progress_bar(0.0..=100.0, pct)
                    .height(Length::Fixed(18.0))
                    .style(move |_| iced::widget::progress_bar::Style {
                        background: Background::Color(p.badge_bg),
                        bar: Background::Color(p.progress_fill),
                        border: Border {
                            color: Color::TRANSPARENT,
                            width: 0.0,
                            radius: 4.0.into(),
                        },
                    }),
                container(
                    container(
                        text(format!("{pct:.1}%"))
                            .font(ui_bold())
                            .size(10.0)
                            .color(Color::WHITE)
                    )
                    .padding([1, 6])
                    .style(|_| container::Style {
                        background: Some(Background::Color(Color::from_rgba8(0, 0, 0, 0.44))),
                        text_color: Some(Color::WHITE),
                        border: Border {
                            color: Color::TRANSPARENT,
                            width: 0.0,
                            radius: 4.0.into(),
                        },
                        shadow: Shadow::default(),
                    })
                )
                .width(Length::Fill)
                .height(Length::Fixed(18.0))
                .center_x(Length::Fill)
                .center_y(Length::Fixed(18.0)),
            ])
            .width(Length::Fixed(W_PROG));

            // V1 Status Pill (badge_bg + colored dot + semibold text)
            let status_pill = container(
                container(
                    row![
                        status_dot(p, st_col, 7.0),
                        text(status_label(loc, display_status))
                            .font(ui_semibold())
                            .size(11.0)
                            .color(p.text_primary),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                )
                .padding([4, 10])
                .style(move |_| p.status_pill_container()),
            )
            .width(Length::Fixed(W_STATUS));

            row_content = row_content
                .push(badge)
                .push(name_col)
                .push(
                    text(format_size_pair(downloaded, total))
                        .size(12.0)
                        .color(p.text_primary)
                        .width(Length::Fixed(W_SIZE)),
                )
                .push(progress_cell)
                .push(
                    text(format_speed_cell(speed))
                        .font(if speed > 1.0 {
                            ui_semibold()
                        } else {
                            ui_regular()
                        })
                        .size(12.0)
                        .color(if speed > 1.0 {
                            p.accent_vivid
                        } else {
                            p.text_secondary
                        })
                        .width(Length::Fixed(W_SPEED)),
                )
                .push(
                    text(format_eta(eta))
                        .size(12.0)
                        .color(p.text_secondary)
                        .width(Length::Fixed(W_ETA)),
                )
                .push(
                    text(conns.to_string())
                        .size(12.0)
                        .color(p.text_secondary)
                        .width(Length::Fixed(W_CONNS)),
                )
                .push(status_pill);

            let id_for_ctx = id_clone.clone();
            let row_btn = mouse_area(
                button(row_content)
                    .width(Length::Fill)
                    .padding([9, 16])
                    .style(move |_, st| p.v1_table_row_button(is_selected, st))
                    .on_press(Message::SelectDownload(id_clone)),
            )
            .on_right_press(Message::OpenRowContextMenu(id_for_ctx));

            list = list.push(row_btn).push(h_divider(p));

            // Inline Dynamic Segments Tray directly under the selected row (V1 RowDetailsTemplate!)
            if is_selected {
                list = list
                    .push(build_inline_segments_tray(app, &item.id, pct))
                    .push(h_divider(p));
            }
        }

        if total_filtered > render_count {
            let more_bar = container(
                row![
                    text(format!("{render_count} / {total_filtered}"))
                        .font(ui_medium())
                        .size(FONT_SM)
                        .color(p.text_secondary),
                    button(text("+100").font(ui_semibold()).size(FONT_SM))
                        .padding([5, 14])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::LoadMoreDownloads),
                    button(text(loc.tr("Filter_All")).font(ui_semibold()).size(FONT_SM))
                        .padding([5, 14])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::ShowAllDownloads),
                ]
                .spacing(10)
                .align_y(Vertical::Center),
            )
            .width(Length::Fill)
            .padding([10, 16])
            .center_x(Length::Fill)
            .style(move |_| p.flat_panel(p.toolbar_bg));
            list = list.push(more_bar);
        }

        // Stable scrollable ID + ONLY attaching `.on_scroll` while a right-click context menu
        // is actually open keeps normal wheel/trackpad scrolling 100% native with ZERO
        // per-wheel-notch `update()`/`view()` round-trips!
        let scroll_id = scrollable::Id::new("jdi_main_download_list");
        let mut list_scroll = scrollable(list)
            .id(scroll_id)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(8)
                    .margin(2)
                    .scroller_width(6),
            ))
            .height(Length::Fill)
            .width(Length::Fill)
            .style(move |_, st| p.scrollable_style(st));
        if app.context_menu.is_some() {
            list_scroll =
                list_scroll.on_scroll(|vp| Message::DownloadListScrolled(vp.absolute_offset().y));
        }

        column![header, h_divider(p), list_scroll]
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
    };

    // 3. Exact V1 Collapsible Slide-Up Live Inspector Drawer
    let inspector = build_inspector(app);

    column![strip_box, h_divider(p), table_area, h_divider(p), inspector,]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn build_inspector(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    let speed_pill = container(
        text(format_speed(app.aggregate_speed_bps))
            .font(ui_bold())
            .size(11.0)
            .color(p.accent_vivid),
    )
    .padding([2, 9])
    .style(move |_| p.count_badge_container(true));

    // Exact V1 full-width clickable inspector header bar
    let header_bar = button(
        row![
            icon(
                if app.inspector_expanded {
                    IconKind::ChevronDown
                } else {
                    IconKind::ChevronUp
                },
                11.0,
                p.accent_vivid,
            ),
            status_dot(p, p.accent_vivid, 7.0),
            text(loc.tr("Inspector_Title"))
                .font(ui_semibold())
                .size(12.0)
                .color(p.text_primary),
            speed_pill,
            horizontal_space(),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .width(Length::Fill)
    .padding([7, 14])
    .style(move |_, st| p.sidebar_item_button(false, st))
    .on_press(Message::ToggleInspectorExpanded);

    if !app.inspector_expanded && app.inspector_anim_height <= 1.0 {
        return container(header_bar)
            .width(Length::Fill)
            .style(move |_| p.flat_panel(p.sidebar_bg))
            .into();
    }

    // Exact V1 2-tab strip (Speed & File Details | Connection Logs)
    let is_logs_tab = app.inspector_tab == InspectorTab::Logs;
    let tab_strip = row![
        button(
            text(loc.tr("Inspector_TabOverview"))
                .font(if !is_logs_tab {
                    ui_semibold()
                } else {
                    ui_medium()
                })
                .size(12.0)
        )
        .padding([6, 12])
        .style(move |_, st| p.v1_inspector_tab_button(!is_logs_tab, st))
        .on_press(Message::SetInspectorTab(InspectorTab::Overview)),
        button(
            text(loc.tr("Inspector_TabLogs"))
                .font(if is_logs_tab {
                    ui_semibold()
                } else {
                    ui_medium()
                })
                .size(12.0)
        )
        .padding([6, 12])
        .style(move |_, st| p.v1_inspector_tab_button(is_logs_tab, st))
        .on_press(Message::SetInspectorTab(InspectorTab::Logs)),
        horizontal_space(),
    ]
    .spacing(4)
    .align_y(Vertical::Bottom);

    let animated_h = app.inspector_anim_height.clamp(0.0, 152.0);
    let insp_ratio = (animated_h / 152.0).clamp(0.0, 1.0);

    let body: Element<'_, Message> = if is_logs_tab {
        let mut log_col = Column::new().spacing(3);
        if app.selected_logs.is_empty() {
            log_col = log_col.push(
                text(loc.tr("Inspector_NoLogs"))
                    .size(11.5)
                    .color(p.text_muted),
            );
        } else {
            for entry in app.selected_logs.iter().take(80) {
                log_col = log_col.push(
                    text(format!(
                        "[{}] {}: {}",
                        entry.timestamp.format("%H:%M:%S"),
                        entry.level,
                        entry.message
                    ))
                    .font(mono_font(Weight::Normal))
                    .size(11.0)
                    .color(p.text_secondary),
                );
            }
        }
        container(
            scrollable(log_col)
                .height(Length::Fill)
                .style(move |_, st| p.scrollable_style(st)),
        )
        .padding(10)
        .width(Length::Fill)
        .height(Length::Fixed(152.0))
        .style(move |_| p.graph_container())
        .into()
    } else {
        // Tab 1: Exact V1 2-card layout (Left: Live Throughput grid chart | Right: File Details)
        let samples: Vec<f64> = app.speed_history.iter().copied().collect();
        let graph = container(
            column![
                row![
                    text(loc.tr("Inspector_SpeedGraph"))
                        .font(ui_semibold())
                        .size(11.5)
                        .color(p.text_primary),
                    horizontal_space(),
                    text(format_speed(app.aggregate_speed_bps))
                        .font(ui_bold())
                        .size(12.0)
                        .color(p.accent_vivid),
                ]
                .spacing(6)
                .align_y(Vertical::Center),
                telemetry_chart(
                    &samples,
                    None,
                    98.0,
                    app.active_chart_style(),
                    p.progress_fill,
                    with_alpha(p.card_border, 0.55),
                    p.graph_bg,
                ),
            ]
            .spacing(6),
        )
        .padding([10, 12])
        .width(Length::Fixed(340.0))
        .height(Length::Fill)
        .style(move |_| p.graph_container());

        let detail_panel: Element<'_, Message> = if let Some(sel) = app.selected_download() {
            let live = app.live_snapshots.get(&sel.id);
            let dl_bytes = live
                .map(|s| s.downloaded_bytes)
                .unwrap_or(sel.downloaded_bytes);
            let tot_bytes = live.map(|s| s.total_bytes).unwrap_or(sel.total_bytes);
            let pct = if tot_bytes > 0 {
                ((dl_bytes as f64 / tot_bytes as f64) * 100.0).clamp(0.0, 100.0)
            } else if sel.status == DownloadStatus::Completed {
                100.0
            } else {
                0.0
            };
            let st_col = status_color(sel.status);
            let source_display = format!(
                "{} · {} · {}",
                extract_url_host(&sel.url),
                protocol_label(sel.protocol),
                sel.category
            );

            container(
                column![
                    // Row 1: Tên tệp + filename + Status pill + % pill (exact V1 layout)
                    row![
                        text(loc.tr("Inspector_LabelFilename"))
                            .size(11.0)
                            .color(p.text_secondary),
                        text(truncate_filename(&sel.filename, 46))
                            .font(ui_semibold())
                            .size(12.5)
                            .color(p.text_primary)
                            .width(Length::Fill),
                        container(
                            row![
                                status_dot(p, st_col, 7.0),
                                text(status_label(loc, sel.status))
                                    .font(ui_semibold())
                                    .size(10.5)
                                    .color(p.text_primary),
                            ]
                            .spacing(5)
                            .align_y(Vertical::Center)
                        )
                        .padding([3, 9])
                        .style(move |_| p.status_pill_container()),
                        container(
                            text(format!("{pct:.1}%"))
                                .font(ui_bold())
                                .size(10.5)
                                .color(p.accent_vivid)
                        )
                        .padding([3, 9])
                        .style(move |_| p.count_badge_container(true)),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                    // Row 2: Dung lượng + size + Nguồn + host · protocol · category
                    row![
                        text(loc.tr("Inspector_LabelSize"))
                            .size(11.0)
                            .color(p.text_secondary),
                        text(format_size_pair(dl_bytes, tot_bytes))
                            .font(ui_semibold())
                            .size(11.5)
                            .color(p.text_primary),
                        horizontal_space().width(Length::Fixed(14.0)),
                        text(loc.tr("Inspector_LabelSource"))
                            .size(11.0)
                            .color(p.text_secondary),
                        text(truncate_filename(&source_display, 48))
                            .font(ui_semibold())
                            .size(11.5)
                            .color(p.text_primary)
                            .width(Length::Fill),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                    // Row 3: Vị trí lưu + path + compact quick action icon buttons
                    row![
                        text(loc.tr("Inspector_LabelPath"))
                            .size(11.0)
                            .color(p.text_secondary),
                        text(truncate_filename(&sel.final_path, 58))
                            .size(11.5)
                            .color(p.text_primary)
                            .width(Length::Fill),
                        with_tooltip(
                            p,
                            button(icon(
                                IconKind::Folder,
                                12.0,
                                Color::from_rgb8(0xFB, 0xBF, 0x24)
                            ))
                            .padding([4, 7])
                            .style(move |_, st| p.secondary_button(false, st))
                            .on_press(Message::RevealDownloadFolder(sel.id.clone())),
                            loc.tr("Tooltip_OpenFolder"),
                        ),
                        with_tooltip(
                            p,
                            button(icon(IconKind::Info, 12.0, p.accent_vivid))
                                .padding([4, 7])
                                .style(move |_, st| p.secondary_button(false, st))
                                .on_press(Message::OpenWindow(WindowKind::TaskDetails(
                                    sel.id.clone()
                                ))),
                            loc.tr("Tooltip_Details"),
                        ),
                        with_tooltip(
                            p,
                            button(icon(IconKind::Refresh, 12.0, p.text_primary))
                                .padding([4, 7])
                                .style(move |_, st| p.secondary_button(false, st))
                                .on_press(Message::OpenWindow(WindowKind::RefreshAddress(
                                    sel.id.clone()
                                ))),
                            loc.tr("Tooltip_RefreshUrl"),
                        ),
                        with_tooltip(
                            p,
                            button(icon(IconKind::Trash, 12.0, p.danger))
                                .padding([4, 7])
                                .style(move |_, st| p.secondary_button(false, st))
                                .on_press(Message::DeleteDownload(sel.id.clone(), false)),
                            loc.tr("Tooltip_Delete"),
                        ),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                    // Row 4: Link tải chi tiết + dark monospace blue URL box + primary Copy Link button
                    row![
                        text(loc.tr("Inspector_LabelUrl"))
                            .size(11.0)
                            .color(p.text_secondary),
                        container(
                            text(truncate_filename(&sel.url, 64))
                                .font(mono_font(Weight::Normal))
                                .size(11.0)
                                .color(Color::from_rgb8(0x60, 0xA5, 0xFA))
                        )
                        .padding([5, 9])
                        .width(Length::Fill)
                        .style(move |_| p.graph_container()),
                        button(
                            row![
                                icon(IconKind::Copy, 11.5, p.primary_button_fg()),
                                text(loc.tr("Inspector_CopyUrl"))
                                    .font(ui_semibold())
                                    .size(11.0),
                            ]
                            .spacing(5)
                            .align_y(Vertical::Center)
                        )
                        .padding([5, 11])
                        .style(move |_, st| p.primary_button(st))
                        .on_press(Message::CopyDownloadUrl(sel.id.clone())),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                ]
                .spacing(7),
            )
            .padding([10, 14])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| p.card_container())
            .into()
        } else {
            container(
                column![
                    icon(IconKind::Info, 18.0, p.text_muted),
                    text(loc.tr("Inspector_SelectFileHint"))
                        .size(FONT_SM)
                        .color(p.text_secondary),
                ]
                .spacing(6)
                .align_x(iced::Alignment::Center),
            )
            .padding(14)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .style(move |_| p.card_container())
            .into()
        };

        row![graph, detail_panel]
            .spacing(12)
            .height(Length::Fixed(152.0))
            .into()
    };

    let drawer_total_h = (198.0 * insp_ratio).max(1.0);
    let drawer_content = container(column![tab_strip, body].spacing(6))
        .padding(Padding {
            top: 2.0,
            right: 12.0,
            bottom: 10.0,
            left: 12.0,
        })
        .width(Length::Fill)
        .height(Length::Fixed(drawer_total_h))
        .clip(true);

    container(column![header_bar, drawer_content].spacing(0))
        .width(Length::Fill)
        .style(move |_| p.flat_panel(p.sidebar_bg))
        .into()
}

fn build_status_bar(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let cur_mode = app.settings.performance_mode;

    // Exact 5 signature colors & icons from V1 ModeSwitcherControl.xaml
    let modes = [
        (
            DownloadPerformanceMode::Eco,
            loc.tr("Perf_Eco"),
            IconKind::Leaf,
            Color::from_rgb8(0x0D, 0x94, 0x88),
        ),
        (
            DownloadPerformanceMode::Balance,
            loc.tr("Perf_Balance"),
            IconKind::Sliders,
            Color::from_rgb8(0x16, 0xA3, 0x4A),
        ),
        (
            DownloadPerformanceMode::Turbo,
            loc.tr("Perf_Turbo"),
            IconKind::Bolt,
            Color::from_rgb8(0x25, 0x63, 0xEB),
        ),
        (
            DownloadPerformanceMode::Heavy24x7,
            loc.tr("Perf_Heavy"),
            IconKind::Clock,
            Color::from_rgb8(0xD9, 0x77, 0x06),
        ),
        (
            DownloadPerformanceMode::Auto,
            loc.tr("Perf_Auto"),
            IconKind::Sparkle,
            Color::from_rgb8(0x7C, 0x3A, 0xED),
        ),
    ];

    // Continuous 60fps sliding pill highlight across all 5 equal-width mode slots
    const SLOT_W: f32 = 88.0;
    const SLOT_H: f32 = 26.0;
    const SLOT_GAP: f32 = 3.0;
    let slide_pos = app.mode_slide_pos.clamp(0.0, 4.0);
    let idx_lo = (slide_pos.floor() as usize).min(4);
    let idx_hi = (slide_pos.ceil() as usize).min(4);
    let frac = slide_pos - (idx_lo as f32);
    let pill_color = mix(modes[idx_lo].3, modes[idx_hi].3, frac);
    let pill_left = slide_pos * (SLOT_W + SLOT_GAP);
    let track_total_w = SLOT_W * 5.0 + SLOT_GAP * 4.0;
    let glow = app.mode_pulse_intensity();
    let cur_color = mode_signature_color(cur_mode);

    let sliding_pill_layer = container(
        container(horizontal_space())
            .width(Length::Fixed(SLOT_W))
            .height(Length::Fixed(SLOT_H))
            .style(move |_| container::Style {
                background: Some(Background::Color(pill_color)),
                text_color: None,
                border: Border {
                    color: with_alpha(Color::WHITE, 0.30),
                    width: 1.0,
                    radius: 10.0.into(),
                },
                shadow: Shadow::default(),
            }),
    )
    .padding(Padding {
        top: 0.0,
        right: 0.0,
        bottom: 0.0,
        left: pill_left,
    })
    .width(Length::Fixed(track_total_w))
    .height(Length::Fixed(SLOT_H));

    let mut switcher_row = row![]
        .spacing(SLOT_GAP)
        .align_y(Vertical::Center)
        .width(Length::Fixed(track_total_w))
        .height(Length::Fixed(SLOT_H));

    for (idx, (mode, label, kind, _fill)) in modes.into_iter().enumerate() {
        let proximity = (1.0 - (idx as f32 - slide_pos).abs()).clamp(0.0, 1.0);
        let fg = mix(p.text_secondary, Color::WHITE, proximity);
        switcher_row = switcher_row.push(
            button(
                container(
                    row![
                        icon(kind, 12.0, fg),
                        text(label)
                            .font(ui_semibold())
                            .size(11.5)
                            .color(fg)
                            .wrapping(iced::widget::text::Wrapping::None),
                    ]
                    .spacing(4)
                    .align_y(Vertical::Center),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill),
            )
            .width(Length::Fixed(SLOT_W))
            .height(Length::Fixed(SLOT_H))
            .padding(0)
            .style(move |_, st| {
                let hovered = matches!(st, button::Status::Hovered) && proximity < 0.5;
                button::Style {
                    background: if hovered {
                        Some(Background::Color(with_alpha(
                            p.text_primary,
                            if p.is_dark { 0.08 } else { 0.06 },
                        )))
                    } else {
                        None
                    },
                    text_color: fg,
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: 10.0.into(),
                    },
                    shadow: Shadow::default(),
                }
            })
            .on_press(Message::SetPerformanceMode(mode)),
        );
    }

    let switcher_capsule = container(stack![sliding_pill_layer, switcher_row])
        .padding(3)
        .style(move |_| {
            let mut st = p.segmented_track_container(13.0);
            if glow > 0.01 {
                st.border.color = mix(p.card_border, cur_color, 0.50 * glow);
            }
            st
        });

    container(
        row![
            text(loc.tr("Status_TotalSpeed"))
                .size(FONT_SM)
                .color(p.text_secondary),
            text(format_speed(app.aggregate_speed_bps))
                .font(ui_semibold())
                .size(FONT_SM)
                .color(p.text_primary),
            v_divider(p, 14.0),
            text(loc.tr("Status_TasksLabel"))
                .size(FONT_SM)
                .color(p.text_secondary),
            text(format!("{} / {}", app.active_count, app.downloads.len()))
                .font(ui_semibold())
                .size(FONT_SM)
                .color(p.text_primary),
            horizontal_space(),
            switcher_capsule,
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .padding([7, 14])
    .width(Length::Fill)
    .style(move |_| p.flat_panel(p.toolbar_bg))
    .into()
}
