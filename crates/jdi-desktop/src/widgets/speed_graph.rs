use iced::alignment::Vertical;
use iced::widget::{column, container, row, stack, vertical_space};
use iced::{Background, Border, Color, Element, Length, Shadow};

use crate::theme::with_alpha;

/// Pure-quad live throughput bar sparkline (zero `Canvas` dependency so it renders
/// identically and crisply across both `wgpu` and `tiny-skia` on all platforms).
pub fn speed_graph<'a, M: 'a>(
    samples: &[f64],
    height: f32,
    bar_color: Color,
    grid_color: Color,
    bg_color: Color,
) -> Element<'a, M> {
    const BUCKETS: usize = 28;
    let max_val = samples.iter().copied().fold(1024.0_f64, f64::max);
    let inner_h = (height - 14.0).max(16.0);

    let start = samples.len().saturating_sub(BUCKETS);
    let slice = &samples[start..];
    let pad = BUCKETS.saturating_sub(slice.len());

    let mut bars = row![].spacing(2).align_y(Vertical::Bottom);
    for i in 0..BUCKETS {
        let bps = if i < pad { 0.0 } else { slice[i - pad] };
        let ratio = (bps / max_val).clamp(0.0, 1.0) as f32;
        let bar_h = if bps > 1.0 {
            (ratio * inner_h).max(3.0)
        } else {
            2.0
        };
        let fill = if bps > 1.0 {
            with_alpha(bar_color, 0.55 + 0.45 * ratio)
        } else {
            with_alpha(grid_color, 0.35)
        };
        bars = bars.push(
            column![
                vertical_space(),
                container(vertical_space().height(Length::Fixed(bar_h)))
                    .width(Length::Fill)
                    .height(Length::Fixed(bar_h))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(fill)),
                        text_color: None,
                        border: Border {
                            color: Color::TRANSPARENT,
                            width: 0.0,
                            radius: 2.0.into(),
                        },
                        shadow: Shadow::default(),
                    }),
            ]
            .width(Length::Fill)
            .height(Length::Fixed(inner_h)),
        );
    }

    container(bars)
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .padding([6, 8])
        .style(move |_| container::Style {
            background: Some(Background::Color(bg_color)),
            text_color: None,
            border: Border {
                color: grid_color,
                width: 1.0,
                radius: 6.0.into(),
            },
            shadow: Shadow::default(),
        })
        .into()
}

