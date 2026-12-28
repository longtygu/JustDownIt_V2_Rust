use std::collections::HashMap;
use std::sync::OnceLock;

use iced::widget::image;
use iced::{Color, ContentFit, Element, Length};
use parking_lot::Mutex;

/// Cross-platform, zero-dependency crisp antialiased icons rendered via analytic SDFs into
/// cached 48x48 RGBA `iced::widget::image::Handle` bitmaps.
///
/// Why RGBA SDF icons instead of Unicode glyphs, `Canvas`, or `svg`:
/// - Unicode symbols render as tofu boxes (`▯`) when missing from system fonts.
/// - `iced_wgpu 0.13`'s `Canvas` (`triangle.rs`) clips translated meshes to `(0, 0, w, h)`.
/// - `iced_tiny_skia 0.13`'s `svg` calls `fontdb.load_system_fonts()` synchronously per window
///   open, stalling the UI thread for 1–3s on Windows.
/// - Pre-rasterized 48x48 RGBA `image::Handle` renders in <0.1ms with identical crisp quality
///   on both `tiny-skia` and `wgpu` across Windows, Linux, and macOS.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IconKind {
    Minimize,
    Maximize,
    Close,
    Plus,
    Play,
    Pause,
    Stop,
    Settings,
    ChevronDown,
    ChevronRight,
    ChevronUp,
    Info,
    Folder,
    Refresh,
    Trash,
    Heart,
    Activity,
    // Toolbar, Sidebar, Mode Switcher & Settings navigation icons
    Layers,
    Download,
    CheckCircle,
    AlertCircle,
    Film,
    Magnet,
    Archive,
    Swap,
    Clock,
    Tag,
    Copy,
    Palette,
    Sparkle,
    Plug,
    Terminal,
    Leaf,
    Sliders,
    Bolt,
    Search,
    Star,
}

const TEX_SIZE: u32 = 32;

type IconCache = Mutex<HashMap<(IconKind, [u8; 4]), image::Handle>>;

fn icon_cache() -> &'static IconCache {
    static CACHE: OnceLock<IconCache> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn color_key(c: Color) -> [u8; 4] {
    let raw_a = (c.a.clamp(0.0, 1.0) * 255.0).round() as u8;
    // Quantize animated translucent alphas into 16 steps so fade animations never thrash the cache.
    let quant_a = if raw_a >= 248 {
        255
    } else if raw_a <= 8 {
        0
    } else {
        (raw_a / 16) * 16
    };
    [
        (c.r.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.g.clamp(0.0, 1.0) * 255.0).round() as u8,
        (c.b.clamp(0.0, 1.0) * 255.0).round() as u8,
        quant_a,
    ]
}

fn cached_handle(kind: IconKind, color: Color) -> image::Handle {
    let key = (kind, color_key(color));
    let mut cache = icon_cache().lock();
    if let Some(handle) = cache.get(&key) {
        return handle.clone();
    }
    let rgba = rasterize_sdf(kind, key.1);
    let handle = image::Handle::from_rgba(TEX_SIZE, TEX_SIZE, rgba);
    if cache.len() > 1024 {
        // Evict only animated translucent variants first; keep steady opaque UI icons warm.
        cache.retain(|(_, rgba_key), _| rgba_key[3] == 255);
        if cache.len() > 1024 {
            cache.clear();
        }
    }
    cache.insert(key, handle.clone());
    handle
}

pub fn icon<'a, M: 'a>(kind: IconKind, size: f32, color: Color) -> Element<'a, M> {
    image::Image::new(cached_handle(kind, color))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .content_fit(ContentFit::Contain)
        .into()
}

/// Signed distance to line segment AB.
fn sd_segment(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let pax = px - ax;
    let pay = py - ay;
    let bax = bx - ax;
    let bay = by - ay;
    let denom = (bax * bax + bay * bay).max(1e-6);
    let h = ((pax * bax + pay * bay) / denom).clamp(0.0, 1.0);
    let dx = pax - bax * h;
    let dy = pay - bay * h;
    (dx * dx + dy * dy).sqrt()
}

