use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::OnceLock;

use iced::widget::{container, image};
use iced::{Background, Border, Color, ContentFit, Element, Length, Shadow};
use parking_lot::Mutex;

use crate::theme::with_alpha;

/// User-selectable chart rendering style applied consistently across throughput,
/// live media speed, companion tool, and Task Manager performance graphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChartStyle {
    /// Authentic Windows 10 Task Manager aesthetic: fine grid + crisp anti-aliased continuous line + translucent area fill.
    TaskManager,
    /// Smooth Catmull-Rom curve with neon dual-layer glow stroke and rich gradient fill.
    SmoothWave,
    /// Precision vertical histogram bars with bright top highlight caps and subtle grid.
    BarHistogram,
    /// Clean minimal anti-aliased polyline with gentle wash and zero grid clutter.
    MinimalLine,
    /// Technical step-hold phosphor trace over a dot-matrix oscilloscope grid (Braun/TE look).
    Oscilloscope,
}

impl ChartStyle {
    pub const ALL: &'static [ChartStyle] = &[
        ChartStyle::TaskManager,
        ChartStyle::SmoothWave,
        ChartStyle::BarHistogram,
        ChartStyle::MinimalLine,
        ChartStyle::Oscilloscope,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::TaskManager => "TaskManager",
            Self::SmoothWave => "SmoothWave",
            Self::BarHistogram => "BarHistogram",
            Self::MinimalLine => "MinimalLine",
            Self::Oscilloscope => "Oscilloscope",
        }
    }

    pub fn from_id(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "smoothwave" | "smooth_wave" | "wave" => Self::SmoothWave,
            "barhistogram" | "bar_histogram" | "bars" | "bar" => Self::BarHistogram,
            "minimalline" | "minimal_line" | "minimal" => Self::MinimalLine,
            "oscilloscope" | "retrostep" | "retro_step" | "step" => Self::Oscilloscope,
            _ => Self::TaskManager,
        }
    }

    pub fn i18n_label_key(self) -> &'static str {
        match self {
            Self::TaskManager => "Chart_Style_TaskManager",
            Self::SmoothWave => "Chart_Style_SmoothWave",
            Self::BarHistogram => "Chart_Style_BarHistogram",
            Self::MinimalLine => "Chart_Style_MinimalLine",
            Self::Oscilloscope => "Chart_Style_Oscilloscope",
        }
    }

    pub fn i18n_desc_key(self) -> &'static str {
        match self {
            Self::TaskManager => "Chart_Style_TaskManager_Desc",
            Self::SmoothWave => "Chart_Style_SmoothWave_Desc",
            Self::BarHistogram => "Chart_Style_BarHistogram_Desc",
            Self::MinimalLine => "Chart_Style_MinimalLine_Desc",
            Self::Oscilloscope => "Chart_Style_Oscilloscope_Desc",
        }
    }
}

type ChartCache = Mutex<HashMap<u64, image::Handle>>;

fn chart_cache() -> &'static ChartCache {
    static CACHE: OnceLock<ChartCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn rgba_u8(c: Color) -> [u8; 4] {
    [
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.a.clamp(0.0, 1.0) * 255.0).round() as u8,
    ]
}

#[allow(clippy::too_many_arguments)]
fn blend_px(buf: &mut [u8], w: u32, h: u32, x: i32, y: i32, r: u8, g: u8, b: u8, alpha: f32) {
    if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || alpha <= 0.002 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    let idx = ((y as u32 * w + x as u32) * 4) as usize;
    let inv = 1.0 - a;
    buf[idx] = (r as f32 * a + buf[idx] as f32 * inv).round() as u8;
    buf[idx + 1] = (g as f32 * a + buf[idx + 1] as f32 * inv).round() as u8;
    buf[idx + 2] = (b as f32 * a + buf[idx + 2] as f32 * inv).round() as u8;
    let dst_a = buf[idx + 3] as f32 / 255.0;
    let out_a = (a + dst_a * inv).clamp(0.0, 1.0);
    buf[idx + 3] = (out_a * 255.0).round() as u8;
}

