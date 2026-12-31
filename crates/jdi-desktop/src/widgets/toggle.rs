use iced::alignment::Vertical;
use iced::widget::{button, container, horizontal_space, row, tooltip, Space};
use iced::{Background, Border, Color, Element, Length, Shadow};

use crate::theme::{
    ui_medium, ui_semibold, ui_text as text, with_alpha, AppearancePalette, OsChromeStyle,
};

/// Returns theme-calibrated toggle switch visual metrics `(track_w, track_h, track_radius, thumb_d, thumb_radius, active_fill, inactive_fill, active_border, inactive_border, thumb_color, show_symbols)`.
fn toggle_metrics(
    p: AppearancePalette,
) -> (
    f32,
    f32,
    f32,
    f32,
    f32,
    Color,
    Color,
    Color,
    Color,
    Color,
    bool,
) {
    match p.chrome_style {
        OsChromeStyle::BraunTactile => {
            // Tactile Braun / Teenage Engineering hardware slide switch:
            // Safety Orange active well, matte recessed off well, crisp machined key thumb.
            let active_fill = p.accent;
            let inactive_fill = if p.is_dark {
                Color::from_rgb8(0x23, 0x26, 0x2E)
            } else {
                Color::from_rgb8(0xC6, 0xC8, 0xCD)
            };
            let active_border = if p.is_dark {
                Color::from_rgb8(0xB8, 0x3D, 0x0C)
            } else {
                Color::from_rgb8(0xC0, 0x42, 0x0E)
            };
            let inactive_border = if p.is_dark {
                Color::from_rgb8(0x3D, 0x41, 0x4C)
            } else {
                Color::from_rgb8(0xA4, 0xA7, 0xAF)
            };
            let thumb = if p.is_dark {
                Color::from_rgb8(0xF1, 0xF3, 0xF6)
            } else {
                Color::from_rgb8(0xFA, 0xFB, 0xFC)
            };
            (
                44.0,
                22.0,
                11.0,
                16.0,
                8.0,
                active_fill,
                inactive_fill,
                active_border,
                inactive_border,
                thumb,
                true,
            )
        }
        OsChromeStyle::Win98Classic => {
            let active_fill = p.accent;
            let inactive_fill = Color::from_rgb8(0xB8, 0xB4, 0xAC);
            let border = Color::from_rgb8(0x40, 0x40, 0x40);
            let thumb = Color::from_rgb8(0xEC, 0xE9, 0xD8);
            (
                40.0,
                20.0,
                0.0,
                14.0,
                0.0,
                active_fill,
                inactive_fill,
                border,
                border,
                thumb,
                false,
            )
        }
        OsChromeStyle::Win8Metro | OsChromeStyle::Win10Fluent => {
            let active_fill = p.accent;
            let inactive_fill = if p.is_dark {
                Color::from_rgb8(0x28, 0x2F, 0x3C)
            } else {
                Color::from_rgb8(0xCB, 0xD5, 0xE1)
            };
            let border_off = p.card_border;
            (
                42.0,
                20.0,
                2.0,
                14.0,
                1.0,
                active_fill,
                inactive_fill,
                active_fill,
                border_off,
                Color::WHITE,
                false,
            )
        }
        OsChromeStyle::MacOsAqua
        | OsChromeStyle::MacOsGraphite
        | OsChromeStyle::AppleLiquidGlass => {
            let active_fill = if p.chrome_style == OsChromeStyle::MacOsGraphite {
                Color::from_rgb8(0x6E, 0x73, 0x7D)
            } else {
                Color::from_rgb8(0x34, 0xC7, 0x59)
            };
            let inactive_fill = if p.is_dark {
                with_alpha(Color::WHITE, 0.16)
            } else {
                with_alpha(Color::BLACK, 0.16)
            };
            (
                42.0,
                22.0,
                11.0,
                16.0,
                8.0,
                active_fill,
                inactive_fill,
                with_alpha(active_fill, 0.85),
                with_alpha(p.card_border, 0.7),
                Color::WHITE,
                false,
            )
        }
        OsChromeStyle::WinXP | OsChromeStyle::WinXPOlive | OsChromeStyle::WinXPRoyale => {
            let active_fill = p.accent;
            let inactive_fill = Color::from_rgb8(0xC9, 0xC6, 0xBA);
            (
                42.0,
                21.0,
                5.0,
                15.0,
                3.0,
                active_fill,
                inactive_fill,
                with_alpha(active_fill, 0.9),
                Color::from_rgb8(0x7F, 0x9D, 0xB9),
                Color::WHITE,
                false,
            )
        }
        OsChromeStyle::IndigoBento => {
            let active_fill = p.accent;
            let inactive_fill = if p.is_dark {
                Color::from_rgb8(0x2B, 0x30, 0x54)
            } else {
                Color::from_rgb8(0xDD, 0xE0, 0xF2)
            };
            let inactive_border = if p.is_dark {
                Color::from_rgb8(0x3E, 0x45, 0x73)
            } else {
                Color::from_rgb8(0xC7, 0xCC, 0xE8)
            };
            (
                44.0,
                22.0,
                11.0,
                16.0,
                8.0,
                active_fill,
                inactive_fill,
                with_alpha(active_fill, 0.85),
                inactive_border,
                Color::WHITE,
                false,
            )
        }
        OsChromeStyle::CyanOutline => {
            let active_fill = p.accent;
            let inactive_fill = if p.is_dark {
                Color::from_rgb8(0x1E, 0x2D, 0x42)
            } else {
                Color::from_rgb8(0xF2, 0xF1, 0xFA)
            };
            let active_border = Color::from_rgb8(0x8B, 0x5C, 0xF6);
            let inactive_border = if p.is_dark {
                Color::from_rgb8(0x47, 0x5B, 0x80)
            } else {
                Color::from_rgb8(0xB4, 0xAC, 0xD6)
            };
            (
                44.0,
                22.0,
                11.0,
                16.0,
                8.0,
                active_fill,
                inactive_fill,
                active_border,
                inactive_border,
                Color::WHITE,
                true,
            )
        }
        OsChromeStyle::PlumSunset => {
            let active_fill = p.accent;
            let inactive_fill = if p.is_dark {
                Color::from_rgb8(0x36, 0x1E, 0x57)
            } else {
                Color::from_rgb8(0xE8, 0xD7, 0xF0)
            };
            let active_border = Color::from_rgb8(0xFF, 0x9F, 0x68);
            let inactive_border = if p.is_dark {
                Color::from_rgb8(0x57, 0x35, 0x82)
            } else {
                Color::from_rgb8(0xCF, 0xB3, 0xDE)
            };
            (
                44.0,
                22.0,
                11.0,
                16.0,
                8.0,
                active_fill,
                inactive_fill,
                active_border,
                inactive_border,
                Color::WHITE,
                false,
            )
        }
        OsChromeStyle::ObsidianCobalt => {
            let active_fill = p.accent;
            let inactive_fill = if p.is_dark {
                Color::from_rgb8(0x23, 0x27, 0x33)
            } else {
                Color::from_rgb8(0xD3, 0xD8, 0xE3)
            };
            let inactive_border = if p.is_dark {
                Color::from_rgb8(0x34, 0x39, 0x48)
            } else {
                Color::from_rgb8(0xB8, 0xC0, 0xD0)
            };
            (
                42.0,
                21.0,
                10.5,
                15.0,
                7.5,
                active_fill,
                inactive_fill,
                with_alpha(active_fill, 0.90),
                inactive_border,
                Color::WHITE,
                false,
            )
        }
        OsChromeStyle::OrchidSlate => {
            let active_fill = p.accent;
            let inactive_fill = if p.is_dark {
                Color::from_rgb8(0x39, 0x42, 0x61)
            } else {
                Color::from_rgb8(0xD5, 0xDC, 0xEC)
            };
            let active_border = Color::from_rgb8(0xF5, 0x84, 0xC8);
            let inactive_border = if p.is_dark {
                Color::from_rgb8(0x52, 0x5E, 0x85)
            } else {
                Color::from_rgb8(0xB6, 0xC1, 0xDA)
            };
            (
                44.0,
                22.0,
                11.0,
                16.0,
                8.0,
                active_fill,
                inactive_fill,
                active_border,
                inactive_border,
                Color::WHITE,
                false,
            )
        }
        _ => {
            // Fluent / Windows 11 / Win7 Aero / Linux / Modern Styles:
            // Matches the signature JustDownIt emerald-teal pill switch with `|` / `o` indicator!
            let active_fill = if p.chrome_style == OsChromeStyle::UbuntuYaru
                || p.chrome_style == OsChromeStyle::KdeBreeze
                || p.chrome_style == OsChromeStyle::KaliXfce
            {
                p.accent
            } else {
                Color::from_rgb8(0x10, 0xB9, 0x81)
            };
            let inactive_fill = if p.is_dark {
                Color::from_rgb8(0x28, 0x31, 0x42)
            } else {
                Color::from_rgb8(0xCB, 0xD5, 0xE1)
            };
            let active_border = with_alpha(active_fill, 0.85);
            let inactive_border = if p.is_dark {
                Color::from_rgb8(0x47, 0x55, 0x69)
            } else {
                Color::from_rgb8(0x94, 0xA3, 0xB8)
            };
            (
                44.0,
                22.0,
                11.0,
                16.0,
                8.0,
                active_fill,
                inactive_fill,
                active_border,
                inactive_border,
                Color::WHITE,
                true,
            )
        }
    }
}

