use iced::alignment::{Horizontal, Vertical};
use iced::gradient::Linear;
use iced::widget::{button, container, horizontal_space, mouse_area, row, text};
use iced::{Background, Border, Color, Element, Length, Radians, Shadow};

use crate::theme::{with_alpha, AppearancePalette, OsChromeStyle};

/// Authentic OS-themed custom window titlebar supporting all 15 OS chrome styles,
/// drag-to-move, optional clickable Update Available pill banner, and native caption buttons.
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

    let title_text = text(title).size(12.5).color(palette.title_bar_text);

    let update_pill: Element<'a, M> = if let Some((label, msg)) = update_banner {
        let accent = palette.accent;
        button(text(label).size(11).color(Color::WHITE))
            .padding([3, 10])
            .style(move |_, status| {
                let bg = match status {
                    button::Status::Hovered => with_alpha(accent, 1.0),
                    _ => with_alpha(accent, 0.88),
                };
                button::Style {
                    background: Some(Background::Color(bg)),
                    text_color: Color::WHITE,
                    border: Border {
                        color: with_alpha(Color::WHITE, 0.35),
                        width: 1.0,
                        radius: 999.0.into(),
                    },
                    shadow: Shadow::default(),
                }
            })
            .on_press(msg)
            .into()
    } else {
        horizontal_space().width(Length::Shrink).into()
    };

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

        let mut dots = row![traffic_dot(red, on_close)]
            .spacing(7)
            .align_y(Vertical::Center);
        if show_minimize {
            dots = dots.push(traffic_dot(yellow, on_minimize));
        }
        if show_maximize {
            dots = dots.push(traffic_dot(green, on_maximize));
        }
        dots.into()
    } else {
        let close_bg = match style {
            OsChromeStyle::WinXP | OsChromeStyle::WinXPOlive | OsChromeStyle::WinXPRoyale => {
                Some(Color::from_rgb8(0xD9, 0x43, 0x2F))
            }
            OsChromeStyle::UbuntuYaru => Some(Color::from_rgb8(0xE9, 0x54, 0x20)),
            _ => None,
        };
        let round_buttons = matches!(
            style,
            OsChromeStyle::GnomeAdwaita | OsChromeStyle::UbuntuYaru
        );
        let btn_radius = if round_buttons {
            999.0
        } else if matches!(
            style,
            OsChromeStyle::Win8Metro | OsChromeStyle::Win10Fluent | OsChromeStyle::Win98Classic
        ) {
            0.0
        } else {
            4.0
        };

        let mut btns = row![].spacing(4).align_y(Vertical::Center);
        if show_minimize {
            btns = btns.push(caption_btn(
                "—",
                palette.title_bar_text,
                None,
                btn_radius,
                on_minimize,
            ));
        }
        if show_maximize {
            btns = btns.push(caption_btn(
                "□",
                palette.title_bar_text,
                None,
                btn_radius,
                on_maximize,
            ));
        }
        btns = btns.push(caption_btn(
            "✕",
            if close_bg.is_some() {
                Color::WHITE
            } else {
                palette.title_bar_text
            },
            close_bg,
            btn_radius,
            on_close,
        ));
        btns.into()
    };

    let inner_row: Element<'a, M> = if is_left_mac {
        row![
            controls,
            horizontal_space(),
            title_text,
            horizontal_space(),
            update_pill,
        ]
        .spacing(10)
        .align_y(Vertical::Center)
        .width(Length::Fill)
        .into()
    } else {
        let centered_linux = matches!(style, OsChromeStyle::GnomeAdwaita);
        if centered_linux {
            row![
                update_pill,
                horizontal_space(),
                title_text,
                horizontal_space(),
                controls,
            ]
            .spacing(10)
            .align_y(Vertical::Center)
            .width(Length::Fill)
            .into()
        } else {
            row![title_text, horizontal_space(), update_pill, controls,]
                .spacing(10)
                .align_y(Vertical::Center)
                .width(Length::Fill)
                .into()
        }
    };

    let start = palette.title_bar_start;
    let end = palette.title_bar_end;
    let border_bottom = match style {
        OsChromeStyle::KdeBreeze => Color::from_rgb8(0x3D, 0xAE, 0xE9),
        OsChromeStyle::KaliXfce => Color::from_rgb8(0x36, 0x7B, 0xF0),
        _ => palette.card_border,
    };

    let bar = container(inner_row)
        .padding([6, 12])
        .width(Length::Fill)
        .style(move |_| {
            let gradient = Linear::new(Radians(std::f32::consts::FRAC_PI_2))
                .add_stop(0.0, start)
                .add_stop(1.0, end);
            container::Style {
                background: Some(Background::Gradient(iced::Gradient::Linear(gradient))),
                text_color: None,
                border: Border {
                    color: border_bottom,
                    width: if matches!(style, OsChromeStyle::KdeBreeze) {
                        1.5
                    } else {
                        1.0
                    },
                    radius: 0.0.into(),
                },
                shadow: Shadow::default(),
            }
        });

    mouse_area(bar).on_press(on_drag).into()
}

fn traffic_dot<'a, M: Clone + 'a>(color: Color, on_press: M) -> Element<'a, M> {
    button(text("").size(8))
        .width(Length::Fixed(13.0))
        .height(Length::Fixed(13.0))
        .padding(0)
        .style(move |_, status| {
            let bg = match status {
                button::Status::Hovered => with_alpha(color, 0.82),
                _ => color,
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: Color::TRANSPARENT,
                border: Border {
                    color: with_alpha(Color::BLACK, 0.25),
                    width: 1.0,
                    radius: 999.0.into(),
                },
                shadow: Shadow::default(),
            }
        })
        .on_press(on_press)
        .into()
}

fn caption_btn<'a, M: Clone + 'a>(
    symbol: &'static str,
    fg: Color,
    fixed_bg: Option<Color>,
    radius: f32,
    on_press: M,
) -> Element<'a, M> {
    button(
        text(symbol)
            .size(11.5)
            .color(fg)
            .align_x(Horizontal::Center)
            .align_y(Vertical::Center),
    )
    .width(Length::Fixed(28.0))
    .height(Length::Fixed(22.0))
    .padding(0)
    .style(move |_, status| {
        let is_close = symbol == "✕";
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
                    with_alpha(Color::WHITE, 0.4)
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