/// Anti-aliased line segment rasterizer using exact point-to-segment SDF coverage.
#[allow(clippy::too_many_arguments)]
fn draw_aa_segment(
    buf: &mut [u8],
    w: u32,
    h: u32,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thickness: f32,
    rgb: [u8; 3],
    alpha: f32,
) {
    let half = thickness * 0.5;
    let pad = half + 1.2;
    let min_x = (x0.min(x1) - pad).floor().max(0.0) as i32;
    let max_x = (x0.max(x1) + pad).ceil().min((w as f32) - 1.0) as i32;
    let min_y = (y0.min(y1) - pad).floor().max(0.0) as i32;
    let max_y = (y0.max(y1) + pad).ceil().min((h as f32) - 1.0) as i32;

    let dx = x1 - x0;
    let dy = y1 - y0;
    let len_sq = (dx * dx + dy * dy).max(1e-6);

    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            let t = (((fx - x0) * dx + (fy - y0) * dy) / len_sq).clamp(0.0, 1.0);
            let cx = x0 + dx * t;
            let cy = y0 + dy * t;
            let dist = ((fx - cx) * (fx - cx) + (fy - cy) * (fy - cy)).sqrt();
            let cov = (half + 0.75 - dist).clamp(0.0, 1.0);
            if cov > 0.005 {
                blend_px(buf, w, h, px, py, rgb[0], rgb[1], rgb[2], cov * alpha);
            }
        }
    }
}

/// Anti-aliased filled circle for live indicator dots.
#[allow(clippy::too_many_arguments)]
fn draw_aa_circle(
    buf: &mut [u8],
    w: u32,
    h: u32,
    cx: f32,
    cy: f32,
    radius: f32,
    rgb: [u8; 3],
    alpha: f32,
) {
    let min_x = (cx - radius - 1.5).floor().max(0.0) as i32;
    let max_x = (cx + radius + 1.5).ceil().min((w as f32) - 1.0) as i32;
    let min_y = (cy - radius - 1.5).floor().max(0.0) as i32;
    let max_y = (cy + radius + 1.5).ceil().min((h as f32) - 1.0) as i32;
    for py in min_y..=max_y {
        let dy = (py as f32 + 0.5) - cy;
        for px in min_x..=max_x {
            let dx = (px as f32 + 0.5) - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let cov = (radius + 0.7 - dist).clamp(0.0, 1.0);
            if cov > 0.005 {
                blend_px(buf, w, h, px, py, rgb[0], rgb[1], rgb[2], cov * alpha);
            }
        }
    }
}

/// Resamples incoming samples into `N` right-aligned normalized `[0.0..=1.0]` values.
fn normalize_samples<const N: usize>(samples: &[f64], max_scale: Option<f64>) -> ([f32; N], bool) {
    let peak = samples.iter().copied().fold(0.0_f64, f64::max);
    let any_active = peak > 1e-3;
    let denom = match max_scale {
        Some(fixed) if fixed > 0.0 => fixed.max(peak),
        _ => peak.max(1024.0),
    };

    let mut out = [0.0_f32; N];
    if samples.is_empty() {
        return (out, false);
    }
    let src_start = samples.len().saturating_sub(N);
    let src = &samples[src_start..];
    let offset = N.saturating_sub(src.len());
    for (i, &val) in src.iter().enumerate() {
        out[offset + i] = (val.max(0.0) / denom).clamp(0.0, 1.0) as f32;
    }
    (out, any_active)
}

fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