/// Renders a standalone themed toggle switch (no label).
pub fn themed_toggle<'a, Message: Clone + 'a>(
    p: AppearancePalette,
    checked: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    let (
        track_w,
        track_h,
        track_r,
        thumb_d,
        thumb_r,
        active_fill,
        inactive_fill,
        active_border,
        inactive_border,
        thumb_color,
        show_symbols,
    ) = toggle_metrics(p);

    let thumb_border = if p.chrome_style == OsChromeStyle::BraunTactile {
        if checked {
            Color::from_rgb8(0xA6, 0x38, 0x0A)
        } else {
            Color::from_rgb8(0x94, 0x97, 0xA0)
        }
    } else if p.chrome_style == OsChromeStyle::Win98Classic {
        Color::from_rgb8(0x40, 0x40, 0x40)
    } else {
        with_alpha(Color::BLACK, 0.12)
    };

    let thumb = container(Space::new(Length::Fixed(0.0), Length::Fixed(0.0)))
        .width(Length::Fixed(thumb_d))
        .height(Length::Fixed(thumb_d))
        .style(move |_| container::Style {
            background: Some(Background::Color(thumb_color)),
            text_color: None,
            border: Border {
                color: thumb_border,
                width: 1.0,
                radius: thumb_r.into(),
            },
            shadow: Shadow::default(),
        });

    let track_inner: Element<'a, Message> = if checked {
        let on_sym: Element<'a, Message> = if show_symbols {
            container(text("|").font(ui_semibold()).size(9.5).color(Color::WHITE))
                .width(Length::Fill)
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .into()
        } else {
            horizontal_space().into()
        };
        row![on_sym, thumb]
            .align_y(Vertical::Center)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    } else {
        let off_sym: Element<'a, Message> = if show_symbols {
            container(
                text("o")
                    .font(ui_semibold())
                    .size(8.5)
                    .color(with_alpha(p.text_secondary, 0.85)),
            )
            .width(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into()
        } else {
            horizontal_space().into()
        };
        row![thumb, off_sym]
            .align_y(Vertical::Center)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    };

    let next_val = !checked;
    button(
        container(track_inner)
            .width(Length::Fixed(track_w))
            .height(Length::Fixed(track_h))
            .padding([2, 3])
            .center_y(Length::Fixed(track_h)),
    )
    .padding(0)
    .style(move |_, status| {
        let bg = if checked { active_fill } else { inactive_fill };
        let bdr = if checked {
            active_border
        } else {
            inactive_border
        };
        let hovered_bg = match status {
            button::Status::Hovered => {
                if checked {
                    with_alpha(bg, 0.90)
                } else {
                    with_alpha(bdr, 0.55)
                }
            }
            button::Status::Pressed => with_alpha(bg, 0.82),
            _ => bg,
        };
        button::Style {
            background: Some(Background::Color(hovered_bg)),
            text_color: Color::WHITE,
            border: Border {
                color: bdr,
                width: 1.0,
                radius: track_r.into(),
            },
            shadow: Shadow::default(),
        }
    })
    .on_press(on_toggle(next_val))
    .into()
}

