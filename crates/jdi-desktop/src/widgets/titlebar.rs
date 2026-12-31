use iced::alignment::Vertical;
use iced::gradient::Linear;
use iced::widget::{button, column, container, horizontal_space, image, mouse_area, row};
use iced::{Background, Border, Color, ContentFit, Element, Length, Padding, Radians, Shadow};

use crate::theme::{
    mix, ui_bold, ui_semibold, ui_text as text, with_alpha, AppearancePalette, OsChromeStyle,
};
use crate::widgets::brand::app_icon_handle;
use crate::widgets::icons::{icon, IconKind};

/// Authentic OS-themed custom window titlebar supporting all OS chrome styles
/// (including Braun / Teenage Engineering tactile hardware), drag-to-move,
/// optional clickable Update Available pill banner, and native caption clusters.
#[allow(clippy::too_many_arguments)]
pub fn themed_titlebar<'a, M: Clone + 'a>(
    palette: &AppearancePalette,
    title: String,
    show_minimize: bool,
    show_maximize: bool,
    update_banner: Option<(String, M)>,
    on_drag: M,
    on_minimize: M,
    on_maximize: M,
    on_close: M,
) -> Element<'a, M> {
    let style = palette.chrome_style;
    let is_left_mac = style.is_left_traffic_lights();
    let is_win98 = style == OsChromeStyle::Win98Classic;
    let is_winxp = matches!(
        style,
        OsChromeStyle::WinXP | OsChromeStyle::WinXPOlive | OsChromeStyle::WinXPRoyale
    );
    let is_win7 = style == OsChromeStyle::Win7Aero;
    let is_win8 = style == OsChromeStyle::Win8Metro;
    let is_win10 = style == OsChromeStyle::Win10Fluent;
    let is_liquid_glass = style == OsChromeStyle::AppleLiquidGlass;
    let is_gnome = style == OsChromeStyle::GnomeAdwaita;
    let is_kde = style == OsChromeStyle::KdeBreeze;
    let is_ubuntu = style == OsChromeStyle::UbuntuYaru;
    let is_kali = style == OsChromeStyle::KaliXfce;
    let is_braun = style == OsChromeStyle::BraunTactile;
    let is_indigo_bento = style == OsChromeStyle::IndigoBento;
    let is_cyan_outline = style == OsChromeStyle::CyanOutline;
    let is_plum_sunset = style == OsChromeStyle::PlumSunset;
    let is_obsidian_cobalt = style == OsChromeStyle::ObsidianCobalt;
    let is_orchid_slate = style == OsChromeStyle::OrchidSlate;

    let bar_height = if is_win98 {
        28.0
    } else if is_win10 {
        32.0
    } else if is_winxp || is_win7 || is_win8 || is_kali {
        34.0
    } else if is_gnome || is_liquid_glass {
        40.0
    } else if is_left_mac || is_orchid_slate || is_indigo_bento || is_cyan_outline {
        38.0
    } else {
        36.0
    };

    let icon_sz = if is_win98 { 16.0 } else { 19.0 };
    let app_mark = image::Image::new(app_icon_handle())
        .width(Length::Fixed(icon_sz))
        .height(Length::Fixed(icon_sz))
        .content_fit(ContentFit::Contain);

    let title_font = if is_win98 || is_winxp || is_liquid_glass {
        ui_bold()
    } else {
        ui_semibold()
    };
    let title_size = if is_win98 {
        11.5
    } else if is_gnome || is_liquid_glass {
        13.0
    } else {
        12.5
    };

    let title_cluster: Element<'a, M> = if is_braun {
        let led_color = palette.accent;
        row![
            container(horizontal_space())
                .width(Length::Fixed(8.0))
                .height(Length::Fixed(8.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(led_color)),
                    text_color: None,
                    border: Border {
                        color: with_alpha(Color::BLACK, 0.25),
                        width: 0.75,
                        radius: 999.0.into(),
                    },
                    shadow: Shadow::default(),
                }),
            app_mark,
            text(title)
                .font(ui_bold())
                .size(12.0)
                .color(palette.title_bar_text),
        ]
        .spacing(8)
        .align_y(Vertical::Center)
        .into()
    } else {
        row![
            app_mark,
            text(title)
                .font(title_font)
                .size(title_size)
                .color(palette.title_bar_text),
        ]
        .spacing(8)
        .align_y(Vertical::Center)
        .into()
    };

    let update_pill: Element<'a, M> = if let Some((label, msg)) = update_banner {
        button(
            text(label)
                .font(ui_bold())
                .size(11)
                .color(Color::from_rgb8(0x11, 0x18, 0x27)),
        )
        .padding([3, 10])
        .style(move |_, status| {
            let bg = match status {
                button::Status::Hovered => Color::from_rgb8(0xFB, 0xBF, 0x24),
                _ => Color::from_rgb8(0xF5, 0x9E, 0x0B),
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: Color::from_rgb8(0x11, 0x18, 0x27),
                border: Border {
                    color: Color::from_rgb8(0xFD, 0xE6, 0x8A),
                    width: 1.0,
                    radius: if is_win98 || is_win8 { 0.0 } else { 999.0 }.into(),
                },
                shadow: Shadow::default(),
            }
        })
        .on_press(msg)
        .into()
    } else {
        horizontal_space().width(Length::Shrink).into()
    };

    // Authentic OS-specific window caption controls
    let controls: Element<'a, M> = if is_left_mac {
        let is_graphite = style == OsChromeStyle::MacOsGraphite;
        let red = if is_graphite {
            Color::from_rgb8(0x8E, 0x8E, 0x93)
        } else {
            Color::from_rgb8(0xFF, 0x5F, 0x56)
        };
        let yellow = if is_graphite {
            Color::from_rgb8(0x8E, 0x8E, 0x93)
        } else {
            Color::from_rgb8(0xFF, 0xBD, 0x2E)
        };
        let green = if is_graphite {
            Color::from_rgb8(0x8E, 0x8E, 0x93)
        } else {
            Color::from_rgb8(0x27, 0xC9, 0x3F)
        };

        let mut dots = row![traffic_dot(red, IconKind::Close, on_close)]
            .spacing(8)
            .align_y(Vertical::Center);
        if show_minimize {
            dots = dots.push(traffic_dot(yellow, IconKind::Minimize, on_minimize));
        }
        if show_maximize {
            dots = dots.push(traffic_dot(green, IconKind::Maximize, on_maximize));
        }
        dots.into()
    } else if is_win98 {
        // Authentic Windows 98 / 2000 raised #D4D0C8 3D beveled caption buttons
        let mut btns = row![].spacing(2).align_y(Vertical::Center);
        if show_minimize {
            btns = btns.push(win98_caption_btn(IconKind::Minimize, on_minimize));
        }
        if show_maximize {
            btns = btns.push(win98_caption_btn(IconKind::Maximize, on_maximize));
        }
        btns = btns.push(win98_caption_btn(IconKind::Close, on_close));
        btns.into()
    } else if is_winxp {
        // Authentic Windows XP glossy rounded-square caption buttons + glowing red-orange Close
        let normal_bg = match style {
            OsChromeStyle::WinXPOlive => Color::from_rgb8(0x76, 0x8A, 0x47),
            OsChromeStyle::WinXPRoyale => Color::from_rgb8(0x23, 0x5B, 0xBF),
            _ => Color::from_rgb8(0x1D, 0x62, 0xD8),
        };
        let close_bg = match style {
            OsChromeStyle::WinXPOlive => Color::from_rgb8(0xDC, 0x58, 0x30),
            _ => Color::from_rgb8(0xE0, 0x4A, 0x2E),
        };
        let mut btns = row![].spacing(4).align_y(Vertical::Center);
        if show_minimize {
            btns = btns.push(xp_caption_btn(IconKind::Minimize, normal_bg, on_minimize));
        }
        if show_maximize {
            btns = btns.push(xp_caption_btn(IconKind::Maximize, normal_bg, on_maximize));
        }
        btns = btns.push(xp_caption_btn(IconKind::Close, close_bg, on_close));
        btns.into()
    } else if is_win7 {
        // Authentic Windows 7 Aero Glass grouped recessed caption strip (wider luminous red Close)
        let aero_glass_bg = with_alpha(
            if palette.is_dark {
                Color::from_rgb8(0x3B, 0x64, 0x8F)
            } else {
                Color::from_rgb8(0xE6, 0xF3, 0xFF)
            },
            0.55,
        );
        let aero_close_bg = with_alpha(Color::from_rgb8(0xC9, 0x48, 0x3D), 0.90);
        let mut cluster = row![].spacing(1).align_y(Vertical::Center);
        if show_minimize {
            cluster = cluster.push(aero_caption_btn(
                IconKind::Minimize,
                palette.title_bar_text,
                aero_glass_bg,
                29.0,
                on_minimize,
            ));
        }
        if show_maximize {
            cluster = cluster.push(aero_caption_btn(
                IconKind::Maximize,
                palette.title_bar_text,
                aero_glass_bg,
                29.0,
                on_maximize,
            ));
        }
        cluster = cluster.push(aero_caption_btn(
            IconKind::Close,
            Color::WHITE,
            aero_close_bg,
            45.0,
            on_close,
        ));
        container(cluster)
            .padding(1)
            .style(move |_| container::Style {
                background: Some(Background::Color(with_alpha(Color::WHITE, 0.35))),
                text_color: None,
                border: Border {
                    color: with_alpha(Color::from_rgb8(0x1E, 0x3A, 0x5F), 0.45),
                    width: 1.0,
                    radius: 4.0.into(),
                },
                shadow: Shadow::default(),
            })
            .into()
    } else if is_braun {
        // Braun / Teenage Engineering anodized tactile hardware keys
        let mut btns = row![].spacing(5).align_y(Vertical::Center);
        if show_minimize {
            btns = btns.push(braun_caption_btn(
                IconKind::Minimize,
                palette.is_dark,
                palette.accent,
                on_minimize,
            ));
        }
        if show_maximize {
            btns = btns.push(braun_caption_btn(
                IconKind::Maximize,
                palette.is_dark,
                palette.accent,
                on_maximize,
            ));
        }
        btns = btns.push(braun_caption_btn(
            IconKind::Close,
            palette.is_dark,
            palette.accent,
            on_close,
        ));
        btns.into()
    } else {
        let close_bg = if is_ubuntu {
            Some(Color::from_rgb8(0xE9, 0x54, 0x20))
        } else if is_win8 {
            Some(Color::from_rgb8(0xC7, 0x50, 0x50))
        } else if is_gnome {
            Some(if palette.is_dark {
                Color::from_rgb8(0x3D, 0x3D, 0x3D)
            } else {
                Color::from_rgb8(0xDC, 0xDC, 0xDC)
            })
        } else {
            None
        };
        let round_buttons = is_gnome || is_ubuntu || is_kde || is_orchid_slate;
        let soft_pill_buttons = is_indigo_bento || is_cyan_outline;
        let btn_radius = if round_buttons {
            999.0
        } else if soft_pill_buttons {
            7.0
        } else if is_win8 || is_win10 || style == OsChromeStyle::Fluent || is_obsidian_cobalt {
            0.0
        } else {
            3.0
        };
        let (btn_w, btn_h, btn_gap) = if round_buttons {
            (25.0, 25.0, 6.0)
        } else if soft_pill_buttons {
            (28.0, 24.0, 5.0)
        } else if is_kali {
            (28.0, 24.0, 4.0)
        } else if is_win8 {
            (38.0, bar_height, 0.0)
        } else {
            (46.0, bar_height, 0.0)
        };

        let mut btns = row![].spacing(btn_gap).align_y(Vertical::Center);
        if show_minimize {
            btns = btns.push(caption_btn(
                IconKind::Minimize,
                palette.title_bar_text,
                None,
                btn_w,
                btn_h,
                btn_radius,
                on_minimize,
            ));
        }
        if show_maximize {
            btns = btns.push(caption_btn(
                IconKind::Maximize,
                palette.title_bar_text,
                None,
                btn_w,
                btn_h,
                btn_radius,
                on_maximize,
            ));
        }
        btns = btns.push(caption_btn(
            IconKind::Close,
            if is_ubuntu || is_win8 {
                Color::WHITE
            } else {
                palette.title_bar_text
            },
            close_bg,
            btn_w,
            btn_h,
            btn_radius,
            on_close,
        ));
        btns.into()
    };

    let flush_right_win = !is_left_mac
        && matches!(
            style,
            OsChromeStyle::Fluent
                | OsChromeStyle::Win10Fluent
                | OsChromeStyle::Win8Metro
                | OsChromeStyle::ObsidianCobalt
        );

    // Build separate draggable title zone so caption buttons are NEVER wrapped inside `mouse_area`
    // (eliminates stuck hover/red-box ghost states and accidental `SC_MOVE` modal drag capture).
    let inner_row: Element<'a, M> = if is_left_mac {
        row![
            controls,
            mouse_area(
                container(horizontal_space())
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .on_press(on_drag.clone()),
            mouse_area(
                container(title_cluster)
                    .height(Length::Fill)
                    .align_y(Vertical::Center),
            )
            .on_press(on_drag.clone()),
            mouse_area(
                container(horizontal_space())
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .on_press(on_drag),
            update_pill,
        ]
        .spacing(10)
        .align_y(Vertical::Center)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else if is_gnome {
        row![
            update_pill,
            mouse_area(
                container(horizontal_space())
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .on_press(on_drag.clone()),
            mouse_area(
                container(title_cluster)
                    .height(Length::Fill)
                    .align_y(Vertical::Center),
            )
            .on_press(on_drag.clone()),
            mouse_area(
                container(horizontal_space())
                    .width(Length::Fill)
                    .height(Length::Fill),
            )
            .on_press(on_drag),
            controls,
        ]
        .spacing(10)
        .align_y(Vertical::Center)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    } else {
        row![
            mouse_area(
                container(title_cluster)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_y(Vertical::Center),
            )
            .on_press(on_drag),
            update_pill,
            controls,
        ]
        .spacing(10)
        .align_y(Vertical::Center)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
    };

    let start = palette.title_bar_start;
    let end = palette.title_bar_end;
    let bar_padding = if flush_right_win {
        Padding {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 12.0,
        }
    } else if is_win98 {
        Padding {
            top: 0.0,
            right: 4.0,
            bottom: 0.0,
            left: 6.0,
        }
    } else {
        Padding {
            top: 0.0,
            right: 10.0,
            bottom: 0.0,
            left: 12.0,
        }
    };

    let is_dark = palette.is_dark;
    let bar = container(inner_row)
        .padding(bar_padding)
        .width(Length::Fill)
        .height(Length::Fixed(bar_height))
        .align_y(Vertical::Center)
        .style(move |_| {
            let bg = if is_winxp {
                // Authentic vertical multi-stop glossy Windows XP titlebar sheen
                let gloss_hi = mix(end, Color::WHITE, 0.34);
                let deep_bot = mix(start, Color::BLACK, 0.14);
                let g = Linear::new(Radians(std::f32::consts::PI))
                    .add_stop(0.0, gloss_hi)
                    .add_stop(0.18, end)
                    .add_stop(0.84, start)
                    .add_stop(1.0, deep_bot);
                Background::Gradient(iced::Gradient::Linear(g))
            } else if is_win7 {
                // Authentic vertical frosted icy Aero Glass reflection strip
                let aero_hi = with_alpha(mix(start, Color::WHITE, 0.45), start.a);
                let g = Linear::new(Radians(std::f32::consts::PI))
                    .add_stop(0.0, aero_hi)
                    .add_stop(0.46, end)
                    .add_stop(0.50, start)
                    .add_stop(1.0, end);
                Background::Gradient(iced::Gradient::Linear(g))
            } else {
                let g = Linear::new(Radians(std::f32::consts::FRAC_PI_2))
                    .add_stop(0.0, start)
                    .add_stop(1.0, end);
                Background::Gradient(iced::Gradient::Linear(g))
            };
            let border = if is_liquid_glass {
                Border {
                    color: with_alpha(Color::WHITE, if is_dark { 0.16 } else { 0.65 }),
                    width: 0.0,
                    radius: 0.0.into(),
                }
            } else {
                Border::default()
            };
            container::Style {
                background: Some(bg),
                text_color: None,
                border,
                shadow: Shadow::default(),
            }
        });

    // OS-specific bottom accent strip (KDE Breeze cyan 2px underline, Kali tactical cyan-blue line,
    // Braun hardware 1px machined seam, Apple Liquid Glass subtle luminous hairline)
    let wrapped: Element<'a, M> = if is_kde {
        column![
            bar,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(2.0))
                .style(|_| container::Style {
                    background: Some(Background::Color(Color::from_rgb8(0x3D, 0xAE, 0xE9))),
                    ..Default::default()
                }),
        ]
        .into()
    } else if is_kali {
        column![
            bar,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(2.0))
                .style(|_| {
                    let g = Linear::new(Radians(std::f32::consts::FRAC_PI_2))
                        .add_stop(0.0, Color::from_rgb8(0x36, 0x7B, 0xF0))
                        .add_stop(1.0, Color::from_rgb8(0x00, 0xC2, 0xFF));
                    container::Style {
                        background: Some(Background::Gradient(iced::Gradient::Linear(g))),
                        ..Default::default()
                    }
                }),
        ]
        .into()
    } else if is_braun {
        let seam = if palette.is_dark {
            Color::from_rgb8(0x2E, 0x31, 0x3A)
        } else {
            Color::from_rgb8(0xB4, 0xB7, 0xBE)
        };
        column![
            bar,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(seam)),
                    ..Default::default()
                }),
        ]
        .into()
    } else if is_cyan_outline {
        column![
            bar,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(2.0))
                .style(|_| {
                    let g = Linear::new(Radians(std::f32::consts::FRAC_PI_2))
                        .add_stop(0.0, Color::from_rgb8(0x0E, 0x95, 0xD2))
                        .add_stop(1.0, Color::from_rgb8(0x8B, 0x5C, 0xF6));
                    container::Style {
                        background: Some(Background::Gradient(iced::Gradient::Linear(g))),
                        ..Default::default()
                    }
                }),
        ]
        .into()
    } else if is_plum_sunset {
        let seam = if palette.is_dark {
            with_alpha(Color::from_rgb8(0xC7, 0x92, 0xEA), 0.35)
        } else {
            Color::from_rgb8(0xDB, 0xC4, 0xE6)
        };
        column![
            bar,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(seam)),
                    ..Default::default()
                }),
        ]
        .into()
    } else if is_obsidian_cobalt {
        let seam = if palette.is_dark {
            Color::from_rgb8(0x23, 0x26, 0x31)
        } else {
            Color::from_rgb8(0xDC, 0xE1, 0xEB)
        };
        column![
            bar,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(seam)),
                    ..Default::default()
                }),
        ]
        .into()
    } else if is_liquid_glass {
        column![
            bar,
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| container::Style {
                    background: Some(Background::Color(with_alpha(
                        Color::WHITE,
                        if is_dark { 0.16 } else { 0.72 }
                    ))),
                    ..Default::default()
                }),
        ]
        .into()
    } else {
        bar.into()
    };

    wrapped
}