fn fill_bg(buf: &mut [u8], bg: [u8; 4]) {
    for px in buf.as_chunks_mut::<4>().0 {
        *px = bg;
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_grid(
    buf: &mut [u8],
    w: u32,
    h: u32,
    cols: u32,
    rows: u32,
    grid_rgb: [u8; 3],
    h_alpha: f32,
    v_alpha: f32,
) {
    if rows > 1 {
        for r in 1..rows {
            let y = ((r as f32 / rows as f32) * (h as f32)).round() as i32;
            for x in 0..w as i32 {
                blend_px(
                    buf,
                    w,
                    h,
                    x,
                    y,
                    grid_rgb[0],
                    grid_rgb[1],
                    grid_rgb[2],
                    h_alpha,
                );
            }
        }
    }
    if cols > 1 {
        for c in 1..cols {
            let x = ((c as f32 / cols as f32) * (w as f32)).round() as i32;
            for y in 0..h as i32 {
                blend_px(
                    buf,
                    w,
                    h,
                    x,
                    y,
                    grid_rgb[0],
                    grid_rgb[1],
                    grid_rgb[2],
                    v_alpha,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn rasterize_chart_handle(
    style: ChartStyle,
    norm: &[f32; 60],
    any_active: bool,
    w: u32,
    h: u32,
    line_color: Color,
    grid_color: Color,
    bg_color: Color,
) -> image::Handle {
    let line_c = rgba_u8(line_color);
    let grid_c = rgba_u8(grid_color);
    let bg_c = rgba_u8(bg_color);
    let line_rgb = [line_c[0], line_c[1], line_c[2]];
    let grid_rgb = [grid_c[0], grid_c[1], grid_c[2]];

    // Build deterministic cache key from quantized sample curve + colors + dimensions
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (style, w, h, line_c, grid_c, bg_c, any_active).hash(&mut hasher);
    for &v in norm {
        ((v * 255.0).round() as u8).hash(&mut hasher);
    }
    let key = hasher.finish();

    {
        let cache = chart_cache().lock();
        if let Some(handle) = cache.get(&key) {
            return handle.clone();
        }
    }

    let mut buf = vec![0u8; (w * h * 4) as usize];
    fill_bg(&mut buf, [bg_c[0], bg_c[1], bg_c[2], 255]);

    let wf = w as f32;
    let hf = h as f32;
    let top_pad = 5.0_f32;
    let bot_pad = 3.0_f32;
    let plot_h = (hf - top_pad - bot_pad).max(8.0);
    let base_y = hf - bot_pad;

    let y_for =
        |ratio: f32| -> f32 { (base_y - ratio.clamp(0.0, 1.0) * plot_h).clamp(top_pad, base_y) };

    match style {
        ChartStyle::TaskManager => {
            // Authentic Windows 10 Task Manager 10x4 precision grid
            let tm_grid = [
                ((grid_rgb[0] as f32 * 0.65) + (line_rgb[0] as f32 * 0.35)).round() as u8,
                ((grid_rgb[1] as f32 * 0.65) + (line_rgb[1] as f32 * 0.35)).round() as u8,
                ((grid_rgb[2] as f32 * 0.65) + (line_rgb[2] as f32 * 0.35)).round() as u8,
            ];
            draw_grid(&mut buf, w, h, 10, 4, tm_grid, 0.32, 0.24);

            // Sample continuous curve per X pixel for seamless area fill + crisp diagonal polyline
            let n = norm.len();
            let mut ys = vec![base_y; w as usize];
            for (x, y_slot) in ys.iter_mut().enumerate() {
                let u = (x as f32 / (wf - 1.0).max(1.0)) * ((n - 1) as f32);
                let i0 = (u.floor() as usize).min(n - 1);
                let i1 = (i0 + 1).min(n - 1);
                let frac = u - (i0 as f32);
                let val = norm[i0] + (norm[i1] - norm[i0]) * frac;
                let y_curve = y_for(val);
                *y_slot = y_curve;

                // Translucent vertical gradient area fill underneath curve
                let y_top = y_curve.ceil() as i32;
                let y_bot = base_y.floor() as i32;
                let span = (y_bot - y_top).max(1) as f32;
                if val > 0.004 {
                    for py in y_top..=y_bot {
                        let depth = ((py - y_top) as f32 / span).clamp(0.0, 1.0);
                        let fill_a = 0.34 * (1.0 - depth) + 0.07 * depth;
                        blend_px(
                            &mut buf,
                            w,
                            h,
                            x as i32,
                            py,
                            line_rgb[0],
                            line_rgb[1],
                            line_rgb[2],
                            fill_a,
                        );
                    }
                }
            }

            // Crisp anti-aliased continuous diagonal polyline across sample vertices
            for i in 0..(n - 1) {
                let x0 = (i as f32 / (n - 1) as f32) * (wf - 1.0);
                let x1 = ((i + 1) as f32 / (n - 1) as f32) * (wf - 1.0);
                let y0 = y_for(norm[i]);
                let y1 = y_for(norm[i + 1]);
                let seg_a = if any_active || norm[i] > 0.0 || norm[i + 1] > 0.0 {
                    0.96
                } else {
                    0.40
                };
                draw_aa_segment(&mut buf, w, h, x0, y0, x1, y1, 1.75, line_rgb, seg_a);
            }

            if any_active {
                let end_y = y_for(norm[n - 1]);
                draw_aa_circle(&mut buf, w, h, wf - 2.5, end_y, 3.6, line_rgb, 0.32);
                draw_aa_circle(&mut buf, w, h, wf - 2.5, end_y, 2.0, line_rgb, 0.98);
            }
        }
        ChartStyle::SmoothWave => {
            draw_grid(&mut buf, w, h, 0, 4, grid_rgb, 0.22, 0.0);

            let n = norm.len();
            let mut ys = vec![base_y; w as usize];
            for (x, y_slot) in ys.iter_mut().enumerate() {
                let u = (x as f32 / (wf - 1.0).max(1.0)) * ((n - 1) as f32);
                let i1 = (u.floor() as usize).min(n - 1);
                let i0 = i1.saturating_sub(1);
                let i2 = (i1 + 1).min(n - 1);
                let i3 = (i1 + 2).min(n - 1);
                let t = u - (i1 as f32);
                let val = catmull_rom(norm[i0], norm[i1], norm[i2], norm[i3], t).clamp(0.0, 1.0);
                let y_curve = y_for(val);
                *y_slot = y_curve;

                if val > 0.004 {
                    let y_top = y_curve.ceil() as i32;
                    let y_bot = base_y.floor() as i32;
                    let span = (y_bot - y_top).max(1) as f32;
                    for py in y_top..=y_bot {
                        let depth = ((py - y_top) as f32 / span).clamp(0.0, 1.0);
                        let fill_a = 0.42 * (1.0 - depth).powf(1.35) + 0.04;
                        blend_px(
                            &mut buf,
                            w,
                            h,
                            x as i32,
                            py,
                            line_rgb[0],
                            line_rgb[1],
                            line_rgb[2],
                            fill_a,
                        );
                    }
                }
            }

            // Dual-pass neon glow + crisp core along interpolated spline
            let step = 3usize;
            let mut x = 0usize;
            while x + step < w as usize {
                let nx = (x + step).min((w as usize) - 1);
                draw_aa_segment(
                    &mut buf, w, h, x as f32, ys[x], nx as f32, ys[nx], 4.0, line_rgb, 0.26,
                );
                draw_aa_segment(
                    &mut buf,
                    w,
                    h,
                    x as f32,
                    ys[x],
                    nx as f32,
                    ys[nx],
                    1.8,
                    line_rgb,
                    if any_active { 0.98 } else { 0.45 },
                );
                x = nx;
            }
            if any_active {
                let end_y = ys[(w as usize) - 1];
                draw_aa_circle(&mut buf, w, h, wf - 3.0, end_y, 4.5, line_rgb, 0.30);
                draw_aa_circle(&mut buf, w, h, wf - 3.0, end_y, 2.2, [255, 255, 255], 0.85);
            }
        }
        ChartStyle::BarHistogram => {
            draw_grid(&mut buf, w, h, 6, 4, grid_rgb, 0.28, 0.16);
            const BARS: usize = 30;
            let slot_w = wf / (BARS as f32);
            let gap = 2.0_f32;
            let bar_w = (slot_w - gap).max(2.0);
            for b in 0..BARS {
                // Average 2 adjacent samples from the 60-sample buffer
                let v = (norm[b * 2] + norm[b * 2 + 1]) * 0.5;
                let x0 = (b as f32 * slot_w + gap * 0.5).round() as i32;
                let x1 = ((b as f32 * slot_w + gap * 0.5 + bar_w).round() as i32).min(w as i32 - 1);
                let bar_h = if v > 0.004 {
                    (v * plot_h).max(3.0)
                } else {
                    2.0
                };
                let y_top = (base_y - bar_h).round() as i32;
                let y_bot = base_y.round() as i32;
                let fill_a = if v > 0.004 { 0.48 + 0.42 * v } else { 0.18 };
                for py in y_top..=y_bot {
                    let is_cap = v > 0.004 && py <= y_top + 1;
                    for px in x0..=x1 {
                        if is_cap {
                            blend_px(&mut buf, w, h, px, py, 255, 255, 255, 0.65);
                            blend_px(
                                &mut buf,
                                w,
                                h,
                                px,
                                py,
                                line_rgb[0],
                                line_rgb[1],
                                line_rgb[2],
                                0.85,
                            );
                        } else {
                            blend_px(
                                &mut buf,
                                w,
                                h,
                                px,
                                py,
                                line_rgb[0],
                                line_rgb[1],
                                line_rgb[2],
                                fill_a,
                            );
                        }
                    }
                }
            }
        }
        ChartStyle::MinimalLine => {
            // Subtle bottom baseline only (zero grid lines)
            let by = base_y.round() as i32;
            for x in 0..w as i32 {
                blend_px(
                    &mut buf,
                    w,
                    h,
                    x,
                    by,
                    grid_rgb[0],
                    grid_rgb[1],
                    grid_rgb[2],
                    0.30,
                );
            }
            let n = norm.len();
            for x in 0..w as usize {
                let u = (x as f32 / (wf - 1.0).max(1.0)) * ((n - 1) as f32);
                let i0 = (u.floor() as usize).min(n - 1);
                let i1 = (i0 + 1).min(n - 1);
                let frac = u - (i0 as f32);
                let val = norm[i0] + (norm[i1] - norm[i0]) * frac;
                if val > 0.004 {
                    let y_top = y_for(val).ceil() as i32;
                    let y_bot = base_y.floor() as i32;
                    let span = (y_bot - y_top).max(1) as f32;
                    for py in y_top..=y_bot {
                        let depth = ((py - y_top) as f32 / span).clamp(0.0, 1.0);
                        let fill_a = 0.16 * (1.0 - depth);
                        blend_px(
                            &mut buf,
                            w,
                            h,
                            x as i32,
                            py,
                            line_rgb[0],
                            line_rgb[1],
                            line_rgb[2],
                            fill_a,
                        );
                    }
                }
            }
            for i in 0..(n - 1) {
                let x0 = (i as f32 / (n - 1) as f32) * (wf - 1.0);
                let x1 = ((i + 1) as f32 / (n - 1) as f32) * (wf - 1.0);
                draw_aa_segment(
                    &mut buf,
                    w,
                    h,
                    x0,
                    y_for(norm[i]),
                    x1,
                    y_for(norm[i + 1]),
                    1.9,
                    line_rgb,
                    if any_active { 0.95 } else { 0.42 },
                );
            }
        }
        ChartStyle::Oscilloscope => {
            // Dot-matrix oscilloscope grid (every 16px X, 16px Y)
            let mut gx = 12i32;
            while gx < w as i32 - 4 {
                let mut gy = 10i32;
                while gy < h as i32 - 4 {
                    blend_px(
                        &mut buf,
                        w,
                        h,
                        gx,
                        gy,
                        grid_rgb[0],
                        grid_rgb[1],
                        grid_rgb[2],
                        0.55,
                    );
                    gy += 16;
                }
                gx += 16;
            }
            // Step-hold phosphor trace (Braun / hardware telemetry aesthetic)
            let n = norm.len();
            for i in 0..(n - 1) {
                let x0 = (i as f32 / (n - 1) as f32) * (wf - 1.0);
                let x1 = ((i + 1) as f32 / (n - 1) as f32) * (wf - 1.0);
                let y0 = y_for(norm[i]);
                let y1 = y_for(norm[i + 1]);
                if norm[i] > 0.004 {
                    let ix0 = x0.round() as i32;
                    let ix1 = x1.round() as i32;
                    let y_top = y0.ceil() as i32;
                    let y_bot = base_y.floor() as i32;
                    for px in ix0..=ix1 {
                        for py in y_top..=y_bot {
                            blend_px(
                                &mut buf,
                                w,
                                h,
                                px,
                                py,
                                line_rgb[0],
                                line_rgb[1],
                                line_rgb[2],
                                0.14,
                            );
                        }
                    }
                }
                let trace_a = if any_active { 0.95 } else { 0.45 };
                // Horizontal hold + vertical step with soft phosphor halo
                draw_aa_segment(&mut buf, w, h, x0, y0, x1, y0, 3.2, line_rgb, 0.22);
                draw_aa_segment(&mut buf, w, h, x0, y0, x1, y0, 1.6, line_rgb, trace_a);
                if (y1 - y0).abs() > 0.5 {
                    draw_aa_segment(&mut buf, w, h, x1, y0, x1, y1, 1.5, line_rgb, trace_a);
                }
            }
        }
    }

    let handle = image::Handle::from_rgba(w, h, buf);
    let mut cache = chart_cache().lock();
    if cache.len() >= 128 {
        cache.clear();
    }
    cache.insert(key, handle.clone());
    handle
}

/// Universal high-performance cached RGBA telemetry chart supporting all 5 `ChartStyle` modes.
/// Renders into a single `iced::widget::Image` (1 widget instead of 200+ nested containers)
/// with identical crisp anti-aliased quality on both `tiny-skia` and `wgpu`.
pub fn telemetry_chart<'a, M: 'a>(
    samples: &[f64],
    max_scale: Option<f64>,
    height: f32,
    style: ChartStyle,
    line_color: Color,
    grid_color: Color,
    bg_color: Color,
) -> Element<'a, M> {
    let clamped_h = height.clamp(32.0, 220.0);
    let tex_h = (clamped_h.round() as u32).clamp(40, 220);
    let tex_w = 360u32;
    let (norm, any_active) = normalize_samples::<60>(samples, max_scale);
    let handle = rasterize_chart_handle(
        style, &norm, any_active, tex_w, tex_h, line_color, grid_color, bg_color,
    );

    let border_col = match style {
        ChartStyle::TaskManager => with_alpha(line_color, 0.55),
        ChartStyle::SmoothWave => with_alpha(line_color, 0.45),
        ChartStyle::MinimalLine => with_alpha(grid_color, 0.45),
        _ => with_alpha(grid_color, 0.78),
    };
    let radius: f32 = match style {
        ChartStyle::TaskManager => 4.0,
        ChartStyle::Oscilloscope => 4.0,
        _ => 7.0,
    };

    container(
        image::Image::new(handle)
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(clamped_h))
    .padding(1)
    .style(move |_| container::Style {
        background: Some(Background::Color(bg_color)),
        text_color: None,
        border: Border {
            color: border_col,
            width: 1.0,
            radius: radius.into(),
        },
        shadow: Shadow::default(),
    })
    .into()
}

/// Backward-compatible sparkline wrapper delegating to the fast RGBA chart engine.
pub fn speed_graph<'a, M: 'a>(
    samples: &[f64],
    height: f32,
    bar_color: Color,
    grid_color: Color,
    bg_color: Color,
) -> Element<'a, M> {
    telemetry_chart(
        samples,
        None,
        height,
        ChartStyle::TaskManager,
        bar_color,
        grid_color,
        bg_color,
    )
}

/// Backward-compatible grid speed chart wrapper delegating to the fast RGBA chart engine.
pub fn grid_speed_graph<'a, M: 'a>(
    samples: &[f64],
    height: f32,
    bar_color: Color,
    grid_color: Color,
    bg_color: Color,
) -> Element<'a, M> {
    telemetry_chart(
        samples,
        None,
        height,
        ChartStyle::TaskManager,
        bar_color,
        grid_color,
        bg_color,
    )
}

/// Backward-compatible continuous grid area chart delegating to the fast RGBA chart engine.
pub fn continuous_grid_speed_graph<'a, M: 'a>(
    samples: &[f64],
    height: f32,
    line_color: Color,
    grid_color: Color,
    bg_color: Color,
) -> Element<'a, M> {
    telemetry_chart(
        samples,
        None,
        height,
        ChartStyle::TaskManager,
        line_color,
        grid_color,
        bg_color,
    )
}

/// Combined live progress + smooth sinusoidal wave chart for the inline App Update drawer,
/// rendered into a single cached RGBA bitmap (1 widget instead of 240 nested containers).
pub fn waveform_progress_speed_graph<'a, M: 'a>(
    samples: &[f64],
    progress_pct: f32,
    wave_phase: f32,
    height: f32,
    wave_color: Color,
    grid_color: Color,
    bg_color: Color,
) -> Element<'a, M> {
    let clamped_h = height.clamp(40.0, 180.0);
    let w = 360u32;
    let h = (clamped_h.round() as u32).clamp(44, 180);
    let pct = progress_pct.clamp(0.0, 100.0);
    let (norm, any_active) = normalize_samples::<60>(samples, None);

    let wave_c = rgba_u8(wave_color);
    let grid_c = rgba_u8(grid_color);
    let bg_c = rgba_u8(bg_color);
    let wave_rgb = [wave_c[0], wave_c[1], wave_c[2]];
    let grid_rgb = [grid_c[0], grid_c[1], grid_c[2]];

    // Quantize phase & pct slightly so steady frames hit cache
    let phase_q = ((wave_phase * 10.0).round() as i32).rem_euclid(64);
    let pct_q = (pct * 2.0).round() as u16;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (
        0x57415645u32,
        w,
        h,
        wave_c,
        grid_c,
        bg_c,
        pct_q,
        phase_q,
        any_active,
    )
        .hash(&mut hasher);
    for &v in &norm {
        ((v * 255.0).round() as u8).hash(&mut hasher);
    }
    let key = hasher.finish();

    let handle = {
        let cache = chart_cache().lock();
        cache.get(&key).cloned()
    }
    .unwrap_or_else(|| {
        let mut buf = vec![0u8; (w * h * 4) as usize];
        fill_bg(&mut buf, [bg_c[0], bg_c[1], bg_c[2], 255]);
        draw_grid(&mut buf, w, h, 8, 4, grid_rgb, 0.28, 0.18);

        let wf = w as f32;
        let hf = h as f32;
        let top_pad = 6.0_f32;
        let bot_pad = 4.0_f32;
        let plot_h = (hf - top_pad - bot_pad).max(12.0);
        let base_y = hf - bot_pad;
        let prog_x = ((pct / 100.0) * wf).round() as i32;

        let mut ys = vec![base_y; w as usize];
        for (x, y_slot) in ys.iter_mut().enumerate() {
            let u = (x as f32 / (wf - 1.0).max(1.0)) * 59.0;
            let i0 = (u.floor() as usize).min(59);
            let i1 = (i0 + 1).min(59);
            let frac = u - (i0 as f32);
            let speed_r = norm[i0] + (norm[i1] - norm[i0]) * frac;
            let in_prog = (x as i32) <= prog_x && pct > 0.2;
            let ripple = ((x as f32 * 0.055) - wave_phase * 4.2).sin() * 0.075;
            let eff = if speed_r > 0.005 {
                (speed_r * 0.80 + 0.16 + ripple).clamp(0.08, 0.96)
            } else if in_prog {
                (0.26 + ripple * 0.85).clamp(0.12, 0.44)
            } else {
                0.03
            };
            let y_curve = (base_y - eff * plot_h).clamp(top_pad, base_y);
            *y_slot = y_curve;

            let y_top = y_curve.ceil() as i32;
            let y_bot = base_y.floor() as i32;
            let span = (y_bot - y_top).max(1) as f32;
            if in_prog || speed_r > 0.005 {
                let top_a = if in_prog { 0.44 } else { 0.24 };
                for py in y_top..=y_bot {
                    let depth = ((py - y_top) as f32 / span).clamp(0.0, 1.0);
                    let a = top_a * (1.0 - depth) + 0.06;
                    blend_px(
                        &mut buf,
                        w,
                        h,
                        x as i32,
                        py,
                        wave_rgb[0],
                        wave_rgb[1],
                        wave_rgb[2],
                        a,
                    );
                }
            }
        }

        // Crisp neon crest stroke
        let mut x = 0usize;
        while x + 3 < w as usize {
            let nx = (x + 3).min((w as usize) - 1);
            let active_seg = (x as i32) <= prog_x || any_active;
            draw_aa_segment(
                &mut buf,
                w,
                h,
                x as f32,
                ys[x],
                nx as f32,
                ys[nx],
                3.6,
                wave_rgb,
                if active_seg { 0.26 } else { 0.08 },
            );
            draw_aa_segment(
                &mut buf,
                w,
                h,
                x as f32,
                ys[x],
                nx as f32,
                ys[nx],
                1.8,
                wave_rgb,
                if active_seg { 0.96 } else { 0.35 },
            );
            x = nx;
        }

        // Vertical glowing progress cursor line
        if prog_x > 1 && prog_x < w as i32 - 1 {
            for py in 2..(h as i32 - 2) {
                blend_px(&mut buf, w, h, prog_x, py, 255, 255, 255, 0.55);
            }
            let cy = ys[prog_x as usize];
            draw_aa_circle(&mut buf, w, h, prog_x as f32, cy, 4.0, wave_rgb, 0.45);
            draw_aa_circle(
                &mut buf,
                w,
                h,
                prog_x as f32,
                cy,
                2.0,
                [255, 255, 255],
                0.92,
            );
        }

        let hdl = image::Handle::from_rgba(w, h, buf);
        let mut cache = chart_cache().lock();
        if cache.len() >= 128 {
            cache.clear();
        }
        cache.insert(key, hdl.clone());
        hdl
    });

    container(
        image::Image::new(handle)
            .width(Length::Fill)
            .height(Length::Fill)
            .content_fit(ContentFit::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(clamped_h))
    .padding(1)
    .style(move |_| container::Style {
        background: Some(Background::Color(bg_color)),
        text_color: None,
        border: Border {
            color: with_alpha(wave_color, 0.48),
            width: 1.0,
            radius: 8.0.into(),
        },
        shadow: Shadow::default(),
    })
    .into()
}