/// Circular `?` help tooltip badge matching the original JustDownIt V1 Settings design.
pub fn help_badge<'a, Message: 'a>(p: AppearancePalette, tip: &'a str) -> Element<'a, Message> {
    let badge = container(
        text("?")
            .font(ui_semibold())
            .size(10.0)
            .color(p.text_secondary),
    )
    .width(Length::Fixed(18.0))
    .height(Length::Fixed(18.0))
    .center_x(Length::Fixed(18.0))
    .center_y(Length::Fixed(18.0))
    .style(move |_| container::Style {
        background: Some(Background::Color(with_alpha(p.card_border, 0.45))),
        text_color: Some(p.text_secondary),
        border: Border {
            color: with_alpha(p.card_border, 0.85),
            width: 1.0,
            radius: 999.0.into(),
        },
        shadow: Shadow::default(),
    });

    tooltip(
        badge,
        container(text(tip).size(11.5).color(p.text_primary))
            .max_width(340.0)
            .padding([6, 10])
            .style(move |_| p.tooltip_container()),
        tooltip::Position::Top,
    )
    .gap(6)
    .into()
}

/// Themed toggle switch paired with a clickable text label.
pub fn themed_toggle_label<'a, Message: Clone + 'a>(
    p: AppearancePalette,
    label: impl Into<String>,
    checked: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    themed_toggle_help(p, label, None, checked, on_toggle)
}

/// Themed toggle switch + clickable label + optional circular `(?)` tooltip icon (V1 Settings row).
pub fn themed_toggle_help<'a, Message: Clone + 'a>(
    p: AppearancePalette,
    label: impl Into<String>,
    help_tip: Option<&'a str>,
    checked: bool,
    on_toggle: impl Fn(bool) -> Message + 'a,
) -> Element<'a, Message> {
    let next_val = !checked;
    let msg = on_toggle(next_val);
    let label_str = label.into();

    let mut r = row![
        themed_toggle(p, checked, on_toggle),
        button(
            text(label_str)
                .font(ui_medium())
                .size(p.sz(13.0))
                .color(p.text_primary)
        )
        .padding([2, 4])
        .style(move |_, _| button::Style {
            background: None,
            text_color: p.text_primary,
            border: Border::default(),
            shadow: Shadow::default(),
        })
        .on_press(msg),
    ]
    .spacing(10)
    .align_y(Vertical::Center);

    if let Some(tip) = help_tip {
        if !tip.is_empty() {
            r = r.push(help_badge(p, tip));
        }
    }

    r.into()
}