fn traffic_dot<'a, M: Clone + 'a>(color: Color, _kind: IconKind, on_press: M) -> Element<'a, M> {
    button(text("").size(8))
        .width(Length::Fixed(12.5))
        .height(Length::Fixed(12.5))
        .padding(0)
        .style(move |_, status| {
            let bg = match status {
                button::Status::Hovered => mix(color, Color::WHITE, 0.16),
                button::Status::Pressed => mix(color, Color::BLACK, 0.18),
                _ => color,
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: Color::TRANSPARENT,
                border: Border {
                    color: with_alpha(Color::BLACK, 0.28),
                    width: 1.0,
                    radius: 999.0.into(),
                },
                shadow: Shadow::default(),
            }
        })
        .on_press(on_press)
        .into()
}

fn win98_caption_btn<'a, M: Clone + 'a>(kind: IconKind, on_press: M) -> Element<'a, M> {
    button(
        container(icon(kind, 9.5, Color::BLACK))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(20.0))
    .height(Length::Fixed(18.0))
    .padding(0)
    .style(|_, status| {
        let bg = match status {
            button::Status::Hovered => Color::from_rgb8(0xE2, 0xDF, 0xD8),
            button::Status::Pressed => Color::from_rgb8(0xBD, 0xB9, 0xB0),
            _ => Color::from_rgb8(0xD4, 0xD0, 0xC8),
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::BLACK,
            border: Border {
                color: Color::from_rgb8(0x40, 0x40, 0x40),
                width: 1.5,
                radius: 0.0.into(),
            },
            shadow: Shadow::default(),
        }
    })
    .on_press(on_press)
    .into()
}

