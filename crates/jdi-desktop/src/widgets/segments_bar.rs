use iced::widget::{container, horizontal_space, row};
use iced::{Background, Border, Color, Element, Length, Shadow};
use jdi_core::models::{ChunkSnapshot, ChunkState};

use crate::theme::with_alpha;

/// Pure-quad proportional segment map (zero `Canvas` dependency so it renders reliably
/// on both `wgpu` and `tiny-skia`).
pub fn compact_segments_bar<'a, M: 'a>(
    chunks: &[ChunkSnapshot],
    height: f32,
    bg_color: Color,
    active_color: Color,
    completed_color: Color,
    failed_color: Color,
    border_color: Color,
) -> Element<'a, M> {
    let mut seg_row = row![].spacing(2).width(Length::Fill).height(Length::Fill);

    for ch in chunks.iter().take(32) {
        let len = (ch.end_offset - ch.start_offset + 1).max(1);
        let done = (ch.current_offset - ch.start_offset).clamp(0, len);
        let pct = ((done as f64 / len as f64) * 100.0).round() as u16;
        let fill_col = match ch.state {
            ChunkState::Completed => completed_color,
            ChunkState::Active => active_color,
            ChunkState::Failed => failed_color,
            ChunkState::Pending => with_alpha(active_color, 0.25),
        };

        let inner: Element<'a, M> = if pct >= 100 {
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(Background::Color(fill_col)),
                    text_color: None,
                    border: Border::default(),
                    shadow: Shadow::default(),
                })
                .into()
        } else if pct == 0 {
            container(horizontal_space())
                .width(Length::Fill)
                .height(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(Background::Color(bg_color)),
                    text_color: None,
                    border: Border::default(),
                    shadow: Shadow::default(),
                })
                .into()
        } else {
            let filled = pct.max(1);
            let rem = (100 - filled).max(1);
            row![
                container(horizontal_space())
                    .width(Length::FillPortion(filled))
                    .height(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(fill_col)),
                        text_color: None,
                        border: Border::default(),
                        shadow: Shadow::default(),
                    }),
                container(horizontal_space())
                    .width(Length::FillPortion(rem))
                    .height(Length::Fill)
                    .style(move |_| container::Style {
                        background: Some(Background::Color(bg_color)),
                        text_color: None,
                        border: Border::default(),
                        shadow: Shadow::default(),
                    }),
            ]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        };

        seg_row = seg_row.push(
            container(inner)
                .width(Length::FillPortion(1))
                .height(Length::Fill)
                .style(move |_| container::Style {
                    background: Some(Background::Color(bg_color)),
                    text_color: None,
                    border: Border {
                        color: with_alpha(border_color, 0.65),
                        width: 1.0,
                        radius: 3.0.into(),
                    },
                    shadow: Shadow::default(),
                }),
        );
    }

    container(seg_row)
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .padding(3)
        .style(move |_| container::Style {
            background: Some(Background::Color(bg_color)),
            text_color: None,
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 6.0.into(),
            },
            shadow: Shadow::default(),
        })
        .into()
}