/// Themed radio button option (used for Keep Copy vs Overwrite in Post-Processing rules).
pub fn themed_radio_row<'a, Message: Clone + 'a>(
    p: AppearancePalette,
    label: impl Into<String>,
    selected: bool,
    on_press: Message,
) -> Element<'a, Message> {
    let inner_dot: Element<'a, Message> = if selected {
        container(Space::new(Length::Fixed(0.0), Length::Fixed(0.0)))
            .width(Length::Fixed(8.0))
            .height(Length::Fixed(8.0))
            .style(move |_| container::Style {
                background: Some(Background::Color(Color::WHITE)),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 999.0.into(),
                },
                ..Default::default()
            })
            .into()
    } else {
        Space::new(Length::Fixed(0.0), Length::Fixed(0.0)).into()
    };

    let ring = container(inner_dot)
        .width(Length::Fixed(18.0))
        .height(Length::Fixed(18.0))
        .center_x(Length::Fixed(18.0))
        .center_y(Length::Fixed(18.0))
        .style(move |_| container::Style {
            background: Some(Background::Color(if selected {
                p.accent
            } else {
                Color::TRANSPARENT
            })),
            border: Border {
                color: if selected { p.accent } else { p.card_border },
                width: 1.5,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
            text_color: None,
        });

    button(
        row![
            ring,
            text(label.into())
                .font(ui_medium())
                .size(p.sz(12.5))
                .color(p.text_primary),
        ]
        .spacing(8)
        .align_y(Vertical::Center),
    )
    .padding([3, 4])
    .style(move |_, _| button::Style {
        background: None,
        text_color: p.text_primary,
        border: Border::default(),
        shadow: Shadow::default(),
    })
    .on_press(on_press)
    .into()
}
