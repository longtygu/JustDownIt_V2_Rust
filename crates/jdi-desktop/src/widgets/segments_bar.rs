use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};
use jdi_core::models::{ChunkSnapshot, ChunkState};

use crate::theme::with_alpha;

/// Renders all dynamic segments proportionally across the entire file length in a single
/// compact Canvas map (blue = active, green = completed, red = failed, subtle = pending).
#[derive(Debug, Clone)]
pub struct CompactSegmentsProgram {
    pub total_bytes: i64,
    pub chunks: Vec<ChunkSnapshot>,
    pub bg_color: Color,
    pub active_color: Color,
    pub completed_color: Color,
    pub failed_color: Color,
    pub border_color: Color,
}

impl<M> canvas::Program<M> for CompactSegmentsProgram {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = Frame::new(renderer, bounds.size());
        let w = bounds.width.max(1.0);
        let h = bounds.height.max(1.0);

        frame.fill_rectangle(Point::ORIGIN, Size::new(w, h), self.bg_color);

        let total = self.total_bytes.max(1) as f64;
        for chunk in &self.chunks {
            let seg_len = (chunk.end_offset - chunk.start_offset + 1).max(0) as f64;
            if seg_len <= 0.0 {
                continue;
            }
            let x0 = ((chunk.start_offset as f64) / total) as f32 * w;
            let seg_w = ((seg_len / total) as f32 * w).max(1.0);

            let done_bytes = (chunk.current_offset - chunk.start_offset)
                .clamp(0, chunk.end_offset - chunk.start_offset + 1)
                as f64;
            let fill_w = ((done_bytes / total) as f32 * w).clamp(0.0, seg_w);

            let fill_col = match chunk.state {
                ChunkState::Completed => self.completed_color,
                ChunkState::Active => self.active_color,
                ChunkState::Failed => self.failed_color,
                ChunkState::Pending => with_alpha(self.active_color, 0.25),
            };

            if fill_w > 0.0 {
                frame.fill_rectangle(Point::new(x0, 1.0), Size::new(fill_w, h - 2.0), fill_col);
            }

            // Thin divider between segments so work-stealing splits are visibly clear.
            if x0 > 0.5 {
                let divider = Path::line(Point::new(x0, 0.0), Point::new(x0, h));
                frame.stroke(
                    &divider,
                    Stroke::default()
                        .with_color(with_alpha(self.border_color, 0.7))
                        .with_width(1.0),
                );
            }
        }

        vec![frame.into_geometry()]
    }
}