fn xp_caption_btn<'a, M: Clone + 'a>(kind: IconKind, fill: Color, on_press: M) -> Element<'a, M> {
    button(
        container(icon(kind, 10.5, Color::WHITE))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(23.0))
    .height(Length::Fixed(23.0))
    .padding(0)
    .style(move |_, status| {
        let top = match status {
            button::Status::Hovered => mix(fill, Color::WHITE, 0.42),
            button::Status::Pressed => mix(fill, Color::BLACK, 0.14),
            _ => mix(fill, Color::WHITE, 0.28),
        };
        let bot = match status {
            button::Status::Hovered => mix(fill, Color::WHITE, 0.12),
            button::Status::Pressed => mix(fill, Color::BLACK, 0.28),
            _ => fill,
        };
        let grad = Linear::new(Radians(std::f32::consts::PI))
            .add_stop(0.0, top)
            .add_stop(0.5, fill)
            .add_stop(1.0, bot);
        button::Style {
            background: Some(Background::Gradient(iced::Gradient::Linear(grad))),
            text_color: Color::WHITE,
            border: Border {
                color: with_alpha(Color::WHITE, 0.85),
                width: 1.2,
                radius: 4.0.into(),
            },
            shadow: Shadow::default(),
        }
    })
    .on_press(on_press)
    .into()
}

