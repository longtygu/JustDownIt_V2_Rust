use iced::alignment::Vertical;
use iced::font::Weight;
use iced::widget::{
    button, column, container, horizontal_space, image, pick_list, progress_bar, row, scrollable,
    slider, stack, text_input, Column, Row, Rule,
};
use iced::{window, Background, Border, Color, ContentFit, Element, Length, Padding, Shadow};
use jdi_core::media::updater::{ManagedToolId, ToolCompatibility, ToolTransferStage};
use jdi_core::models::{DownloadPerformanceMode, PostProcessActionType};
use jdi_core::updates::github_updater::UpdateTransferStage;

use crate::format::{format_bytes, format_size_pair, format_speed, format_uptime};
use crate::i18n::Language;
use crate::state::{
    DiagnosticsSubTab, JustDownItApp, LegalDocTab, Message, SettingsTab, ThemeCategoryFilter,
    WindowKind,
};
use crate::theme::{
    mix, mode_signature_color, mono_font, parse_hex, try_parse_hex, ui_bold, ui_medium, ui_regular,
    ui_semibold, ui_shaping, ui_text as text, with_alpha, AppearancePalette,
    AppearancePaletteBuilder, GlassMaterial, OsChromeStyle, BUILT_IN_PRESETS, FONT_MD,
    FONT_PRESETS, FONT_SM, FONT_SUBTITLE, FONT_XS,
};
use crate::widgets::brand::app_icon_handle;
use crate::widgets::icons::{icon, IconKind};
use crate::widgets::speed_graph::{telemetry_chart, waveform_progress_speed_graph, ChartStyle};
use crate::widgets::titlebar::themed_titlebar;
use crate::widgets::toggle::{
    help_badge, themed_radio_row, themed_toggle, themed_toggle_help, themed_toggle_label,
};

fn card_heading<'a>(
    p: AppearancePalette,
    kind: IconKind,
    title: impl Into<String>,
) -> Element<'a, Message> {
    row![
        icon(kind, 16.0, p.accent_vivid),
        text(title.into())
            .font(ui_semibold())
            .size(FONT_SUBTITLE)
            .color(p.text_primary),
    ]
    .spacing(8)
    .align_y(Vertical::Center)
    .into()
}

fn h_divider<'a>(p: AppearancePalette) -> Element<'a, Message> {
    Rule::horizontal(1).style(move |_| p.divider_rule()).into()
}

pub fn view(app: &JustDownItApp, window_id: window::Id) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    let titlebar = themed_titlebar(
        &p,
        loc.tr("Settings_Title").to_string(),
        true,
        true,
        None,
        Message::DragWindow(window_id),
        Message::MinimizeWindow(window_id),
        Message::MaximizeWindow(window_id),
        Message::WindowCloseRequested(window_id),
    );

    let tabs = [
        (
            SettingsTab::General,
            IconKind::Sliders,
            loc.tr("Settings_Tab_General"),
        ),
        (
            SettingsTab::Appearance,
            IconKind::Palette,
            loc.tr("Settings_Tab_Appearance"),
        ),
        (
            SettingsTab::Downloads,
            IconKind::Download,
            loc.tr("Settings_Tab_Downloads"),
        ),
        (
            SettingsTab::PostProcessing,
            IconKind::Sparkle,
            loc.tr("Settings_Tab_PostProcessing"),
        ),
        (
            SettingsTab::Integrations,
            IconKind::Plug,
            loc.tr("Settings_Tab_Integrations"),
        ),
        (
            SettingsTab::Updates,
            IconKind::Refresh,
            loc.tr("Settings_Tab_Updates"),
        ),
        (
            SettingsTab::Diagnostics,
            IconKind::Terminal,
            loc.tr("Settings_Tab_Diagnostics"),
        ),
        (
            SettingsTab::About,
            IconKind::Info,
            loc.tr("Settings_Tab_About"),
        ),
    ];

    let mut nav_col = Column::new().spacing(3);
    let nav_pad_x = p.tab_padding_x.clamp(8.0, 22.0);
    for (tab, kind, label) in tabs {
        let active = app.settings_tab == tab;
        let on_solid = active && p.sidebar_selected_uses_solid_accent();
        nav_col = nav_col.push(
            button(
                row![
                    icon(
                        kind,
                        14.5,
                        if on_solid {
                            Color::WHITE
                        } else if active {
                            p.accent_vivid
                        } else {
                            p.text_secondary
                        }
                    ),
                    text(label)
                        .font(if active { ui_semibold() } else { ui_medium() })
                        .size(p.sz(FONT_MD)),
                ]
                .spacing(10)
                .align_y(Vertical::Center),
            )
            .width(Length::Fill)
            .padding(Padding {
                top: 9.0,
                right: nav_pad_x,
                bottom: 9.0,
                left: nav_pad_x,
            })
            .style(move |_, st| p.sidebar_item_button(active, st))
            .on_press(Message::SetSettingsTab(tab)),
        );
    }

    let left_rail = container(nav_col)
        .width(Length::Fixed(p.settings_nav_width))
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

    let right_pane: Element<'_, Message> = scrollable(
        container(
            container(content)
                .width(Length::Fill)
                .max_width(p.card_max_width),
        )
        .width(Length::Fill)
        .padding(Padding {
            top: 2.0,
            right: 8.0,
            bottom: 12.0,
            left: 6.0,
        }),
    )
    .id(scrollable::Id::new("jdi_settings_content"))
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_, st| p.scrollable_style(st))
    .into();

    let main_area = row![left_rail, right_pane]
        .spacing(14)
        .padding(16)
        .height(Length::Fill);

    let footer = container(
        row![
            text(loc.tr("Settings_Footer"))
                .size(11.5)
                .color(p.text_muted),
            horizontal_space(),
            button(
                text(loc.tr("Settings_Cancel"))
                    .font(ui_medium())
                    .size(FONT_MD)
            )
            .padding([8, 18])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::WindowCloseRequested(window_id)),
            button(
                text(loc.tr("Settings_Save"))
                    .font(ui_semibold())
                    .size(FONT_MD)
            )
            .padding([8, 20])
            .style(move |_, st| p.primary_button(st))
            .on_press(Message::SettingsSave),
        ]
        .spacing(10)
        .align_y(Vertical::Center),
    )
    .padding([10, 16])
    .width(Length::Fill)
    .style(move |_| p.flat_panel(p.toolbar_bg));

    container(column![
        titlebar,
        h_divider(p),
        main_area,
        h_divider(p),
        footer,
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| p.surface_container())
    .into()
}