/// Pure-quad live speed chart with crisp horizontal & vertical grid lines (for the expandable
/// mini telemetry drawer underneath downloading companion tools).
pub fn grid_speed_graph<'a, M: 'a>(
    samples: &[f64],
    height: f32,
    bar_color: Color,
    grid_color: Color,
    bg_color: Color,
) -> Element<'a, M> {
    const BUCKETS: usize = 28;
    const H_ROWS: usize = 3;
    const V_COLS: usize = 5;

    let max_val = samples.iter().copied().fold(1024.0_f64, f64::max);
    let inner_h = (height - 10.0).max(20.0);

    // Background horizontal grid lines
    let h_line_color = with_alpha(grid_color, 0.38);
    let v_line_color = with_alpha(grid_color, 0.25);

    let mut h_grid = column![].width(Length::Fill).height(Length::Fixed(inner_h));
    for r in 0..H_ROWS {
        h_grid = h_grid.push(
            column![
                container(vertical_space().height(Length::Fixed(1.0)))
                    .width(Length::Fill)
                    .height(Length::Fixed(1.0))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(if r == 0 {
                            with_alpha(grid_color, 0.22)
                        } else {
                            h_line_color
                        })),
                        text_color: None,
                        border: Border::default(),
                        shadow: Shadow::default(),
                    }),
                vertical_space().height(Length::Fill),
            ]
            .width(Length::Fill)
            .height(Length::Fill),
        );
    }

    // Background vertical grid lines
    let mut v_grid = row![].width(Length::Fill).height(Length::Fixed(inner_h));
    for c in 0..V_COLS {
        v_grid = v_grid.push(
            row![
                container(vertical_space().height(Length::Fixed(inner_h)))
                    .width(Length::Fixed(1.0))
                    .height(Length::Fixed(inner_h))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(if c == 0 {
                            Color::TRANSPARENT
                        } else {
                            v_line_color
                        })),
                        text_color: None,
                        border: Border::default(),
                        shadow: Shadow::default(),
                    }),
                vertical_space().width(Length::Fill),
            ]
            .width(Length::Fill)
            .height(Length::Fixed(inner_h)),
        );
    }

    // Foreground dynamic speed bars
    let start = samples.len().saturating_sub(BUCKETS);
    let slice = &samples[start..];
    let pad = BUCKETS.saturating_sub(slice.len());

    let mut bars = row![]
        .spacing(2)
        .align_y(Vertical::Bottom)
        .width(Length::Fill)
        .height(Length::Fixed(inner_h));

    for i in 0..BUCKETS {
        let bps = if i < pad { 0.0 } else { slice[i - pad] };
        let ratio = (bps / max_val).clamp(0.0, 1.0) as f32;
        let bar_h = if bps > 1.0 {
            (ratio * inner_h).max(3.0)
        } else {
            1.5
        };
        let fill = if bps > 1.0 {
            with_alpha(bar_color, 0.48 + 0.50 * ratio)
        } else {
            with_alpha(grid_color, 0.22)
        };
        let cap_color = if bps > 1.0 {
            with_alpha(Color::WHITE, 0.55)
        } else {
            Color::TRANSPARENT
        };
        bars = bars.push(
            column![
                vertical_space(),
                container(
                    container(vertical_space().height(Length::Fixed(2.0)))
                        .width(Length::Fill)
                        .height(Length::Fixed(2.0))
                        .style(move |_| container::Style {
                            background: Some(Background::Color(cap_color)),
                            text_color: None,
                            border: Border::default(),
                            shadow: Shadow::default(),
                        })
                )
                .width(Length::Fill)
                .height(Length::Fixed(bar_h))
                .style(move |_| container::Style {
                    background: Some(Background::Color(fill)),
                    text_color: None,
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: 1.5.into(),
                    },
                    shadow: Shadow::default(),
                }),
            ]
            .width(Length::Fill)
            .height(Length::Fixed(inner_h)),
        );
    }

    container(stack![h_grid, v_grid, bars])
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .padding([4, 6])
        .style(move |_| container::Style {
            background: Some(Background::Color(bg_color)),
            text_color: None,
            border: Border {
                color: with_alpha(grid_color, 0.72),
                width: 1.0,
                radius: 6.0.into(),
            },
            shadow: Shadow::default(),
        })
        .into()
}