fn aero_caption_btn<'a, M: Clone + 'a>(
    kind: IconKind,
    fg: Color,
    fill: Color,
    width: f32,
    on_press: M,
) -> Element<'a, M> {
    let is_close = kind == IconKind::Close;
    button(
        container(icon(kind, 10.5, fg))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(width))
    .height(Length::Fixed(21.0))
    .padding(0)
    .style(move |_, status| {
        let base = match status {
            button::Status::Hovered => {
                if is_close {
                    Color::from_rgb8(0xE8, 0x3D, 0x30)
                } else {
                    with_alpha(mix(fill, Color::WHITE, 0.45), 0.85)
                }
            }
            button::Status::Pressed => {
                if is_close {
                    Color::from_rgb8(0xA6, 0x26, 0x1D)
                } else {
                    with_alpha(mix(fill, Color::BLACK, 0.20), 0.85)
                }
            }
            _ => fill,
        };
        button::Style {
            background: Some(Background::Color(base)),
            text_color: fg,
            border: Border {
                color: with_alpha(Color::WHITE, 0.55),
                width: 1.0,
                radius: 3.0.into(),
            },
            shadow: Shadow::default(),
        }
    })
    .on_press(on_press)
    .into()
}

fn braun_caption_btn<'a, M: Clone + 'a>(
    kind: IconKind,
    is_dark: bool,
    accent: Color,
    on_press: M,
) -> Element<'a, M> {
    let is_close = kind == IconKind::Close;
    let icon_fg = if is_dark {
        Color::from_rgb8(0xE8, 0xEA, 0xEE)
    } else {
        Color::from_rgb8(0x1E, 0x20, 0x24)
    };
    button(
        container(icon(kind, 9.5, icon_fg))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(26.0))
    .height(Length::Fixed(22.0))
    .padding(0)
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered);
        let pressed = matches!(status, button::Status::Pressed);
        let bg = if is_close && hovered {
            accent
        } else if is_close && pressed {
            mix(accent, Color::BLACK, 0.16)
        } else if is_dark {
            if pressed {
                Color::from_rgb8(0x1D, 0x1F, 0x24)
            } else if hovered {
                Color::from_rgb8(0x32, 0x35, 0x3E)
            } else {
                Color::from_rgb8(0x27, 0x2A, 0x31)
            }
        } else if pressed {
            Color::from_rgb8(0xD3, 0xD6, 0xDC)
        } else if hovered {
            Color::from_rgb8(0xF8, 0xF9, 0xFB)
        } else {
            Color::from_rgb8(0xEC, 0xED, 0xF0)
        };
        let border_color = if is_close && (hovered || pressed) {
            mix(accent, Color::BLACK, 0.12)
        } else if is_dark {
            Color::from_rgb8(0x3A, 0x3E, 0x48)
        } else {
            Color::from_rgb8(0xB0, 0xB3, 0xBA)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if is_close && (hovered || pressed) {
                Color::WHITE
            } else {
                icon_fg
            },
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 4.0.into(),
            },
            shadow: Shadow::default(),
        }
    })
    .on_press(on_press)
    .into()
}