/// Signed distance to axis-aligned box centered at (cx, cy) with half-extents (hx, hy) and corner radius r.
fn sd_rounded_box(px: f32, py: f32, cx: f32, cy: f32, hx: f32, hy: f32, r: f32) -> f32 {
    let qx = (px - cx).abs() - (hx - r);
    let qy = (py - cy).abs() - (hy - r);
    let ox = qx.max(0.0);
    let oy = qy.max(0.0);
    (ox * ox + oy * oy).sqrt() + qx.max(qy).min(0.0) - r
}

/// Signed distance to circle centered at (cx, cy) with radius r.
fn sd_circle(px: f32, py: f32, cx: f32, cy: f32, r: f32) -> f32 {
    let dx = px - cx;
    let dy = py - cy;
    (dx * dx + dy * dy).sqrt() - r
}

/// Signed distance to filled triangle (counter-clockwise or clockwise).
fn sd_triangle(px: f32, py: f32, p0: (f32, f32), p1: (f32, f32), p2: (f32, f32)) -> f32 {
    let d0 = sd_segment(px, py, p0.0, p0.1, p1.0, p1.1);
    let d1 = sd_segment(px, py, p1.0, p1.1, p2.0, p2.1);
    let d2 = sd_segment(px, py, p2.0, p2.1, p0.0, p0.1);
    let dist = d0.min(d1).min(d2);
    let cross = |a: (f32, f32), b: (f32, f32)| (b.0 - a.0) * (py - a.1) - (b.1 - a.1) * (px - a.0);
    let c0 = cross(p0, p1);
    let c1 = cross(p1, p2);
    let c2 = cross(p2, p0);
    let inside = (c0 >= 0.0 && c1 >= 0.0 && c2 >= 0.0) || (c0 <= 0.0 && c1 <= 0.0 && c2 <= 0.0);
    if inside {
        -dist
    } else {
        dist
    }
}