fn tab_general(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;
    let loc = &app.loc;

    let behavior_card = container(
        column![
            card_heading(p, IconKind::Sliders, loc.tr("Settings_General_Title")),
            h_divider(p),
            themed_toggle_help(
                p,
                loc.tr("Settings_General_MiniWidget"),
                Some(loc.tr("Help_MiniWidget")),
                s.enable_mini_widget,
                Message::SettingsToggleMiniWidget,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_General_DropZone"),
                Some(loc.tr("Help_DropZone")),
                s.enable_drop_zone,
                Message::SettingsToggleDropZone,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_General_PromptBrowser"),
                Some(loc.tr("Help_PromptBrowser")),
                s.prompt_on_browser_download,
                Message::SettingsTogglePromptBrowser,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_General_Clipboard"),
                Some(loc.tr("Help_Clipboard")),
                s.enable_clipboard_monitor,
                Message::SettingsToggleClipboard,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_General_Toasts"),
                Some(loc.tr("Help_Toasts")),
                s.enable_toast_notifications,
                Message::SettingsToggleToasts,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_General_MinimizeTray"),
                Some(loc.tr("Help_MinimizeTray")),
                s.minimize_to_tray_on_close,
                Message::SettingsToggleMinimizeTray,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_General_Autostart"),
                Some(loc.tr("Help_Autostart")),
                s.start_with_windows,
                Message::SettingsToggleAutostart,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_General_AutoUpdate"),
                Some(loc.tr("Help_AutoUpdate")),
                s.auto_check_for_updates,
                Message::SettingsToggleAutoUpdates,
            ),
        ]
        .spacing(12),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let anim_card = container(
        column![
            card_heading(p, IconKind::Sparkle, loc.tr("Settings_General_AnimTitle")),
            h_divider(p),
            themed_toggle_label(
                p,
                loc.tr("Settings_General_Animations"),
                s.enable_animations,
                Message::SettingsToggleAnimations,
            ),
            row![
                text(loc.tr("Settings_General_ModeToastDuration"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_secondary),
                horizontal_space(),
                button(text("1.0s").font(ui_semibold()).size(11.0))
                    .padding([5, 9])
                    .style(move |_, st| p.secondary_button(s.mode_toast_duration_ms == 1000, st))
                    .on_press(Message::SettingsModeToastPreset(1000)),
                button(text("2.0s").font(ui_semibold()).size(11.0))
                    .padding([5, 9])
                    .style(move |_, st| p.secondary_button(s.mode_toast_duration_ms == 2000, st))
                    .on_press(Message::SettingsModeToastPreset(2000)),
                button(text("3.0s").font(ui_semibold()).size(11.0))
                    .padding([5, 9])
                    .style(move |_, st| p.secondary_button(s.mode_toast_duration_ms == 3000, st))
                    .on_press(Message::SettingsModeToastPreset(3000)),
                button(text("5.0s").font(ui_semibold()).size(11.0))
                    .padding([5, 9])
                    .style(move |_, st| p.secondary_button(s.mode_toast_duration_ms == 5000, st))
                    .on_press(Message::SettingsModeToastPreset(5000)),
                text_input("2.2", &app.draft_mode_toast_secs_text)
                    .on_input(Message::SettingsModeToastDurationChanged)
                    .width(Length::Fixed(64.0))
                    .padding([5, 8])
                    .size(FONT_SM)
                    .font(mono_font(Weight::Normal))
                    .style(move |_, st| p.text_input_style(st)),
                text("s").size(FONT_SM).color(p.text_muted),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        ]
        .spacing(12),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![behavior_card, anim_card].spacing(14).into()
}

fn tab_appearance(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;
    let loc = &app.loc;

    let lang_card = container(
        row![
            column![
                card_heading(p, IconKind::Info, loc.tr("Settings_Lang_Title")),
                text(loc.tr("Settings_Lang_Subtitle"))
                    .size(FONT_SM)
                    .color(p.text_secondary),
            ]
            .spacing(4),
            horizontal_space(),
            pick_list(
                Language::ALL,
                Some(Language::from_code(&s.language)),
                Message::SettingsSelectLanguage
            )
            .font(ui_regular())
            .text_shaping(iced::widget::text::Shaping::Advanced)
            .padding([7, 12])
            .text_size(FONT_MD)
            .width(Length::Fixed(250.0))
            .style(move |_, st| p.pick_list_style(st))
            .menu_style(move |_| p.pick_list_menu_style()),
        ]
        .align_y(Vertical::Center),
    )
    .padding([12, 16])
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let renderer_card = container(
        row![
            text(loc.tr("Settings_Renderer_Title"))
                .font(ui_semibold())
                .size(13.0)
                .color(p.text_primary),
            horizontal_space(),
            themed_toggle_label(
                p,
                loc.tr("Settings_Renderer_Gpu"),
                s.enable_gpu_acceleration,
                Message::SettingsToggleGpu,
            ),
        ]
        .spacing(12)
        .align_y(Vertical::Center),
    )
    .padding([11, 16])
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let filtered = app.filtered_presets();
    let active_preset = AppearancePaletteBuilder::resolve_preset(Some(&s.theme_preset));
    // Reuse the live-synced palette directly instead of rebuilding AppearancePaletteBuilder every frame.
    let preview_palette = p;

    // Preset List with authentic 3-color Swatches (TitleBar, Accent, Progress) per preset
    let mut preset_list = Column::new().spacing(3).padding([3, 4]);
    for preset in filtered {
        let selected = preset.id.eq_ignore_ascii_case(&s.theme_preset);
        let sw_title = parse_hex(if p.is_dark {
            preset.dark_title_bar_start_hex
        } else {
            preset.light_title_bar_start_hex
        });
        let sw_accent = parse_hex(preset.accent_hex);
        let sw_prog = parse_hex(preset.progress_hex);
        let on_solid = selected && p.sidebar_selected_uses_solid_accent();
        let label_color = if on_solid || (selected && p.is_dark) {
            Color::WHITE
        } else {
            p.text_primary
        };
        let badge_col = if on_solid {
            Color::WHITE
        } else if selected {
            p.accent_vivid
        } else {
            p.text_muted
        };

        preset_list = preset_list.push(
            button(
                row![
                    container(horizontal_space())
                        .width(Length::Fixed(10.0))
                        .height(Length::Fixed(10.0))
                        .style(move |_| p.swatch_container(sw_title)),
                    container(horizontal_space())
                        .width(Length::Fixed(10.0))
                        .height(Length::Fixed(10.0))
                        .style(move |_| p.swatch_container(sw_accent)),
                    container(horizontal_space())
                        .width(Length::Fixed(10.0))
                        .height(Length::Fixed(10.0))
                        .style(move |_| p.swatch_container(sw_prog)),
                    text(preset.picker_label())
                        .font(if selected { ui_semibold() } else { ui_medium() })
                        .size(FONT_SM)
                        .color(label_color),
                    horizontal_space(),
                    container(
                        text(preset.recommended_mode)
                            .font(ui_semibold())
                            .size(9.5)
                            .color(badge_col)
                    )
                    .padding([1, 6])
                    .style(move |_| p.count_badge_container(selected)),
                ]
                .spacing(5)
                .align_y(Vertical::Center),
            )
            .width(Length::Fill)
            .padding([7, 8])
            .style(move |_, st| p.sidebar_item_button(selected, st))
            .on_press(Message::SettingsSelectThemePreset(preset.id.to_string())),
        );
    }

    let preset_panel = container(
        scrollable(preset_list)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_, st| p.scrollable_style(st)),
    )
    .padding(6)
    .width(Length::FillPortion(5))
    .height(Length::Fill)
    .style(move |_| p.inner_card_container());

    // Side-by-Side Miniature OS Window Live Preview (authentic per-OS chrome & titlebar)
    let p_chrome = preview_palette.chrome_style;
    let is_mac_preview = p_chrome.is_left_traffic_lights();
    let is_graphite_preview = p_chrome == OsChromeStyle::MacOsGraphite;
    let mini_caption: Element<'_, Message> = if is_mac_preview {
        let (c1, c2, c3) = if is_graphite_preview {
            (
                Color::from_rgb8(0x8E, 0x8E, 0x93),
                Color::from_rgb8(0x8E, 0x8E, 0x93),
                Color::from_rgb8(0x8E, 0x8E, 0x93),
            )
        } else {
            (
                Color::from_rgb8(0xFF, 0x5F, 0x56),
                Color::from_rgb8(0xFF, 0xBD, 0x2E),
                Color::from_rgb8(0x27, 0xC9, 0x3F),
            )
        };
        row![
            container(horizontal_space())
                .width(Length::Fixed(9.0))
                .height(Length::Fixed(9.0))
                .style(move |_| preview_palette.status_dot_container(c1)),
            container(horizontal_space())
                .width(Length::Fixed(9.0))
                .height(Length::Fixed(9.0))
                .style(move |_| preview_palette.status_dot_container(c2)),
            container(horizontal_space())
                .width(Length::Fixed(9.0))
                .height(Length::Fixed(9.0))
                .style(move |_| preview_palette.status_dot_container(c3)),
        ]
        .spacing(5)
        .align_y(Vertical::Center)
        .into()
    } else if matches!(
        p_chrome,
        OsChromeStyle::WinXP | OsChromeStyle::WinXPOlive | OsChromeStyle::WinXPRoyale
    ) {
        row![
            container(icon(IconKind::Minimize, 7.5, Color::WHITE))
                .padding([2, 4])
                .style(move |_| container::Style {
                    background: Some(Background::Color(preview_palette.accent)),
                    border: Border {
                        color: Color::WHITE,
                        width: 1.0,
                        radius: 2.0.into(),
                    },
                    ..Default::default()
                }),
            container(icon(IconKind::Close, 7.5, Color::WHITE))
                .padding([2, 4])
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0xE0, 0x4A, 0x2E))),
                    border: Border {
                        color: Color::WHITE,
                        width: 1.0,
                        radius: 2.0.into(),
                    },
                    ..Default::default()
                }),
        ]
        .spacing(3)
        .align_y(Vertical::Center)
        .into()
    } else if p_chrome == OsChromeStyle::Win98Classic {
        row![
            container(icon(IconKind::Minimize, 7.0, Color::BLACK))
                .padding([2, 4])
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0xD4, 0xD0, 0xC8))),
                    border: Border {
                        color: Color::from_rgb8(0x40, 0x40, 0x40),
                        width: 1.0,
                        radius: 0.0.into(),
                    },
                    ..Default::default()
                }),
            container(icon(IconKind::Close, 7.0, Color::BLACK))
                .padding([2, 4])
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0xD4, 0xD0, 0xC8))),
                    border: Border {
                        color: Color::from_rgb8(0x40, 0x40, 0x40),
                        width: 1.0,
                        radius: 0.0.into(),
                    },
                    ..Default::default()
                }),
        ]
        .spacing(2)
        .align_y(Vertical::Center)
        .into()
    } else if p_chrome == OsChromeStyle::UbuntuYaru {
        row![
            icon(IconKind::Minimize, 8.0, preview_palette.title_bar_text),
            container(icon(IconKind::Close, 7.5, Color::WHITE))
                .padding(3)
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0xE9, 0x54, 0x20))),
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: 999.0.into(),
                    },
                    ..Default::default()
                }),
        ]
        .spacing(5)
        .align_y(Vertical::Center)
        .into()
    } else if p_chrome == OsChromeStyle::BraunTactile {
        let key_bg = if preview_palette.is_dark {
            Color::from_rgb8(0x2A, 0x2D, 0x35)
        } else {
            Color::from_rgb8(0xF1, 0xF2, 0xF4)
        };
        let key_border = if preview_palette.is_dark {
            Color::from_rgb8(0x3B, 0x3F, 0x49)
        } else {
            Color::from_rgb8(0xB0, 0xB3, 0xBA)
        };
        row![
            container(horizontal_space())
                .width(Length::Fixed(7.0))
                .height(Length::Fixed(7.0))
                .style(move |_| preview_palette.status_dot_container(preview_palette.accent)),
            container(icon(
                IconKind::Minimize,
                7.0,
                preview_palette.title_bar_text
            ))
            .padding([2, 4])
            .style(move |_| container::Style {
                background: Some(Background::Color(key_bg)),
                border: Border {
                    color: key_border,
                    width: 1.0,
                    radius: 3.0.into(),
                },
                ..Default::default()
            }),
            container(icon(IconKind::Close, 7.0, Color::WHITE))
                .padding([2, 4])
                .style(move |_| container::Style {
                    background: Some(Background::Color(preview_palette.accent)),
                    border: Border {
                        color: key_border,
                        width: 1.0,
                        radius: 3.0.into(),
                    },
                    ..Default::default()
                }),
        ]
        .spacing(4)
        .align_y(Vertical::Center)
        .into()
    } else if p_chrome == OsChromeStyle::Win7Aero {
        row![
            icon(IconKind::Minimize, 8.0, preview_palette.title_bar_text),
            icon(IconKind::Maximize, 8.0, preview_palette.title_bar_text),
            container(icon(IconKind::Close, 7.5, Color::WHITE))
                .padding([2, 8])
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0xC9, 0x48, 0x3D))),
                    border: Border {
                        color: with_alpha(Color::WHITE, 0.7),
                        width: 1.0,
                        radius: 3.0.into(),
                    },
                    ..Default::default()
                }),
        ]
        .spacing(4)
        .align_y(Vertical::Center)
        .into()
    } else {
        row![
            icon(IconKind::Minimize, 8.5, preview_palette.title_bar_text),
            icon(IconKind::Maximize, 8.5, preview_palette.title_bar_text),
            icon(IconKind::Close, 8.5, preview_palette.title_bar_text),
        ]
        .spacing(8)
        .align_y(Vertical::Center)
        .into()
    };

    let mini_bar_body = container(
        if is_mac_preview || p_chrome == OsChromeStyle::GnomeAdwaita {
            if is_mac_preview {
                row![
                    mini_caption,
                    horizontal_space(),
                    text("JustDownIt V2")
                        .font(ui_semibold())
                        .size(10.5)
                        .color(preview_palette.title_bar_text),
                    horizontal_space(),
                ]
                .align_y(Vertical::Center)
            } else {
                row![
                    horizontal_space(),
                    text("JustDownIt V2")
                        .font(ui_semibold())
                        .size(10.5)
                        .color(preview_palette.title_bar_text),
                    horizontal_space(),
                    mini_caption,
                ]
                .align_y(Vertical::Center)
            }
        } else {
            row![
                image::Image::new(app_icon_handle())
                    .width(Length::Fixed(12.0))
                    .height(Length::Fixed(12.0))
                    .content_fit(ContentFit::Contain),
                text("JustDownIt V2")
                    .font(ui_semibold())
                    .size(10.5)
                    .color(preview_palette.title_bar_text),
                horizontal_space(),
                mini_caption,
            ]
            .spacing(6)
            .align_y(Vertical::Center)
        },
    )
    .padding([5, 10])
    .width(Length::Fill)
    .style(move |_| {
        let g = iced::gradient::Linear::new(iced::Radians(std::f32::consts::FRAC_PI_2))
            .add_stop(0.0, preview_palette.title_bar_start)
            .add_stop(1.0, preview_palette.title_bar_end);
        container::Style {
            background: Some(Background::Gradient(iced::Gradient::Linear(g))),
            text_color: Some(preview_palette.title_bar_text),
            border: Border::default(),
            shadow: Shadow::default(),
        }
    });

    let mini_titlebar: Element<'_, Message> = if p_chrome == OsChromeStyle::KdeBreeze {
        column![
            mini_bar_body,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(2.0))
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0x3D, 0xAE, 0xE9))),
                    ..Default::default()
                }),
        ]
        .into()
    } else if p_chrome == OsChromeStyle::KaliXfce {
        column![
            mini_bar_body,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(2.0))
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0x00, 0xC2, 0xFF))),
                    ..Default::default()
                }),
        ]
        .into()
    } else if p_chrome == OsChromeStyle::CyanOutline {
        column![
            mini_bar_body,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(2.0))
                .style(|_| {
                    let g = iced::gradient::Linear::new(iced::Radians(std::f32::consts::FRAC_PI_2))
                        .add_stop(0.0, Color::from_rgb8(0x0E, 0x95, 0xD2))
                        .add_stop(1.0, Color::from_rgb8(0x8B, 0x5C, 0xF6));
                    container::Style {
                        background: Some(Background::Gradient(iced::Gradient::Linear(g))),
                        ..Default::default()
                    }
                }),
        ]
        .into()
    } else if p_chrome == OsChromeStyle::PlumSunset {
        let seam = if preview_palette.is_dark {
            with_alpha(Color::from_rgb8(0xC7, 0x92, 0xEA), 0.45)
        } else {
            Color::from_rgb8(0xDB, 0xC4, 0xE6)
        };
        column![
            mini_bar_body,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(seam)),
                    ..Default::default()
                }),
        ]
        .into()
    } else if p_chrome == OsChromeStyle::ObsidianCobalt {
        let seam = if preview_palette.is_dark {
            Color::from_rgb8(0x23, 0x26, 0x31)
        } else {
            Color::from_rgb8(0xDC, 0xE1, 0xEB)
        };
        column![
            mini_bar_body,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(seam)),
                    ..Default::default()
                }),
        ]
        .into()
    } else {
        mini_bar_body.into()
    };

    let mini_toolbar = container(
        row![
            container(
                text("+ URL")
                    .font(ui_semibold())
                    .size(9.5)
                    .color(preview_palette.primary_button_fg())
            )
            .padding([2, 7])
            .style(move |_| container::Style {
                background: Some(Background::Color(preview_palette.accent)),
                text_color: Some(preview_palette.primary_button_fg()),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: preview_palette.button_radius.min(6.0).into(),
                },
                shadow: Shadow::default(),
            }),
            container(icon(IconKind::Play, 8.0, Color::WHITE))
                .padding([3, 6])
                .style(move |_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0x16, 0xA3, 0x4A))),
                    text_color: None,
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: preview_palette.button_radius.min(5.0).into(),
                    },
                    shadow: Shadow::default(),
                }),
            container(icon(IconKind::Pause, 8.0, Color::WHITE))
                .padding([3, 6])
                .style(move |_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0xEA, 0x58, 0x0C))),
                    text_color: None,
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: preview_palette.button_radius.min(5.0).into(),
                    },
                    shadow: Shadow::default(),
                }),
            container(
                text(loc.tr("Toolbar_SearchPlaceholder"))
                    .size(9.0)
                    .color(preview_palette.text_muted)
            )
            .padding([2, 7])
            .width(Length::Fill)
            .style(move |_| preview_palette.inner_card_container()),
        ]
        .spacing(5)
        .align_y(Vertical::Center),
    )
    .padding([5, 8])
    .width(Length::Fill)
    .style(move |_| preview_palette.flat_panel(preview_palette.toolbar_bg));

    let mini_sidebar = container(
        column![
            container(
                text(format!("{} (2)", loc.tr("Filter_All")))
                    .font(ui_semibold())
                    .size(9.5)
                    .color(if preview_palette.is_dark {
                        Color::WHITE
                    } else {
                        preview_palette.accent
                    })
            )
            .padding([3, 6])
            .width(Length::Fill)
            .style(move |_| preview_palette.count_badge_container(true)),
            text(format!("{} (1)", loc.tr("Filter_Active")))
                .size(9.0)
                .color(preview_palette.text_secondary),
            text(format!("{} (1)", loc.tr("Filter_Completed")))
                .size(9.0)
                .color(preview_palette.text_secondary),
            text(format!("{} (0)", loc.tr("Sidebar_Torrent")))
                .size(9.0)
                .color(preview_palette.text_muted),
        ]
        .spacing(5),
    )
    .padding(7)
    .width(Length::Fixed(78.0))
    .height(Length::Fill)
    .style(move |_| preview_palette.flat_panel(preview_palette.sidebar_bg));

    let mini_content = container(
        column![
            container(
                column![
                    row![
                        text("ubuntu-24.04-desktop.iso")
                            .font(ui_semibold())
                            .size(10.0)
                            .color(preview_palette.text_primary),
                        horizontal_space(),
                        text("72.4%")
                            .font(ui_bold())
                            .size(9.5)
                            .color(preview_palette.accent_vivid),
                    ],
                    progress_bar(0.0..=100.0, 72.4)
                        .height(Length::Fixed(7.0))
                        .style(move |_| preview_palette.progress_bar_style()),
                ]
                .spacing(5)
            )
            .padding([7, 8])
            .width(Length::Fill)
            .style(move |_| preview_palette.card_container()),
            container(
                row![
                    text("rust-1.85-x86_64.tar.gz")
                        .font(ui_medium())
                        .size(9.5)
                        .color(preview_palette.text_secondary),
                    horizontal_space(),
                    container(horizontal_space())
                        .width(Length::Fixed(6.0))
                        .height(Length::Fixed(6.0))
                        .style(
                            move |_| preview_palette.status_dot_container(preview_palette.success)
                        ),
                    text(loc.tr("Status_Completed"))
                        .font(ui_semibold())
                        .size(9.0)
                        .color(preview_palette.text_primary),
                ]
                .spacing(5)
                .align_y(Vertical::Center)
            )
            .padding([6, 8])
            .width(Length::Fill)
            .style(move |_| preview_palette.inner_card_container()),
        ]
        .spacing(6),
    )
    .padding(8)
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| preview_palette.flat_panel(preview_palette.window_surface));

    let mini_window_frame = container(column![
        mini_titlebar,
        Rule::horizontal(1).style(move |_| preview_palette.divider_rule()),
        mini_toolbar,
        Rule::horizontal(1).style(move |_| preview_palette.divider_rule()),
        row![
            mini_sidebar,
            Rule::vertical(1).style(move |_| preview_palette.divider_rule()),
            mini_content,
        ]
        .height(Length::Fill),
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| container::Style {
        background: Some(Background::Color(preview_palette.window_surface)),
        text_color: Some(preview_palette.text_primary),
        border: Border {
            color: preview_palette.card_border,
            width: 1.0,
            radius: preview_palette.card_radius.min(10.0).into(),
        },
        shadow: Shadow::default(),
    });

    let preview_box = container(
        column![
            row![
                text(loc.tr("Settings_Studio_Preview"))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.text_primary),
                horizontal_space(),
                container(
                    text(active_preset.chrome_style.chrome_badge_label())
                        .font(ui_semibold())
                        .size(10.0)
                        .color(p.accent_vivid)
                )
                .padding([2, 8])
                .style(move |_| p.count_badge_container(true)),
            ]
            .align_y(Vertical::Center),
            mini_window_frame,
            text(active_preset.description)
                .size(11.0)
                .color(p.text_secondary),
        ]
        .spacing(8),
    )
    .padding(12)
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| p.inner_card_container());

    let is_light = s.theme.eq_ignore_ascii_case("Light");
    let mode_capsule = container(
        row![
            button(
                text(loc.tr("Settings_Studio_Dark"))
                    .font(ui_semibold())
                    .size(11.5)
            )
            .padding([4, 12])
            .style(move |_, st| p.segmented_pill_button(!is_light, p.accent, 6.0, st))
            .on_press(Message::SettingsSetThemeMode("Dark".into())),
            button(
                text(loc.tr("Settings_Studio_Light"))
                    .font(ui_semibold())
                    .size(11.5)
            )
            .padding([4, 12])
            .style(move |_, st| p.segmented_pill_button(is_light, p.accent, 6.0, st))
            .on_press(Message::SettingsSetThemeMode("Light".into())),
        ]
        .spacing(2),
    )
    .padding(2)
    .style(move |_| p.segmented_track_container(8.0));

    let cur_accent_color = preview_palette.accent;
    let mode_controls = container(
        row![
            text(loc.tr("Settings_Studio_Mode"))
                .font(ui_medium())
                .size(FONT_SM)
                .color(p.text_secondary),
            mode_capsule,
            horizontal_space(),
            text(loc.tr("Settings_Studio_Accent"))
                .font(ui_medium())
                .size(11.5)
                .color(p.text_secondary),
            container(horizontal_space())
                .width(Length::Fixed(22.0))
                .height(Length::Fixed(22.0))
                .style(move |_| p.swatch_container(cur_accent_color)),
            text_input("#2563EB", &s.accent_color_hex)
                .on_input(Message::SettingsAccentChanged)
                .width(Length::Fixed(88.0))
                .padding([5, 8])
                .size(11.5)
                .font(mono_font(Weight::Normal))
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(7)
        .align_y(Vertical::Center),
    )
    .padding([8, 12])
    .width(Length::Fill)
    .style(move |_| p.inner_card_container());

    let right_preview_col = column![preview_box, mode_controls]
        .spacing(8)
        .width(Length::FillPortion(5))
        .height(Length::Fill);

    let total_presets = BUILT_IN_PRESETS.len();
    let os_presets = BUILT_IN_PRESETS
        .iter()
        .filter(|pr| pr.category == "OS Skin")
        .count();
    let style_presets = BUILT_IN_PRESETS
        .iter()
        .filter(|pr| pr.category == "Style")
        .count();

    let filter_capsule = container(
        row![
            button(
                text(format!(
                    "{} ({})",
                    loc.tr("Settings_Studio_FilterAll"),
                    total_presets
                ))
                .font(ui_semibold())
                .size(11.5)
            )
            .padding([4, 11])
            .style(move |_, st| {
                p.segmented_pill_button(
                    app.theme_category_filter == ThemeCategoryFilter::All,
                    p.accent,
                    6.0,
                    st,
                )
            })
            .on_press(Message::SetThemeCategoryFilter(ThemeCategoryFilter::All)),
            button(
                text(format!(
                    "{} ({})",
                    loc.tr("Settings_Studio_FilterOs"),
                    os_presets
                ))
                .font(ui_semibold())
                .size(11.5)
            )
            .padding([4, 11])
            .style(move |_, st| {
                p.segmented_pill_button(
                    app.theme_category_filter == ThemeCategoryFilter::OsSkin,
                    p.accent,
                    6.0,
                    st,
                )
            })
            .on_press(Message::SetThemeCategoryFilter(ThemeCategoryFilter::OsSkin)),
            button(
                text(format!(
                    "{} ({})",
                    loc.tr("Settings_Studio_FilterStyles"),
                    style_presets
                ))
                .font(ui_semibold())
                .size(11.5)
            )
            .padding([4, 11])
            .style(move |_, st| {
                p.segmented_pill_button(
                    app.theme_category_filter == ThemeCategoryFilter::Style,
                    p.accent,
                    6.0,
                    st,
                )
            })
            .on_press(Message::SetThemeCategoryFilter(ThemeCategoryFilter::Style)),
        ]
        .spacing(2),
    )
    .padding(2)
    .style(move |_| p.segmented_track_container(8.0));

    let studio_card = container(
        column![
            row![
                card_heading(
                    p,
                    IconKind::Palette,
                    format!(
                        "{} ({})",
                        loc.tr("Settings_Studio_Title"),
                        BUILT_IN_PRESETS.len()
                    )
                ),
                horizontal_space(),
                button(
                    text(loc.tr("Settings_Studio_Import"))
                        .font(ui_medium())
                        .size(11.5)
                )
                .padding([5, 11])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsImportTheme),
                button(
                    text(loc.tr("Settings_Studio_Export"))
                        .font(ui_medium())
                        .size(11.5)
                )
                .padding([5, 11])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsExportTheme),
                button(text(loc.tr("Settings_Reset")).font(ui_medium()).size(11.5))
                    .padding([5, 11])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsResetAppearance),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            filter_capsule,
            row![preset_panel, right_preview_col]
                .spacing(12)
                .height(Length::Fixed(272.0)),
        ]
        .spacing(10),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // 2. Typography & Global Font Studio Card (Arial default + live switch)
    let font_presets_vec: Vec<String> = FONT_PRESETS.iter().map(|f| (*f).to_string()).collect();
    let selected_font_preset = FONT_PRESETS
        .iter()
        .find(|f| f.eq_ignore_ascii_case(&s.font_family_name))
        .map(|f| (*f).to_string());
    let base_font_val = (s.base_font_size as f32).clamp(11.0, 18.0);
    let typography_card = container(
        column![
            card_heading(p, IconKind::Tag, loc.tr("Appearance_Font_Title")),
            h_divider(p),
            row![
                text(loc.tr("Appearance_Font_Preset"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary)
                    .width(Length::Fixed(140.0)),
                pick_list(
                    font_presets_vec,
                    selected_font_preset,
                    Message::SettingsSelectFont
                )
                .font(ui_regular())
                .text_shaping(ui_shaping())
                .placeholder("Noto Sans")
                .padding([6, 10])
                .text_size(FONT_SM)
                .width(Length::Fixed(190.0))
                .style(move |_, st| p.pick_list_style(st))
                .menu_style(move |_| p.pick_list_menu_style()),
                text_input(loc.tr("Appearance_Font_Custom"), &s.font_family_name)
                    .font(ui_regular())
                    .on_input(Message::SettingsCustomFontChanged)
                    .padding([6, 10])
                    .size(FONT_SM)
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            row![
                text(loc.tr("Appearance_Font_Size"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary)
                    .width(Length::Fixed(140.0)),
                slider(
                    11.0..=18.0,
                    base_font_val,
                    Message::SettingsBaseFontSizeChanged
                )
                .step(0.5_f32)
                .width(Length::Fill),
                text(format!("{base_font_val:.1} px"))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.accent_vivid)
                    .width(Length::Fixed(58.0)),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            container(
                text(loc.tr("Appearance_Font_Preview"))
                    .font(ui_regular())
                    .size(base_font_val)
                    .color(p.text_primary)
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(move |_| p.inner_card_container()),
        ]
        .spacing(10),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // 3. Cards, Tabs & Layout Dimensions Studio
    let sidebar_w_val = (s.sidebar_width as f32).clamp(180.0, 340.0);
    let nav_w_val = (s.settings_nav_width as f32).clamp(170.0, 320.0);
    let card_max_val = (s.card_max_width as f32).clamp(640.0, 1600.0);
    let tab_px_val = (s.tab_padding_x as f32).clamp(6.0, 28.0);
    let card_pad_val = (s.card_padding as f32).clamp(8.0, 24.0);
    let card_rad_val = (s.card_corner_radius as f32).clamp(0.0, 22.0);
    let btn_rad_val = (s.button_corner_radius as f32).clamp(0.0, 18.0);

    let dim_row = |label: String,
                   val: f32,
                   range: std::ops::RangeInclusive<f32>,
                   step: f32,
                   unit: &'static str,
                   msg: fn(f32) -> Message|
     -> Element<'_, Message> {
        row![
            text(label)
                .font(ui_medium())
                .size(p.sz(FONT_SM))
                .color(p.text_secondary)
                .width(Length::Fixed(205.0)),
            slider(range, val, msg).step(step).width(Length::Fill),
            text(format!("{val:.0} {unit}"))
                .font(ui_semibold())
                .size(FONT_SM)
                .color(p.accent_vivid)
                .width(Length::Fixed(58.0)),
        ]
        .spacing(10)
        .align_y(Vertical::Center)
        .into()
    };

    let layout_card = container(
        column![
            card_heading(p, IconKind::Sliders, loc.tr("Appearance_Layout_Title")),
            h_divider(p),
            dim_row(
                loc.tr("Appearance_Layout_SidebarW").to_string(),
                sidebar_w_val,
                180.0..=340.0,
                4.0,
                "px",
                Message::SettingsSidebarWidthChanged
            ),
            dim_row(
                loc.tr("Appearance_Layout_SettingsNavW").to_string(),
                nav_w_val,
                170.0..=320.0,
                4.0,
                "px",
                Message::SettingsNavWidthChanged
            ),
            dim_row(
                loc.tr("Appearance_Layout_CardMaxW").to_string(),
                card_max_val,
                640.0..=1600.0,
                20.0,
                "px",
                Message::SettingsCardMaxWidthChanged
            ),
            dim_row(
                loc.tr("Appearance_Layout_TabPadX").to_string(),
                tab_px_val,
                6.0..=28.0,
                1.0,
                "px",
                Message::SettingsTabPaddingChanged
            ),
            dim_row(
                loc.tr("Appearance_Layout_CardPad").to_string(),
                card_pad_val,
                8.0..=24.0,
                1.0,
                "px",
                Message::SettingsCardPaddingChanged
            ),
            dim_row(
                loc.tr("Appearance_Layout_CardRadius").to_string(),
                card_rad_val,
                0.0..=22.0,
                1.0,
                "px",
                Message::SettingsCardRadiusChanged
            ),
            dim_row(
                loc.tr("Appearance_Layout_BtnRadius").to_string(),
                btn_rad_val,
                0.0..=18.0,
                1.0,
                "px",
                Message::SettingsButtonRadiusChanged
            ),
        ]
        .spacing(8),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // 4. Custom Color Studio Card (Accent swatches + Surface, Card, Progress hex overrides)
    let quick_accents: &[&str] = &[
        "#2563EB", "#0EA5E9", "#10B981", "#8B5CF6", "#E11D48", "#F59E0B", "#EC4899", "#14B8A6",
    ];
    let mut accent_swatches = Row::new().spacing(5).align_y(Vertical::Center);
    for &hex in quick_accents {
        let sw_color = parse_hex(hex);
        let active_sw = s.accent_color_hex.eq_ignore_ascii_case(hex);
        accent_swatches = accent_swatches.push(
            button(
                container(horizontal_space())
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(sw_color)),
                        text_color: None,
                        border: Border {
                            color: if active_sw {
                                Color::WHITE
                            } else {
                                with_alpha(Color::WHITE, 0.25)
                            },
                            width: if active_sw { 2.0 } else { 1.0 },
                            radius: 999.0.into(),
                        },
                        shadow: Shadow::default(),
                    }),
            )
            .padding(1)
            .style(|_, _| button::Style {
                background: None,
                ..Default::default()
            })
            .on_press(Message::SettingsAccentChanged(hex.to_string())),
        );
    }

    let surface_preview =
        try_parse_hex(&s.custom_surface_color_hex).unwrap_or(preview_palette.window_surface);
    let card_preview = try_parse_hex(&s.custom_card_color_hex).unwrap_or(preview_palette.card);
    let progress_preview =
        try_parse_hex(&s.custom_progress_color_hex).unwrap_or(preview_palette.progress_fill);

    let color_card = container(
        column![
            card_heading(p, IconKind::Sparkle, loc.tr("Appearance_Color_Title")),
            h_divider(p),
            row![
                text(loc.tr("Appearance_Color_Accent"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary)
                    .width(Length::Fixed(150.0)),
                accent_swatches,
                horizontal_space(),
                text_input("#2563EB", &s.accent_color_hex)
                    .font(mono_font(Weight::Normal))
                    .on_input(Message::SettingsAccentChanged)
                    .width(Length::Fixed(96.0))
                    .padding([5, 8])
                    .size(FONT_SM)
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                text(loc.tr("Appearance_Color_Surface"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary)
                    .width(Length::Fixed(150.0)),
                container(horizontal_space())
                    .width(Length::Fixed(22.0))
                    .height(Length::Fixed(22.0))
                    .style(move |_| p.swatch_container(surface_preview)),
                text_input("#0F131A (Auto)", &s.custom_surface_color_hex)
                    .font(mono_font(Weight::Normal))
                    .on_input(Message::SettingsSurfaceColorChanged)
                    .width(Length::Fixed(140.0))
                    .padding([5, 8])
                    .size(FONT_SM)
                    .style(move |_, st| p.text_input_style(st)),
                button(
                    text(loc.tr("Appearance_Color_Reset"))
                        .font(ui_medium())
                        .size(11.0)
                )
                .padding([4, 9])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsClearCustomColor(0)),
                horizontal_space(),
                text(loc.tr("Appearance_Color_Card"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary),
                container(horizontal_space())
                    .width(Length::Fixed(22.0))
                    .height(Length::Fixed(22.0))
                    .style(move |_| p.swatch_container(card_preview)),
                text_input("#1B2230 (Auto)", &s.custom_card_color_hex)
                    .font(mono_font(Weight::Normal))
                    .on_input(Message::SettingsCardColorChanged)
                    .width(Length::Fixed(130.0))
                    .padding([5, 8])
                    .size(FONT_SM)
                    .style(move |_, st| p.text_input_style(st)),
                button(
                    text(loc.tr("Appearance_Color_Reset"))
                        .font(ui_medium())
                        .size(11.0)
                )
                .padding([4, 9])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsClearCustomColor(1)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                text(loc.tr("Appearance_Color_Progress"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary)
                    .width(Length::Fixed(150.0)),
                container(horizontal_space())
                    .width(Length::Fixed(22.0))
                    .height(Length::Fixed(22.0))
                    .style(move |_| p.swatch_container(progress_preview)),
                text_input("#38BDF8 (Auto)", &s.custom_progress_color_hex)
                    .font(mono_font(Weight::Normal))
                    .on_input(Message::SettingsProgressColorChanged)
                    .width(Length::Fixed(140.0))
                    .padding([5, 8])
                    .size(FONT_SM)
                    .style(move |_, st| p.text_input_style(st)),
                button(
                    text(loc.tr("Appearance_Color_Reset"))
                        .font(ui_medium())
                        .size(11.0)
                )
                .padding([4, 9])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsClearCustomColor(2)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        ]
        .spacing(9),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // 4b. Chart Style Customization Card (Task Manager, Smooth Wave, Histogram, Minimal, Oscilloscope)
    let active_chart = ChartStyle::from_id(&s.chart_style);
    let mut chart_pills = Row::new().spacing(6).align_y(Vertical::Center);
    for &style in ChartStyle::ALL {
        let selected = active_chart == style;
        chart_pills = chart_pills.push(
            button(
                text(loc.tr(style.i18n_label_key()))
                    .font(if selected { ui_bold() } else { ui_medium() })
                    .size(11.5)
                    .color(if selected {
                        Color::WHITE
                    } else {
                        p.text_primary
                    })
                    .wrapping(iced::widget::text::Wrapping::None),
            )
            .padding([7, 10])
            .style(move |_, st| p.segmented_pill_button(selected, p.accent, 7.0, st))
            .on_press(Message::SettingsSelectChartStyle(style)),
        );
    }

    const SAMPLE_CHART_CURVE: [f64; 32] = [
        4.2e6, 5.1e6, 6.8e6, 8.9e6, 11.4e6, 10.2e6, 13.5e6, 16.8e6, 15.1e6, 18.4e6, 21.0e6, 19.6e6,
        22.8e6, 24.5e6, 21.3e6, 18.7e6, 20.4e6, 25.2e6, 28.9e6, 27.1e6, 29.8e6, 31.4e6, 28.2e6,
        26.5e6, 30.1e6, 33.0e6, 31.8e6, 29.4e6, 32.6e6, 34.2e6, 33.5e6, 35.1e6,
    ];
    let chart_style_card = container(
        column![
            row![
                card_heading(p, IconKind::Activity, loc.tr("Appearance_Chart_Title")),
                horizontal_space(),
                text(loc.tr("Appearance_Chart_LivePreview"))
                    .font(ui_medium())
                    .size(11.0)
                    .color(p.text_muted),
            ]
            .align_y(Vertical::Center),
            h_divider(p),
            container(chart_pills)
                .padding(4)
                .width(Length::Fill)
                .style(move |_| p.segmented_track_container(10.0)),
            text(loc.tr(active_chart.i18n_desc_key()))
                .font(ui_regular())
                .size(FONT_SM)
                .color(p.accent_vivid),
            telemetry_chart(
                &SAMPLE_CHART_CURVE,
                None,
                82.0,
                active_chart,
                p.progress_fill,
                with_alpha(p.card_border, 0.60),
                p.graph_bg,
            ),
        ]
        .spacing(9),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // 5. Transparency & OS Glass Material Studio (Win 7 Aero, Win 10 Acrylic, iOS 26 Liquid Glass, macOS Latest)
    let active_glass = GlassMaterial::from_id(Some(&s.window_backdrop));
    let mut glass_pills = Row::new().spacing(6).align_y(Vertical::Center);
    for &mat in GlassMaterial::ALL {
        let selected = active_glass == mat;
        glass_pills = glass_pills.push(
            button(
                column![text(loc.tr(mat.i18n_label_key()))
                    .font(if selected { ui_bold() } else { ui_medium() })
                    .size(11.5)
                    .color(if selected {
                        Color::WHITE
                    } else {
                        p.text_primary
                    }),]
                .spacing(2),
            )
            .padding([7, 10])
            .style(move |_, st| p.segmented_pill_button(selected, p.accent, 7.0, st))
            .on_press(Message::SettingsSelectGlassMaterial(mat)),
        );
    }

    let win_op_val = (s.window_opacity as f32).clamp(0.55, 1.0);
    let card_op_val = (s.card_opacity as f32).clamp(0.45, 1.0);
    let blur_val = s.backdrop_blur_strength.clamp(0, 100);

    let glass_card = container(
        column![
            card_heading(p, IconKind::Sparkle, loc.tr("Appearance_Glass_Title")),
            h_divider(p),
            container(glass_pills)
                .padding(4)
                .width(Length::Fill)
                .style(move |_| p.segmented_track_container(10.0)),
            text(loc.tr(active_glass.i18n_desc_key()))
                .font(ui_regular())
                .size(FONT_SM)
                .color(p.accent_vivid),
            if cfg!(windows)
                && active_glass != GlassMaterial::Solid
                && !app.windows_transparency_enabled
            {
                container(
                    row![
                        icon(IconKind::Info, 13.0, p.warning),
                        text(loc.tr("Appearance_Glass_WinOffHint"))
                            .font(ui_regular())
                            .size(11.0)
                            .color(p.text_primary)
                            .width(Length::Fill),
                        button(
                            text(loc.tr("Appearance_Glass_OpenWinSettings"))
                                .font(ui_semibold())
                                .size(11.0)
                        )
                        .padding([4, 10])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::OpenExternalUrl(
                            "ms-settings:personalization-colors".into()
                        )),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                )
                .padding([7, 10])
                .width(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(Background::Color(with_alpha(p.warning, 0.14))),
                    border: Border {
                        color: with_alpha(p.warning, 0.45),
                        width: 1.0,
                        radius: 8.0.into(),
                    },
                    ..Default::default()
                })
                .into()
            } else {
                Element::from(horizontal_space().height(Length::Fixed(0.0)))
            },
            row![
                text(loc.tr("Appearance_Glass_WinOpacity"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary)
                    .width(Length::Fixed(190.0)),
                slider(
                    0.55..=1.0,
                    win_op_val,
                    Message::SettingsWindowOpacityChanged
                )
                .step(0.01_f32)
                .width(Length::Fill),
                text(format!("{:.0}%", win_op_val * 100.0))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.accent_vivid)
                    .width(Length::Fixed(52.0)),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            row![
                text(loc.tr("Appearance_Glass_CardOpacity"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary)
                    .width(Length::Fixed(190.0)),
                slider(0.45..=1.0, card_op_val, Message::SettingsCardOpacityChanged)
                    .step(0.01_f32)
                    .width(Length::Fill),
                text(format!("{:.0}%", card_op_val * 100.0))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.accent_vivid)
                    .width(Length::Fixed(52.0)),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            row![
                text(loc.tr("Appearance_Glass_Blur"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary)
                    .width(Length::Fixed(190.0)),
                slider(0..=100, blur_val, Message::SettingsBackdropBlurChanged)
                    .step(2)
                    .width(Length::Fill),
                text(format!("{blur_val}%"))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.accent_vivid)
                    .width(Length::Fixed(52.0)),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
        ]
        .spacing(9),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![
        lang_card,
        studio_card,
        typography_card,
        layout_card,
        color_card,
        chart_style_card,
        glass_card,
        renderer_card
    ]
    .spacing(12)
    .into()
}

fn tab_downloads(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;
    let loc = &app.loc;

    let stepper_box = |val: &str,
                       on_input: fn(String) -> Message,
                       on_dec: Message,
                       on_inc: Message,
                       width: f32|
     -> Element<'_, Message> {
        row![
            text_input("", val)
                .on_input(on_input)
                .font(mono_font(Weight::Normal))
                .padding([7, 10])
                .size(FONT_MD)
                .width(Length::Fixed(width))
                .style(move |_, st| p.text_input_style(st)),
            button(text("-").font(ui_bold()).size(13.0))
                .padding([6, 10])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(on_dec),
            button(text("+").font(ui_bold()).size(13.0))
                .padding([6, 10])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(on_inc),
        ]
        .spacing(4)
        .align_y(Vertical::Center)
        .into()
    };

    // Card 1: Default Save Folder & Connections (exact V1 Screenshot 2 top card)
    let mut per_type_col = Column::new().spacing(8).push(
        row![
            column![
                text(loc.tr("Settings_Dl_PerTypeToggle"))
                    .font(ui_semibold())
                    .size(p.sz(FONT_MD))
                    .color(p.text_primary),
                text(loc.tr("Settings_Dl_PerTypeDesc"))
                    .size(11.5)
                    .color(p.text_secondary),
            ]
            .spacing(3)
            .width(Length::Fill),
            themed_toggle(
                p,
                s.enable_per_type_default_folders,
                Message::SettingsTogglePerTypeFolders,
            ),
        ]
        .spacing(12)
        .align_y(Vertical::Center),
    );

    if s.enable_per_type_default_folders {
        let slots: [(u8, &str, &str); 6] = [
            (0, loc.tr("Filter_Video"), &s.default_video_folder),
            (1, loc.tr("Filter_Audio"), &s.default_audio_folder),
            (2, loc.tr("Filter_Documents"), &s.default_documents_folder),
            (3, loc.tr("Filter_Archives"), &s.default_archives_folder),
            (4, loc.tr("Filter_Programs"), &s.default_programs_folder),
            (5, loc.tr("Filter_General"), &s.default_other_folder),
        ];
        per_type_col = per_type_col.push(h_divider(p));
        for (slot, lbl, val) in slots {
            per_type_col = per_type_col.push(
                row![
                    text(lbl)
                        .font(ui_medium())
                        .size(FONT_SM)
                        .color(p.text_secondary)
                        .width(Length::Fixed(120.0)),
                    text_input(&s.default_download_directory, val)
                        .on_input(move |v| Message::SettingsPerTypeFolderChanged(slot, v))
                        .padding([6, 9])
                        .size(FONT_SM)
                        .width(Length::Fill)
                        .style(move |_, st| p.text_input_style(st)),
                    button(text(loc.tr("Common_Browse")).font(ui_medium()).size(11.5))
                        .padding([6, 11])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::SettingsBrowsePerTypeFolder(slot)),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
            );
        }
    }

    let folder_conn_card = container(
        column![
            card_heading(p, IconKind::Download, loc.tr("Settings_Dl_Title")),
            h_divider(p),
            text(loc.tr("Settings_Dl_SaveDir"))
                .font(ui_medium())
                .size(FONT_SM)
                .color(p.text_secondary),
            row![
                text_input("Download directory", &s.default_download_directory)
                    .on_input(Message::SettingsDownloadDirChanged)
                    .padding([7, 10])
                    .size(FONT_MD)
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
                button(
                    text(loc.tr("Common_Browse"))
                        .font(ui_medium())
                        .size(FONT_SM)
                )
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsBrowseDownloadDir),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            container(per_type_col)
                .padding([10, 12])
                .width(Length::Fill)
                .style(move |_| p.inner_card_container()),
            row![
                column![
                    row![
                        text(loc.tr("Settings_Dl_MaxConn"))
                            .font(ui_medium())
                            .size(FONT_SM)
                            .color(p.text_secondary),
                        help_badge(p, loc.tr("Help_MaxConn")),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                    stepper_box(
                        &app.draft_max_conn_text,
                        Message::SettingsMaxConnChanged,
                        Message::SettingsStepMaxConn(-2),
                        Message::SettingsStepMaxConn(2),
                        110.0,
                    ),
                ]
                .spacing(6)
                .width(Length::FillPortion(1)),
                column![
                    row![
                        text(loc.tr("Settings_Dl_SpeedLimit"))
                            .font(ui_medium())
                            .size(FONT_SM)
                            .color(p.text_secondary),
                        help_badge(p, loc.tr("Help_SpeedLimit")),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                    stepper_box(
                        &app.draft_global_limit_text,
                        Message::SettingsGlobalLimitChanged,
                        Message::SettingsStepGlobalLimit(-512),
                        Message::SettingsStepGlobalLimit(512),
                        120.0,
                    ),
                ]
                .spacing(6)
                .width(Length::FillPortion(1)),
                column![
                    text(loc.tr("Settings_Dl_MaxConcurrent"))
                        .font(ui_medium())
                        .size(FONT_SM)
                        .color(p.text_secondary),
                    text_input("3", &app.draft_max_concurrent_text)
                        .on_input(Message::SettingsMaxConcurrentChanged)
                        .font(mono_font(Weight::Normal))
                        .width(Length::Fixed(92.0))
                        .padding([7, 10])
                        .size(FONT_MD)
                        .style(move |_, st| p.text_input_style(st)),
                ]
                .spacing(6),
            ]
            .spacing(14)
            .align_y(Vertical::Bottom),
        ]
        .spacing(12),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // Card 2: Turbo Acceleration, Stability & 5 Operating Modes (exact V1 Screenshot 2 middle card)
    let modes = [
        (
            DownloadPerformanceMode::Eco,
            loc.tr("Perf_Eco"),
            IconKind::Leaf,
            loc.tr("Mode_Eco_Desc"),
        ),
        (
            DownloadPerformanceMode::Balance,
            loc.tr("Perf_Balance"),
            IconKind::Sliders,
            loc.tr("Mode_Balance_Desc"),
        ),
        (
            DownloadPerformanceMode::Turbo,
            loc.tr("Perf_Turbo"),
            IconKind::Bolt,
            loc.tr("Mode_Turbo_Desc"),
        ),
        (
            DownloadPerformanceMode::Heavy24x7,
            loc.tr("Perf_Heavy"),
            IconKind::Clock,
            loc.tr("Mode_Heavy_Desc"),
        ),
        (
            DownloadPerformanceMode::Auto,
            loc.tr("Perf_Auto"),
            IconKind::Sparkle,
            loc.tr("Mode_Auto_Desc"),
        ),
    ];

    let mut mode_bar = Row::new().spacing(4).align_y(Vertical::Center);
    let mut active_mode_desc = loc.tr("Mode_Auto_Desc");
    for (m, label, kind, desc) in modes {
        let selected = s.performance_mode == m;
        if selected {
            active_mode_desc = desc;
        }
        let sig_color = mode_signature_color(m);
        let fg = if selected {
            Color::WHITE
        } else {
            p.text_secondary
        };
        mode_bar = mode_bar.push(
            button(
                row![
                    icon(kind, 12.5, fg),
                    text(label).font(ui_semibold()).size(12.0).color(fg),
                ]
                .spacing(5)
                .align_y(Vertical::Center),
            )
            .padding([6, 13])
            .style(move |_, st| p.segmented_pill_button(selected, sig_color, 10.0, st))
            .on_press(Message::SettingsSetDraftPerformanceMode(m)),
        );
    }

    let active_mode = s.performance_mode;
    let active_prof = s.performance_mode_profiles.profile(active_mode);
    let active_sig = mode_signature_color(active_mode);

    let mut mode_profile_col = Column::new().spacing(10).push(
        row![
            text(loc.tr("ModeCfg_PanelTitle"))
                .font(ui_semibold())
                .size(FONT_SM)
                .color(p.text_primary),
            container(
                text(match active_mode {
                    DownloadPerformanceMode::Eco => loc.tr("Perf_Eco"),
                    DownloadPerformanceMode::Balance => loc.tr("Perf_Balance"),
                    DownloadPerformanceMode::Turbo => loc.tr("Perf_Turbo"),
                    DownloadPerformanceMode::Heavy24x7 => loc.tr("Perf_Heavy"),
                    DownloadPerformanceMode::Auto => loc.tr("Perf_Auto"),
                })
                .font(ui_bold())
                .size(11.0)
                .color(active_sig)
                .wrapping(iced::widget::text::Wrapping::None)
            )
            .padding([2, 8])
            .style(move |_| p.badge_container(with_alpha(active_sig, 0.16), active_sig)),
            horizontal_space(),
            button(
                text(loc.tr("ModeCfg_ResetBtn"))
                    .font(ui_medium())
                    .size(11.0)
                    .wrapping(iced::widget::text::Wrapping::None)
            )
            .padding([4, 10])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::SettingsResetModeProfiles),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    );

    mode_profile_col = mode_profile_col.push(
        row![
            column![
                text(loc.tr("ModeCfg_Connections"))
                    .font(ui_medium())
                    .size(11.5)
                    .color(p.text_secondary),
                stepper_box(
                    &app.draft_mode_conns_text,
                    Message::SettingsModeProfileConnsChanged,
                    Message::SettingsModeProfileStepConns(-2),
                    Message::SettingsModeProfileStepConns(2),
                    64.0,
                ),
            ]
            .spacing(4)
            .width(Length::Fill),
            column![
                text(loc.tr("ModeCfg_Concurrent"))
                    .font(ui_medium())
                    .size(11.5)
                    .color(p.text_secondary),
                stepper_box(
                    &app.draft_mode_concurrent_text,
                    Message::SettingsModeProfileConcurrentChanged,
                    Message::SettingsModeProfileStepConcurrent(-1),
                    Message::SettingsModeProfileStepConcurrent(1),
                    64.0,
                ),
            ]
            .spacing(4)
            .width(Length::Fill),
            column![
                text(loc.tr("ModeCfg_SpeedCap"))
                    .font(ui_medium())
                    .size(11.5)
                    .color(p.text_secondary),
                stepper_box(
                    &app.draft_mode_speed_cap_text,
                    Message::SettingsModeProfileSpeedCapChanged,
                    Message::SettingsModeProfileStepSpeedCap(-512),
                    Message::SettingsModeProfileStepSpeedCap(512),
                    84.0,
                ),
            ]
            .spacing(4)
            .width(Length::Fill),
        ]
        .spacing(10),
    );

    mode_profile_col = mode_profile_col.push(
        row![
            container(themed_toggle_label(
                p,
                loc.tr("ModeCfg_EcoQos"),
                active_prof.low_impact_eco_qos,
                Message::SettingsModeProfileToggleEcoQos,
            ))
            .width(Length::Fill),
            container(themed_toggle_label(
                p,
                loc.tr("ModeCfg_PreventSleep"),
                active_prof.prevent_sleep,
                Message::SettingsModeProfileTogglePreventSleep,
            ))
            .width(Length::Fill),
        ]
        .spacing(12)
        .align_y(Vertical::Center),
    );

    if active_mode == DownloadPerformanceMode::Auto {
        mode_profile_col = mode_profile_col
            .push(h_divider(p))
            .push(
                row![
                    container(themed_toggle_label(
                        p,
                        loc.tr("ModeCfg_AutoBattery"),
                        s.auto_eco_on_battery,
                        Message::SettingsToggleAutoEcoBattery,
                    ))
                    .width(Length::Fill),
                    container(themed_toggle_label(
                        p,
                        loc.tr("ModeCfg_AutoMinimized"),
                        s.auto_eco_on_minimized,
                        Message::SettingsToggleAutoEcoMinimized,
                    ))
                    .width(Length::Fill),
                ]
                .spacing(12)
                .align_y(Vertical::Center),
            )
            .push(
                row![
                    text(loc.tr("ModeCfg_AutoTurboMb"))
                        .font(ui_medium())
                        .size(11.5)
                        .color(p.text_secondary),
                    horizontal_space(),
                    stepper_box(
                        &app.draft_auto_turbo_mb_text,
                        Message::SettingsAutoTurboLargeFileChanged,
                        Message::SettingsStepAutoTurboLargeFile(-64),
                        Message::SettingsStepAutoTurboLargeFile(64),
                        84.0,
                    ),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
            );
    }

    let mode_profile_box = container(mode_profile_col)
        .padding([11, 13])
        .width(Length::Fill)
        .style(move |_| p.inner_card_container());

    let turbo_card = container(
        column![
            card_heading(p, IconKind::Bolt, loc.tr("Settings_Dl_TurboCardTitle")),
            h_divider(p),
            row![
                text(loc.tr("Settings_Dl_PerfModeLabel"))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.text_primary),
                help_badge(p, loc.tr("Help_PerfMode")),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            container(mode_bar)
                .padding(4)
                .style(move |_| p.segmented_track_container(12.0)),
            text(active_mode_desc).size(11.5).color(p.text_secondary),
            mode_profile_box,
            themed_toggle_help(
                p,
                loc.tr("Settings_Dl_PreventSleep"),
                Some(loc.tr("Help_PreventSleep")),
                s.prevent_sleep_while_downloading,
                Message::SettingsTogglePreventSleep,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_Dl_AutoTurbo"),
                Some(loc.tr("Help_AutoTurbo")),
                s.enable_turbo_auto_scaling,
                Message::SettingsToggleAutoTurbo,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_Dl_AutoReconnect"),
                Some(loc.tr("Help_AutoReconnect")),
                s.auto_reconnect_on_network_drop,
                Message::SettingsToggleAutoReconnect,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_Dl_LowImpact"),
                Some(loc.tr("Help_LowImpact")),
                s.low_impact_performance_mode,
                Message::SettingsToggleLowImpact,
            ),
            h_divider(p),
            row![
                text(loc.tr("Settings_Dl_MinFreeDisk"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_primary),
                help_badge(p, loc.tr("Help_MinFreeDisk")),
                horizontal_space(),
                stepper_box(
                    &app.draft_min_free_disk_text,
                    Message::SettingsMinFreeDiskChanged,
                    Message::SettingsStepMinFreeDisk(-128),
                    Message::SettingsStepMinFreeDisk(128),
                    100.0,
                ),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                text(loc.tr("Settings_Dl_ReadTimeout"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_primary),
                help_badge(p, loc.tr("Help_ReadTimeout")),
                horizontal_space(),
                stepper_box(
                    &app.draft_read_timeout_text,
                    Message::SettingsReadTimeoutChanged,
                    Message::SettingsStepReadTimeout(-5),
                    Message::SettingsStepReadTimeout(5),
                    100.0,
                ),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        ]
        .spacing(11),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // Card 3: Reliability Core, RAM Buffer & Host Resolvers (exact V1 Screenshot 2 bottom card)
    let reliability_card = container(
        column![
            card_heading(
                p,
                IconKind::CheckCircle,
                loc.tr("Settings_Dl_CoreCardTitle")
            ),
            h_divider(p),
            themed_toggle_help(
                p,
                loc.tr("Settings_Dl_ResumeOverlap"),
                Some(loc.tr("Help_ResumeOverlap")),
                s.enable_resume_overlap_verification,
                Message::SettingsToggleResumeOverlap,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_Dl_HostResolvers"),
                Some(loc.tr("Help_HostResolvers")),
                s.enable_host_resolvers,
                Message::SettingsToggleHostResolvers,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_Dl_HttpPreview"),
                Some(loc.tr("Help_HttpPreview")),
                s.enable_http_sequential_preview,
                Message::SettingsToggleHttpPreview,
            ),
            h_divider(p),
            row![
                text(loc.tr("Settings_Dl_RamCap"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_primary),
                horizontal_space(),
                stepper_box(
                    &app.draft_ram_cap_text,
                    Message::SettingsRamCapChanged,
                    Message::SettingsStepRamCap(-32),
                    Message::SettingsStepRamCap(32),
                    100.0,
                ),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        ]
        .spacing(11),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // Card 4: Per-Site Rules (Domain Overrides)
    let mut site_rules_col = Column::new().spacing(6);
    if s.site_rules.is_empty() {
        site_rules_col = site_rules_col.push(
            text(loc.tr("Settings_Dl_SiteRulesEmpty"))
                .size(FONT_SM)
                .color(p.text_muted),
        );
    } else {
        for rule in &s.site_rules {
            let id_toggle = rule.id.clone();
            let id_del = rule.id.clone();
            let summary = format!(
                "Conns: {}  |  Limit: {}  |  Seq: {}  |  TLS: {}",
                rule.max_connections
                    .map(|c| c.to_string())
                    .unwrap_or_else(|| "Default".into()),
                rule.speed_limit_bps
                    .map(|b| format!("{} KB/s", b / 1024))
                    .unwrap_or_else(|| "Unlimited".into()),
                if rule.sequential_mode { "ON" } else { "OFF" },
                if rule.use_tls_impersonation {
                    "ON"
                } else {
                    "OFF"
                },
            );
            site_rules_col = site_rules_col.push(
                container(
                    row![
                        themed_toggle(p, rule.is_enabled, move |_| {
                            Message::SettingsToggleSiteRule(id_toggle.clone())
                        }),
                        column![
                            text(&rule.domain_pattern)
                                .font(ui_semibold())
                                .size(FONT_SM)
                                .color(p.text_primary),
                            text(summary).size(FONT_XS).color(p.text_secondary),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                        button(text(loc.tr("Common_Delete")).font(ui_semibold()).size(11.0))
                            .padding([5, 10])
                            .style(move |_, st| p.colored_button(p.danger, st))
                            .on_press(Message::SettingsRemoveSiteRule(id_del)),
                    ]
                    .spacing(10)
                    .align_y(Vertical::Center),
                )
                .padding([8, 12])
                .width(Length::Fill)
                .style(move |_| p.inner_card_container()),
            );
        }
    }

    let site_rules_card = container(
        column![
            card_heading(p, IconKind::Tag, loc.tr("Settings_Dl_SiteRulesTitle")),
            h_divider(p),
            row![
                text_input(
                    loc.tr("Settings_Dl_SiteRulesHint"),
                    &app.site_rule_draft_domain
                )
                .on_input(Message::SettingsSiteRuleDomainChanged)
                .padding([6, 9])
                .size(FONT_SM)
                .width(Length::FillPortion(3))
                .style(move |_, st| p.text_input_style(st)),
                text_input("Conns (1-48)", &app.site_rule_draft_max_conn)
                    .on_input(Message::SettingsSiteRuleMaxConnChanged)
                    .padding([6, 9])
                    .size(FONT_SM)
                    .width(Length::Fixed(104.0))
                    .style(move |_, st| p.text_input_style(st)),
                text_input("KB/s", &app.site_rule_draft_speed_kbps)
                    .on_input(Message::SettingsSiteRuleSpeedLimitChanged)
                    .padding([6, 9])
                    .size(FONT_SM)
                    .width(Length::Fixed(86.0))
                    .style(move |_, st| p.text_input_style(st)),
                themed_toggle_label(
                    p,
                    loc.tr("Settings_Dl_SiteSeq"),
                    app.site_rule_draft_seq,
                    Message::SettingsSiteRuleSeqToggled,
                ),
                themed_toggle_label(
                    p,
                    loc.tr("Settings_Dl_SiteTls"),
                    app.site_rule_draft_tls,
                    Message::SettingsSiteRuleTlsToggled,
                ),
                button(text(loc.tr("Common_Add")).font(ui_semibold()).size(FONT_SM))
                    .padding([6, 14])
                    .style(move |_, st| p.primary_button(st))
                    .on_press(Message::SettingsAddSiteRule),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            site_rules_col,
        ]
        .spacing(10),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![
        folder_conn_card,
        turbo_card,
        reliability_card,
        site_rules_card
    ]
    .spacing(14)
    .into()
}

fn tab_post_processing(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;
    let loc = &app.loc;

    // Card 1: Post-Processing Automation (exact V1 Screenshot 3 top card)
    let auto_move_val = s.auto_move_completed_directory.as_deref().unwrap_or("");
    let base_card = container(
        column![
            card_heading(p, IconKind::Sparkle, loc.tr("Settings_Pp_Title")),
            h_divider(p),
            themed_toggle_help(
                p,
                loc.tr("Settings_Pp_AutoExtract"),
                Some(loc.tr("Help_AutoExtract")),
                s.auto_extract_archives,
                Message::SettingsToggleAutoExtract,
            ),
            themed_toggle_help(
                p,
                loc.tr("Settings_Pp_VirusScan"),
                Some(loc.tr("Help_VirusScan")),
                s.scan_with_windows_defender,
                Message::SettingsToggleVirusScan,
            ),
            row![
                text(loc.tr("Settings_Pp_AutoMoveLabel"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_primary),
                help_badge(p, loc.tr("Help_AutoMove")),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            row![
                text_input(loc.tr("Settings_Pp_AutoMovePlaceholder"), auto_move_val)
                    .on_input(Message::SettingsAutoMoveDirChanged)
                    .padding([7, 10])
                    .size(FONT_SM)
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
                button(
                    text(loc.tr("Common_Browse"))
                        .font(ui_medium())
                        .size(FONT_SM)
                )
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsBrowseAutoMoveDir),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
        ]
        .spacing(11),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // Card 2: Auto Convert (exact V1 Screenshot 3 middle card)
    let video_fmts: Vec<String> = ["mp4", "mkv", "webm", "mov", "avi"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    let audio_fmts: Vec<String> = ["mp3", "flac", "m4a", "opus", "wav", "ogg"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();

    let mut convert_col = column![
        row![
            card_heading(
                p,
                IconKind::Film,
                loc.tr("Settings_Pp_AutoConvertCardTitle")
            ),
            help_badge(p, loc.tr("Help_AutoConvert")),
        ]
        .spacing(6)
        .align_y(Vertical::Center),
        themed_toggle_label(
            p,
            loc.tr("Settings_Pp_AutoConvert"),
            s.auto_convert_media,
            Message::SettingsToggleAutoConvert,
        ),
    ]
    .spacing(10);

    if s.auto_convert_media {
        convert_col = convert_col.push(h_divider(p)).push(
            row![
                text(loc.tr("Settings_Pp_VideoFmt"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_secondary),
                pick_list(
                    video_fmts,
                    Some(s.auto_convert_video_format.clone()),
                    Message::SettingsAutoConvertVideoFmtChanged,
                )
                .font(ui_regular())
                .text_shaping(ui_shaping())
                .padding([6, 10])
                .text_size(FONT_SM)
                .width(Length::Fixed(110.0))
                .style(move |_, st| p.pick_list_style(st))
                .menu_style(move |_| p.pick_list_menu_style()),
                horizontal_space().width(Length::Fixed(12.0)),
                text(loc.tr("Settings_Pp_AudioFmt"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_secondary),
                pick_list(
                    audio_fmts,
                    Some(s.auto_convert_audio_format.clone()),
                    Message::SettingsAutoConvertAudioFmtChanged,
                )
                .font(ui_regular())
                .text_shaping(ui_shaping())
                .padding([6, 10])
                .text_size(FONT_SM)
                .width(Length::Fixed(110.0))
                .style(move |_, st| p.pick_list_style(st))
                .menu_style(move |_| p.pick_list_menu_style()),
                horizontal_space(),
                themed_toggle_label(
                    p,
                    loc.tr("Settings_Pp_OverwriteOriginal"),
                    s.auto_convert_overwrite_original,
                    Message::SettingsAutoConvertOverwriteToggled,
                ),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        );
    }

    let auto_convert_card = container(convert_col)
        .padding(p.card_padding)
        .width(Length::Fill)
        .style(move |_| p.card_container());

    // Card 3: Custom Post-Processing Rules with 6 Quick Templates + Full Form (exact V1 Screenshot 3 bottom card)
    let tpl_btn = |idx: u8, label: &'static str| -> Element<'_, Message> {
        button(text(label).font(ui_medium()).size(11.5))
            .padding([5, 10])
            .style(move |_, st| p.secondary_button(false, st))
            .on_press(Message::SettingsPpApplyTemplate(idx))
            .into()
    };

    let actions_list = vec![
        PostProcessActionType::ConvertMedia,
        PostProcessActionType::MoveToDirectory,
        PostProcessActionType::ExtractArchive,
        PostProcessActionType::RunCommand,
    ];
    let target_fmts: Vec<String> = ["mp4", "mp3", "mkv", "webm", "m4a", "flac", "wav", "opus"]
        .iter()
        .map(|s| (*s).to_string())
        .collect();

    let action_detail_row: Element<'_, Message> = match app.pp_rule_draft_action {
        PostProcessActionType::ConvertMedia => row![
            column![
                text(loc.tr("Settings_Pp_FieldTargetFmt"))
                    .font(ui_medium())
                    .size(FONT_XS)
                    .color(p.text_secondary),
                pick_list(
                    target_fmts,
                    Some(app.pp_rule_draft_format.clone()),
                    Message::SettingsPpRuleFormatChanged,
                )
                .font(ui_regular())
                .text_shaping(ui_shaping())
                .padding([7, 10])
                .text_size(FONT_SM)
                .width(Length::Fixed(160.0))
                .style(move |_, st| p.pick_list_style(st))
                .menu_style(move |_| p.pick_list_menu_style()),
            ]
            .spacing(4),
            column![
                themed_radio_row(
                    p,
                    loc.tr("Settings_Pp_KeepCopy"),
                    !app.pp_rule_draft_overwrite,
                    Message::SettingsPpRuleOverwriteChanged(false),
                ),
                themed_radio_row(
                    p,
                    loc.tr("Settings_Pp_Overwrite"),
                    app.pp_rule_draft_overwrite,
                    Message::SettingsPpRuleOverwriteChanged(true),
                ),
            ]
            .spacing(6),
        ]
        .spacing(16)
        .align_y(Vertical::Center)
        .into(),
        PostProcessActionType::MoveToDirectory | PostProcessActionType::ExtractArchive => column![
            text(loc.tr("Settings_Pp_FieldTargetDir"))
                .font(ui_medium())
                .size(FONT_XS)
                .color(p.text_secondary),
            row![
                text_input("Target folder path...", &app.pp_rule_draft_target_dir)
                    .on_input(Message::SettingsPpRuleTargetDirChanged)
                    .padding([7, 10])
                    .size(FONT_SM)
                    .width(Length::Fill)
                    .style(move |_, st| p.text_input_style(st)),
                button(
                    text(loc.tr("Common_Browse"))
                        .font(ui_medium())
                        .size(FONT_SM)
                )
                .padding([7, 13])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsPpRuleBrowseTargetDir),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        ]
        .spacing(4)
        .into(),
        PostProcessActionType::RunCommand => column![
            text(loc.tr("Settings_Pp_FieldCmd"))
                .font(ui_medium())
                .size(FONT_XS)
                .color(p.text_secondary),
            text_input(
                "e.g. powershell -File hook.ps1 \"{file}\"",
                &app.pp_rule_draft_command
            )
            .on_input(Message::SettingsPpRuleCommandChanged)
            .font(mono_font(Weight::Normal))
            .padding([7, 10])
            .size(FONT_SM)
            .width(Length::Fill)
            .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(4)
        .into(),
    };

    let mut rules_col = Column::new().spacing(6);
    if s.custom_post_process_rules.is_empty() {
        rules_col = rules_col.push(
            text(loc.tr("Settings_Pp_RulesEmpty"))
                .size(FONT_SM)
                .color(p.text_muted),
        );
    } else {
        for rule in &s.custom_post_process_rules {
            let id_toggle = rule.id.clone();
            let id_edit = rule.id.clone();
            let id_remove = rule.id.clone();
            let is_editing = app.pp_rule_editing_id.as_deref() == Some(rule.id.as_str());
            rules_col = rules_col.push(
                container(
                    row![
                        themed_toggle(p, rule.is_enabled, move |_| {
                            Message::SettingsTogglePpRule(id_toggle.clone())
                        }),
                        button(
                            column![
                                text(&rule.name).font(ui_semibold()).size(FONT_SM).color(
                                    if is_editing {
                                        p.accent_vivid
                                    } else {
                                        p.text_primary
                                    }
                                ),
                                text(rule.summary_text())
                                    .size(FONT_XS)
                                    .color(p.text_secondary),
                            ]
                            .spacing(2)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding(0)
                        .style(|_, _| button::Style {
                            background: None,
                            ..Default::default()
                        })
                        .on_press(Message::SettingsPpRuleEdit(id_edit)),
                        button(text(loc.tr("Common_Delete")).font(ui_semibold()).size(11.0))
                            .padding([5, 10])
                            .style(move |_, st| p.colored_button(p.danger, st))
                            .on_press(Message::SettingsRemovePpRule(id_remove)),
                    ]
                    .spacing(10)
                    .align_y(Vertical::Center),
                )
                .padding([8, 12])
                .width(Length::Fill)
                .style(move |_| p.inner_card_container()),
            );
        }
    }

    let domain_rules_card = container(
        column![
            row![
                card_heading(p, IconKind::Sparkle, loc.tr("Settings_Pp_RulesTitle")),
                help_badge(p, loc.tr("Help_PpRules")),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
            text(loc.tr("Settings_Pp_RulesSub"))
                .size(11.5)
                .color(p.text_secondary),
            text(loc.tr("Settings_Pp_QuickTemplates"))
                .font(ui_semibold())
                .size(11.5)
                .color(p.text_muted),
            row![
                tpl_btn(0, "+ SoundCloud / Spotify MP4 -> MP3"),
                tpl_btn(1, "+ MKV/WebM -> MP4"),
                tpl_btn(2, "+ M4A/Opus -> MP3"),
                tpl_btn(3, "+ Move by Ext"),
            ]
            .spacing(6),
            row![
                tpl_btn(4, "+ Extract to Folder"),
                tpl_btn(5, "+ Run Command / Script"),
            ]
            .spacing(6),
            container(
                column![
                    row![
                        column![
                            text(loc.tr("Settings_Pp_FieldName"))
                                .font(ui_medium())
                                .size(FONT_XS)
                                .color(p.text_secondary),
                            text_input("e.g. Convert MKV -> MP4", &app.pp_rule_draft_name)
                                .on_input(Message::SettingsPpRuleNameChanged)
                                .padding([7, 10])
                                .size(FONT_SM)
                                .style(move |_, st| p.text_input_style(st)),
                        ]
                        .spacing(4)
                        .width(Length::FillPortion(3)),
                        column![
                            text(loc.tr("Settings_Pp_FieldAction"))
                                .font(ui_medium())
                                .size(FONT_XS)
                                .color(p.text_secondary),
                            pick_list(
                                actions_list,
                                Some(app.pp_rule_draft_action),
                                Message::SettingsPpRuleActionChanged,
                            )
                            .font(ui_regular())
                            .text_shaping(ui_shaping())
                            .padding([7, 10])
                            .text_size(FONT_SM)
                            .width(Length::Fill)
                            .style(move |_, st| p.pick_list_style(st))
                            .menu_style(move |_| p.pick_list_menu_style()),
                        ]
                        .spacing(4)
                        .width(Length::FillPortion(2)),
                        column![
                            text(loc.tr("Settings_Pp_FieldExts"))
                                .font(ui_medium())
                                .size(FONT_XS)
                                .color(p.text_secondary),
                            text_input(".mkv, .webm", &app.pp_rule_draft_exts)
                                .on_input(Message::SettingsPpRuleExtsChanged)
                                .padding([7, 10])
                                .size(FONT_SM)
                                .style(move |_, st| p.text_input_style(st)),
                        ]
                        .spacing(4)
                        .width(Length::FillPortion(2)),
                    ]
                    .spacing(10),
                    column![
                        text(loc.tr("Settings_Pp_FieldDomain"))
                            .font(ui_medium())
                            .size(FONT_XS)
                            .color(p.text_secondary),
                        text_input(
                            "e.g. soundcloud.com, spotify.com, *.example.com (blank = all sites)",
                            &app.pp_rule_draft_domain
                        )
                        .on_input(Message::SettingsPpRuleDomainChanged)
                        .padding([7, 10])
                        .size(FONT_SM)
                        .width(Length::Fill)
                        .style(move |_, st| p.text_input_style(st)),
                    ]
                    .spacing(4),
                    action_detail_row,
                    row![
                        themed_toggle_label(
                            p,
                            loc.tr("Settings_Pp_EnableRule"),
                            app.pp_rule_draft_enabled,
                            Message::SettingsPpRuleEnabledChanged,
                        ),
                        horizontal_space(),
                        button(
                            text(loc.tr("Settings_Pp_BtnNew"))
                                .font(ui_medium())
                                .size(FONT_SM)
                        )
                        .padding([7, 14])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::SettingsPpRuleNew),
                        button(
                            text(loc.tr("Settings_Pp_BtnSave"))
                                .font(ui_semibold())
                                .size(FONT_SM)
                                .color(Color::WHITE)
                        )
                        .padding([7, 16])
                        .style(move |_, st| p.colored_button(p.success, st))
                        .on_press(Message::SettingsAddPpRule),
                    ]
                    .spacing(10)
                    .align_y(Vertical::Center),
                ]
                .spacing(10),
            )
            .padding(14)
            .width(Length::Fill)
            .style(move |_| p.inner_card_container()),
            rules_col,
        ]
        .spacing(10),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![base_card, auto_convert_card, domain_rules_card]
        .spacing(14)
        .into()
}

fn tab_integrations(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let s = &app.draft_settings;
    let loc = &app.loc;

    let mut browsers_row = Row::new().spacing(6).align_y(Vertical::Center);
    if app.detected_browsers.is_empty() {
        browsers_row = browsers_row.push(
            text(loc.tr("Browser_NoneDetected"))
                .font(ui_regular())
                .size(FONT_SM)
                .color(p.text_muted),
        );
    } else {
        for b in &app.detected_browsers {
            let dot_color = if b.is_extension_loaded {
                p.accent_vivid
            } else if b.is_native_host_registered {
                p.success
            } else {
                p.text_muted
            };
            let tag = if b.is_extension_loaded {
                "Active"
            } else if b.is_native_host_registered {
                "Host OK"
            } else {
                "Detected"
            };
            browsers_row = browsers_row.push(
                container(
                    row![
                        container(horizontal_space())
                            .width(Length::Fixed(8.0))
                            .height(Length::Fixed(8.0))
                            .style(move |_| p.status_dot_container(dot_color)),
                        text(&b.name)
                            .font(ui_semibold())
                            .size(11.5)
                            .color(p.text_primary),
                        text(format!("({tag})"))
                            .font(ui_regular())
                            .size(10.5)
                            .color(dot_color),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                )
                .padding([5, 10])
                .style(move |_| p.inner_card_container()),
            );
        }
    }

    let browser_card = container(
        column![
            card_heading(p, IconKind::Plug, loc.tr("Settings_Int_BrowserTitle")),
            text(loc.tr("Settings_Int_BrowserSub"))
                .font(ui_regular())
                .size(FONT_SM)
                .color(p.text_secondary),
            row![
                text(loc.tr("Browser_DetectedLabel"))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.text_primary),
                browsers_row,
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            row![
                button(
                    row![
                        icon(IconKind::Sparkle, 13.0, Color::WHITE),
                        text(loc.tr("Settings_Int_InstallBtn"))
                            .font(ui_semibold())
                            .size(FONT_SM)
                            .color(Color::WHITE),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center)
                )
                .padding([8, 14])
                .style(move |_, st| p.colored_button(p.success, st))
                .on_press(Message::SettingsInstallBrowsers),
                button(
                    row![
                        icon(IconKind::Folder, 13.0, Color::from_rgb8(0xFB, 0xBF, 0x24)),
                        text(loc.tr("Browser_OpenFolder"))
                            .font(ui_medium())
                            .size(FONT_SM),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center)
                )
                .padding([8, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsOpenExtensionFolder),
                button(
                    row![
                        icon(IconKind::Copy, 12.0, p.text_primary),
                        text(loc.tr("Browser_CopyPath"))
                            .font(ui_medium())
                            .size(FONT_SM),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center)
                )
                .padding([8, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsCopyExtensionPath),
                button(
                    row![
                        icon(IconKind::Refresh, 12.0, p.text_primary),
                        text(loc.tr("Browser_Rescan"))
                            .font(ui_medium())
                            .size(FONT_SM),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center)
                )
                .padding([8, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsScanBrowsers),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            container(
                column![
                    text(loc.tr("Browser_GuideTitle"))
                        .font(ui_semibold())
                        .size(FONT_SM)
                        .color(p.text_primary),
                    text(loc.tr("Browser_GuideSteps"))
                        .font(ui_regular())
                        .size(11.5)
                        .color(p.text_secondary),
                    text(format!("Extension folder: {}", app.extension_staged_dir))
                        .font(mono_font(Weight::Normal))
                        .size(11.0)
                        .color(p.accent_vivid),
                    row![
                        button(text("chrome://extensions").font(ui_medium()).size(11.0))
                            .padding([4, 9])
                            .style(move |_, st| p.secondary_button(false, st))
                            .on_press(Message::SettingsCopyBrowserUrl(
                                "chrome://extensions".into()
                            )),
                        button(text("edge://extensions").font(ui_medium()).size(11.0))
                            .padding([4, 9])
                            .style(move |_, st| p.secondary_button(false, st))
                            .on_press(Message::SettingsCopyBrowserUrl("edge://extensions".into())),
                        button(text("brave://extensions").font(ui_medium()).size(11.0))
                            .padding([4, 9])
                            .style(move |_, st| p.secondary_button(false, st))
                            .on_press(Message::SettingsCopyBrowserUrl("brave://extensions".into())),
                        button(
                            text("about:debugging#/runtime/this-firefox")
                                .font(ui_medium())
                                .size(11.0)
                        )
                        .padding([4, 9])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::SettingsCopyBrowserUrl(
                            "about:debugging#/runtime/this-firefox".into()
                        )),
                    ]
                    .spacing(6),
                ]
                .spacing(6)
            )
            .padding(11)
            .width(Length::Fill)
            .style(move |_| p.graph_container()),
            row![
                text_input(
                    loc.tr("Browser_ExtIdPlaceholder"),
                    &app.browser_extension_id_input
                )
                .font(mono_font(Weight::Normal))
                .on_input(Message::SettingsExtensionIdChanged)
                .padding([6, 10])
                .size(FONT_SM)
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
                button(
                    text(loc.tr("Browser_InstallId"))
                        .font(ui_semibold())
                        .size(FONT_SM)
                )
                .padding([6, 12])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::SettingsInstallBrowserWithId),
                button(
                    text(loc.tr("Browser_UninstallAll"))
                        .font(ui_medium())
                        .size(FONT_SM)
                )
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsUninstallBrowsers),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            text(&app.browser_install_summary)
                .font(ui_regular())
                .size(11.5)
                .color(p.accent_vivid),
        ]
        .spacing(10),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let ext_rules_card = container(
        column![
            card_heading(p, IconKind::Tag, loc.tr("Browser_RulesTitle")),
            h_divider(p),
            themed_toggle_label(
                p,
                loc.tr("Settings_General_PromptBrowser"),
                s.prompt_on_browser_download,
                Message::SettingsTogglePromptBrowser,
            ),
            row![
                text(loc.tr("Browser_MinSizeMb"))
                    .font(ui_medium())
                    .size(p.sz(FONT_SM))
                    .color(p.text_secondary)
                    .width(Length::Fill),
                text_input("5", &app.draft_ext_min_size_text)
                    .font(mono_font(Weight::Normal))
                    .on_input(Message::SettingsExtMinSizeChanged)
                    .width(Length::Fixed(96.0))
                    .padding([6, 9])
                    .size(FONT_SM)
                    .style(move |_, st| p.text_input_style(st)),
                text("MB")
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(p.text_muted),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            text(loc.tr("Browser_MonitoredExts"))
                .font(ui_medium())
                .size(p.sz(FONT_SM))
                .color(p.text_secondary),
            text_input(
                ".zip, .rar, .7z, .mp4, .mkv, .exe, .iso...",
                &s.extension_monitored_extensions
            )
            .font(mono_font(Weight::Normal))
            .on_input(Message::SettingsExtMonitoredChanged)
            .padding([6, 10])
            .size(FONT_SM)
            .width(Length::Fill)
            .style(move |_, st| p.text_input_style(st)),
            text(loc.tr("Browser_IgnoredDomains"))
                .font(ui_medium())
                .size(p.sz(FONT_SM))
                .color(p.text_secondary),
            text_input("localhost, 127.0.0.1", &s.extension_ignored_domains)
                .font(mono_font(Weight::Normal))
                .on_input(Message::SettingsExtIgnoredChanged)
                .padding([6, 10])
                .size(FONT_SM)
                .width(Length::Fill)
                .style(move |_, st| p.text_input_style(st)),
        ]
        .spacing(9),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let web_card = container(
        column![
            card_heading(p, IconKind::Terminal, loc.tr("Settings_Int_WebTitle")),
            themed_toggle_label(
                p,
                loc.tr("Settings_Int_WebEnable"),
                s.remote_web_api_enabled,
                Message::SettingsToggleRemoteWeb,
            ),
            row![
                text(loc.tr("Settings_Int_PortLabel"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_secondary),
                text_input("17890", &app.draft_remote_port_text)
                    .on_input(Message::SettingsRemoteWebPortChanged)
                    .width(Length::Fixed(96.0))
                    .padding([6, 9])
                    .size(FONT_SM)
                    .font(mono_font(Weight::Normal))
                    .style(move |_, st| p.text_input_style(st)),
                button(
                    text(loc.tr("Settings_Int_RegenKey"))
                        .font(ui_medium())
                        .size(11.5)
                )
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsGenerateApiKey),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            text(if s.remote_web_api_key.is_empty() {
                format!(
                    "{} ({})",
                    loc.tr("Settings_Int_ApiKeyLabel"),
                    loc.tr("Settings_Int_ApiKeyNotSet")
                )
            } else {
                let prefix: String = s.remote_web_api_key.chars().take(12).collect();
                format!(
                    "{} {prefix}... ({})",
                    loc.tr("Settings_Int_ApiKeyLabel"),
                    loc.tr("Settings_Int_EncryptedRest")
                )
            })
            .font(mono_font(Weight::Normal))
            .size(11.5)
            .color(p.text_muted),
            themed_toggle_label(
                p,
                loc.tr("Settings_Int_Aria2"),
                s.enable_aria2_rpc,
                Message::SettingsToggleAria2,
            ),
            themed_toggle_label(
                p,
                loc.tr("Settings_Int_Mcp"),
                s.enable_mcp_server,
                Message::SettingsToggleMcp,
            ),
            container(
                column![
                    row![
                        text(loc.tr("Settings_Int_McpStdioTitle"))
                            .font(ui_semibold())
                            .size(FONT_MD)
                            .color(p.text_primary),
                        horizontal_space(),
                        button(
                            row![
                                icon(IconKind::Copy, 11.5, p.text_primary),
                                text(loc.tr("Settings_Int_CopyMcp"))
                                    .font(ui_medium())
                                    .size(11.5),
                            ]
                            .spacing(5)
                            .align_y(Vertical::Center)
                        )
                        .padding([5, 11])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::SettingsCopyMcpSnippet),
                    ]
                    .align_y(Vertical::Center),
                    text(format!(
                        "{}: {}   |   CLI: jdi-native-host add <url> --wait | list | pause --all | limit 2M",
                        loc.tr("Settings_Int_HelperBin"),
                        app.native_host_binary_path().display()
                    ))
                    .font(mono_font(Weight::Normal))
                    .size(11.0)
                    .color(p.text_secondary),
                ]
                .spacing(6),
            )
            .padding(12)
            .width(Length::Fill)
            .style(move |_| p.graph_container()),
        ]
        .spacing(10),
    )
    .padding(16)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let debrid_card = container(
        column![
            card_heading(p, IconKind::Bolt, loc.tr("Settings_Int_DebridTitle")),
            themed_toggle_label(
                p,
                loc.tr("Settings_Int_DebridEnable"),
                s.enable_debrid,
                Message::SettingsToggleDebrid,
            ),
            row![
                text(loc.tr("Settings_Int_ProviderLabel"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_secondary),
                text_input(
                    "RealDebrid / AllDebrid / Premiumize / TorBox",
                    &s.debrid_provider
                )
                .on_input(Message::SettingsDebridProviderChanged)
                .width(Length::Fixed(230.0))
                .padding([6, 9])
                .size(FONT_SM)
                .style(move |_, st| p.text_input_style(st)),
                text(loc.tr("Settings_Int_ApiKeyLabel"))
                    .font(ui_medium())
                    .size(FONT_SM)
                    .color(p.text_secondary),
                text_input(loc.tr("Settings_Int_EncryptedRest"), &s.debrid_api_key)
                    .secure(true)
                    .on_input(Message::SettingsDebridKeyChanged)
                    .width(Length::Fill)
                    .padding([6, 9])
                    .size(FONT_SM)
                    .style(move |_, st| p.text_input_style(st)),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
        ]
        .spacing(10),
    )
    .padding(16)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![browser_card, ext_rules_card, web_card, debrid_card]
        .spacing(14)
        .into()
}

fn tab_updates(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    let cur_ver = format!("v{}", env!("CARGO_PKG_VERSION"));
    let latest_ver = app
        .update_info
        .as_ref()
        .map(|u| format!("v{}", u.latest_version))
        .unwrap_or_else(|| "—".to_string());
    let has_update = app
        .update_info
        .as_ref()
        .is_some_and(|u| u.is_update_available);
    let status_txt = app
        .update_info
        .as_ref()
        .map(|u| u.status_message.clone())
        .unwrap_or_else(|| format!("JustDownIt V2 {cur_ver}"));

    let ui = &app.app_update_ui;
    let (release_title, published_txt, asset_txt, sha_preview, notes_txt, rel_url) =
        if let Some(info) = &app.update_info {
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
                info.release_page_url.clone(),
            )
        } else {
            (
                format!("JustDownIt V2 {cur_ver}"),
                "—".to_string(),
                "—".to_string(),
                "—".to_string(),
                loc.tr("Update_NoNotes").to_string(),
                "https://github.com/longtygu/JustDownIt_V2_Rust/releases".to_string(),
            )
        };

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
                    .color(p.text_muted)
                    .wrapping(iced::widget::text::Wrapping::None),
                text(value)
                    .font(ui_bold())
                    .size(12.5)
                    .color(color)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(2),
        )
        .padding([7, 10])
        .width(Length::Fill)
        .style(move |_| p.inner_card_container())
        .into()
    };

    let is_downloading = matches!(
        ui.stage,
        UpdateTransferStage::Downloading | UpdateTransferStage::VerifyingSha256
    );
    let can_install = ui.stage == UpdateTransferStage::Completed && ui.downloaded_path.is_some();
    // Strict duplicate-version guard: Download is ONLY enabled when a newer version exists!
    let can_download = !is_downloading
        && has_update
        && app
            .update_info
            .as_ref()
            .is_some_and(|i| i.is_update_available && i.download_url.is_some());

    let primary_upd_btn: Element<'_, Message> = if can_install {
        button(
            row![
                icon(IconKind::CheckCircle, 13.0, Color::WHITE),
                text(loc.tr("Update_InstallNow"))
                    .font(ui_bold())
                    .size(FONT_SM)
                    .color(Color::WHITE)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([7, 15])
        .style(move |_, st| p.colored_button(p.success, st))
        .on_press(Message::AppUpdateInstallNow)
        .into()
    } else if is_downloading {
        button(
            row![
                icon(IconKind::Close, 12.5, Color::WHITE),
                text(loc.tr("Update_Cancel"))
                    .font(ui_semibold())
                    .size(FONT_SM)
                    .color(Color::WHITE)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([7, 15])
        .style(move |_, st| p.colored_button(p.danger, st))
        .on_press(Message::AppUpdateCancelDownload)
        .into()
    } else {
        let mut b = button(
            row![
                icon(IconKind::Download, 13.0, Color::WHITE),
                text(loc.tr("Update_BtnDownloadShort"))
                    .font(ui_bold())
                    .size(FONT_SM)
                    .color(Color::WHITE)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(6)
            .align_y(Vertical::Center),
        )
        .padding([7, 15])
        .style(move |_, st| p.primary_button(st));
        if can_download {
            b = b.on_press(Message::AppUpdateStartDownload);
        }
        b.into()
    };

    let mut upd_log_col = Column::new().spacing(2);
    if ui.logs.is_empty() {
        upd_log_col = upd_log_col.push(
            text(status_txt)
                .font(ui_regular())
                .size(11.0)
                .color(p.text_muted),
        );
    } else {
        for line in ui.logs.iter().rev() {
            upd_log_col = upd_log_col.push(
                text(line)
                    .font(mono_font(Weight::Normal))
                    .size(10.8)
                    .color(p.text_secondary),
            );
        }
    }

    let show_new_banner = has_update || is_downloading || can_install;
    let drawer_open = app.update_details_expanded || is_downloading || can_install;

    let mut update_card_col = Column::new().spacing(10).push(
        row![
            card_heading(p, IconKind::Refresh, loc.tr("Settings_Upd_Title")),
            horizontal_space(),
            container(
                text(if has_update {
                    format!("{cur_ver} -> {latest_ver}")
                } else {
                    cur_ver.clone()
                })
                .font(ui_semibold())
                .size(11.0)
                .color(if has_update {
                    p.success
                } else {
                    p.accent_vivid
                })
                .wrapping(iced::widget::text::Wrapping::None)
            )
            .padding([3, 10])
            .width(Length::Shrink)
            .style(move |_| {
                let c = if has_update { p.success } else { p.accent };
                p.badge_container(with_alpha(c, 0.16), c)
            }),
            container(
                text(stage_label)
                    .font(ui_semibold())
                    .size(11.0)
                    .color(stage_color)
                    .wrapping(iced::widget::text::Wrapping::None)
            )
            .padding([3, 10])
            .width(Length::Shrink)
            .style(move |_| p.badge_container(with_alpha(stage_color, 0.16), stage_color)),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    );
    update_card_col = update_card_col.push(h_divider(p));

    if !show_new_banner {
        let is_failed = ui.stage == UpdateTransferStage::Failed;
        let is_checking = ui.stage == UpdateTransferStage::Checking;
        let (banner_icon, banner_color, banner_title, banner_sub) = if is_failed {
            (
                IconKind::AlertCircle,
                p.danger,
                loc.tr("Update_StageFailed").to_string(),
                if ui.status_message.trim().is_empty() {
                    format!("JustDownIt V2 {cur_ver}")
                } else {
                    ui.status_message.clone()
                },
            )
        } else if is_checking {
            (
                IconKind::Refresh,
                p.accent_vivid,
                loc.tr("Update_StageChecking").to_string(),
                format!("JustDownIt V2 {cur_ver} · GitHub Releases"),
            )
        } else {
            (
                IconKind::CheckCircle,
                p.success,
                loc.tr("Update_AlreadyLatestBanner").to_string(),
                format!("JustDownIt V2 {cur_ver}"),
            )
        };

        // Collapsed status banner when up to date / checking / failed (prevents clutter & duplicate download)
        let latest_banner = container(
            row![
                container(icon(banner_icon, 16.0, banner_color))
                    .width(Length::Fixed(32.0))
                    .height(Length::Fixed(32.0))
                    .center_x(Length::Fixed(32.0))
                    .center_y(Length::Fixed(32.0))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(with_alpha(banner_color, 0.16))),
                        text_color: None,
                        border: Border {
                            color: with_alpha(banner_color, 0.42),
                            width: 1.0,
                            radius: 999.0.into(),
                        },
                        shadow: Shadow::default(),
                    }),
                column![
                    text(banner_title)
                        .font(ui_bold())
                        .size(p.sz(FONT_MD))
                        .color(p.text_primary),
                    text(banner_sub)
                        .font(ui_regular())
                        .size(11.5)
                        .color(p.text_secondary),
                ]
                .spacing(2)
                .width(Length::Fill),
                button(
                    row![
                        icon(IconKind::Refresh, 12.5, p.text_primary),
                        text(loc.tr("Settings_Upd_CheckApp"))
                            .font(ui_medium())
                            .size(FONT_SM)
                            .wrapping(iced::widget::text::Wrapping::None),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center)
                )
                .padding([7, 13])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsCheckAppUpdate),
                button(
                    text(loc.tr("Settings_Upd_OpenRepo"))
                        .font(ui_medium())
                        .size(FONT_SM)
                        .wrapping(iced::widget::text::Wrapping::None)
                )
                .padding([7, 13])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::OpenExternalUrl(rel_url)),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
        )
        .padding([12, 14])
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(with_alpha(
                banner_color,
                if p.is_dark { 0.11 } else { 0.08 },
            ))),
            text_color: Some(p.text_primary),
            border: Border {
                color: with_alpha(banner_color, 0.45),
                width: 1.0,
                radius: 10.0.into(),
            },
            shadow: Shadow::default(),
        });
        update_card_col = update_card_col.push(latest_banner);
    } else {
        // Vibrant Neon Pulsing Banner ("Ting ting! Đã có phiên bản mới!")
        let phase = app.update_neon_phase;
        let pulse = (phase.sin() * 0.5 + 0.5).clamp(0.0, 1.0);
        let neon_c1 = if p.is_dark {
            Color::from_rgb8(0x22, 0xD3, 0xEE) // Neon Cyan
        } else {
            Color::from_rgb8(0x02, 0x84, 0xC7) // Vivid Deep Cyan (high contrast on light)
        };
        let neon_c2 = if p.is_dark {
            Color::from_rgb8(0xF4, 0x72, 0xB6) // Neon Pink
        } else {
            Color::from_rgb8(0xDB, 0x27, 0x77) // Vivid Magenta (high contrast on light)
        };
        let neon_c3 = if p.is_dark {
            Color::from_rgb8(0x4A, 0xDE, 0x80) // Neon Lime
        } else {
            Color::from_rgb8(0x05, 0x96, 0x69) // Vivid Emerald
        };
        let neon_text = if pulse < 0.5 {
            mix(neon_c1, neon_c2, pulse * 2.0)
        } else {
            mix(neon_c2, neon_c3, (pulse - 0.5) * 2.0)
        };
        let neon_border = with_alpha(neon_text, 0.55 + 0.40 * pulse);
        let neon_bg = with_alpha(neon_text, if p.is_dark { 0.14 } else { 0.08 });

        let neon_banner = container(
            column![
                row![
                    container(icon(IconKind::Sparkle, 16.0, neon_text))
                        .width(Length::Fixed(34.0))
                        .height(Length::Fixed(34.0))
                        .center_x(Length::Fixed(34.0))
                        .center_y(Length::Fixed(34.0))
                        .style(move |_| container::Style {
                            background: Some(Background::Color(with_alpha(neon_text, 0.18))),
                            text_color: None,
                            border: Border {
                                color: neon_border,
                                width: 1.2,
                                radius: 999.0.into(),
                            },
                            shadow: Shadow::default(),
                        }),
                    column![
                        text(loc.tr("Update_NewAvailableBanner"))
                            .font(ui_bold())
                            .size(p.sz(FONT_SUBTITLE))
                            .color(neon_text),
                        text(format!("{release_title}  ({cur_ver} -> {latest_ver})"))
                            .font(ui_medium())
                            .size(11.5)
                            .color(p.text_secondary),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                ]
                .spacing(10)
                .align_y(Vertical::Center),
                row![
                    primary_upd_btn,
                    button(
                        row![
                            icon(
                                if drawer_open {
                                    IconKind::ChevronUp
                                } else {
                                    IconKind::ChevronDown
                                },
                                12.0,
                                p.text_primary
                            ),
                            text(loc.tr("Update_BtnDetailsShort"))
                                .font(ui_semibold())
                                .size(FONT_SM)
                                .wrapping(iced::widget::text::Wrapping::None),
                        ]
                        .spacing(6)
                        .align_y(Vertical::Center)
                    )
                    .padding([7, 14])
                    .style(move |_, st| p.secondary_button(drawer_open, st))
                    .on_press(Message::ToggleUpdateDetailsExpanded),
                    horizontal_space(),
                    button(
                        row![
                            icon(IconKind::Refresh, 12.0, p.text_primary),
                            text(loc.tr("Settings_Upd_CheckApp"))
                                .font(ui_medium())
                                .size(11.5)
                                .wrapping(iced::widget::text::Wrapping::None),
                        ]
                        .spacing(5)
                        .align_y(Vertical::Center)
                    )
                    .padding([6, 11])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::SettingsCheckAppUpdate),
                    button(
                        text(loc.tr("Settings_Upd_OpenRepo"))
                            .font(ui_medium())
                            .size(11.5)
                            .wrapping(iced::widget::text::Wrapping::None)
                    )
                    .padding([6, 11])
                    .style(move |_, st| p.secondary_button(false, st))
                    .on_press(Message::OpenExternalUrl(rel_url)),
                ]
                .spacing(8)
                .align_y(Vertical::Center),
            ]
            .spacing(10),
        )
        .padding([12, 14])
        .width(Length::Fill)
        .style(move |_| container::Style {
            background: Some(Background::Color(neon_bg)),
            text_color: Some(p.text_primary),
            border: Border {
                color: neon_border,
                width: 1.5,
                radius: 10.0.into(),
            },
            shadow: Shadow::default(),
        });

        update_card_col = update_card_col.push(neon_banner);

        if drawer_open {
            // Expandable Update Details + Live Waveform Progress Chart showing % & speed
            let details_drawer = container(
                column![
                    row![
                        image::Image::new(app_icon_handle())
                            .width(Length::Fixed(28.0))
                            .height(Length::Fixed(28.0))
                            .content_fit(ContentFit::Contain),
                        column![
                            text(release_title)
                                .font(ui_bold())
                                .size(p.sz(FONT_MD))
                                .color(p.text_primary),
                            text(format!(
                                "{} {published_txt}   ·   {} {asset_txt}   ·   SHA-256: {sha_preview}",
                                loc.tr("Update_PublishedLabel"),
                                loc.tr("Update_AssetLabel")
                            ))
                            .font(ui_regular())
                            .size(11.0)
                            .color(p.text_secondary),
                        ]
                        .spacing(2)
                        .width(Length::Fill),
                    ]
                    .spacing(10)
                    .align_y(Vertical::Center),
                    container(
                        scrollable(
                            container(
                                text(notes_txt)
                                    .font(ui_regular())
                                    .size(11.5)
                                    .color(p.text_secondary)
                            )
                            .padding([4, 6])
                        )
                        .height(Length::Fixed(104.0))
                        .style(move |_, st| p.scrollable_style(st))
                    )
                    .padding(6)
                    .width(Length::Fill)
                    .style(move |_| p.graph_container()),
                    // Live Waveform + Progress Chart showing BOTH wave throughput & live %
                    stack![
                        waveform_progress_speed_graph(
                            &ui.speed_samples,
                            pct,
                            app.update_neon_phase,
                            82.0,
                            neon_text,
                            p.card_border,
                            p.graph_bg,
                        ),
                        container(
                            row![
                                container(
                                    text(format!("{pct:.1}%"))
                                        .font(ui_bold())
                                        .size(12.0)
                                        .color(Color::WHITE)
                                        .wrapping(iced::widget::text::Wrapping::None)
                                )
                                .padding([3, 9])
                                .style(|_| container::Style {
                                    background: Some(Background::Color(Color::from_rgba8(
                                        15, 23, 42, 0.78
                                    ))),
                                    text_color: Some(Color::WHITE),
                                    border: Border {
                                        color: Color::TRANSPARENT,
                                        width: 0.0,
                                        radius: 6.0.into(),
                                    },
                                    shadow: Shadow::default(),
                                }),
                                horizontal_space(),
                                container(
                                    text(speed_txt.clone())
                                        .font(ui_bold())
                                        .size(11.5)
                                        .color(Color::from_rgb8(0x7D, 0xD3, 0xFC))
                                        .wrapping(iced::widget::text::Wrapping::None)
                                )
                                .padding([3, 9])
                                .style(|_| container::Style {
                                    background: Some(Background::Color(Color::from_rgba8(
                                        15, 23, 42, 0.74
                                    ))),
                                    text_color: Some(Color::WHITE),
                                    border: Border {
                                        color: Color::TRANSPARENT,
                                        width: 0.0,
                                        radius: 6.0.into(),
                                    },
                                    shadow: Shadow::default(),
                                }),
                            ]
                            .align_y(Vertical::Center),
                        )
                        .padding([6, 8])
                        .width(Length::Fill),
                    ],
                    progress_bar(0.0..=100.0, pct)
                        .height(Length::Fixed(6.0))
                        .width(Length::Fill)
                        .style(move |_| p.progress_bar_style()),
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
                    container(
                        scrollable(upd_log_col)
                            .height(Length::Fixed(56.0))
                            .style(move |_, st| p.scrollable_style(st))
                    )
                    .padding([5, 8])
                    .width(Length::Fill)
                    .style(move |_| p.graph_container()),
                ]
                .spacing(9),
            )
            .padding(12)
            .width(Length::Fill)
            .style(move |_| p.inner_card_container());
            update_card_col = update_card_col.push(details_drawer);
        }
    }

    let app_update_card = container(update_card_col)
        .padding(p.card_padding)
        .width(Length::Fill)
        .style(move |_| p.card_container());

    // Expanded Companion Tools Table (6 tools: Name / Size / Version / Compatibility / Download-Repair-Delete)
    let table_header = container(
        row![
            text(loc.tr("Tools_ColName"))
                .font(ui_bold())
                .size(11.0)
                .color(p.text_muted)
                .width(Length::FillPortion(4)),
            text(loc.tr("Tools_ColSize"))
                .font(ui_bold())
                .size(11.0)
                .color(p.text_muted)
                .width(Length::Fixed(82.0)),
            text(loc.tr("Tools_ColVersion"))
                .font(ui_bold())
                .size(11.0)
                .color(p.text_muted)
                .width(Length::Fixed(108.0)),
            text(loc.tr("Tools_ColCompat"))
                .font(ui_bold())
                .size(11.0)
                .color(p.text_muted)
                .width(Length::FillPortion(3)),
            text(loc.tr("Tools_ColActions"))
                .font(ui_bold())
                .size(11.0)
                .color(p.text_muted)
                .width(Length::Fixed(186.0)),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .padding([6, 10])
    .width(Length::Fill)
    .style(move |_| p.graph_container());

    let mut tools_list = Column::new().spacing(7);
    for &tool_id in ManagedToolId::ALL {
        let info = app.managed_tools.iter().find(|t| t.id == tool_id);
        let busy_label = app.tool_busy.get(&tool_id).cloned();

        let (size_txt, ver_txt, compat, compat_note, arch_txt, is_installed, can_dl, can_del) =
            if let Some(t) = info {
                (
                    if t.size_bytes > 0 {
                        format_bytes(t.size_bytes as i64)
                    } else {
                        "—".to_string()
                    },
                    t.version.clone().unwrap_or_else(|| "—".to_string()),
                    t.compatibility,
                    t.compatibility_note.clone(),
                    t.arch_label.clone(),
                    t.is_installed,
                    t.can_download,
                    t.can_delete,
                )
            } else {
                let installed_fallback = match tool_id {
                    ManagedToolId::YtDlp => app.yt_dlp_installed,
                    ManagedToolId::Ffmpeg => app.ffmpeg_installed,
                    _ => false,
                };
                (
                    "—".to_string(),
                    "—".to_string(),
                    if installed_fallback {
                        ToolCompatibility::Healthy
                    } else {
                        ToolCompatibility::Missing
                    },
                    if app.tools_scanning {
                        "Scanning...".to_string()
                    } else {
                        "—".to_string()
                    },
                    format!("{}/{}", std::env::consts::OS, std::env::consts::ARCH),
                    installed_fallback,
                    true,
                    installed_fallback,
                )
            };

        let (badge_txt, badge_color) = match compat {
            ToolCompatibility::Healthy => (loc.tr("Tools_StatusHealthy"), p.success),
            ToolCompatibility::Warning => (loc.tr("Tools_StatusWarning"), p.warning),
            ToolCompatibility::Incompatible => (loc.tr("Tools_StatusIncompatible"), p.danger),
            ToolCompatibility::Missing => (loc.tr("Tools_StatusMissing"), p.text_muted),
        };

        let actions_row: Element<'_, Message> = if let Some(busy) = busy_label {
            container(
                text(busy)
                    .font(ui_semibold())
                    .size(11.0)
                    .color(p.accent_vivid),
            )
            .width(Length::Fixed(186.0))
            .padding([5, 8])
            .style(move |_| p.badge_container(with_alpha(p.accent, 0.14), p.accent_vivid))
            .into()
        } else {
            let mut btn_dl = button(
                text(loc.tr("Tools_BtnDownload"))
                    .font(ui_semibold())
                    .size(11.0)
                    .color(Color::WHITE),
            )
            .padding([5, 9])
            .style(move |_, st| p.primary_button(st));
            if can_dl {
                btn_dl = btn_dl.on_press(Message::SettingsToolDownload(tool_id));
            } else {
                btn_dl =
                    btn_dl.on_press(Message::OpenExternalUrl(tool_id.official_url().to_string()));
            }

            let mut btn_repair = button(
                text(loc.tr("Tools_BtnRepair"))
                    .font(ui_semibold())
                    .size(11.0),
            )
            .padding([5, 9])
            .style(move |_, st| p.secondary_button(false, st));
            if can_dl {
                btn_repair = btn_repair.on_press(Message::SettingsToolRepair(tool_id));
            }

            let mut btn_del = button(
                text(loc.tr("Tools_BtnDelete"))
                    .font(ui_semibold())
                    .size(11.0),
            )
            .padding([5, 9])
            .style(move |_, st| p.colored_button(p.danger, st));
            if can_del && is_installed {
                btn_del = btn_del.on_press(Message::SettingsToolDelete(tool_id));
            }

            row![btn_dl, btn_repair, btn_del]
                .spacing(5)
                .width(Length::Fixed(186.0))
                .align_y(Vertical::Center)
                .into()
        };

        tools_list = tools_list.push(
            container(
                row![
                    column![
                        text(tool_id.display_name())
                            .font(ui_bold())
                            .size(p.sz(FONT_MD))
                            .color(p.text_primary),
                        text(loc.tr(tool_id.role_key()))
                            .font(ui_regular())
                            .size(10.5)
                            .color(p.text_secondary),
                    ]
                    .spacing(2)
                    .width(Length::FillPortion(4)),
                    text(size_txt)
                        .font(mono_font(Weight::Normal))
                        .size(11.5)
                        .color(p.text_primary)
                        .width(Length::Fixed(82.0)),
                    text(ver_txt)
                        .font(mono_font(Weight::Normal))
                        .size(11.0)
                        .color(p.text_secondary)
                        .width(Length::Fixed(108.0)),
                    column![
                        container(
                            text(badge_txt)
                                .font(ui_semibold())
                                .size(10.5)
                                .color(badge_color)
                        )
                        .padding([2, 8])
                        .style(
                            move |_| p.badge_container(with_alpha(badge_color, 0.14), badge_color)
                        ),
                        text(format!("{arch_txt} · {compat_note}"))
                            .font(ui_regular())
                            .size(10.0)
                            .color(p.text_muted),
                    ]
                    .spacing(3)
                    .width(Length::FillPortion(3)),
                    actions_row,
                ]
                .spacing(8)
                .align_y(Vertical::Center),
            )
            .padding([9, 10])
            .width(Length::Fill)
            .style(move |_| p.inner_card_container()),
        );

        // Expandable mini grid speed chart & progress drawer directly underneath EVERY active tool
        // independently (supports 5–6 simultaneous downloads without state desync).
        // Each drawer collapses & hides immediately when that specific tool finishes.
        if let Some(tr) = app.active_tool_transfers.get(&tool_id) {
            let stage_txt = match tr.progress.stage {
                ToolTransferStage::Resolving => loc.tr("Tools_Drawer_Stage_Resolving"),
                ToolTransferStage::Downloading => loc.tr("Tools_Drawer_Stage_Downloading"),
                ToolTransferStage::Verifying => loc.tr("Tools_Drawer_Stage_Verifying"),
                ToolTransferStage::Extracting => loc.tr("Tools_Drawer_Stage_Extracting"),
                ToolTransferStage::Completed => loc.tr("Tools_Drawer_Stage_Completed"),
                ToolTransferStage::Failed => loc.tr("Tools_Drawer_Stage_Failed"),
                ToolTransferStage::Idle => "",
            };
            let speed_txt = format!("{}/s", format_bytes(tr.progress.speed_bps as i64));
            let bytes_txt = if tr.progress.total_bytes > 0 {
                format!(
                    "{} / {}",
                    format_bytes(tr.progress.downloaded_bytes as i64),
                    format_bytes(tr.progress.total_bytes as i64)
                )
            } else if tr.progress.downloaded_bytes > 0 {
                format_bytes(tr.progress.downloaded_bytes as i64)
            } else {
                "—".to_string()
            };
            let samples = tr.speed_samples();
            let pct = tr.progress.percent.clamp(0.0, 100.0);
            let drawer_t = app.tool_drawer_anim_t.get(&tool_id).copied().unwrap_or(1.0);
            let drawer_h = (132.0 * drawer_t.clamp(0.0, 1.0)).max(1.0);

            let drawer_inner = container(
                column![
                    row![
                        text(format!(
                            "{stage_txt}   ·   {}",
                            loc.tr("Tools_Drawer_LiveSpeed")
                        ))
                        .font(ui_semibold())
                        .size(11.0)
                        .color(p.text_primary),
                        horizontal_space(),
                        text(speed_txt)
                            .font(mono_font(Weight::Bold))
                            .size(11.5)
                            .color(p.accent_vivid),
                        text(format!("{pct:.1}%"))
                            .font(mono_font(Weight::Bold))
                            .size(11.5)
                            .color(p.success),
                        button(
                            text(loc.tr("Tools_BtnCancel"))
                                .font(ui_semibold())
                                .size(10.5)
                        )
                        .padding([3, 8])
                        .style(move |_, st| p.colored_button(p.danger, st))
                        .on_press(Message::SettingsToolCancel(tool_id)),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                    telemetry_chart(
                        &samples,
                        None,
                        68.0,
                        app.active_chart_style(),
                        p.accent_vivid,
                        p.card_border,
                        p.graph_bg,
                    ),
                    row![
                        container(
                            progress_bar(0.0..=100.0, pct)
                                .height(Length::Fixed(7.0))
                                .style(move |_| p.progress_bar_style())
                        )
                        .width(Length::Fill),
                        text(bytes_txt)
                            .font(mono_font(Weight::Normal))
                            .size(10.5)
                            .color(p.text_secondary),
                    ]
                    .spacing(10)
                    .align_y(Vertical::Center),
                ]
                .spacing(6),
            )
            .padding([8, 12])
            .width(Length::Fill)
            .style(move |_| p.graph_container());

            let animated_drawer = if drawer_t >= 0.995 {
                drawer_inner
            } else {
                container(drawer_inner)
                    .width(Length::Fill)
                    .height(Length::Fixed(drawer_h))
                    .clip(true)
            };
            tools_list = tools_list.push(animated_drawer);
        } else if let Some(err_msg) = app.tool_errors.get(&tool_id) {
            let err_short: String = err_msg.chars().take(160).collect();
            tools_list = tools_list.push(
                container(
                    row![
                        icon(IconKind::AlertCircle, 13.0, p.danger),
                        text(err_short)
                            .font(ui_regular())
                            .size(11.0)
                            .color(p.danger)
                            .width(Length::Fill),
                        button(
                            text(loc.tr("Tools_BtnRetry"))
                                .font(ui_semibold())
                                .size(10.5)
                                .color(Color::WHITE)
                        )
                        .padding([4, 9])
                        .style(move |_, st| p.primary_button(st))
                        .on_press(Message::SettingsToolDownload(tool_id)),
                        button(
                            text(loc.tr("Tools_BtnDismiss"))
                                .font(ui_semibold())
                                .size(10.5)
                        )
                        .padding([4, 8])
                        .style(move |_, st| p.secondary_button(false, st))
                        .on_press(Message::SettingsToolDismissError(tool_id)),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                )
                .padding([7, 11])
                .width(Length::Fill)
                .style(move |_| p.badge_container(with_alpha(p.danger, 0.12), p.danger)),
            );
        }
    }

    let tools_card = container(
        column![
            row![
                column![
                    card_heading(p, IconKind::Sparkle, loc.tr("Tools_Section_Title")),
                    text(loc.tr("Tools_Section_Sub"))
                        .font(ui_regular())
                        .size(11.5)
                        .color(p.text_secondary),
                ]
                .spacing(3)
                .width(Length::Fill),
                button(
                    row![
                        icon(IconKind::Refresh, 12.5, p.text_primary),
                        text(if app.tools_scanning {
                            "..."
                        } else {
                            loc.tr("Tools_RescanBtn")
                        })
                        .font(ui_semibold())
                        .size(FONT_SM),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center)
                )
                .padding([7, 13])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsScanTools),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
            h_divider(p),
            table_header,
            tools_list,
        ]
        .spacing(10),
    )
    .padding(p.card_padding)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![app_update_card, tools_card].spacing(14).into()
}

fn tab_diagnostics(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;

    let is_perf = app.diagnostics_sub_tab == DiagnosticsSubTab::Performance;
    let sub_tabs = container(
        row![
            button(
                row![
                    icon(
                        IconKind::Activity,
                        13.5,
                        if is_perf {
                            Color::WHITE
                        } else {
                            p.accent_vivid
                        }
                    ),
                    text(loc.tr("Diag_SubTab_Performance"))
                        .font(if is_perf { ui_bold() } else { ui_semibold() })
                        .size(12.0)
                        .wrapping(iced::widget::text::Wrapping::None),
                ]
                .spacing(6)
                .align_y(Vertical::Center)
            )
            .padding([7, 16])
            .style(move |_, st| p.segmented_pill_button(is_perf, p.accent, 7.0, st))
            .on_press(Message::SetDiagnosticsSubTab(
                DiagnosticsSubTab::Performance
            )),
            button(
                row![
                    icon(
                        IconKind::Terminal,
                        13.5,
                        if !is_perf {
                            Color::WHITE
                        } else {
                            p.text_secondary
                        }
                    ),
                    text(loc.tr("Diag_SubTab_StorageLogs"))
                        .font(if !is_perf { ui_bold() } else { ui_semibold() })
                        .size(12.0)
                        .wrapping(iced::widget::text::Wrapping::None),
                ]
                .spacing(6)
                .align_y(Vertical::Center)
            )
            .padding([7, 16])
            .style(move |_, st| p.segmented_pill_button(!is_perf, p.accent, 7.0, st))
            .on_press(Message::SetDiagnosticsSubTab(
                DiagnosticsSubTab::StorageLogs
            )),
            horizontal_space(),
        ]
        .spacing(4)
        .align_y(Vertical::Center),
    )
    .padding(4)
    .width(Length::Fill)
    .style(move |_| p.segmented_track_container(10.0));

    if is_perf {
        let hw = &app.hardware_info;
        let snap = &app.latest_resource_snap;
        let chart_style = app.active_chart_style();
        let portable = app.boot.paths.is_portable_mode();

        let total_ram_bytes = snap.system_ram_total_bytes.max(hw.total_ram_bytes);
        let used_ram_bytes = snap.system_ram_used_bytes;
        let ram_pct = if total_ram_bytes > 0 {
            (used_ram_bytes as f64 / total_ram_bytes as f64 * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let app_ram_pct = if total_ram_bytes > 0 {
            (snap.app_ram_bytes as f64 / total_ram_bytes as f64 * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let cpu_clock = hw
            .cpu_mhz
            .map(|mhz| format!(" · {:.2} GHz", mhz as f64 / 1000.0))
            .unwrap_or_default();
        let renderer_name = if app.settings.enable_gpu_acceleration {
            "GPU (wgpu)"
        } else {
            "CPU (tiny-skia)"
        };
        let storage_mode_name = if portable {
            loc.tr("Diag_Storage_Portable")
        } else {
            loc.tr("Diag_Storage_UserAppData")
        };

        let spec_cell = |ic: IconKind,
                         ic_col: Color,
                         label: &'static str,
                         primary: String,
                         sub: String|
         -> Element<'_, Message> {
            container(
                column![
                    row![
                        icon(ic, 13.0, ic_col),
                        text(label)
                            .font(ui_semibold())
                            .size(11.0)
                            .color(p.text_muted),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center),
                    text(primary)
                        .font(ui_semibold())
                        .size(12.5)
                        .color(p.text_primary),
                    text(sub).size(11.0).color(p.text_secondary),
                ]
                .spacing(4),
            )
            .padding([10, 12])
            .width(Length::FillPortion(1))
            .style(move |_| p.inner_card_container())
            .into()
        };

        let hw_card = container(
            column![
                row![
                    card_heading(p, IconKind::Layers, loc.tr("Diag_Perf_SysSpecTitle")),
                    horizontal_space(),
                    container(
                        text(format!(
                            "PID {}  ·  {} {}",
                            hw.pid,
                            loc.tr("Diag_Perf_Uptime"),
                            format_uptime(snap.uptime_secs)
                        ))
                        .font(mono_font(Weight::Normal))
                        .size(10.5)
                        .color(p.accent_vivid)
                    )
                    .padding([3, 9])
                    .style(move |_| p.badge_container(with_alpha(p.accent, 0.14), p.accent_vivid)),
                ]
                .align_y(Vertical::Center),
                h_divider(p),
                row![
                    spec_cell(
                        IconKind::Info,
                        Color::from_rgb8(0x38, 0xBD, 0xF8),
                        loc.tr("Diag_Perf_SpecOs"),
                        hw.os_name.clone(),
                        format!("{}  ·  {}", hw.os_version, hw.arch),
                    ),
                    spec_cell(
                        IconKind::Bolt,
                        Color::from_rgb8(0x0E, 0xA5, 0xE9),
                        loc.tr("Diag_Perf_SpecCpu"),
                        hw.cpu_model.clone(),
                        format!(
                            "{} {}{}",
                            hw.logical_cores,
                            loc.tr("Diag_Perf_LogicalCores"),
                            cpu_clock
                        ),
                    ),
                ]
                .spacing(10),
                row![
                    spec_cell(
                        IconKind::Activity,
                        Color::from_rgb8(0x8B, 0x5C, 0xF6),
                        loc.tr("Diag_Perf_SpecRam"),
                        format_bytes(total_ram_bytes as i64),
                        if used_ram_bytes > 0 {
                            format!(
                                "{}: {} ({ram_pct:.0}%)",
                                loc.tr("Diag_Perf_RamUsed"),
                                format_bytes(used_ram_bytes as i64)
                            )
                        } else {
                            loc.tr("Diag_Perf_Sampling").to_string()
                        },
                    ),
                    spec_cell(
                        IconKind::Palette,
                        Color::from_rgb8(0x10, 0xB9, 0x81),
                        loc.tr("Diag_Perf_SpecGpu"),
                        hw.gpu_name.clone(),
                        format!(
                            "{}: {renderer_name}  ·  {storage_mode_name}",
                            loc.tr("Diag_Perf_Renderer")
                        ),
                    ),
                ]
                .spacing(10),
            ]
            .spacing(10),
        )
        .padding(p.card_padding)
        .width(Length::Fill)
        .style(move |_| p.card_container());

        // Task Manager 2x2 live resource telemetry grid for JustDownIt V2
        let cpu_samples: Vec<f64> = app.perf_cpu_history.iter().copied().collect();
        let ram_samples: Vec<f64> = app.perf_ram_mb_history.iter().copied().collect();
        let net_samples: Vec<f64> = app.speed_history.iter().copied().collect();
        let disk_samples: Vec<f64> = app.perf_disk_io_history.iter().copied().collect();

        let ram_max_scale = ram_samples
            .iter()
            .copied()
            .fold(64.0_f64, f64::max)
            .mul_add(1.25, 0.0);

        let tm_card = |title: &'static str,
                       big_val: String,
                       sub_left: String,
                       sub_right: String,
                       line_col: Color,
                       samples: &[f64],
                       max_scale: Option<f64>|
         -> Element<'_, Message> {
            container(
                column![
                    row![
                        row![
                            container(horizontal_space())
                                .width(Length::Fixed(8.0))
                                .height(Length::Fixed(8.0))
                                .style(move |_| p.status_dot_container(line_col)),
                            text(title)
                                .font(ui_semibold())
                                .size(12.0)
                                .color(p.text_primary),
                        ]
                        .spacing(6)
                        .align_y(Vertical::Center),
                        horizontal_space(),
                        text(big_val)
                            .font(mono_font(Weight::Bold))
                            .size(14.0)
                            .color(line_col),
                    ]
                    .align_y(Vertical::Center),
                    telemetry_chart(
                        samples,
                        max_scale,
                        92.0,
                        chart_style,
                        line_col,
                        with_alpha(p.card_border, 0.60),
                        p.graph_bg,
                    ),
                    row![
                        text(sub_left).size(10.5).color(p.text_secondary),
                        horizontal_space(),
                        text(sub_right)
                            .font(mono_font(Weight::Normal))
                            .size(10.5)
                            .color(p.text_muted),
                    ]
                    .align_y(Vertical::Center),
                ]
                .spacing(6),
            )
            .padding([10, 12])
            .width(Length::FillPortion(1))
            .style(move |_| p.inner_card_container())
            .into()
        };

        let cpu_col = Color::from_rgb8(0x0E, 0xA5, 0xE9);
        let ram_col = Color::from_rgb8(0x8B, 0x5C, 0xF6);
        let net_col = Color::from_rgb8(0x10, 0xB9, 0x81);
        let disk_col = Color::from_rgb8(0xF5, 0x9E, 0x0B);

        let disk_total_bps = snap.disk_read_bps + snap.disk_write_bps;
        let app_res_card = container(
            column![
                row![
                    card_heading(p, IconKind::Activity, loc.tr("Diag_Perf_AppResTitle")),
                    horizontal_space(),
                    text(loc.tr("Diag_Perf_LiveInterval"))
                        .size(11.0)
                        .color(p.text_muted),
                ]
                .align_y(Vertical::Center),
                h_divider(p),
                row![
                    tm_card(
                        loc.tr("Diag_Perf_CpuCard"),
                        format!("{:.1}%", snap.app_cpu_pct),
                        format!(
                            "{}: {:.1}%",
                            loc.tr("Diag_Perf_SysCpu"),
                            snap.system_cpu_pct
                        ),
                        if snap.thread_count > 0 {
                            format!("{} {}", snap.thread_count, loc.tr("Diag_Perf_Threads"))
                        } else {
                            format!("{} {}", hw.logical_cores, loc.tr("Diag_Perf_LogicalCores"))
                        },
                        cpu_col,
                        &cpu_samples,
                        Some(100.0),
                    ),
                    tm_card(
                        loc.tr("Diag_Perf_RamCard"),
                        format_bytes(snap.app_ram_bytes as i64),
                        format!("{app_ram_pct:.2}% {}", loc.tr("Diag_Perf_OfTotalRam")),
                        format!(
                            "{}: {}",
                            loc.tr("Diag_Perf_CommitRam"),
                            format_bytes(snap.app_commit_bytes as i64)
                        ),
                        ram_col,
                        &ram_samples,
                        Some(ram_max_scale),
                    ),
                ]
                .spacing(10),
                row![
                    tm_card(
                        loc.tr("Diag_Perf_NetCard"),
                        format_speed(app.aggregate_speed_bps),
                        format!(
                            "{}: {} / {}",
                            loc.tr("Status_TasksLabel"),
                            app.active_count,
                            app.downloads.len()
                        ),
                        format!(
                            "{}: {}",
                            loc.tr("Diag_Perf_Peak"),
                            format_speed(net_samples.iter().copied().fold(0.0_f64, f64::max))
                        ),
                        net_col,
                        &net_samples,
                        None,
                    ),
                    tm_card(
                        loc.tr("Diag_Perf_DiskCard"),
                        format_speed(disk_total_bps),
                        format!(
                            "R: {} · W: {}",
                            format_speed(snap.disk_read_bps),
                            format_speed(snap.disk_write_bps)
                        ),
                        format!("{}: {}", loc.tr("Diag_Perf_Handles"), snap.handle_count),
                        disk_col,
                        &disk_samples,
                        None,
                    ),
                ]
                .spacing(10),
            ]
            .spacing(10),
        )
        .padding(p.card_padding)
        .width(Length::Fill)
        .style(move |_| p.card_container());

        return column![sub_tabs, hw_card, app_res_card].spacing(12).into();
    }

    let base_dir = app.boot.paths.base_dir().display().to_string();
    let logs_dir = app
        .boot
        .paths
        .base_dir()
        .join("logs")
        .join("activity.log")
        .display()
        .to_string();
    let portable = app.boot.paths.is_portable_mode();

    let storage_card = container(
        column![
            card_heading(p, IconKind::Terminal, loc.tr("Settings_Diag_Title")),
            h_divider(p),
            container(
                column![
                    text(format!("{}: {base_dir}", loc.tr("Diag_Storage_DataDir")))
                        .font(mono_font(Weight::Normal))
                        .size(11.5)
                        .color(p.text_primary),
                    text(format!(
                        "{}: {}   |   {}: {}",
                        loc.tr("Diag_Storage_ModeLabel"),
                        if portable {
                            loc.tr("Diag_Storage_Portable")
                        } else {
                            loc.tr("Diag_Storage_UserAppData")
                        },
                        loc.tr("Diag_Perf_Renderer"),
                        if app.settings.enable_gpu_acceleration {
                            "GPU (wgpu)"
                        } else {
                            "CPU (tiny-skia)"
                        }
                    ))
                    .size(FONT_SM)
                    .color(p.text_secondary),
                ]
                .spacing(6)
            )
            .padding(12)
            .width(Length::Fill)
            .style(move |_| p.graph_container()),
            row![
                button(
                    text(loc.tr("Settings_Diag_Wal"))
                        .font(ui_medium())
                        .size(FONT_SM)
                )
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsCheckpointWal),
                button(
                    row![
                        icon(IconKind::Folder, 13.0, Color::from_rgb8(0xFB, 0xBF, 0x24)),
                        text(loc.tr("Settings_Diag_OpenFolder"))
                            .font(ui_medium())
                            .size(FONT_SM),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center)
                )
                .padding([7, 14])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::OpenExternalUrl(base_dir)),
            ]
            .spacing(10),
        ]
        .spacing(13),
    )
    .padding(16)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    let log_text = if app.activity_log_preview.trim().is_empty() {
        loc.tr("Settings_Diag_LogEmpty").to_string()
    } else {
        app.activity_log_preview.clone()
    };

    // Dedicated clean two-row header + action bar so "Xoá nhật ký" NEVER wraps onto 2 lines
    let activity_card = container(
        column![
            row![
                card_heading(p, IconKind::Sparkle, loc.tr("Settings_Diag_ActivityTitle")),
                horizontal_space(),
            ]
            .align_y(Vertical::Center),
            row![
                button(
                    row![
                        icon(IconKind::Refresh, 12.0, p.text_primary),
                        text(loc.tr("Settings_Diag_RefreshLog"))
                            .font(ui_semibold())
                            .size(11.5)
                            .wrapping(iced::widget::text::Wrapping::None),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center)
                )
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsRefreshActivityLog),
                button(
                    row![
                        icon(IconKind::Copy, 12.0, p.text_primary),
                        text(loc.tr("Settings_Diag_CopyLog"))
                            .font(ui_semibold())
                            .size(11.5)
                            .wrapping(iced::widget::text::Wrapping::None),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center)
                )
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsCopyActivityLog),
                button(
                    row![
                        icon(IconKind::Folder, 12.0, Color::from_rgb8(0xFB, 0xBF, 0x24)),
                        text(loc.tr("Settings_Diag_OpenLogsFolder"))
                            .font(ui_semibold())
                            .size(11.5)
                            .wrapping(iced::widget::text::Wrapping::None),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center)
                )
                .padding([6, 12])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::SettingsOpenLogsFolder),
                horizontal_space(),
                button(
                    row![
                        icon(IconKind::Trash, 12.0, Color::WHITE),
                        text(loc.tr("Settings_Diag_ClearLog"))
                            .font(ui_semibold())
                            .size(11.5)
                            .color(Color::WHITE)
                            .wrapping(iced::widget::text::Wrapping::None),
                    ]
                    .spacing(5)
                    .align_y(Vertical::Center)
                )
                .padding([6, 13])
                .style(move |_, st| p.colored_button(p.danger, st))
                .on_press(Message::SettingsClearActivityLog),
            ]
            .spacing(8)
            .align_y(Vertical::Center),
            h_divider(p),
            themed_toggle_label(
                p,
                loc.tr("Settings_Diag_DetailedLog"),
                app.draft_settings.enable_detailed_activity_log,
                Message::SettingsToggleDetailedLog,
            ),
            text(format!(
                "{}  ({logs_dir})",
                loc.tr("Settings_Diag_DetailedLogSub")
            ))
            .font(ui_regular())
            .size(10.5)
            .color(p.text_muted),
            container(
                scrollable(
                    text(log_text)
                        .font(mono_font(Weight::Normal))
                        .size(10.8)
                        .color(p.text_primary),
                )
                .width(Length::Fill)
                .height(Length::Fixed(240.0))
                .style(move |_, st| p.scrollable_style(st)),
            )
            .padding([8, 10])
            .width(Length::Fill)
            .style(move |_| p.graph_container()),
        ]
        .spacing(10),
    )
    .padding(16)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![sub_tabs, storage_card, activity_card]
        .spacing(12)
        .into()
}

fn tab_about(app: &JustDownItApp) -> Element<'_, Message> {
    let p = app.palette;
    let loc = &app.loc;
    let accepted = app.has_accepted_legal_notice();

    let os_tag = if cfg!(target_os = "windows") {
        "Windows x64"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    };

    // 1. Hero Card matching JustDownIt 0.3.1 (76x76 AppIcon, version/runtime pills, tagline, crimson Donate CTA)
    let hero_card = container(
        column![
            row![
                image::Image::new(app_icon_handle())
                    .width(Length::Fixed(76.0))
                    .height(Length::Fixed(76.0))
                    .content_fit(ContentFit::Contain),
                column![
                    row![
                        text("JustDownIt V2")
                            .font(ui_bold())
                            .size(22.0)
                            .color(p.text_primary),
                        container(
                            text(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .font(ui_semibold())
                                .size(11.5)
                                .color(p.accent_vivid)
                        )
                        .padding([2, 9])
                        .style(
                            move |_| p.badge_container(with_alpha(p.accent, 0.16), p.accent_vivid)
                        ),
                        container(
                            text(format!("Pure Rust · Tokio · iced · {os_tag}"))
                                .size(11.0)
                                .color(p.text_secondary)
                        )
                        .padding([2, 9])
                        .style(move |_| p.inner_card_container()),
                    ]
                    .spacing(8)
                    .align_y(Vertical::Center),
                    text("From Longtygu with Luv <3")
                        .font(ui_semibold())
                        .size(13.0)
                        .color(Color::from_rgb8(0xFF, 0x5C, 0x7A)),
                    text(loc.tr("About_Summary"))
                        .size(FONT_SM)
                        .color(p.text_secondary),
                ]
                .spacing(6)
                .width(Length::Fill),
            ]
            .spacing(16)
            .align_y(Vertical::Center),
            h_divider(p),
            row![
                // Prominent crimson Donate CTA button (ported from JustDownIt 0.3.1)
                button(
                    row![
                        icon(IconKind::Heart, 14.0, Color::WHITE),
                        text(loc.tr("About_DonateBtn"))
                            .font(ui_bold())
                            .size(13.0)
                            .color(Color::WHITE),
                    ]
                    .spacing(7)
                    .align_y(Vertical::Center)
                )
                .padding([9, 18])
                .style(move |_, st| p.colored_button(Color::from_rgb8(0xE1, 0x1D, 0x48), st))
                .on_press(Message::OpenWindow(WindowKind::Donate)),
                button(
                    row![
                        icon(IconKind::Terminal, 13.5, p.text_primary),
                        text(loc.tr("About_OpenGitHubBtn"))
                            .font(ui_semibold())
                            .size(FONT_MD),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center)
                )
                .padding([9, 15])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::OpenExternalUrl(
                    "https://github.com/longtygu/JustDownIt_V2_Rust".into()
                )),
                button(
                    row![
                        icon(IconKind::Refresh, 13.5, p.accent_vivid),
                        text(loc.tr("About_OpenReleasesBtn"))
                            .font(ui_medium())
                            .size(FONT_MD),
                    ]
                    .spacing(6)
                    .align_y(Vertical::Center)
                )
                .padding([9, 15])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::OpenExternalUrl(
                    "https://github.com/longtygu/JustDownIt_V2_Rust/releases".into()
                )),
            ]
            .spacing(10)
            .align_y(Vertical::Center),
        ]
        .spacing(13),
    )
    .padding(16)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // 2. Integrated Technologies Overview Card (2x4 grid of 8 tech cards from JustDownIt 0.3.1)
    let tech_card = |ic: IconKind,
                     ic_col: Color,
                     title_key: &'static str,
                     stack_line: &'static str,
                     desc_key: &'static str|
     -> Element<'_, Message> {
        container(
            column![
                row![
                    icon(ic, 14.5, ic_col),
                    text(loc.tr(title_key))
                        .font(ui_semibold())
                        .size(12.5)
                        .color(p.text_primary),
                ]
                .spacing(7)
                .align_y(Vertical::Center),
                text(stack_line)
                    .font(mono_font(Weight::Normal))
                    .size(10.5)
                    .color(p.accent_vivid),
                text(loc.tr(desc_key)).size(FONT_XS).color(p.text_secondary),
            ]
            .spacing(5),
        )
        .padding(12)
        .width(Length::FillPortion(1))
        .style(move |_| p.inner_card_container())
        .into()
    };

    let tech_overview_card = container(
        column![
            card_heading(p, IconKind::Sparkle, loc.tr("About_TechHeader")),
            text(loc.tr("About_TechSubtitle"))
                .size(FONT_XS)
                .color(p.text_secondary),
            row![
                tech_card(
                    IconKind::Bolt,
                    Color::from_rgb8(0x38, 0xBD, 0xF8),
                    "About_Tech1_Title",
                    "HTTP/1.1 · HTTP/2 · Multi-IP DNS · Work-Stealing · 48 Conns",
                    "About_Tech1_Desc",
                ),
                tech_card(
                    IconKind::Download,
                    Color::from_rgb8(0x34, 0xD3, 0x99),
                    "About_Tech2_Title",
                    "Zero-Merge Positional I/O · Bounded SQLite Pool · 64B Overlap",
                    "About_Tech2_Desc",
                ),
            ]
            .spacing(10),
            row![
                tech_card(
                    IconKind::Film,
                    Color::from_rgb8(0xA7, 0x8B, 0xFA),
                    "About_Tech3_Title",
                    "yt-dlp · FFmpeg 2-Pass · Direct Audio Scanner · Bitrate Control",
                    "About_Tech3_Desc",
                ),
                tech_card(
                    IconKind::Magnet,
                    Color::from_rgb8(0xFB, 0xBF, 0x24),
                    "About_Tech4_Title",
                    "librqbit Torrent · FTP/FTPS · SFTP · Remote ZIP · Debrid",
                    "About_Tech4_Desc",
                ),
            ]
            .spacing(10),
            row![
                tech_card(
                    IconKind::Plug,
                    Color::from_rgb8(0x2D, 0xD4, 0xBF),
                    "About_Tech5_Title",
                    "MV3 Extension V2 · Audio/Video Sniffer · Named Pipe / UDS",
                    "About_Tech5_Desc",
                ),
                tech_card(
                    IconKind::Palette,
                    Color::from_rgb8(0xF4, 0x72, 0xB6),
                    "About_Tech6_Title",
                    "iced 0.13 · 31 Themes · 5 Chart Styles · Noto Sans · 7 Langs",
                    "About_Tech6_Desc",
                ),
            ]
            .spacing(10),
            row![
                tech_card(
                    IconKind::Terminal,
                    Color::from_rgb8(0x60, 0xA5, 0xFA),
                    "About_Tech7_Title",
                    "Axum · WebSocket · Aria2 JSON-RPC · Stdio/HTTP MCP",
                    "About_Tech7_Desc",
                ),
                tech_card(
                    IconKind::CheckCircle,
                    Color::from_rgb8(0x4A, 0xDE, 0x80),
                    "About_Tech8_Title",
                    "Task Manager Telemetry · 5 Power Modes · SHA-256 Wave Updater",
                    "About_Tech8_Desc",
                ),
            ]
            .spacing(10),
        ]
        .spacing(10),
    )
    .padding(16)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    // 2. Legal & Apache-2.0 Compliance Card (promoted above Integrated Technologies Overview)
    let legal_card = container(
        column![
            card_heading(p, IconKind::Info, loc.tr("Settings_About_LegalTitle")),
            h_divider(p),
            text(format!(
                "{}  |  {}: {}",
                loc.tr("Settings_About_LicenseLine"),
                loc.tr("Settings_About_TermsStatus"),
                if accepted {
                    loc.tr("Settings_About_Accepted")
                } else {
                    loc.tr("Settings_About_Pending")
                }
            ))
            .font(ui_medium())
            .size(FONT_SM)
            .color(p.text_secondary),
            text(loc.tr("Settings_About_DisclaimerNote"))
                .size(11.5)
                .color(p.text_muted),
            row![
                button(
                    text(loc.tr("Settings_About_ReviewLegal"))
                        .font(ui_semibold())
                        .size(FONT_SM)
                )
                .padding([7, 14])
                .style(move |_, st| p.primary_button(st))
                .on_press(Message::OpenLegalDoc(LegalDocTab::Disclaimer)),
                button(
                    text(loc.tr("Settings_About_Apache"))
                        .font(ui_medium())
                        .size(FONT_SM)
                )
                .padding([7, 13])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::OpenLegalDoc(LegalDocTab::ApacheLicense)),
                button(
                    text(loc.tr("Settings_About_Privacy"))
                        .font(ui_medium())
                        .size(FONT_SM)
                )
                .padding([7, 13])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::OpenLegalDoc(LegalDocTab::Privacy)),
                button(
                    text(loc.tr("Settings_About_Notice"))
                        .font(ui_medium())
                        .size(FONT_SM)
                )
                .padding([7, 13])
                .style(move |_, st| p.secondary_button(false, st))
                .on_press(Message::OpenLegalDoc(LegalDocTab::ThirdPartyNotice)),
            ]
            .spacing(8),
        ]
        .spacing(11),
    )
    .padding(16)
    .width(Length::Fill)
    .style(move |_| p.card_container());

    column![hero_card, legal_card, tech_overview_card]
        .spacing(14)
        .into()
}