#[allow(clippy::too_many_arguments)]
fn caption_btn<'a, M: Clone + 'a>(
    kind: IconKind,
    fg: Color,
    fixed_bg: Option<Color>,
    width: f32,
    height: f32,
    radius: f32,
    on_press: M,
) -> Element<'a, M> {
    let is_close = kind == IconKind::Close;
    button(
        container(icon(kind, 11.0, fg))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(width))
    .height(Length::Fixed(height))
    .padding(0)
    .style(move |_, status| {
        let bg = match status {
            button::Status::Hovered => {
                if is_close {
                    Some(Background::Color(Color::from_rgb8(0xE8, 0x11, 0x23)))
                } else {
                    Some(Background::Color(with_alpha(fg, 0.16)))
                }
            }
            button::Status::Pressed => {
                if is_close {
                    Some(Background::Color(Color::from_rgb8(0xB8, 0x0E, 0x1D)))
                } else {
                    Some(Background::Color(with_alpha(fg, 0.28)))
                }
            }
            _ => fixed_bg.map(Background::Color),
        };
        let text_col =
            if matches!(status, button::Status::Hovered | button::Status::Pressed) && is_close {
                Color::WHITE
            } else {
                fg
            };
        button::Style {
            background: bg,
            text_color: text_col,
            border: Border {
                color: if fixed_bg.is_some() {
                    with_alpha(Color::WHITE, 0.28)
                } else {
                    Color::TRANSPARENT
                },
                width: if fixed_bg.is_some() { 1.0 } else { 0.0 },
                radius: radius.into(),
            },
            shadow: Shadow::default(),
        }
    })
    .on_press(on_press)
    .into()
}