/// Evaluates signed distance in normalized `[0.0, 24.0]` icon coordinates. Negative = inside.
fn icon_sdf(kind: IconKind, x: f32, y: f32) -> f32 {
    const HALF_STROKE: f32 = 1.25;
    match kind {
        IconKind::Minimize => sd_segment(x, y, 4.0, 12.5, 20.0, 12.5) - HALF_STROKE,
        IconKind::Maximize => sd_rounded_box(x, y, 12.0, 12.0, 7.6, 7.6, 1.5).abs() - HALF_STROKE,
        IconKind::Close => {
            let a = sd_segment(x, y, 5.2, 5.2, 18.8, 18.8);
            let b = sd_segment(x, y, 18.8, 5.2, 5.2, 18.8);
            a.min(b) - HALF_STROKE
        }
        IconKind::Plus => {
            let v = sd_segment(x, y, 12.0, 4.0, 12.0, 20.0);
            let h = sd_segment(x, y, 4.0, 12.0, 20.0, 12.0);
            v.min(h) - HALF_STROKE
        }
        IconKind::Play => sd_triangle(x, y, (6.0, 3.8), (20.2, 12.0), (6.0, 20.2)),
        IconKind::Pause => {
            let l = sd_rounded_box(x, y, 7.8, 12.0, 2.4, 8.0, 1.0);
            let r = sd_rounded_box(x, y, 16.2, 12.0, 2.4, 8.0, 1.0);
            l.min(r)
        }
        IconKind::Stop => sd_rounded_box(x, y, 12.0, 12.0, 7.0, 7.0, 1.8),
        IconKind::Settings => {
            let ring = sd_circle(x, y, 12.0, 12.0, 5.5).abs() - 1.4;
            let mut teeth = f32::MAX;
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (s, c) = ang.sin_cos();
                let d = sd_segment(
                    x,
                    y,
                    12.0 + c * 6.4,
                    12.0 + s * 6.4,
                    12.0 + c * 9.5,
                    12.0 + s * 9.5,
                ) - 1.35;
                teeth = teeth.min(d);
            }
            ring.min(teeth)
        }
        IconKind::ChevronDown => {
            let a = sd_segment(x, y, 5.0, 8.5, 12.0, 15.8);
            let b = sd_segment(x, y, 12.0, 15.8, 19.0, 8.5);
            a.min(b) - HALF_STROKE
        }
        IconKind::ChevronRight => {
            let a = sd_segment(x, y, 8.5, 5.0, 15.8, 12.0);
            let b = sd_segment(x, y, 15.8, 12.0, 8.5, 19.0);
            a.min(b) - HALF_STROKE
        }
        IconKind::ChevronUp => {
            let a = sd_segment(x, y, 5.0, 15.5, 12.0, 8.2);
            let b = sd_segment(x, y, 12.0, 8.2, 19.0, 15.5);
            a.min(b) - HALF_STROKE
        }
        IconKind::Info => {
            let ring = sd_circle(x, y, 12.0, 12.0, 9.0).abs() - 1.15;
            let dot = sd_circle(x, y, 12.0, 7.7, 1.35);
            let stem = sd_segment(x, y, 12.0, 11.4, 12.0, 16.6) - 1.15;
            ring.min(dot).min(stem)
        }
        IconKind::Folder => {
            let d1 = sd_segment(x, y, 3.2, 6.0, 9.8, 6.0);
            let d2 = sd_segment(x, y, 9.8, 6.0, 11.8, 8.6);
            let d3 = sd_segment(x, y, 11.8, 8.6, 20.8, 8.6);
            let d4 = sd_segment(x, y, 20.8, 8.6, 20.8, 18.8);
            let d5 = sd_segment(x, y, 20.8, 18.8, 3.2, 18.8);
            let d6 = sd_segment(x, y, 3.2, 18.8, 3.2, 6.0);
            d1.min(d2).min(d3).min(d4).min(d5).min(d6) - 1.15
        }
        IconKind::Refresh => {
            // Circular arc spanning ~275 degrees + crisp arrowhead at top-right
            let dx = x - 12.0;
            let dy = y - 12.0;
            let angle = dy.atan2(dx); // [-pi, pi]
            let in_gap = angle > -1.05 && angle < -0.10;
            let arc = if in_gap {
                let p1 = sd_circle(
                    x,
                    y,
                    12.0 + (-1.05f32).cos() * 8.0,
                    12.0 + (-1.05f32).sin() * 8.0,
                    1.15,
                );
                let p2 = sd_circle(
                    x,
                    y,
                    12.0 + (-0.10f32).cos() * 8.0,
                    12.0 + (-0.10f32).sin() * 8.0,
                    1.15,
                );
                p1.min(p2)
            } else {
                sd_circle(x, y, 12.0, 12.0, 8.0).abs() - 1.15
            };
            let h1 = sd_segment(x, y, 19.6, 3.8, 19.6, 9.2) - 1.15;
            let h2 = sd_segment(x, y, 14.2, 9.2, 19.6, 9.2) - 1.15;
            arc.min(h1).min(h2)
        }
        IconKind::Trash => {
            let lid = sd_segment(x, y, 3.6, 6.2, 20.4, 6.2);
            let handle = sd_segment(x, y, 9.2, 3.6, 14.8, 3.6)
                .min(sd_segment(x, y, 9.2, 3.6, 9.2, 6.2))
                .min(sd_segment(x, y, 14.8, 3.6, 14.8, 6.2));
            let left = sd_segment(x, y, 5.6, 6.2, 6.8, 20.2);
            let right = sd_segment(x, y, 18.4, 6.2, 17.2, 20.2);
            let bottom = sd_segment(x, y, 6.8, 20.2, 17.2, 20.2);
            let bar1 = sd_segment(x, y, 10.0, 10.4, 10.2, 16.6);
            let bar2 = sd_segment(x, y, 14.0, 10.4, 13.8, 16.6);
            lid.min(handle)
                .min(left)
                .min(right)
                .min(bottom)
                .min(bar1)
                .min(bar2)
                - 1.10
        }
        IconKind::Heart => {
            let l_lobe = sd_circle(x, y, 8.2, 8.6, 4.6);
            let r_lobe = sd_circle(x, y, 15.8, 8.6, 4.6);
            let base = sd_triangle(x, y, (3.8, 10.2), (20.2, 10.2), (12.0, 20.4));
            l_lobe.min(r_lobe).min(base)
        }
        IconKind::Activity => {
            let a = sd_segment(x, y, 2.4, 12.2, 6.6, 12.2);
            let b = sd_segment(x, y, 6.6, 12.2, 9.4, 4.4);
            let c = sd_segment(x, y, 9.4, 4.4, 14.6, 19.6);
            let d = sd_segment(x, y, 14.6, 19.6, 17.4, 12.2);
            let e = sd_segment(x, y, 17.4, 12.2, 21.6, 12.2);
            a.min(b).min(c).min(d).min(e) - 1.2
        }
        IconKind::Layers => {
            // 3 stacked horizontal list lines (Batch / All Downloads)
            let l1 = sd_segment(x, y, 4.0, 6.5, 20.0, 6.5);
            let l2 = sd_segment(x, y, 4.0, 12.0, 20.0, 12.0);
            let l3 = sd_segment(x, y, 4.0, 17.5, 15.5, 17.5);
            l1.min(l2).min(l3) - 1.25
        }
        IconKind::Download => {
            let stem = sd_segment(x, y, 12.0, 3.8, 12.0, 15.2);
            let left = sd_segment(x, y, 7.2, 10.6, 12.0, 15.4);
            let right = sd_segment(x, y, 16.8, 10.6, 12.0, 15.4);
            let tray_b = sd_segment(x, y, 4.2, 19.4, 19.8, 19.4);
            let tray_l = sd_segment(x, y, 4.2, 16.0, 4.2, 19.4);
            let tray_r = sd_segment(x, y, 19.8, 16.0, 19.8, 19.4);
            stem.min(left)
                .min(right)
                .min(tray_b)
                .min(tray_l)
                .min(tray_r)
                - 1.2
        }
        IconKind::CheckCircle => {
            let ring = sd_circle(x, y, 12.0, 12.0, 8.8).abs() - 1.15;
            let c1 = sd_segment(x, y, 8.0, 12.2, 10.8, 15.2) - 1.2;
            let c2 = sd_segment(x, y, 10.8, 15.2, 16.4, 9.0) - 1.2;
            ring.min(c1).min(c2)
        }
        IconKind::AlertCircle => {
            let ring = sd_circle(x, y, 12.0, 12.0, 8.8).abs() - 1.15;
            let bar = sd_segment(x, y, 12.0, 7.2, 12.0, 12.8) - 1.2;
            let dot = sd_circle(x, y, 12.0, 16.2, 1.3);
            ring.min(bar).min(dot)
        }
        IconKind::Film => {
            let frame = sd_rounded_box(x, y, 12.0, 12.0, 8.4, 6.8, 1.8).abs() - 1.15;
            let tri = sd_triangle(x, y, (9.8, 8.6), (16.0, 12.0), (9.8, 15.4));
            frame.min(tri)
        }
        IconKind::Magnet => {
            // U-shaped magnet with two vertical poles
            let left = sd_segment(x, y, 6.4, 4.4, 6.4, 13.0) - 1.35;
            let right = sd_segment(x, y, 17.6, 4.4, 17.6, 13.0) - 1.35;
            let arc = if y >= 13.0 {
                sd_circle(x, y, 12.0, 13.0, 5.6).abs() - 1.35
            } else {
                f32::MAX
            };
            let tip_l = sd_segment(x, y, 5.2, 7.8, 7.6, 7.8) - 0.9;
            let tip_r = sd_segment(x, y, 16.4, 7.8, 18.8, 7.8) - 0.9;
            left.min(right).min(arc).min(tip_l).min(tip_r)
        }
        IconKind::Archive => {
            let top = sd_rounded_box(x, y, 12.0, 6.4, 8.8, 2.2, 1.0).abs() - 1.1;
            let body = sd_rounded_box(x, y, 12.0, 14.4, 7.4, 5.6, 1.2).abs() - 1.1;
            let clasp = sd_segment(x, y, 9.6, 13.4, 14.4, 13.4) - 1.15;
            top.min(body).min(clasp)
        }
        IconKind::Swap => {
            let top = sd_segment(x, y, 4.4, 8.4, 19.2, 8.4);
            let t1 = sd_segment(x, y, 15.2, 4.8, 19.2, 8.4);
            let t2 = sd_segment(x, y, 15.2, 12.0, 19.2, 8.4);
            let bot = sd_segment(x, y, 4.8, 15.6, 19.6, 15.6);
            let b1 = sd_segment(x, y, 8.8, 12.0, 4.8, 15.6);
            let b2 = sd_segment(x, y, 8.8, 19.2, 4.8, 15.6);
            top.min(t1).min(t2).min(bot).min(b1).min(b2) - 1.15
        }
        IconKind::Clock => {
            let ring = sd_circle(x, y, 12.0, 12.0, 8.8).abs() - 1.15;
            let h1 = sd_segment(x, y, 12.0, 12.0, 12.0, 7.0) - 1.15;
            let h2 = sd_segment(x, y, 12.0, 12.0, 15.8, 14.2) - 1.15;
            ring.min(h1).min(h2)
        }
        IconKind::Tag => {
            let e1 = sd_segment(x, y, 4.2, 4.2, 12.2, 4.2);
            let e2 = sd_segment(x, y, 12.2, 4.2, 20.0, 12.0);
            let e3 = sd_segment(x, y, 20.0, 12.0, 12.0, 20.0);
            let e4 = sd_segment(x, y, 12.0, 20.0, 4.2, 12.2);
            let e5 = sd_segment(x, y, 4.2, 12.2, 4.2, 4.2);
            let hole = sd_circle(x, y, 8.4, 8.4, 1.4);
            e1.min(e2).min(e3).min(e4).min(e5).min(hole) - 1.1
        }
        IconKind::Copy => {
            let front = sd_rounded_box(x, y, 14.2, 14.2, 5.2, 5.8, 1.3).abs() - 1.1;
            let b1 = sd_segment(x, y, 4.8, 4.2, 14.6, 4.2) - 1.1;
            let b2 = sd_segment(x, y, 4.8, 4.2, 4.8, 15.0) - 1.1;
            front.min(b1).min(b2)
        }
        IconKind::Palette => {
            let ring = sd_circle(x, y, 12.0, 12.0, 8.8).abs() - 1.15;
            let d1 = sd_circle(x, y, 8.6, 9.6, 1.35);
            let d2 = sd_circle(x, y, 12.6, 7.8, 1.35);
            let d3 = sd_circle(x, y, 16.0, 10.6, 1.35);
            let d4 = sd_circle(x, y, 14.8, 15.2, 1.65);
            ring.min(d1).min(d2).min(d3).min(d4)
        }
        IconKind::Sparkle => {
            let v = sd_segment(x, y, 12.0, 3.4, 12.0, 20.6) - 1.1;
            let h = sd_segment(x, y, 3.4, 12.0, 20.6, 12.0) - 1.1;
            let d1 = sd_segment(x, y, 7.4, 7.4, 16.6, 16.6) - 0.9;
            let d2 = sd_segment(x, y, 16.6, 7.4, 7.4, 16.6) - 0.9;
            let core = sd_circle(x, y, 12.0, 12.0, 2.8);
            v.min(h).min(d1).min(d2).min(core)
        }
        IconKind::Plug => {
            let p1 = sd_segment(x, y, 9.0, 3.8, 9.0, 8.6);
            let p2 = sd_segment(x, y, 15.0, 3.8, 15.0, 8.6);
            let body = sd_rounded_box(x, y, 12.0, 11.4, 5.2, 3.0, 1.4).abs();
            let cord = sd_segment(x, y, 12.0, 14.4, 12.0, 20.4);
            p1.min(p2).min(body).min(cord) - 1.15
        }
        IconKind::Terminal => {
            let box_d = sd_rounded_box(x, y, 12.0, 12.0, 8.6, 7.2, 1.8).abs() - 1.1;
            let gt1 = sd_segment(x, y, 7.0, 9.2, 10.2, 12.0) - 1.1;
            let gt2 = sd_segment(x, y, 10.2, 12.0, 7.0, 14.8) - 1.1;
            let ul = sd_segment(x, y, 12.2, 14.8, 16.8, 14.8) - 1.1;
            box_d.min(gt1).min(gt2).min(ul)
        }
        IconKind::Leaf => {
            let stem = sd_segment(x, y, 5.2, 19.2, 17.8, 6.6) - 1.1;
            let top = sd_segment(x, y, 6.8, 13.0, 18.6, 5.4) - 1.15;
            let bot = sd_segment(x, y, 11.0, 17.2, 18.6, 5.4) - 1.15;
            let curve = sd_circle(x, y, 10.2, 13.8, 4.4).abs() - 1.1;
            stem.min(top).min(bot).min(curve.max(x - 14.0))
        }
        IconKind::Sliders => {
            let l1 = sd_segment(x, y, 4.0, 7.2, 20.0, 7.2) - 1.0;
            let l2 = sd_segment(x, y, 4.0, 12.0, 20.0, 12.0) - 1.0;
            let l3 = sd_segment(x, y, 4.0, 16.8, 20.0, 16.8) - 1.0;
            let k1 = sd_circle(x, y, 9.0, 7.2, 2.2);
            let k2 = sd_circle(x, y, 15.2, 12.0, 2.2);
            let k3 = sd_circle(x, y, 10.6, 16.8, 2.2);
            l1.min(l2).min(l3).min(k1).min(k2).min(k3)
        }
        IconKind::Bolt => {
            let t1 = sd_triangle(x, y, (13.6, 3.2), (5.8, 13.2), (12.4, 13.2));
            let t2 = sd_triangle(x, y, (11.6, 10.8), (18.2, 10.8), (10.4, 20.8));
            t1.min(t2)
        }
        IconKind::Search => {
            let lens = sd_circle(x, y, 10.6, 10.6, 5.8).abs() - 1.2;
            let handle = sd_segment(x, y, 14.9, 14.9, 19.6, 19.6) - 1.3;
            lens.min(handle)
        }
        IconKind::Star => {
            // Crisp 5-point filled star built from 5 symmetric triangles around (12, 12.2)
            let cx = 12.0_f32;
            let cy = 12.2_f32;
            let r_outer = 8.4_f32;
            let r_inner = 3.5_f32;
            let mut d = 1e6_f32;
            for i in 0..5 {
                let a0 = -std::f32::consts::FRAC_PI_2 + (i as f32) * std::f32::consts::TAU / 5.0;
                let a_prev = a0 - std::f32::consts::PI / 5.0;
                let a_next = a0 + std::f32::consts::PI / 5.0;
                let tip = (cx + r_outer * a0.cos(), cy + r_outer * a0.sin());
                let p1 = (cx + r_inner * a_prev.cos(), cy + r_inner * a_prev.sin());
                let p2 = (cx + r_inner * a_next.cos(), cy + r_inner * a_next.sin());
                d = d.min(sd_triangle(x, y, tip, p1, (cx, cy)));
                d = d.min(sd_triangle(x, y, tip, (cx, cy), p2));
            }
            d
        }
    }
}

fn rasterize_sdf(kind: IconKind, rgba_color: [u8; 4]) -> Vec<u8> {
    let mut buf = vec![0u8; (TEX_SIZE * TEX_SIZE * 4) as usize];
    let scale = 24.0 / (TEX_SIZE as f32);
    let aa_width = scale * 0.85;
    let base_alpha = (rgba_color[3] as f32) / 255.0;

    for py in 0..TEX_SIZE {
        let y = (py as f32 + 0.5) * scale;
        for px in 0..TEX_SIZE {
            let x = (px as f32 + 0.5) * scale;
            let d = icon_sdf(kind, x, y);
            let cov = (0.5 - d / (2.0 * aa_width)).clamp(0.0, 1.0);
            if cov > 0.002 {
                let idx = ((py * TEX_SIZE + px) * 4) as usize;
                buf[idx] = rgba_color[0];
                buf[idx + 1] = rgba_color[1];
                buf[idx + 2] = rgba_color[2];
                buf[idx + 3] = (cov * base_alpha * 255.0).round() as u8;
            }
        }
    }
    buf
}