/// Seamless continuous grid area chart (zero horizontal gap between fine-grained buckets,
/// smooth interpolated fill + crisp glowing top crest over a 4x6 precision grid).
/// Works identically across `tiny-skia` and `wgpu` with zero Canvas/shader overhead.
pub fn continuous_grid_speed_graph<'a, M: 'a>(
    samples: &[f64],
    height: f32,
    line_color: Color,
    grid_color: Color,
    bg_color: Color,
) -> Element<'a, M> {
    const BUCKETS: usize = 56;
    const H_ROWS: usize = 4;
    const V_COLS: usize = 6;

    let max_val = samples.iter().copied().fold(64.0 * 1024.0_f64, f64::max);
    let inner_h = (height - 10.0).max(28.0);

    let h_line_color = with_alpha(grid_color, 0.36);
    let v_line_color = with_alpha(grid_color, 0.24);

    let mut h_grid = column![].width(Length::Fill).height(Length::Fixed(inner_h));
    for r in 0..H_ROWS {
        h_grid = h_grid.push(
            column![
                container(vertical_space().height(Length::Fixed(1.0)))
                    .width(Length::Fill)
                    .height(Length::Fixed(1.0))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(if r == 0 {
                            with_alpha(grid_color, 0.18)
                        } else {
                            h_line_color
                        })),
                        text_color: None,
                        border: Border::default(),
                        shadow: Shadow::default(),
                    }),
                vertical_space().height(Length::Fill),
            ]
            .width(Length::Fill)
            .height(Length::Fill),
        );
    }

    let mut v_grid = row![].width(Length::Fill).height(Length::Fixed(inner_h));
    for c in 0..V_COLS {
        v_grid = v_grid.push(
            row![
                container(vertical_space().height(Length::Fixed(inner_h)))
                    .width(Length::Fixed(1.0))
                    .height(Length::Fixed(inner_h))
                    .style(move |_| container::Style {
                        background: Some(Background::Color(if c == 0 {
                            Color::TRANSPARENT
                        } else {
                            v_line_color
                        })),
                        text_color: None,
                        border: Border::default(),
                        shadow: Shadow::default(),
                    }),
                vertical_space().width(Length::Fill),
            ]
            .width(Length::Fill)
            .height(Length::Fixed(inner_h)),
        );
    }

    // Resample / linearly interpolate recent speed samples across BUCKETS seamless columns
    let mut interpolated = [0.0_f64; BUCKETS];
    if samples.len() == 1 {
        interpolated[BUCKETS - 1] = samples[0];
    } else if samples.len() >= 2 {
        let src_start = samples.len().saturating_sub(BUCKETS);
        let src = &samples[src_start..];
        let src_len = src.len();
        if src_len >= BUCKETS {
            interpolated.copy_from_slice(&src[src_len - BUCKETS..]);
        } else {
            let offset = BUCKETS - src_len;
            for (i, &val) in src.iter().enumerate() {
                interpolated[offset + i] = val;
            }
            // Gently smooth a 2-step ramp into the first active sample so the curve feels organic
            if offset >= 2 && src[0] > 0.0 {
                interpolated[offset - 1] = src[0] * 0.55;
                interpolated[offset - 2] = src[0] * 0.22;
            }
        }
    }

    let mut area_cols = row![]
        .spacing(0)
        .align_y(Vertical::Bottom)
        .width(Length::Fill)
        .height(Length::Fixed(inner_h));

    for &bps in &interpolated {
        let ratio = (bps / max_val).clamp(0.0, 1.0) as f32;
        let active = bps > 1.0;
        let col_h = if active {
            (ratio * inner_h).max(3.0)
        } else {
            1.5
        };
        let fill = if active {
            with_alpha(line_color, 0.24 + 0.34 * ratio)
        } else {
            with_alpha(grid_color, 0.16)
        };
        let crest = if active {
            line_color
        } else {
            with_alpha(grid_color, 0.35)
        };
        area_cols = area_cols.push(
            column![
                vertical_space(),
                container(
                    container(vertical_space().height(Length::Fixed(2.2)))
                        .width(Length::Fill)
                        .height(Length::Fixed(2.2))
                        .style(move |_| container::Style {
                            background: Some(Background::Color(crest)),
                            text_color: None,
                            border: Border::default(),
                            shadow: Shadow::default(),
                        })
                )
                .width(Length::Fill)
                .height(Length::Fixed(col_h))
                .style(move |_| container::Style {
                    background: Some(Background::Color(fill)),
                    text_color: None,
                    border: Border::default(),
                    shadow: Shadow::default(),
                }),
            ]
            .width(Length::Fill)
            .height(Length::Fixed(inner_h)),
        );
    }

    container(stack![h_grid, v_grid, area_cols])
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .padding([4, 6])
        .style(move |_| container::Style {
            background: Some(Background::Color(bg_color)),
            text_color: None,
            border: Border {
                color: with_alpha(grid_color, 0.78),
                width: 1.0,
                radius: 8.0.into(),
            },
            shadow: Shadow::default(),
        })
        .into()
}
