use iced::mouse;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::{Color, Point, Rectangle, Renderer, Size, Theme};

use crate::theme::with_alpha;

#[derive(Debug, Clone)]
pub struct SpeedGraphProgram {
    pub samples: Vec<f64>,
    pub stroke_color: Color,
    pub grid_color: Color,
    pub bg_color: Color,
}

impl<M> canvas::Program<M> for SpeedGraphProgram {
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

        // Background
        frame.fill_rectangle(Point::ORIGIN, Size::new(w, h), self.bg_color);

        // Horizontal reference grid lines (25%, 50%, 75%)
        let grid_stroke = Stroke::default()
            .with_color(self.grid_color)
            .with_width(1.0);
        for frac in [0.25f32, 0.50, 0.75] {
            let y = h * frac;
            let line = Path::line(Point::new(0.0, y), Point::new(w, y));
            frame.stroke(&line, grid_stroke);
        }

        if self.samples.len() < 2 {
            return vec![frame.into_geometry()];
        }

        let max_val = self.samples.iter().copied().fold(1024.0_f64, f64::max);
        let count = self.samples.len();
        let step_x = w / ((count - 1).max(1) as f32);

        let points: Vec<Point> = self
            .samples
            .iter()
            .enumerate()
            .map(|(i, &bps)| {
                let x = (i as f32) * step_x;
                let ratio = (bps / max_val).clamp(0.0, 1.0) as f32;
                let y = h - 4.0 - ratio * (h - 10.0);
                Point::new(x, y)
            })
            .collect();

        // Translucent area polygon beneath curve
        let fill_path = Path::new(|b| {
            b.move_to(Point::new(0.0, h));
            for p in &points {
                b.line_to(*p);
            }
            b.line_to(Point::new(w, h));
            b.close();
        });
        frame.fill(&fill_path, with_alpha(self.stroke_color, 0.22));

        // Crisp throughput polyline
        let line_path = Path::new(|b| {
            if let Some(first) = points.first() {
                b.move_to(*first);
                for p in &points[1..] {
                    b.line_to(*p);
                }
            }
        });
        frame.stroke(
            &line_path,
            Stroke::default()
                .with_color(self.stroke_color)
                .with_width(2.2),
        );

        vec![frame.into_geometry()]
    }
}
