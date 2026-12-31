pub mod importer;

use std::sync::{Mutex, OnceLock, RwLock};

use iced::font::{Family, Stretch, Style as FontStyle, Weight};
use iced::widget::{
    button, checkbox, container, overlay, pick_list, progress_bar, rule, scrollable, text_input,
};
use iced::{Background, Border, Color, Font, Shadow, Theme};
use jdi_core::models::{DownloadPerformanceMode, PortableSettings};

/// Canonical typography scale aligned with the original JustDownIt design system.
pub const FONT_XS: f32 = 11.0;
pub const FONT_SM: f32 = 12.0;
pub const FONT_MD: f32 = 12.5;
pub const FONT_BODY: f32 = 13.5;
pub const FONT_SUBTITLE: f32 = 15.5;
pub const FONT_TITLE: f32 = 18.5;

/// Embedded Google Noto Sans (SIL OFL 1.1) with complete Vietnamese, Latin, Greek & Cyrillic glyphs.
pub const NOTO_SANS_REGULAR_TTF: &[u8] =
    include_bytes!("../../../../assets/Fonts/NotoSans-Regular.ttf");
pub const NOTO_SANS_BOLD_TTF: &[u8] = include_bytes!("../../../../assets/Fonts/NotoSans-Bold.ttf");

/// Built-in font family presets shown in Appearance Settings.
/// Noto Sans is the embedded multilingual default; Vietnamese-optimized faces are listed first.
pub const FONT_PRESETS: &[&str] = &[
    "Noto Sans",
    "Be Vietnam Pro",
    "Inter",
    "Roboto",
    "Open Sans",
    "IBM Plex Sans",
    "Plus Jakarta Sans",
    "Nunito",
    "Lexend",
    "Segoe UI",
    "Arial",
    "Tahoma",
    "Verdana",
    "Calibri",
    "Trebuchet MS",
    "SF Pro",
    "Ubuntu",
    "Georgia",
    "Times New Roman",
    "Consolas",
    "JetBrains Mono",
];

use crate::i18n::Language;

fn active_font_slot() -> &'static RwLock<&'static str> {
    static SLOT: OnceLock<RwLock<&'static str>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new("Noto Sans"))
}

fn active_language_slot() -> &'static RwLock<Language> {
    static SLOT: OnceLock<RwLock<Language>> = OnceLock::new();
    SLOT.get_or_init(|| RwLock::new(Language::En))
}

/// Synchronizes the globally active UI language so CJK (Japanese/Korean) and Thai automatically
/// resolve to full-glyph system fonts instead of Latin-only faces like Arial.
pub fn set_active_language(lang: Language) {
    let eff = lang.resolve_effective();
    if let Ok(mut w) = active_language_slot().write() {
        *w = eff;
    }
}

pub fn active_language() -> Language {
    active_language_slot()
        .read()
        .map(|r| *r)
        .unwrap_or(Language::En)
}

fn intern_font_name(name: &str) -> &'static str {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed.eq_ignore_ascii_case("system")
    {
        return "Noto Sans";
    }
    for &preset in FONT_PRESETS {
        if preset.eq_ignore_ascii_case(trimmed) {
            return preset;
        }
    }
    static INTERNED: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    let pool = INTERNED.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = pool.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&existing) = guard.iter().find(|&&s| s.eq_ignore_ascii_case(trimmed)) {
        return existing;
    }
    // Cap custom interned font names so repeated typing in custom font input never leaks unboundedly.
    if guard.len() >= 32 {
        return "Noto Sans";
    }
    let leaked: &'static str = Box::leak(trimmed.to_string().into_boxed_str());
    guard.push(leaked);
    leaked
}

pub fn resolve_font_family(name: &str) -> &'static str {
    intern_font_name(name)
}

/// Synchronizes the globally active UI font family used by all views and widgets.
pub fn set_active_font_family(name: &str) {
    let resolved = intern_font_name(name);
    if let Ok(mut w) = active_font_slot().write() {
        *w = resolved;
    }
}

pub fn active_font_family() -> &'static str {
    active_font_slot().read().map(|r| *r).unwrap_or("Noto Sans")
}

fn normalize_weight_for_family(family_name: &str, weight: Weight) -> Weight {
    // Classic 2-weight faces & our embedded Regular/Bold Noto Sans pair primarily ship
    // Regular (400) and Bold (700). Mapping Medium -> Normal and Semibold -> Bold guarantees
    // cosmic-text always selects crisp exact glyphs on Windows/Linux/macOS.
    let two_weight_face = matches!(
        family_name.to_ascii_lowercase().as_str(),
        "noto sans"
            | "arial"
            | "tahoma"
            | "verdana"
            | "georgia"
            | "times new roman"
            | "trebuchet ms"
            | "consolas"
            | "courier new"
            | "calibri"
            | "yu gothic ui"
            | "malgun gothic"
            | "leelawadee ui"
            | "meiryo"
            | "ms ui gothic"
    );
    if two_weight_face {
        match weight {
            Weight::Semibold | Weight::Bold | Weight::ExtraBold | Weight::Black => Weight::Bold,
            _ => Weight::Normal,
        }
    } else {
        weight
    }
}

pub fn ui_font(weight: Weight) -> Font {
    let name = active_font_family();
    let lang = active_language();
    let is_latin_only_face = matches!(
        name.to_ascii_lowercase().as_str(),
        "noto sans"
            | "be vietnam pro"
            | "open sans"
            | "ibm plex sans"
            | "plus jakarta sans"
            | "nunito"
            | "lexend"
            | "jetbrains mono"
            | "arial"
            | "segoe ui"
            | "calibri"
            | "verdana"
            | "georgia"
            | "times new roman"
            | "trebuchet ms"
            | "consolas"
            | "inter"
            | "roboto"
            | "ubuntu"
            | "sf pro"
    );

    // Automatically select a native full-glyph font for Japanese, Korean, and Thai when the
    // user is using Arial or another Latin-only font so non-Latin scripts never render tofu boxes.
    let (resolved_name, family) =
        if is_latin_only_face && matches!(lang, Language::Ja | Language::Ko | Language::Th) {
            #[cfg(windows)]
            {
                let win_face = match lang {
                    Language::Ja => "Yu Gothic UI",
                    Language::Ko => "Malgun Gothic",
                    Language::Th => "Leelawadee UI",
                    _ => name,
                };
                (win_face, Family::Name(win_face))
            }
            #[cfg(not(windows))]
            {
                (name, Family::SansSerif)
            }
        } else if cfg!(not(any(target_os = "windows", target_os = "macos")))
            && name.eq_ignore_ascii_case("Arial")
        {
            (name, Family::SansSerif)
        } else {
            (name, Family::Name(name))
        };

    let effective_weight = normalize_weight_for_family(resolved_name, weight);
    Font {
        family,
        weight: effective_weight,
        stretch: Stretch::Normal,
        style: FontStyle::Normal,
    }
}

pub fn ui_regular() -> Font {
    ui_font(Weight::Normal)
}

/// Returns true when the string contains complex scripts (Thai combining marks, CJK, Hangul,
/// or symbols) that require HarfBuzz `Shaping::Advanced` + system font fallback in iced 0.13.
pub fn needs_advanced_shaping(s: &str) -> bool {
    if matches!(
        active_language(),
        Language::Ja | Language::Ko | Language::Th
    ) {
        return true;
    }
    s.chars().any(|c| {
        let cp = c as u32;
        // Thai (0x0E00..=0x0E7F), CJK/Hiragana/Katakana/Hangul/Emoji (>= 0x2E80),
        // Arabic/Hebrew/Devanagari (0x0590..=0x0DFF)
        (0x0590..=0x0E7F).contains(&cp) || cp >= 0x2E80
    })
}

/// Returns the active `iced::widget::text::Shaping` strategy for pick_lists and dynamic widgets.
pub fn ui_shaping() -> iced::widget::text::Shaping {
    if matches!(
        active_language(),
        Language::Ja | Language::Ko | Language::Th
    ) {
        iced::widget::text::Shaping::Advanced
    } else {
        iced::widget::text::Shaping::Basic
    }
}

/// Drop-in replacement for `iced::widget::text` that ALWAYS binds the active UI font (Arial or
/// the native CJK/Thai face) and automatically enables HarfBuzz `Shaping::Advanced` for Japanese,
/// Korean, Thai, and any CJK/complex-script filenames so zero tofu boxes or broken Thai marks occur.
pub fn ui_text<'a>(content: impl iced::widget::text::IntoFragment<'a>) -> iced::widget::Text<'a> {
    let frag = content.into_fragment();
    let shaping = if needs_advanced_shaping(&frag) {
        iced::widget::text::Shaping::Advanced
    } else {
        iced::widget::text::Shaping::Basic
    };
    iced::widget::text(frag).font(ui_regular()).shaping(shaping)
}

pub fn ease_out_cubic(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    let inv = 1.0 - c;
    1.0 - inv * inv * inv
}

pub fn ease_out_quint(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    let inv = 1.0 - c;
    1.0 - inv * inv * inv * inv * inv
}

pub fn ease_out_expo(t: f32) -> f32 {
    let c = t.clamp(0.0, 1.0);
    if c >= 1.0 {
        1.0
    } else {
        1.0 - 2.0_f32.powf(-10.0 * c)
    }
}

/// Frame-rate-independent exponential smoothing (`dt` in seconds, `speed` ~ 12.0..20.0).
pub fn smooth_damp(current: f32, target: f32, speed: f32, dt: f32) -> f32 {
    let diff = target - current;
    if diff.abs() < 0.002 {
        return target;
    }
    let alpha = 1.0 - (-speed * dt.clamp(0.001, 0.05)).exp();
    current + diff * alpha
}

pub fn mode_signature_color(mode: DownloadPerformanceMode) -> Color {
    match mode {
        DownloadPerformanceMode::Eco => Color::from_rgb8(0x0D, 0x94, 0x88),
        DownloadPerformanceMode::Balance => Color::from_rgb8(0x16, 0xA3, 0x4A),
        DownloadPerformanceMode::Turbo => Color::from_rgb8(0x25, 0x63, 0xEB),
        DownloadPerformanceMode::Heavy24x7 => Color::from_rgb8(0xD9, 0x77, 0x06),
        DownloadPerformanceMode::Auto => Color::from_rgb8(0x7C, 0x3A, 0xED),
    }
}

pub fn default_ui_font() -> Font {
    ui_font(Weight::Normal)
}

pub fn ui_medium() -> Font {
    ui_font(Weight::Medium)
}

pub fn ui_semibold() -> Font {
    ui_font(Weight::Semibold)
}

pub fn ui_bold() -> Font {
    ui_font(Weight::Bold)
}

/// Keeps monospace-role fields visually unified with the active UI font (Arial by default,
/// or whatever font family the user selects in Appearance Settings).
pub fn mono_font(weight: Weight) -> Font {
    ui_font(weight)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlassMaterial {
    Solid,
    Win7Aero,
    Win10Acrylic,
    Ios26LiquidGlass,
    MacOsTahoeGlass,
}

impl GlassMaterial {
    pub const ALL: &'static [Self] = &[
        Self::Solid,
        Self::Win7Aero,
        Self::Win10Acrylic,
        Self::Ios26LiquidGlass,
        Self::MacOsTahoeGlass,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Solid => "None",
            Self::Win7Aero => "Win7Aero",
            Self::Win10Acrylic => "Win10Acrylic",
            Self::Ios26LiquidGlass => "Ios26LiquidGlass",
            Self::MacOsTahoeGlass => "MacOsTahoeGlass",
        }
    }

    pub fn from_id(raw: Option<&str>) -> Self {
        match raw
            .map(str::trim)
            .unwrap_or("None")
            .to_ascii_lowercase()
            .as_str()
        {
            "win7aero" | "aero" | "win7" => Self::Win7Aero,
            "win10acrylic" | "acrylic" | "win10" => Self::Win10Acrylic,
            "ios26liquidglass" | "liquidglass" | "ios26" => Self::Ios26LiquidGlass,
            "macostahoeglass" | "macosglass" | "macos" | "mica" => Self::MacOsTahoeGlass,
            _ => Self::Solid,
        }
    }

    pub const fn i18n_label_key(self) -> &'static str {
        match self {
            Self::Solid => "Glass_Solid",
            Self::Win7Aero => "Glass_Win7Aero",
            Self::Win10Acrylic => "Glass_Win10Acrylic",
            Self::Ios26LiquidGlass => "Glass_Ios26LiquidGlass",
            Self::MacOsTahoeGlass => "Glass_MacOsTahoeGlass",
        }
    }

    pub const fn i18n_desc_key(self) -> &'static str {
        match self {
            Self::Solid => "Glass_Solid_Desc",
            Self::Win7Aero => "Glass_Win7Aero_Desc",
            Self::Win10Acrylic => "Glass_Win10Acrylic_Desc",
            Self::Ios26LiquidGlass => "Glass_Ios26LiquidGlass_Desc",
            Self::MacOsTahoeGlass => "Glass_MacOsTahoeGlass_Desc",
        }
    }

    /// Returns `(window_opacity, card_opacity, blur_strength, card_radius, button_radius)`.
    pub const fn recommended_tuning(self) -> (f64, f64, i32, f64, f64) {
        match self {
            Self::Solid => (1.0, 1.0, 0, 10.0, 8.0),
            Self::Win7Aero => (0.76, 0.88, 72, 6.0, 4.0),
            Self::Win10Acrylic => (0.80, 0.90, 78, 2.0, 2.0),
            // Calibrated to dickwu/apple-design-skill: functional glass ~55-68%, crisp elevated content cards
            Self::Ios26LiquidGlass => (0.64, 0.94, 86, 18.0, 12.0),
            Self::MacOsTahoeGlass => (0.74, 0.94, 74, 14.0, 9.0),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OsChromeStyle {
    Fluent,
    Win10Fluent,
    WinXP,
    WinXPOlive,
    WinXPRoyale,
    Win7Aero,
    Win8Metro,
    Win98Classic,
    MacOsAqua,
    MacOsGraphite,
    AppleLiquidGlass,
    GnomeAdwaita,
    KdeBreeze,
    UbuntuYaru,
    KaliXfce,
    BraunTactile,
    IndigoBento,
    CyanOutline,
    PlumSunset,
    ObsidianCobalt,
    OrchidSlate,
}

impl OsChromeStyle {
    pub fn is_left_traffic_lights(self) -> bool {
        matches!(
            self,
            Self::MacOsAqua | Self::MacOsGraphite | Self::AppleLiquidGlass | Self::PlumSunset
        )
    }

    pub fn is_classic_os(self) -> bool {
        matches!(
            self,
            Self::WinXP | Self::WinXPOlive | Self::WinXPRoyale | Self::Win98Classic
        )
    }

    pub fn is_tactile_hardware(self) -> bool {
        matches!(self, Self::BraunTactile)
    }

    pub fn is_curated_bento(self) -> bool {
        matches!(
            self,
            Self::IndigoBento
                | Self::CyanOutline
                | Self::PlumSunset
                | Self::ObsidianCobalt
                | Self::OrchidSlate
        )
    }

    pub fn uses_sharp_window_corners(self) -> bool {
        matches!(
            self,
            Self::Win98Classic | Self::Win8Metro | Self::Win10Fluent
        )
    }

    pub fn chrome_badge_label(self) -> &'static str {
        match self {
            Self::Win10Fluent => "Windows 10 Fluent (0px Chrome)",
            Self::WinXP => "Windows XP Luna Chrome",
            Self::WinXPOlive => "Windows XP Olive Chrome",
            Self::WinXPRoyale => "Windows XP Royale Chrome",
            Self::Win7Aero => "Windows 7 Aero Glass Chrome",
            Self::Win8Metro => "Windows 8 Metro Flat Chrome",
            Self::Win98Classic => "Windows 98 Classic 3D Chrome",
            Self::MacOsAqua => "macOS Traffic Lights (Left)",
            Self::MacOsGraphite => "macOS Graphite Traffic Lights",
            Self::AppleLiquidGlass => "Apple Liquid Glass (macOS 26)",
            Self::GnomeAdwaita => "GNOME Adwaita HeaderBar",
            Self::KdeBreeze => "KDE Plasma Breeze Header",
            Self::UbuntuYaru => "Ubuntu Yaru HeaderBar",
            Self::KaliXfce => "Kali Linux XFCE Tactical Header",
            Self::BraunTactile => "Braun / TE Tactile Hardware",
            Self::IndigoBento => "Indigo Bento — Soft Rounded",
            Self::CyanOutline => "Cyan-Violet Outlined Bento",
            Self::PlumSunset => "Plum Sunset — macOS Glass",
            Self::ObsidianCobalt => "Obsidian Carbon — Flat Minimal",
            Self::OrchidSlate => "Orchid Slate — Vivid Gradient Bar",
            Self::Fluent => "Windows 11 Fluent Chrome",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct ThemePresetDefinition {
    pub id: &'static str,
    pub display_name: &'static str,
    pub description: &'static str,
    pub recommended_mode: &'static str,
    pub dark_surface_hex: &'static str,
    pub dark_panel_hex: &'static str,
    pub dark_card_hex: &'static str,
    pub dark_card_inner_hex: &'static str,
    pub light_surface_hex: &'static str,
    pub light_panel_hex: &'static str,
    pub light_card_hex: &'static str,
    pub light_card_inner_hex: &'static str,
    pub accent_hex: &'static str,
    pub progress_hex: &'static str,
    pub card_corner_radius: f32,
    pub button_corner_radius: f32,
    pub recommended_backdrop: &'static str,
    pub category: &'static str,
    pub chrome_style: OsChromeStyle,
    pub recommended_font: &'static str,
    pub dark_title_bar_start_hex: &'static str,
    pub dark_title_bar_end_hex: &'static str,
    pub light_title_bar_start_hex: &'static str,
    pub light_title_bar_end_hex: &'static str,
    pub title_bar_text_dark_hex: &'static str,
    pub title_bar_text_light_hex: &'static str,
    pub has_gloss_highlight: bool,
    pub has_classic_bevel: bool,
}

impl ThemePresetDefinition {
    pub fn picker_label(&self) -> String {
        format!("[{}] {}", self.category, self.display_name)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AppearancePalette {
    pub is_dark: bool,
    pub window_surface: Color,
    pub sidebar_bg: Color,
    pub toolbar_bg: Color,
    pub panel: Color,
    pub card: Color,
    pub card_inner: Color,
    pub graph_bg: Color,
    pub badge_bg: Color,
    pub card_border: Color,
    pub divider: Color,
    pub accent: Color,
    pub accent_vivid: Color,
    pub progress_fill: Color,
    pub title_bar_start: Color,
    pub title_bar_end: Color,
    pub title_bar_text: Color,
    pub text_primary: Color,
    pub text_secondary: Color,
    pub text_muted: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub card_radius: f32,
    pub button_radius: f32,
    pub card_padding: f32,
    pub card_max_width: f32,
    pub sidebar_width: f32,
    pub settings_nav_width: f32,
    pub tab_padding_x: f32,
    pub font_scale: f32,
    pub font_family: &'static str,
    pub glass_material: GlassMaterial,
    pub chrome_style: OsChromeStyle,
    pub has_gloss_highlight: bool,
    pub has_classic_bevel: bool,
}

impl AppearancePalette {
    pub fn sz(&self, base: f32) -> f32 {
        (base * self.font_scale).clamp(9.0, 28.0)
    }

    pub fn to_iced_theme(&self) -> Theme {
        let p = iced::theme::Palette {
            background: self.window_surface,
            text: self.text_primary,
            primary: self.accent,
            success: self.success,
            danger: self.danger,
        };
        Theme::custom("JustDownItV2".to_string(), p)
    }

    pub fn surface_container(&self) -> container::Style {
        let base = with_alpha(self.window_surface, 1.0);
        let bg = match self.glass_material {
            GlassMaterial::Solid => Background::Color(base),
            GlassMaterial::Win7Aero => {
                // Signature diagonal icy sapphire Aero glass sheen (high contrast under frosted panes)
                let hi = if self.is_dark {
                    mix(base, Color::from_rgb8(0x2F, 0x7A, 0xBA), 0.34)
                } else {
                    mix(base, Color::from_rgb8(0xB8, 0xDC, 0xFF), 0.55)
                };
                let mid = if self.is_dark {
                    mix(base, Color::from_rgb8(0x16, 0x35, 0x52), 0.35)
                } else {
                    mix(base, Color::from_rgb8(0xE8, 0xF4, 0xFF), 0.65)
                };
                let lo = if self.is_dark {
                    mix(base, Color::from_rgb8(0x0D, 0x22, 0x36), 0.45)
                } else {
                    mix(base, Color::from_rgb8(0xC6, 0xE2, 0xFC), 0.55)
                };
                let g = iced::gradient::Linear::new(iced::Radians(0.75))
                    .add_stop(0.0, hi)
                    .add_stop(0.42, mid)
                    .add_stop(0.50, hi)
                    .add_stop(1.0, lo);
                Background::Gradient(iced::Gradient::Linear(g))
            }
            GlassMaterial::Win10Acrylic => {
                let top = if self.is_dark {
                    mix(base, Color::from_rgb8(0x3B, 0x44, 0x54), 0.32)
                } else {
                    mix(base, Color::from_rgb8(0xE2, 0xE8, 0xF0), 0.45)
                };
                let bot = if self.is_dark {
                    mix(base, Color::from_rgb8(0x18, 0x1A, 0x20), 0.40)
                } else {
                    mix(base, Color::from_rgb8(0xF8, 0xFA, 0xFC), 0.50)
                };
                let g = iced::gradient::Linear::new(iced::Radians(std::f32::consts::PI))
                    .add_stop(0.0, top)
                    .add_stop(1.0, bot);
                Background::Gradient(iced::Gradient::Linear(g))
            }
            GlassMaterial::Ios26LiquidGlass => {
                // Apple HIG Two-Layer Liquid Glass ambient field so translucent Functional Layer
                // (titlebar, toolbar, sidebar, inspector) visibly refracts depth beneath clean cards.
                let c0 = if self.is_dark {
                    mix(base, self.accent, 0.28)
                } else {
                    mix(Color::from_rgb8(0xDC, 0xEA, 0xFF), self.accent, 0.16)
                };
                let c1 = if self.is_dark {
                    mix(base, Color::from_rgb8(0x3B, 0x1D, 0x5E), 0.28)
                } else {
                    Color::from_rgb8(0xF3, 0xEE, 0xFF)
                };
                let c2 = if self.is_dark {
                    mix(base, Color::from_rgb8(0x0A, 0x35, 0x4D), 0.32)
                } else {
                    Color::from_rgb8(0xE0, 0xF5, 0xFC)
                };
                let g = iced::gradient::Linear::new(iced::Radians(0.92))
                    .add_stop(0.0, c0)
                    .add_stop(0.52, c1)
                    .add_stop(1.0, c2);
                Background::Gradient(iced::Gradient::Linear(g))
            }
            GlassMaterial::MacOsTahoeGlass => {
                let c0 = if self.is_dark {
                    mix(base, self.accent, 0.18)
                } else {
                    mix(Color::from_rgb8(0xEA, 0xF0, 0xF8), self.accent, 0.08)
                };
                let c1 = if self.is_dark {
                    mix(base, Color::from_rgb8(0x28, 0x2C, 0x38), 0.32)
                } else {
                    Color::from_rgb8(0xF5, 0xF5, 0xF7)
                };
                let c2 = if self.is_dark {
                    mix(base, Color::from_rgb8(0x1D, 0x2A, 0x3A), 0.28)
                } else {
                    Color::from_rgb8(0xE8, 0xEC, 0xF2)
                };
                let g = iced::gradient::Linear::new(iced::Radians(1.1))
                    .add_stop(0.0, c0)
                    .add_stop(0.55, c1)
                    .add_stop(1.0, c2);
                Background::Gradient(iced::Gradient::Linear(g))
            }
        };
        let border_color = match self.glass_material {
            GlassMaterial::Win7Aero => with_alpha(
                Color::from_rgb8(0xBF, 0xE2, 0xFF),
                if self.is_dark { 0.45 } else { 0.85 },
            ),
            GlassMaterial::Ios26LiquidGlass => {
                with_alpha(Color::WHITE, if self.is_dark { 0.30 } else { 0.82 })
            }
            GlassMaterial::MacOsTahoeGlass => {
                with_alpha(Color::WHITE, if self.is_dark { 0.22 } else { 0.68 })
            }
            _ => self.card_border,
        };
        container::Style {
            background: Some(bg),
            text_color: Some(self.text_primary),
            border: Border {
                color: border_color,
                width: if self.has_classic_bevel { 2.0 } else { 1.0 },
                radius: 0.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn panel_container(&self) -> container::Style {
        container::Style {
            background: Some(Background::Color(self.panel)),
            text_color: Some(self.text_primary),
            border: Border::default(),
            shadow: Shadow::default(),
        }
    }

    pub fn flat_panel(&self, bg: Color) -> container::Style {
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(self.text_primary),
            border: Border::default(),
            shadow: Shadow::default(),
        }
    }

    pub fn divider_rule(&self) -> rule::Style {
        rule::Style {
            color: self.divider,
            width: 1,
            radius: 0.0.into(),
            fill_mode: rule::FillMode::Full,
        }
    }

    pub fn graph_container(&self) -> container::Style {
        container::Style {
            background: Some(Background::Color(self.graph_bg)),
            text_color: Some(self.text_primary),
            border: Border {
                color: self.card_border,
                width: 1.0,
                radius: (self.card_radius * 0.8).max(4.0).into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn segmented_track_container(&self, radius: f32) -> container::Style {
        let is_tactile = self.chrome_style.is_tactile_hardware();
        container::Style {
            background: Some(Background::Color(if is_tactile {
                if self.is_dark {
                    Color::from_rgb8(0x13, 0x15, 0x18)
                } else {
                    Color::from_rgb8(0xC5, 0xC8, 0xCE)
                }
            } else {
                self.badge_bg
            })),
            text_color: Some(self.text_primary),
            border: Border {
                color: if is_tactile && !self.is_dark {
                    Color::from_rgb8(0xAD, 0xB1, 0xB8)
                } else {
                    self.card_border
                },
                width: 1.0,
                radius: if is_tactile { radius.min(5.0) } else { radius }.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn segmented_pill_button(
        &self,
        active: bool,
        active_fill: Color,
        radius: f32,
        status: button::Status,
    ) -> button::Style {
        let is_tactile = self.chrome_style.is_tactile_hardware();
        let eff_radius = if is_tactile { radius.min(4.0) } else { radius };
        if active {
            if is_tactile && !self.is_dark && active_fill == self.accent {
                // Braun / Teenage Engineering raised light keycap with crisp Safety Orange trim
                let bg = match status {
                    button::Status::Hovered => Color::from_rgb8(0xFB, 0xFC, 0xFD),
                    button::Status::Pressed => Color::from_rgb8(0xE8, 0xEA, 0xEE),
                    _ => Color::from_rgb8(0xF6, 0xF7, 0xF9),
                };
                return button::Style {
                    background: Some(Background::Color(bg)),
                    text_color: Color::from_rgb8(0x1B, 0x1D, 0x21),
                    border: Border {
                        color: self.accent,
                        width: 1.5,
                        radius: eff_radius.into(),
                    },
                    shadow: Shadow::default(),
                };
            }
            let bg = match status {
                button::Status::Hovered => mix(active_fill, Color::WHITE, 0.10),
                button::Status::Pressed => mix(active_fill, Color::BLACK, 0.12),
                _ => active_fill,
            };
            button::Style {
                background: Some(Background::Color(bg)),
                text_color: if is_color_dark(active_fill) {
                    Color::WHITE
                } else {
                    Color::from_rgb8(0x11, 0x18, 0x27)
                },
                border: Border {
                    color: with_alpha(Color::WHITE, 0.28),
                    width: 1.0,
                    radius: eff_radius.into(),
                },
                shadow: Shadow::default(),
            }
        } else {
            let bg = match status {
                button::Status::Hovered => Some(Background::Color(mix(
                    self.badge_bg,
                    self.text_primary,
                    if self.is_dark { 0.10 } else { 0.07 },
                ))),
                button::Status::Pressed => Some(Background::Color(mix(
                    self.badge_bg,
                    self.text_primary,
                    if self.is_dark { 0.16 } else { 0.12 },
                ))),
                _ => None,
            };
            button::Style {
                background: bg,
                text_color: if matches!(status, button::Status::Hovered) {
                    self.text_primary
                } else {
                    self.text_secondary
                },
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: eff_radius.into(),
                },
                shadow: Shadow::default(),
            }
        }
    }

    pub fn status_pill_container(&self) -> container::Style {
        container::Style {
            background: Some(Background::Color(self.badge_bg)),
            text_color: Some(self.text_primary),
            border: Border {
                color: with_alpha(self.card_border, 0.7),
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn status_dot_container(&self, color: Color) -> container::Style {
        container::Style {
            background: Some(Background::Color(color)),
            text_color: None,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn swatch_container(&self, color: Color) -> container::Style {
        container::Style {
            background: Some(Background::Color(color)),
            text_color: None,
            border: Border {
                color: with_alpha(
                    if self.is_dark {
                        Color::WHITE
                    } else {
                        Color::BLACK
                    },
                    0.30,
                ),
                width: 1.0,
                radius: 3.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn sidebar_selected_uses_solid_accent(&self) -> bool {
        self.chrome_style == OsChromeStyle::IndigoBento
    }

    pub fn count_badge_container(&self, selected: bool) -> container::Style {
        let on_solid = selected && self.sidebar_selected_uses_solid_accent();
        container::Style {
            background: Some(Background::Color(if on_solid {
                with_alpha(Color::WHITE, 0.24)
            } else if selected {
                with_alpha(self.accent, if self.is_dark { 0.30 } else { 0.18 })
            } else {
                self.badge_bg
            })),
            text_color: Some(if on_solid {
                Color::WHITE
            } else if selected {
                self.accent_vivid
            } else {
                self.text_secondary
            }),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 8.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn card_container(&self) -> container::Style {
        let border_width = if self.has_classic_bevel {
            2.0
        } else if matches!(
            self.glass_material,
            GlassMaterial::Win7Aero | GlassMaterial::Ios26LiquidGlass
        ) {
            1.5
        } else if self.chrome_style == OsChromeStyle::CyanOutline {
            1.25
        } else {
            1.0
        };
        // Use fast-path solid fill (avoiding per-pixel CPU gradient rasterization in tiny-skia
        // across dozens of cards) while keeping crisp tactile borders.
        container::Style {
            background: Some(Background::Color(self.card)),
            text_color: Some(self.text_primary),
            border: Border {
                color: self.card_border,
                width: border_width,
                radius: self.card_radius.into(),
            },
            // Keep Shadow::default() so iced_wgpu 0.13 never hits quad-shadow layer corruption
            // inside nested containers or multi-window scrollables.
            shadow: Shadow::default(),
        }
    }

    pub fn tooltip_container(&self) -> container::Style {
        container::Style {
            background: Some(Background::Color(if self.is_dark {
                Color::from_rgb8(0x11, 0x16, 0x22)
            } else {
                Color::from_rgb8(0x1F, 0x29, 0x37)
            })),
            text_color: Some(Color::from_rgb8(0xF8, 0xFA, 0xFC)),
            border: Border {
                color: with_alpha(self.accent, 0.45),
                width: 1.0,
                radius: 6.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn inner_card_container(&self) -> container::Style {
        container::Style {
            background: Some(Background::Color(self.card_inner)),
            text_color: Some(self.text_primary),
            border: Border {
                color: self.card_border,
                width: 1.0,
                radius: (self.card_radius * 0.75).max(0.0).into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn badge_container(&self, bg: Color, text: Color) -> container::Style {
        container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(text),
            border: Border {
                color: with_alpha(text, 0.25),
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn primary_button_fg(&self) -> Color {
        if is_color_dark(self.accent) {
            Color::WHITE
        } else {
            Color::from_rgb8(0x11, 0x18, 0x27)
        }
    }

    pub fn primary_button(&self, status: button::Status) -> button::Style {
        let base_bg = match status {
            button::Status::Hovered => mix(self.accent, Color::WHITE, 0.14),
            button::Status::Pressed => mix(self.accent, Color::BLACK, 0.16),
            button::Status::Disabled => with_alpha(self.accent, 0.45),
            button::Status::Active => self.accent,
        };
        let fg = self.primary_button_fg();
        button::Style {
            background: Some(Background::Color(base_bg)),
            text_color: fg,
            border: Border {
                color: with_alpha(
                    Color::WHITE,
                    if self.has_gloss_highlight { 0.35 } else { 0.10 },
                ),
                width: 1.0,
                radius: self.button_radius.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn colored_button(&self, fill: Color, status: button::Status) -> button::Style {
        let is_disabled = matches!(status, button::Status::Disabled);
        let bg = match status {
            button::Status::Hovered => mix(fill, Color::WHITE, 0.14),
            button::Status::Pressed => mix(fill, Color::BLACK, 0.18),
            button::Status::Disabled => with_alpha(fill, if self.is_dark { 0.28 } else { 0.32 }),
            button::Status::Active => fill,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if is_disabled {
                with_alpha(Color::WHITE, 0.65)
            } else {
                Color::WHITE
            },
            border: Border {
                color: if is_disabled {
                    with_alpha(fill, 0.40)
                } else {
                    with_alpha(Color::WHITE, 0.16)
                },
                width: 1.0,
                radius: self.button_radius.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn secondary_button(&self, selected: bool, status: button::Status) -> button::Style {
        if self.chrome_style.is_tactile_hardware() {
            // Fast-path solid anodized keycap fill with crisp 1px border & Safety Orange active trim.
            let bg = if self.is_dark {
                match status {
                    button::Status::Hovered => Color::from_rgb8(0x31, 0x34, 0x3D),
                    button::Status::Pressed => Color::from_rgb8(0x21, 0x23, 0x29),
                    button::Status::Disabled => {
                        with_alpha(Color::from_rgb8(0x26, 0x29, 0x30), 0.50)
                    }
                    button::Status::Active => Color::from_rgb8(0x2A, 0x2D, 0x35),
                }
            } else {
                match status {
                    button::Status::Hovered => Color::from_rgb8(0xF8, 0xF9, 0xFB),
                    button::Status::Pressed => Color::from_rgb8(0xDC, 0xDE, 0xE3),
                    button::Status::Disabled => {
                        with_alpha(Color::from_rgb8(0xE8, 0xEA, 0xEE), 0.55)
                    }
                    button::Status::Active => Color::from_rgb8(0xF1, 0xF2, 0xF5),
                }
            };
            return button::Style {
                background: Some(Background::Color(bg)),
                text_color: if selected {
                    if self.is_dark {
                        Color::WHITE
                    } else {
                        Color::from_rgb8(0x16, 0x18, 0x1C)
                    }
                } else {
                    self.text_primary
                },
                border: Border {
                    color: if selected {
                        self.accent
                    } else {
                        self.card_border
                    },
                    width: if selected { 1.5 } else { 1.0 },
                    radius: self.button_radius.into(),
                },
                shadow: Shadow::default(),
            };
        }
        let base_surface = self.card_inner;
        let bg = if selected {
            match status {
                button::Status::Hovered => mix(
                    base_surface,
                    self.accent,
                    if self.is_dark { 0.34 } else { 0.24 },
                ),
                button::Status::Pressed => mix(
                    base_surface,
                    self.accent,
                    if self.is_dark { 0.42 } else { 0.32 },
                ),
                button::Status::Disabled => mix(base_surface, self.accent, 0.12),
                button::Status::Active => mix(
                    base_surface,
                    self.accent,
                    if self.is_dark { 0.24 } else { 0.16 },
                ),
            }
        } else {
            match status {
                button::Status::Hovered => mix(
                    base_surface,
                    self.accent,
                    if self.is_dark { 0.16 } else { 0.12 },
                ),
                button::Status::Pressed => mix(
                    base_surface,
                    self.accent,
                    if self.is_dark { 0.26 } else { 0.20 },
                ),
                button::Status::Disabled => with_alpha(base_surface, 0.45),
                button::Status::Active => base_surface,
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected {
                if self.is_dark {
                    mix(self.accent, Color::WHITE, 0.65)
                } else {
                    mix(self.accent, Color::BLACK, 0.30)
                }
            } else {
                self.text_primary
            },
            border: Border {
                color: if selected {
                    with_alpha(self.accent, 0.75)
                } else {
                    self.card_border
                },
                width: 1.0,
                radius: self.button_radius.into(),
            },
            shadow: Shadow::default(),
        }
    }

    /// Subtle, high-contrast row style for download table rows so progress bars, file badges,
    /// status pills, and muted subtitles remain crisp even when a row is both selected and hovered.
    pub fn download_row_button(&self, selected: bool, status: button::Status) -> button::Style {
        self.download_row_button_alt(selected, false, status)
    }

    pub fn download_row_button_alt(
        &self,
        selected: bool,
        alt: bool,
        status: button::Status,
    ) -> button::Style {
        let base_row = if alt {
            mix(
                self.window_surface,
                self.card,
                if self.is_dark { 0.55 } else { 0.45 },
            )
        } else {
            self.window_surface
        };
        let bg = if selected {
            match status {
                button::Status::Hovered => mix(
                    self.card,
                    self.accent,
                    if self.is_dark { 0.24 } else { 0.17 },
                ),
                button::Status::Pressed => mix(
                    self.card,
                    self.accent,
                    if self.is_dark { 0.30 } else { 0.22 },
                ),
                _ => mix(
                    self.card,
                    self.accent,
                    if self.is_dark { 0.18 } else { 0.12 },
                ),
            }
        } else {
            match status {
                button::Status::Hovered => mix(
                    self.card,
                    self.accent,
                    if self.is_dark { 0.10 } else { 0.07 },
                ),
                button::Status::Pressed => mix(
                    self.card,
                    self.accent,
                    if self.is_dark { 0.16 } else { 0.11 },
                ),
                _ => base_row,
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: self.text_primary,
            border: Border {
                color: if selected {
                    with_alpha(self.accent, 0.85)
                } else if matches!(status, button::Status::Hovered) {
                    with_alpha(self.accent, 0.38)
                } else {
                    with_alpha(self.divider, 0.70)
                },
                width: if selected { 1.25 } else { 1.0 },
                radius: (self.button_radius * 0.85).clamp(2.0, 8.0).into(),
            },
            shadow: Shadow::default(),
        }
    }

    /// Flat V1 DataGrid row style (0px corners, crisp 1px bottom hairline, deep Royal Blue
    /// selection highlight matching original JustDownIt V1 MainWindow.xaml).
    pub fn v1_table_row_button(&self, selected: bool, status: button::Status) -> button::Style {
        if self.chrome_style == OsChromeStyle::PlumSunset {
            // ASO.dev signature: luminous soft-lavender border highlight around the active row
            let bg = if selected {
                match status {
                    button::Status::Hovered => {
                        if self.is_dark {
                            Color::from_rgb8(0x3B, 0x22, 0x5E)
                        } else {
                            Color::from_rgb8(0xF3, 0xE2, 0xFA)
                        }
                    }
                    button::Status::Pressed => {
                        if self.is_dark {
                            Color::from_rgb8(0x43, 0x27, 0x6B)
                        } else {
                            Color::from_rgb8(0xEB, 0xD4, 0xF5)
                        }
                    }
                    _ => {
                        if self.is_dark {
                            Color::from_rgb8(0x32, 0x1C, 0x52)
                        } else {
                            Color::from_rgb8(0xF8, 0xEC, 0xFC)
                        }
                    }
                }
            } else {
                match status {
                    button::Status::Hovered => mix(
                        self.window_surface,
                        Color::from_rgb8(0xC7, 0x92, 0xEA),
                        if self.is_dark { 0.11 } else { 0.08 },
                    ),
                    button::Status::Pressed => mix(
                        self.window_surface,
                        self.accent,
                        if self.is_dark { 0.16 } else { 0.10 },
                    ),
                    _ => self.window_surface,
                }
            };
            let glow_border = if self.is_dark {
                Color::from_rgb8(0xC7, 0x92, 0xEA)
            } else {
                Color::from_rgb8(0xC0, 0x26, 0xD3)
            };
            return button::Style {
                background: Some(Background::Color(bg)),
                text_color: self.text_primary,
                border: Border {
                    color: if selected {
                        glow_border
                    } else {
                        Color::TRANSPARENT
                    },
                    width: if selected { 1.5 } else { 0.0 },
                    radius: if selected { 6.0 } else { 0.0 }.into(),
                },
                shadow: Shadow::default(),
            };
        }
        if self.chrome_style.is_tactile_hardware() && !self.is_dark {
            let bg = if selected {
                match status {
                    button::Status::Hovered => Color::from_rgb8(0xFB, 0xF7, 0xF5),
                    button::Status::Pressed => Color::from_rgb8(0xF2, 0xE9, 0xE4),
                    _ => Color::from_rgb8(0xF6, 0xF4, 0xF2),
                }
            } else {
                match status {
                    button::Status::Hovered => Color::from_rgb8(0xE7, 0xE8, 0xEB),
                    button::Status::Pressed => Color::from_rgb8(0xE0, 0xDF, 0xDF),
                    _ => self.window_surface,
                }
            };
            return button::Style {
                background: Some(Background::Color(bg)),
                text_color: self.text_primary,
                border: Border {
                    color: if selected {
                        with_alpha(self.accent, 0.45)
                    } else {
                        Color::TRANSPARENT
                    },
                    width: if selected { 1.0 } else { 0.0 },
                    radius: 0.0.into(),
                },
                shadow: Shadow::default(),
            };
        }
        let bg = if selected {
            match status {
                button::Status::Hovered => mix(
                    self.card,
                    self.accent,
                    if self.is_dark { 0.30 } else { 0.20 },
                ),
                button::Status::Pressed => mix(
                    self.card,
                    self.accent,
                    if self.is_dark { 0.36 } else { 0.25 },
                ),
                _ => mix(
                    self.window_surface,
                    self.accent,
                    if self.is_dark { 0.26 } else { 0.16 },
                ),
            }
        } else {
            match status {
                button::Status::Hovered => mix(
                    self.window_surface,
                    self.text_primary,
                    if self.is_dark { 0.05 } else { 0.04 },
                ),
                button::Status::Pressed => mix(
                    self.window_surface,
                    self.accent,
                    if self.is_dark { 0.14 } else { 0.10 },
                ),
                _ => self.window_surface,
            }
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: self.text_primary,
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 0.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    /// Clean underline-style tab button matching V1's Inspector TabControl.
    pub fn v1_inspector_tab_button(&self, selected: bool, status: button::Status) -> button::Style {
        let hovered = matches!(status, button::Status::Hovered);
        let bg = if selected {
            Some(Background::Color(mix(
                self.sidebar_bg,
                self.card,
                if self.is_dark { 0.85 } else { 0.90 },
            )))
        } else if hovered {
            Some(Background::Color(with_alpha(self.text_primary, 0.05)))
        } else {
            None
        };
        button::Style {
            background: bg,
            text_color: if selected || hovered {
                self.text_primary
            } else {
                self.text_secondary
            },
            border: Border {
                color: if selected {
                    self.card_border
                } else {
                    Color::TRANSPARENT
                },
                width: if selected { 1.0 } else { 0.0 },
                radius: Border {
                    radius: iced::border::Radius {
                        top_left: 6.0,
                        top_right: 6.0,
                        bottom_right: 0.0,
                        bottom_left: 0.0,
                    },
                    ..Border::default()
                }
                .radius,
            },
            shadow: Shadow::default(),
        }
    }

    /// Slim centered pull-handle pill under the inline Dynamic Segments tray.
    pub fn v1_tray_handle_button(&self, status: button::Status) -> button::Style {
        let hovered = matches!(status, button::Status::Hovered);
        button::Style {
            background: Some(Background::Color(if hovered {
                mix(self.badge_bg, self.accent, 0.22)
            } else {
                self.badge_bg
            })),
            text_color: if hovered {
                self.text_primary
            } else {
                self.text_secondary
            },
            border: Border {
                color: if hovered {
                    with_alpha(self.accent, 0.65)
                } else {
                    self.card_border
                },
                width: 1.0,
                radius: 999.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn sidebar_item_button(&self, selected: bool, status: button::Status) -> button::Style {
        if self.chrome_style == OsChromeStyle::IndigoBento && selected {
            // Smarthome Indigo Bento signature: solid vibrant Indigo active pill with crisp white text
            let bg = match status {
                button::Status::Hovered => mix(self.accent, Color::WHITE, 0.10),
                button::Status::Pressed => mix(self.accent, Color::BLACK, 0.10),
                _ => self.accent,
            };
            return button::Style {
                background: Some(Background::Color(bg)),
                text_color: Color::WHITE,
                border: Border {
                    color: with_alpha(Color::WHITE, 0.22),
                    width: 1.0,
                    radius: self.button_radius.into(),
                },
                shadow: Shadow::default(),
            };
        }
        if self.chrome_style == OsChromeStyle::ObsidianCobalt && selected {
            // Obsidian Carbon Bento signature: elevated slate pill with crisp Electric Cobalt border
            let base = if self.is_dark {
                Color::from_rgb8(0x22, 0x26, 0x33)
            } else {
                Color::from_rgb8(0xE8, 0xEE, 0xFF)
            };
            let bg = match status {
                button::Status::Hovered => mix(base, self.accent, 0.16),
                button::Status::Pressed => mix(base, self.accent, 0.24),
                _ => base,
            };
            return button::Style {
                background: Some(Background::Color(bg)),
                text_color: if self.is_dark {
                    Color::WHITE
                } else {
                    Color::from_rgb8(0x1D, 0x4E, 0xD8)
                },
                border: Border {
                    color: with_alpha(self.accent, if self.is_dark { 0.72 } else { 0.55 }),
                    width: 1.0,
                    radius: self.button_radius.into(),
                },
                shadow: Shadow::default(),
            };
        }
        if self.chrome_style == OsChromeStyle::PlumSunset && selected {
            // ASO.dev Plum Glass signature: frosted plum-lavender active nav capsule
            let base = if self.is_dark {
                Color::from_rgb8(0x3D, 0x22, 0x61)
            } else {
                Color::from_rgb8(0xF0, 0xDC, 0xF8)
            };
            let bg = match status {
                button::Status::Hovered => mix(base, self.accent, 0.18),
                button::Status::Pressed => mix(base, self.accent, 0.26),
                _ => base,
            };
            return button::Style {
                background: Some(Background::Color(bg)),
                text_color: if self.is_dark {
                    Color::WHITE
                } else {
                    Color::from_rgb8(0x4A, 0x12, 0x5E)
                },
                border: Border {
                    color: if self.is_dark {
                        Color::from_rgb8(0xC7, 0x92, 0xEA)
                    } else {
                        Color::from_rgb8(0xC0, 0x26, 0xD3)
                    },
                    width: 1.0,
                    radius: self.button_radius.into(),
                },
                shadow: Shadow::default(),
            };
        }
        let bg = if selected {
            Some(Background::Color(mix(
                self.panel,
                self.accent,
                if self.is_dark { 0.24 } else { 0.16 },
            )))
        } else if matches!(status, button::Status::Hovered) {
            Some(Background::Color(mix(
                self.panel,
                self.text_primary,
                if self.is_dark { 0.09 } else { 0.06 },
            )))
        } else {
            None
        };
        button::Style {
            background: bg,
            text_color: if selected {
                if self.is_dark {
                    Color::WHITE
                } else {
                    mix(self.accent, Color::BLACK, 0.3)
                }
            } else {
                self.text_primary
            },
            border: Border {
                color: if selected {
                    with_alpha(self.accent, 0.5)
                } else {
                    Color::TRANSPARENT
                },
                width: if selected { 1.0 } else { 0.0 },
                radius: self.button_radius.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn text_input_style(&self, status: text_input::Status) -> text_input::Style {
        let is_tactile = self.chrome_style.is_tactile_hardware();
        let border_color = match status {
            text_input::Status::Focused => self.accent,
            text_input::Status::Hovered => with_alpha(self.accent, 0.55),
            _ => self.card_border,
        };
        let bg = if is_tactile {
            if self.is_dark {
                Color::from_rgb8(0x16, 0x18, 0x1C)
            } else {
                Color::from_rgb8(0xCF, 0xD2, 0xD7)
            }
        } else {
            self.card_inner
        };
        text_input::Style {
            background: Background::Color(bg),
            border: Border {
                color: border_color,
                width: if is_tactile && matches!(status, text_input::Status::Focused) {
                    1.5
                } else {
                    1.0
                },
                radius: self.button_radius.into(),
            },
            icon: self.text_muted,
            placeholder: self.text_muted,
            value: self.text_primary,
            selection: with_alpha(self.accent, 0.35),
        }
    }

    pub fn progress_bar_style(&self) -> progress_bar::Style {
        let track = if self.chrome_style.is_tactile_hardware() {
            if self.is_dark {
                Color::from_rgb8(0x13, 0x15, 0x19)
            } else {
                Color::from_rgb8(0xBC, 0xBF, 0xC6)
            }
        } else if self.is_dark {
            mix(self.window_surface, Color::BLACK, 0.25)
        } else {
            mix(self.window_surface, Color::BLACK, 0.10)
        };
        progress_bar::Style {
            background: Background::Color(track),
            bar: Background::Color(self.progress_fill),
            border: Border {
                color: with_alpha(self.card_border, 0.75),
                width: 0.75,
                radius: (self.button_radius * 0.5).max(2.0).into(),
            },
        }
    }

    pub fn checkbox_style(&self, status: checkbox::Status) -> checkbox::Style {
        let (is_checked, is_hovered) = match status {
            checkbox::Status::Active { is_checked } => (is_checked, false),
            checkbox::Status::Hovered { is_checked } => (is_checked, true),
            checkbox::Status::Disabled { is_checked } => (is_checked, false),
        };
        let bg = if is_checked {
            if is_hovered {
                mix(self.accent, Color::WHITE, 0.14)
            } else {
                self.accent
            }
        } else if is_hovered {
            mix(self.card_inner, self.accent, 0.18)
        } else {
            self.card_inner
        };
        let icon_color = if is_color_dark(self.accent) {
            Color::WHITE
        } else {
            Color::from_rgb8(0x11, 0x18, 0x27)
        };
        checkbox::Style {
            background: Background::Color(bg),
            icon_color,
            border: Border {
                color: if is_checked || is_hovered {
                    self.accent
                } else {
                    self.card_border
                },
                width: 1.5,
                radius: (self.button_radius * 0.5).clamp(2.0, 6.0).into(),
            },
            text_color: Some(self.text_primary),
        }
    }

    pub fn pick_list_style(&self, status: pick_list::Status) -> pick_list::Style {
        let hovered = matches!(
            status,
            pick_list::Status::Hovered | pick_list::Status::Opened
        );
        pick_list::Style {
            text_color: self.text_primary,
            placeholder_color: self.text_muted,
            handle_color: if hovered {
                self.accent
            } else {
                self.text_secondary
            },
            background: Background::Color(if hovered {
                mix(self.card_inner, self.accent, 0.10)
            } else {
                self.card_inner
            }),
            border: Border {
                color: if hovered {
                    self.accent
                } else {
                    self.card_border
                },
                width: 1.0,
                radius: self.button_radius.into(),
            },
        }
    }

    pub fn pick_list_menu_style(&self) -> overlay::menu::Style {
        overlay::menu::Style {
            background: Background::Color(self.card),
            border: Border {
                color: self.card_border,
                width: 1.0,
                radius: self.button_radius.into(),
            },
            text_color: self.text_primary,
            selected_text_color: self.primary_button_fg(),
            selected_background: Background::Color(self.accent),
        }
    }

    pub fn scrollable_style(&self, status: scrollable::Status) -> scrollable::Style {
        let hovered = matches!(
            status,
            scrollable::Status::Hovered { .. } | scrollable::Status::Dragged { .. }
        );
        let scroller_color = with_alpha(self.text_muted, if hovered { 0.65 } else { 0.35 });
        let rail = scrollable::Rail {
            background: Some(Background::Color(Color::TRANSPARENT)),
            border: Border::default(),
            scroller: scrollable::Scroller {
                color: scroller_color,
                border: Border {
                    radius: 4.0.into(),
                    ..Border::default()
                },
            },
        };
        scrollable::Style {
            container: container::Style::default(),
            vertical_rail: rail,
            horizontal_rail: rail,
            gap: None,
        }
    }
}

pub const BUILT_IN_PRESETS: &[ThemePresetDefinition] = &[
    // ==================== 15 AUTHENTIC OS SKINS ====================
    ThemePresetDefinition {
        id: "Default",
        display_name: "Windows 11 — Fluent",
        description: "Modern balanced Windows 11 interface with Royal Blue accent",
        recommended_mode: "Dark",
        dark_surface_hex: "#151B27",
        dark_panel_hex: "#121722",
        dark_card_hex: "#1A2232",
        dark_card_inner_hex: "#212B3E",
        light_surface_hex: "#F3F4F7",
        light_panel_hex: "#FAFAFC",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#F2F4F8",
        accent_hex: "#2563EB",
        progress_hex: "#3B82F6",
        card_corner_radius: 8.0,
        button_corner_radius: 6.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Noto Sans",
        dark_title_bar_start_hex: "#0D111A",
        dark_title_bar_end_hex: "#0D111A",
        light_title_bar_start_hex: "#F3F4F7",
        light_title_bar_end_hex: "#F3F4F7",
        title_bar_text_dark_hex: "#F3F6FC",
        title_bar_text_light_hex: "#111827",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Win10",
        display_name: "Windows 10 — Fluent Classic",
        description: "Sharp 0px Windows 10 frame, flat 46px caption buttons & #0078D7 accent",
        recommended_mode: "Dark",
        dark_surface_hex: "#171717",
        dark_panel_hex: "#1F1F1F",
        dark_card_hex: "#262626",
        dark_card_inner_hex: "#303030",
        light_surface_hex: "#F3F3F3",
        light_panel_hex: "#F9F9F9",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E8E8E8",
        accent_hex: "#0078D7",
        progress_hex: "#0099BC",
        card_corner_radius: 2.0,
        button_corner_radius: 2.0,
        recommended_backdrop: "Win10Acrylic",
        category: "OS Skin",
        chrome_style: OsChromeStyle::Win10Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#000000",
        dark_title_bar_end_hex: "#0A0A0A",
        light_title_bar_start_hex: "#FFFFFF",
        light_title_bar_end_hex: "#F7F7F7",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#111111",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "WinXP",
        display_name: "Windows XP — Luna Blue",
        description: "Iconic glossy blue titlebar, red close button, #ECE9D8 cream surface",
        recommended_mode: "Light",
        dark_surface_hex: "#172030",
        dark_panel_hex: "#1C2940",
        dark_card_hex: "#22324F",
        dark_card_inner_hex: "#2B3F63",
        light_surface_hex: "#ECE9D8",
        light_panel_hex: "#F3F1E5",
        light_card_hex: "#FCFBF7",
        light_card_inner_hex: "#E3DFC8",
        accent_hex: "#0054E3",
        progress_hex: "#25B52A",
        card_corner_radius: 4.0,
        button_corner_radius: 3.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::WinXP,
        recommended_font: "Tahoma",
        dark_title_bar_start_hex: "#083194",
        dark_title_bar_end_hex: "#1F64D6",
        light_title_bar_start_hex: "#0054E3",
        light_title_bar_end_hex: "#3D95FF",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: true,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "WinXPOlive",
        display_name: "Windows XP — Olive Green",
        description: "Classic Windows XP Homestead Olive green with warm orange-red close button",
        recommended_mode: "Light",
        dark_surface_hex: "#1C2118",
        dark_panel_hex: "#242B1E",
        dark_card_hex: "#2D3626",
        dark_card_inner_hex: "#384330",
        light_surface_hex: "#F1EFE2",
        light_panel_hex: "#F6F4EA",
        light_card_hex: "#FDFCF8",
        light_card_inner_hex: "#E4E2CC",
        accent_hex: "#7A8C4B",
        progress_hex: "#62A936",
        card_corner_radius: 4.0,
        button_corner_radius: 3.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::WinXPOlive,
        recommended_font: "Tahoma",
        dark_title_bar_start_hex: "#4D5C2B",
        dark_title_bar_end_hex: "#718445",
        light_title_bar_start_hex: "#879A5A",
        light_title_bar_end_hex: "#B1C185",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: true,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "WinXPRoyale",
        display_name: "Windows XP — Royale Energy",
        description: "Windows XP Media Center Edition glossy sapphire blue",
        recommended_mode: "Light",
        dark_surface_hex: "#141D2E",
        dark_panel_hex: "#1A273D",
        dark_card_hex: "#22324F",
        dark_card_inner_hex: "#2B3E61",
        light_surface_hex: "#EBEFF5",
        light_panel_hex: "#F3F6FA",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#DCE5F2",
        accent_hex: "#1B56BE",
        progress_hex: "#1FA643",
        card_corner_radius: 5.0,
        button_corner_radius: 4.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::WinXPRoyale,
        recommended_font: "Tahoma",
        dark_title_bar_start_hex: "#0E2D6B",
        dark_title_bar_end_hex: "#2762C7",
        light_title_bar_start_hex: "#184CA8",
        light_title_bar_end_hex: "#4B86EC",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: true,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Aero",
        display_name: "Windows 7 — Aero Glass",
        description: "Translucent glass titlebar, luminous caption cluster & Win 7 green progress",
        recommended_mode: "Light",
        dark_surface_hex: "#17202A",
        dark_panel_hex: "#1E2B38",
        dark_card_hex: "#253445",
        dark_card_inner_hex: "#2F4257",
        light_surface_hex: "#EAF1F9",
        light_panel_hex: "#F3F8FD",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#DCE9F7",
        accent_hex: "#2E74C2",
        progress_hex: "#06B025",
        card_corner_radius: 5.0,
        button_corner_radius: 3.0,
        recommended_backdrop: "Win7Aero",
        category: "OS Skin",
        chrome_style: OsChromeStyle::Win7Aero,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#1C3550",
        dark_title_bar_end_hex: "#2F567E",
        light_title_bar_start_hex: "#9AC3EB",
        light_title_bar_end_hex: "#D5E8FA",
        title_bar_text_dark_hex: "#F4F9FF",
        title_bar_text_light_hex: "#0F243B",
        has_gloss_highlight: true,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Win8Metro",
        display_name: "Windows 8 / 8.1 — Metro",
        description: "Pure flat 0px corners with bold solid Metro color header",
        recommended_mode: "Light",
        dark_surface_hex: "#141414",
        dark_panel_hex: "#1E1E1E",
        dark_card_hex: "#262626",
        dark_card_inner_hex: "#323232",
        light_surface_hex: "#F2F2F2",
        light_panel_hex: "#FAFAFA",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E6E6E6",
        accent_hex: "#0078D7",
        progress_hex: "#0099BC",
        card_corner_radius: 0.0,
        button_corner_radius: 0.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::Win8Metro,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#005A9E",
        dark_title_bar_end_hex: "#005A9E",
        light_title_bar_start_hex: "#0078D7",
        light_title_bar_end_hex: "#0078D7",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Win98Classic",
        display_name: "Windows 98 / 2000 — Classic",
        description: "Timeless #D4D0C8 grey, 3D raised bevel borders & deep navy gradient bar",
        recommended_mode: "Light",
        dark_surface_hex: "#1F2226",
        dark_panel_hex: "#282C32",
        dark_card_hex: "#31363D",
        dark_card_inner_hex: "#3B414A",
        light_surface_hex: "#D4D0C8",
        light_panel_hex: "#DFDBD2",
        light_card_hex: "#E6E3DC",
        light_card_inner_hex: "#C9C5BC",
        accent_hex: "#0A246A",
        progress_hex: "#0A246A",
        card_corner_radius: 0.0,
        button_corner_radius: 0.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::Win98Classic,
        recommended_font: "Tahoma",
        dark_title_bar_start_hex: "#0A246A",
        dark_title_bar_end_hex: "#3A6EA5",
        light_title_bar_start_hex: "#0A246A",
        light_title_bar_end_hex: "#A6CAF0",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: false,
        has_classic_bevel: true,
    },
    ThemePresetDefinition {
        id: "MacOsAqua",
        display_name: "macOS — Aqua / Sonoma",
        description: "Left Red/Yellow/Green traffic lights, centered title & soft Apple rounding",
        recommended_mode: "Light",
        dark_surface_hex: "#1C1C1E",
        dark_panel_hex: "#242426",
        dark_card_hex: "#2C2C2E",
        dark_card_inner_hex: "#363638",
        light_surface_hex: "#F2F2F7",
        light_panel_hex: "#EBEBF0",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E5E5EA",
        accent_hex: "#007AFF",
        progress_hex: "#0A84FF",
        card_corner_radius: 14.0,
        button_corner_radius: 9.0,
        recommended_backdrop: "MacOsTahoeGlass",
        category: "OS Skin",
        chrome_style: OsChromeStyle::MacOsAqua,
        recommended_font: "SF Pro",
        dark_title_bar_start_hex: "#2B2B2D",
        dark_title_bar_end_hex: "#242426",
        light_title_bar_start_hex: "#F2F2F4",
        light_title_bar_end_hex: "#E5E5E8",
        title_bar_text_dark_hex: "#F5F5F7",
        title_bar_text_light_hex: "#1D1D1F",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "MacOsGraphite",
        display_name: "macOS — Graphite Pro",
        description: "macOS Pro Studio aesthetic with monochrome Graphite traffic lights",
        recommended_mode: "Dark",
        dark_surface_hex: "#191A1D",
        dark_panel_hex: "#212327",
        dark_card_hex: "#282A30",
        dark_card_inner_hex: "#33363E",
        light_surface_hex: "#ECECEE",
        light_panel_hex: "#E3E4E8",
        light_card_hex: "#F9F9FB",
        light_card_inner_hex: "#DCDDE2",
        accent_hex: "#6E7A8A",
        progress_hex: "#8E9AAF",
        card_corner_radius: 11.0,
        button_corner_radius: 7.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::MacOsGraphite,
        recommended_font: "SF Pro",
        dark_title_bar_start_hex: "#25272C",
        dark_title_bar_end_hex: "#1F2024",
        light_title_bar_start_hex: "#E6E7EB",
        light_title_bar_end_hex: "#D8DAE0",
        title_bar_text_dark_hex: "#ECEEF2",
        title_bar_text_light_hex: "#23252A",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "AppleLiquidGlass",
        display_name: "Apple — Liquid Glass (iOS 26 / macOS 26)",
        description:
            "Apple HIG two-layer Liquid Glass: translucent controls/sidebar over crisp elevated content",
        recommended_mode: "Light",
        dark_surface_hex: "#000000",
        dark_panel_hex: "#1E1E20",
        dark_card_hex: "#1C1C1E",
        dark_card_inner_hex: "#2C2C2E",
        light_surface_hex: "#F2F2F7",
        light_panel_hex: "#FFFFFF",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#F2F2F7",
        accent_hex: "#007AFF",
        progress_hex: "#34C759",
        card_corner_radius: 18.0,
        button_corner_radius: 12.0,
        recommended_backdrop: "Ios26LiquidGlass",
        category: "OS Skin",
        chrome_style: OsChromeStyle::AppleLiquidGlass,
        recommended_font: "Noto Sans",
        dark_title_bar_start_hex: "#222224",
        dark_title_bar_end_hex: "#1A1A1C",
        light_title_bar_start_hex: "#FFFFFF",
        light_title_bar_end_hex: "#F5F5F7",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#000000",
        has_gloss_highlight: true,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Adwaita",
        display_name: "Linux GNOME — Adwaita",
        description: "Centered Libadwaita HeaderBar with circular close button & GTK4 blue",
        recommended_mode: "Dark",
        dark_surface_hex: "#242424",
        dark_panel_hex: "#2A2A2A",
        dark_card_hex: "#303030",
        dark_card_inner_hex: "#3A3A3A",
        light_surface_hex: "#FAFAFA",
        light_panel_hex: "#F0F0F0",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E8E8E8",
        accent_hex: "#3584E4",
        progress_hex: "#62A0EA",
        card_corner_radius: 12.0,
        button_corner_radius: 8.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::GnomeAdwaita,
        recommended_font: "Cantarell",
        dark_title_bar_start_hex: "#303030",
        dark_title_bar_end_hex: "#2A2A2A",
        light_title_bar_start_hex: "#EBEBEB",
        light_title_bar_end_hex: "#E2E2E2",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#2E3436",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Breeze",
        display_name: "Linux KDE — Breeze",
        description: "Crisp KDE Plasma Breeze with signature cyan underline below header",
        recommended_mode: "Dark",
        dark_surface_hex: "#1B1E20",
        dark_panel_hex: "#232629",
        dark_card_hex: "#2A2E32",
        dark_card_inner_hex: "#31363B",
        light_surface_hex: "#EFF0F1",
        light_panel_hex: "#F7F8F9",
        light_card_hex: "#FCFCFC",
        light_card_inner_hex: "#E3E5E7",
        accent_hex: "#3DAEE9",
        progress_hex: "#3DAEE9",
        card_corner_radius: 5.0,
        button_corner_radius: 4.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::KdeBreeze,
        recommended_font: "Noto Sans",
        dark_title_bar_start_hex: "#232629",
        dark_title_bar_end_hex: "#232629",
        light_title_bar_start_hex: "#E3E5E7",
        light_title_bar_end_hex: "#E3E5E7",
        title_bar_text_dark_hex: "#EFF0F1",
        title_bar_text_light_hex: "#232629",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "UbuntuYaru",
        display_name: "Ubuntu — Yaru",
        description: "Signature Ubuntu orange #E95420 circular close button & aubergine dark tone",
        recommended_mode: "Dark",
        dark_surface_hex: "#221E22",
        dark_panel_hex: "#2C272C",
        dark_card_hex: "#352F35",
        dark_card_inner_hex: "#413A41",
        light_surface_hex: "#F7F7F7",
        light_panel_hex: "#EFEFEF",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E6E1E5",
        accent_hex: "#E95420",
        progress_hex: "#E95420",
        card_corner_radius: 8.0,
        button_corner_radius: 6.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::UbuntuYaru,
        recommended_font: "Ubuntu",
        dark_title_bar_start_hex: "#2C242B",
        dark_title_bar_end_hex: "#241E24",
        light_title_bar_start_hex: "#2C242B",
        light_title_bar_end_hex: "#241E24",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "KaliLinux",
        display_name: "Kali Linux — XFCE Dragon",
        description: "Tactical deep-navy #0B0F17 XFCE theme with Kali blue #367BF0 & cyan #00C2FF",
        recommended_mode: "Dark",
        dark_surface_hex: "#0B0F17",
        dark_panel_hex: "#111722",
        dark_card_hex: "#161E2E",
        dark_card_inner_hex: "#1E293D",
        light_surface_hex: "#EDF1F7",
        light_panel_hex: "#E3E9F2",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#D8E1EE",
        accent_hex: "#367BF0",
        progress_hex: "#00C2FF",
        card_corner_radius: 4.0,
        button_corner_radius: 3.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::KaliXfce,
        recommended_font: "Fira Sans",
        dark_title_bar_start_hex: "#0F172A",
        dark_title_bar_end_hex: "#162033",
        light_title_bar_start_hex: "#DCE4F0",
        light_title_bar_end_hex: "#CFD9E8",
        title_bar_text_dark_hex: "#E6F0FF",
        title_bar_text_light_hex: "#0F172A",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    // ==================== 16 CURATED MODERN & DEVELOPER STYLES ====================
    ThemePresetDefinition {
        id: "BraunTactile",
        display_name: "Braun / TE — Tactile Studio",
        description:
            "Industrial hardware UI (Dieter Rams / Teenage Engineering): anodized aluminum, recessed LCD wells & Safety Orange",
        recommended_mode: "Light",
        dark_surface_hex: "#1A1B1E",
        dark_panel_hex: "#141518",
        dark_card_hex: "#23252A",
        dark_card_inner_hex: "#2B2E35",
        light_surface_hex: "#DCDDE0",
        light_panel_hex: "#D2D4D8",
        light_card_hex: "#F1F2F4",
        light_card_inner_hex: "#C7C9CE",
        accent_hex: "#F05819",
        progress_hex: "#EA580C",
        card_corner_radius: 6.0,
        button_corner_radius: 4.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::BraunTactile,
        recommended_font: "Noto Sans",
        dark_title_bar_start_hex: "#17181B",
        dark_title_bar_end_hex: "#141518",
        light_title_bar_start_hex: "#D5D7DB",
        light_title_bar_end_hex: "#CECFD4",
        title_bar_text_dark_hex: "#F1F2F4",
        title_bar_text_light_hex: "#1C1E22",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "IndigoBento",
        display_name: "Indigo Bento — Smarthome",
        description:
            "Soft rounded bento cards, crisp lavender-white / deep indigo surfaces & vivid Indigo-Royal gradient chrome",
        recommended_mode: "Light",
        dark_surface_hex: "#121426",
        dark_panel_hex: "#181B32",
        dark_card_hex: "#202442",
        dark_card_inner_hex: "#292E54",
        light_surface_hex: "#F5F6FC",
        light_panel_hex: "#ECEEF9",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#EDEFF8",
        accent_hex: "#6356E5",
        progress_hex: "#4C6EF5",
        card_corner_radius: 14.0,
        button_corner_radius: 10.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::IndigoBento,
        recommended_font: "Noto Sans",
        dark_title_bar_start_hex: "#4338CA",
        dark_title_bar_end_hex: "#2563EB",
        light_title_bar_start_hex: "#6D5CE7",
        light_title_bar_end_hex: "#4C6EF5",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "CyanOutline",
        display_name: "Cyan Outline — Clean IoT",
        description:
            "Crisp 1.25px lavender-slate outlined cards, Cyan-to-Violet gradient chrome & dual Cyan/Violet accents",
        recommended_mode: "Light",
        dark_surface_hex: "#0E1621",
        dark_panel_hex: "#131F2E",
        dark_card_hex: "#182638",
        dark_card_inner_hex: "#203249",
        light_surface_hex: "#F8FAFD",
        light_panel_hex: "#EAF4FB",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#F1F4FA",
        accent_hex: "#097AB0",
        progress_hex: "#8B5CF6",
        card_corner_radius: 12.0,
        button_corner_radius: 10.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::CyanOutline,
        recommended_font: "Noto Sans",
        dark_title_bar_start_hex: "#0A6D9E",
        dark_title_bar_end_hex: "#6D46D6",
        light_title_bar_start_hex: "#0978AC",
        light_title_bar_end_hex: "#6D45D9",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "PlumSunset",
        display_name: "Plum Sunset — ASO Glass",
        description:
            "Deep plum-noir layers with macOS traffic lights, Sunset Peach & Hot Rose accents & luminous row outline",
        recommended_mode: "Dark",
        dark_surface_hex: "#160B26",
        dark_panel_hex: "#1E0F33",
        dark_card_hex: "#271540",
        dark_card_inner_hex: "#331D52",
        light_surface_hex: "#FBF7FC",
        light_panel_hex: "#F4EAF7",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#F1E4F6",
        accent_hex: "#D82D6C",
        progress_hex: "#FF9F68",
        card_corner_radius: 12.0,
        button_corner_radius: 8.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::PlumSunset,
        recommended_font: "Noto Sans",
        dark_title_bar_start_hex: "#221138",
        dark_title_bar_end_hex: "#31184E",
        light_title_bar_start_hex: "#F4E9F8",
        light_title_bar_end_hex: "#FCE8F2",
        title_bar_text_dark_hex: "#F8F2FC",
        title_bar_text_light_hex: "#261138",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "ObsidianCobalt",
        display_name: "Obsidian Cobalt — Carbon Bento",
        description:
            "Ultra-clean pure obsidian / studio white surfaces, razor hairline borders & Electric Cobalt Blue accent",
        recommended_mode: "Dark",
        dark_surface_hex: "#0E1014",
        dark_panel_hex: "#12141A",
        dark_card_hex: "#171920",
        dark_card_inner_hex: "#20232C",
        light_surface_hex: "#F6F7FA",
        light_panel_hex: "#EEF0F5",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E8EBF2",
        accent_hex: "#3B66FF",
        progress_hex: "#4A74FF",
        card_corner_radius: 12.0,
        button_corner_radius: 8.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::ObsidianCobalt,
        recommended_font: "Noto Sans",
        dark_title_bar_start_hex: "#0E1014",
        dark_title_bar_end_hex: "#0E1014",
        light_title_bar_start_hex: "#FFFFFF",
        light_title_bar_end_hex: "#F6F7FA",
        title_bar_text_dark_hex: "#F4F6FA",
        title_bar_text_light_hex: "#0F1117",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "OrchidSlate",
        display_name: "Orchid Slate — Midnight Glow",
        description:
            "Midnight blue-slate tiles crowned by a vivid Violet-to-Pink gradient header with Orchid & Cyan dual accents",
        recommended_mode: "Dark",
        dark_surface_hex: "#202537",
        dark_panel_hex: "#262C42",
        dark_card_hex: "#2E354F",
        dark_card_inner_hex: "#38415F",
        light_surface_hex: "#F2F4FA",
        light_panel_hex: "#E7ECF7",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#ECEFF8",
        accent_hex: "#C42E91",
        progress_hex: "#38BDF8",
        card_corner_radius: 12.0,
        button_corner_radius: 9.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::OrchidSlate,
        recommended_font: "Noto Sans",
        dark_title_bar_start_hex: "#6E4ED6",
        dark_title_bar_end_hex: "#C2277B",
        light_title_bar_start_hex: "#6848CC",
        light_title_bar_end_hex: "#BA2273",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Emerald",
        display_name: "Emerald",
        description: "Deep charcoal paired with crisp emerald green highlights",
        recommended_mode: "Dark",
        dark_surface_hex: "#181A19",
        dark_panel_hex: "#1E2220",
        dark_card_hex: "#242A27",
        dark_card_inner_hex: "#2C3430",
        light_surface_hex: "#F4F8F6",
        light_panel_hex: "#FAFDFB",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#EAF5EF",
        accent_hex: "#17A673",
        progress_hex: "#3ECF8E",
        card_corner_radius: 8.0,
        button_corner_radius: 6.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#181A19",
        dark_title_bar_end_hex: "#181A19",
        light_title_bar_start_hex: "#F4F8F6",
        light_title_bar_end_hex: "#F4F8F6",
        title_bar_text_dark_hex: "#F3F6FC",
        title_bar_text_light_hex: "#111827",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Nord",
        display_name: "Nord Frost",
        description: "Arctic polar night slate & calming ice blue accents",
        recommended_mode: "Dark",
        dark_surface_hex: "#242933",
        dark_panel_hex: "#2E3440",
        dark_card_hex: "#353C4A",
        dark_card_inner_hex: "#3E4758",
        light_surface_hex: "#ECEFF4",
        light_panel_hex: "#F4F6FA",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E5E9F0",
        accent_hex: "#5E81AC",
        progress_hex: "#88C0D0",
        card_corner_radius: 10.0,
        button_corner_radius: 8.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#242933",
        dark_title_bar_end_hex: "#2E3440",
        light_title_bar_start_hex: "#E5E9F0",
        light_title_bar_end_hex: "#ECEFF4",
        title_bar_text_dark_hex: "#F3F6FC",
        title_bar_text_light_hex: "#111827",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Dracula",
        display_name: "Dracula Neon",
        description: "Deep midnight violet with neon purple & vibrant green progress",
        recommended_mode: "Dark",
        dark_surface_hex: "#1E1F29",
        dark_panel_hex: "#252734",
        dark_card_hex: "#2B2E3D",
        dark_card_inner_hex: "#363A4F",
        light_surface_hex: "#F6F4FA",
        light_panel_hex: "#FBF9FE",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#EFEBF8",
        accent_hex: "#BD93F9",
        progress_hex: "#50FA7B",
        card_corner_radius: 12.0,
        button_corner_radius: 10.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#1E1F29",
        dark_title_bar_end_hex: "#282A36",
        light_title_bar_start_hex: "#EFEBF8",
        light_title_bar_end_hex: "#F6F4FA",
        title_bar_text_dark_hex: "#F3F6FC",
        title_bar_text_light_hex: "#111827",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Catppuccin",
        display_name: "Catppuccin Mocha / Latte",
        description: "Soothing pastel espresso tones with lavender & mint accents",
        recommended_mode: "Dark",
        dark_surface_hex: "#181825",
        dark_panel_hex: "#1E1E2E",
        dark_card_hex: "#262637",
        dark_card_inner_hex: "#313244",
        light_surface_hex: "#EFF1F5",
        light_panel_hex: "#F7F8FB",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E6E9EF",
        accent_hex: "#CBA6F7",
        progress_hex: "#94E2D5",
        card_corner_radius: 12.0,
        button_corner_radius: 9.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#181825",
        dark_title_bar_end_hex: "#1E1E2E",
        light_title_bar_start_hex: "#E6E9EF",
        light_title_bar_end_hex: "#EFF1F5",
        title_bar_text_dark_hex: "#F3F6FC",
        title_bar_text_light_hex: "#111827",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "TokyoNight",
        display_name: "Tokyo Night",
        description: "Tokyo indigo night paired with electric blue #7AA2F7 & cyan #7DCFFF",
        recommended_mode: "Dark",
        dark_surface_hex: "#16161E",
        dark_panel_hex: "#1A1B26",
        dark_card_hex: "#24283B",
        dark_card_inner_hex: "#2F3549",
        light_surface_hex: "#E6E7ED",
        light_panel_hex: "#F0F1F5",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#DFE1EA",
        accent_hex: "#7AA2F7",
        progress_hex: "#7DCFFF",
        card_corner_radius: 10.0,
        button_corner_radius: 8.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#16161E",
        dark_title_bar_end_hex: "#1A1B26",
        light_title_bar_start_hex: "#DFE1EA",
        light_title_bar_end_hex: "#E6E7ED",
        title_bar_text_dark_hex: "#F3F6FC",
        title_bar_text_light_hex: "#111827",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Gruvbox",
        display_name: "Gruvbox Retro",
        description: "Warm retro groove with charcoal / parchment tones & earthy orange",
        recommended_mode: "Dark",
        dark_surface_hex: "#1D2021",
        dark_panel_hex: "#282828",
        dark_card_hex: "#32302F",
        dark_card_inner_hex: "#3C3836",
        light_surface_hex: "#FBF1C7",
        light_panel_hex: "#F2E5BC",
        light_card_hex: "#FFFBE6",
        light_card_inner_hex: "#EBDBB2",
        accent_hex: "#D65D0E",
        progress_hex: "#98971A",
        card_corner_radius: 6.0,
        button_corner_radius: 4.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#1D2021",
        dark_title_bar_end_hex: "#282828",
        light_title_bar_start_hex: "#EBDBB2",
        light_title_bar_end_hex: "#F2E5BC",
        title_bar_text_dark_hex: "#F3F6FC",
        title_bar_text_light_hex: "#111827",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Solarized",
        display_name: "Solarized Precision",
        description: "Precision calibrated contrast palette engineered for eye comfort",
        recommended_mode: "Dark",
        dark_surface_hex: "#002B36",
        dark_panel_hex: "#073642",
        dark_card_hex: "#0C404E",
        dark_card_inner_hex: "#144C5B",
        light_surface_hex: "#FDF6E3",
        light_panel_hex: "#EEE8D5",
        light_card_hex: "#FFFDF5",
        light_card_inner_hex: "#E5DEC9",
        accent_hex: "#268BD2",
        progress_hex: "#2AA198",
        card_corner_radius: 8.0,
        button_corner_radius: 6.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#002B36",
        dark_title_bar_end_hex: "#073642",
        light_title_bar_start_hex: "#EEE8D5",
        light_title_bar_end_hex: "#FDF6E3",
        title_bar_text_dark_hex: "#F3F6FC",
        title_bar_text_light_hex: "#111827",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Sunset",
        display_name: "Sunset Amber",
        description: "Warm obsidian paired with amber sunset glow",
        recommended_mode: "Dark",
        dark_surface_hex: "#191614",
        dark_panel_hex: "#221E1B",
        dark_card_hex: "#2B2521",
        dark_card_inner_hex: "#372F2A",
        light_surface_hex: "#FAF6F2",
        light_panel_hex: "#FDFBF8",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#F5ECE2",
        accent_hex: "#D97706",
        progress_hex: "#F59E0B",
        card_corner_radius: 10.0,
        button_corner_radius: 8.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#191614",
        dark_title_bar_end_hex: "#221E1B",
        light_title_bar_start_hex: "#F5ECE2",
        light_title_bar_end_hex: "#FAF6F2",
        title_bar_text_dark_hex: "#F3F6FC",
        title_bar_text_light_hex: "#111827",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "Cyberpunk",
        display_name: "Cyberpunk Neon",
        description: "Futuristic deep night with hot magenta #FF2A85 & electric cyan #00F0FF",
        recommended_mode: "Dark",
        dark_surface_hex: "#0B0816",
        dark_panel_hex: "#130E24",
        dark_card_hex: "#1B1433",
        dark_card_inner_hex: "#251C45",
        light_surface_hex: "#F4F0FA",
        light_panel_hex: "#FAF7FF",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#EAE0F7",
        accent_hex: "#FF2A85",
        progress_hex: "#00F0FF",
        card_corner_radius: 4.0,
        button_corner_radius: 2.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Win8Metro,
        recommended_font: "Consolas",
        dark_title_bar_start_hex: "#150A2B",
        dark_title_bar_end_hex: "#290F4A",
        light_title_bar_start_hex: "#36125E",
        light_title_bar_end_hex: "#5C1B8A",
        title_bar_text_dark_hex: "#00F0FF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
    ThemePresetDefinition {
        id: "HighContrast",
        display_name: "High Contrast",
        description: "Maximum contrast clarity for peak readability",
        recommended_mode: "Dark",
        dark_surface_hex: "#000000",
        dark_panel_hex: "#0B0D12",
        dark_card_hex: "#11151E",
        dark_card_inner_hex: "#1B2230",
        light_surface_hex: "#FFFFFF",
        light_panel_hex: "#F8FAFC",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E2E8F0",
        accent_hex: "#38BDF8",
        progress_hex: "#22D3EE",
        card_corner_radius: 2.0,
        button_corner_radius: 2.0,
        recommended_backdrop: "None",
        category: "Style",
        chrome_style: OsChromeStyle::Win8Metro,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#000000",
        dark_title_bar_end_hex: "#000000",
        light_title_bar_start_hex: "#000000",
        light_title_bar_end_hex: "#000000",
        title_bar_text_dark_hex: "#FFFFFF",
        title_bar_text_light_hex: "#FFFFFF",
        has_gloss_highlight: false,
        has_classic_bevel: false,
    },
];

pub struct AppearancePaletteBuilder;

impl AppearancePaletteBuilder {
    pub fn resolve_preset(preset_id: Option<&str>) -> &'static ThemePresetDefinition {
        if let Some(id) = preset_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(found) = BUILT_IN_PRESETS
                .iter()
                .find(|p| p.id.eq_ignore_ascii_case(id))
            {
                return found;
            }
        }
        &BUILT_IN_PRESETS[0]
    }

    pub fn from_settings(settings: &PortableSettings) -> AppearancePalette {
        let is_dark = !settings.theme.eq_ignore_ascii_case("Light");
        let mut p = Self::build(
            is_dark,
            Some(settings.accent_color_hex.as_str()),
            settings.window_opacity,
            Some(settings.window_backdrop.as_str()),
            settings.card_opacity,
            settings.card_tint_strength,
            settings.backdrop_blur_strength,
            Some(settings.theme_preset.as_str()),
            Some(settings.custom_surface_color_hex.as_str()),
            Some(settings.custom_card_color_hex.as_str()),
            Some(settings.custom_progress_color_hex.as_str()),
            settings.card_corner_radius as f32,
            settings.button_corner_radius as f32,
        );
        p.card_padding = (settings.card_padding as f32).clamp(8.0, 24.0);
        p.card_max_width = (settings.card_max_width as f32).clamp(640.0, 1600.0);
        p.sidebar_width = (settings.sidebar_width as f32).clamp(180.0, 340.0);
        p.settings_nav_width = (settings.settings_nav_width as f32).clamp(170.0, 320.0);
        p.tab_padding_x = (settings.tab_padding_x as f32).clamp(6.0, 28.0);
        p.font_scale = ((settings.base_font_size as f32) / 13.0).clamp(0.84, 1.38);
        p.font_family = resolve_font_family(&settings.font_family_name);
        p
    }

    #[allow(clippy::too_many_arguments)]
    pub fn build(
        is_dark: bool,
        accent_hex: Option<&str>,
        window_opacity: f64,
        backdrop_type: Option<&str>,
        card_opacity: f64,
        card_tint_strength: f64,
        backdrop_blur_strength: i32,
        theme_preset: Option<&str>,
        custom_surface_hex: Option<&str>,
        custom_card_hex: Option<&str>,
        custom_progress_hex: Option<&str>,
        card_radius: f32,
        button_radius: f32,
    ) -> AppearancePalette {
        let preset = Self::resolve_preset(theme_preset);
        let is_high_contrast = preset.id.eq_ignore_ascii_case("HighContrast");
        let is_classic_os = preset.chrome_style.is_classic_os();
        let is_tactile = preset.chrome_style.is_tactile_hardware();
        let is_curated_bento = preset.chrome_style.is_curated_bento();
        let glass_material = GlassMaterial::from_id(backdrop_type);
        let is_liquid_glass = glass_material == GlassMaterial::Ios26LiquidGlass
            || preset.chrome_style == OsChromeStyle::AppleLiquidGlass;
        let is_win7_aero = glass_material == GlassMaterial::Win7Aero;
        let is_win10_acrylic = glass_material == GlassMaterial::Win10Acrylic;
        let is_macos_glass = glass_material == GlassMaterial::MacOsTahoeGlass;

        let solid = window_opacity >= 0.995 && glass_material == GlassMaterial::Solid;
        let has_backdrop = glass_material != GlassMaterial::Solid;
        let blur_factor = if has_backdrop {
            (backdrop_blur_strength.clamp(0, 100) as f32) / 100.0
        } else {
            0.0
        };

        let o = window_opacity.clamp(0.30, 1.0) as f32;
        let card_alpha = card_opacity.clamp(0.40, 1.0) as f32;
        let tint = if is_classic_os || is_tactile || is_curated_bento {
            0.0
        } else {
            card_tint_strength.clamp(0.0, 0.40) as f32
        };

        let accent = accent_hex
            .and_then(try_parse_hex)
            .unwrap_or_else(|| parse_hex(preset.accent_hex));

        let custom_surface = custom_surface_hex.and_then(try_parse_hex);
        let custom_card = custom_card_hex.and_then(try_parse_hex);
        let custom_progress = custom_progress_hex.and_then(try_parse_hex);

        let base_surface = custom_surface.unwrap_or_else(|| {
            parse_hex(if is_dark {
                preset.dark_surface_hex
            } else {
                preset.light_surface_hex
            })
        });
        let base_panel = custom_surface
            .map(|c| {
                mix(
                    c,
                    if is_dark { Color::WHITE } else { Color::BLACK },
                    if is_dark { 0.04 } else { 0.02 },
                )
            })
            .unwrap_or_else(|| {
                parse_hex(if is_dark {
                    preset.dark_panel_hex
                } else {
                    preset.light_panel_hex
                })
            });
        let base_card = custom_card.unwrap_or_else(|| {
            parse_hex(if is_dark {
                preset.dark_card_hex
            } else {
                preset.light_card_hex
            })
        });
        let base_inner = custom_card
            .map(|c| {
                mix(
                    c,
                    if is_dark { Color::WHITE } else { Color::BLACK },
                    if is_dark { 0.06 } else { 0.04 },
                )
            })
            .unwrap_or_else(|| {
                parse_hex(if is_dark {
                    preset.dark_card_inner_hex
                } else {
                    preset.light_card_inner_hex
                })
            });

        let progress_fill = custom_progress.unwrap_or_else(|| {
            if preset.id.eq_ignore_ascii_case("Default") {
                accent
            } else {
                parse_hex(preset.progress_hex)
            }
        });

        let frost_color = match (glass_material, is_dark) {
            (GlassMaterial::Win7Aero, true) => Color::from_rgb8(0x28, 0x52, 0x7A),
            (GlassMaterial::Win7Aero, false) => Color::from_rgb8(0xD6, 0xEC, 0xFF),
            (GlassMaterial::Win10Acrylic, true) => Color::from_rgb8(0x2A, 0x2F, 0x38),
            (GlassMaterial::Win10Acrylic, false) => Color::from_rgb8(0xF4, 0xF6, 0xFA),
            (GlassMaterial::Ios26LiquidGlass, true) => Color::from_rgb8(0x36, 0x45, 0x62),
            (GlassMaterial::Ios26LiquidGlass, false) => Color::from_rgb8(0xF6, 0xFA, 0xFF),
            (GlassMaterial::MacOsTahoeGlass, true) => Color::from_rgb8(0x32, 0x38, 0x46),
            (GlassMaterial::MacOsTahoeGlass, false) => Color::from_rgb8(0xF7, 0xF8, 0xFC),
            (GlassMaterial::Solid, true) => Color::from_rgb8(0x2D, 0x34, 0x42),
            (GlassMaterial::Solid, false) => Color::WHITE,
        };
        let mut surface_rgb = if is_high_contrast || is_classic_os || is_tactile || is_curated_bento
        {
            base_surface
        } else {
            mix(base_surface, accent, 0.035)
        };
        if blur_factor > 0.0 {
            let frost_mix = match glass_material {
                GlassMaterial::Win7Aero => blur_factor * 0.28,
                GlassMaterial::Ios26LiquidGlass => blur_factor * 0.24,
                GlassMaterial::MacOsTahoeGlass => blur_factor * 0.20,
                GlassMaterial::Win10Acrylic => blur_factor * 0.18,
                GlassMaterial::Solid => blur_factor * 0.14,
            };
            surface_rgb = mix(surface_rgb, frost_color, frost_mix.min(0.42));
        }

        let surface_alpha = if solid {
            1.0
        } else if is_liquid_glass {
            // Apple HIG two-layer model: outer window lets DWM blur breathe underneath,
            // while content cards remain elevated and crisp.
            (o * 0.72).clamp(0.42, 0.88)
        } else if is_macos_glass {
            (o * 0.78).clamp(0.48, 0.90)
        } else if is_win7_aero {
            (o * 0.74).clamp(0.45, 0.88)
        } else if is_win10_acrylic {
            (o * 0.78).clamp(0.50, 0.90)
        } else {
            o.clamp(0.55, 1.0)
        };
        let panel_alpha = if solid {
            1.0
        } else if is_liquid_glass {
            // Functional layer (sidebar/toolbar/titlebar) = true Liquid Glass (~55% per apple-design-skill)
            (o * 0.62).clamp(0.36, 0.74)
        } else if is_macos_glass {
            (o * 0.70).clamp(0.42, 0.82)
        } else if is_win7_aero {
            (o * 0.66).clamp(0.40, 0.80)
        } else if is_win10_acrylic {
            (o * 0.70).clamp(0.44, 0.84)
        } else {
            (o * 0.82).clamp(0.52, 0.94)
        };
        let effective_card_alpha = if solid {
            card_alpha
        } else if is_liquid_glass || is_macos_glass {
            // Apple HIG rule: Content layer stays clean & legible (never muddy glass-on-glass)
            card_alpha.clamp(0.76, 0.98)
        } else if has_backdrop {
            card_alpha.clamp(0.68, 0.95)
        } else {
            card_alpha
        };

        let glass_card_base = if has_backdrop && !is_high_contrast && !is_classic_os {
            mix(base_card, frost_color, (blur_factor * 0.22).min(0.28))
        } else {
            base_card
        };
        let glass_inner_base = if has_backdrop && !is_high_contrast && !is_classic_os {
            mix(base_inner, frost_color, (blur_factor * 0.18).min(0.24))
        } else {
            base_inner
        };

        let window_surface = with_alpha(surface_rgb, surface_alpha);
        let panel = with_alpha(
            if is_high_contrast || is_classic_os || is_tactile {
                base_panel
            } else {
                mix(
                    base_panel,
                    if has_backdrop { frost_color } else { accent },
                    if has_backdrop {
                        (blur_factor * 0.16).min(0.22)
                    } else {
                        tint * 0.45
                    },
                )
            },
            panel_alpha,
        );
        let card = with_alpha(
            if is_high_contrast || is_classic_os || is_tactile {
                glass_card_base
            } else {
                mix(glass_card_base, accent, tint)
            },
            effective_card_alpha,
        );
        let card_inner = with_alpha(
            if is_high_contrast || is_classic_os || is_tactile {
                glass_inner_base
            } else {
                mix(glass_inner_base, accent, (tint * 1.4).min(0.5))
            },
            effective_card_alpha.max(0.56),
        );

        let card_border = if is_high_contrast {
            with_alpha(if is_dark { Color::WHITE } else { Color::BLACK }, 0.72)
        } else if is_tactile {
            if is_dark {
                Color::from_rgb8(0x34, 0x38, 0x41)
            } else {
                Color::from_rgb8(0xB4, 0xB7, 0xBE)
            }
        } else if is_curated_bento {
            match (preset.chrome_style, is_dark) {
                (OsChromeStyle::IndigoBento, true) => Color::from_rgb8(0x36, 0x3D, 0x69),
                (OsChromeStyle::IndigoBento, false) => Color::from_rgb8(0xD7, 0xDB, 0xF0),
                (OsChromeStyle::CyanOutline, true) => Color::from_rgb8(0x3E, 0x51, 0x74),
                (OsChromeStyle::CyanOutline, false) => Color::from_rgb8(0xBA, 0xB3, 0xDA),
                (OsChromeStyle::PlumSunset, true) => Color::from_rgb8(0x4B, 0x2E, 0x70),
                (OsChromeStyle::PlumSunset, false) => Color::from_rgb8(0xDB, 0xC4, 0xE6),
                (OsChromeStyle::ObsidianCobalt, true) => Color::from_rgb8(0x26, 0x2A, 0x35),
                (OsChromeStyle::ObsidianCobalt, false) => Color::from_rgb8(0xD4, 0xDA, 0xE4),
                (OsChromeStyle::OrchidSlate, true) => Color::from_rgb8(0x41, 0x4B, 0x6D),
                (OsChromeStyle::OrchidSlate, false) => Color::from_rgb8(0xCD, 0xD5, 0xE8),
                _ => Color::from_rgb8(0x34, 0x38, 0x41),
            }
        } else if preset.has_classic_bevel {
            if is_dark {
                Color::from_rgb8(0x52, 0x58, 0x62)
            } else {
                Color::from_rgb8(0x80, 0x80, 0x80)
            }
        } else if is_liquid_glass {
            with_alpha(
                mix(Color::WHITE, accent, 0.12),
                if is_dark { 0.34 } else { 0.86 },
            )
        } else if is_win7_aero {
            with_alpha(
                Color::from_rgb8(0xBF, 0xE2, 0xFF),
                if is_dark { 0.40 } else { 0.82 },
            )
        } else if is_macos_glass {
            with_alpha(Color::WHITE, if is_dark { 0.24 } else { 0.70 })
        } else if is_win10_acrylic {
            with_alpha(
                if is_dark { Color::WHITE } else { Color::BLACK },
                if is_dark { 0.20 } else { 0.16 },
            )
        } else {
            with_alpha(
                mix(
                    if is_dark { Color::WHITE } else { Color::BLACK },
                    accent,
                    (tint * 4.0).min(1.0),
                ),
                (if is_dark { 0.16 } else { 0.12 }) + tint,
            )
        };

        let title_bar_start_raw = parse_hex(if is_dark {
            preset.dark_title_bar_start_hex
        } else {
            preset.light_title_bar_start_hex
        });
        let title_bar_end_raw = parse_hex(if is_dark {
            preset.dark_title_bar_end_hex
        } else {
            preset.light_title_bar_end_hex
        });
        let title_alpha = if solid {
            1.0
        } else if is_liquid_glass {
            (o * 0.60).clamp(0.38, 0.74)
        } else if is_win7_aero {
            (o * 0.68).clamp(0.45, 0.82)
        } else if is_macos_glass || is_win10_acrylic {
            (o * 0.72).clamp(0.48, 0.86)
        } else {
            1.0
        };
        let title_bar_start = with_alpha(title_bar_start_raw, title_alpha);
        let title_bar_end = with_alpha(title_bar_end_raw, title_alpha);
        let title_bar_text = parse_hex(if is_dark {
            preset.title_bar_text_dark_hex
        } else {
            preset.title_bar_text_light_hex
        });

        let (text_primary, text_secondary, text_muted) = if is_tactile {
            if is_dark {
                (
                    Color::from_rgb8(0xF1, 0xF2, 0xF5),
                    Color::from_rgb8(0xAA, 0xB0, 0xBC),
                    Color::from_rgb8(0x76, 0x7C, 0x88),
                )
            } else {
                (
                    Color::from_rgb8(0x1C, 0x1E, 0x22),
                    Color::from_rgb8(0x4E, 0x52, 0x5B),
                    Color::from_rgb8(0x76, 0x7B, 0x85),
                )
            }
        } else if is_liquid_glass || is_macos_glass {
            // Calibrated to dickwu/apple-design-skill semantic label tokens (WCAG >= 4.5:1)
            if is_dark {
                (
                    Color::WHITE,
                    Color::from_rgba8(0xEB, 0xEB, 0xF5, 0.74),
                    Color::from_rgba8(0xEB, 0xEB, 0xF5, 0.56),
                )
            } else {
                (
                    Color::BLACK,
                    Color::from_rgba8(0x3C, 0x3C, 0x43, 0.76),
                    Color::from_rgba8(0x3C, 0x3C, 0x43, 0.60),
                )
            }
        } else if is_dark {
            let muted = if preset.chrome_style == OsChromeStyle::OrchidSlate {
                Color::from_rgb8(0xA3, 0xB0, 0xC7)
            } else {
                Color::from_rgb8(0x7D, 0x88, 0x9B)
            };
            (
                Color::from_rgb8(0xF3, 0xF6, 0xFC),
                Color::from_rgb8(0xB4, 0xBE, 0xCE),
                muted,
            )
        } else {
            (
                Color::from_rgb8(0x11, 0x18, 0x27),
                Color::from_rgb8(0x4B, 0x55, 0x63),
                Color::from_rgb8(0x6B, 0x72, 0x80),
            )
        };

        let (apple_success, apple_warning, apple_danger) = if is_tactile {
            if is_dark {
                (
                    Color::from_rgb8(0x34, 0xC7, 0x59),
                    Color::from_rgb8(0xF5, 0x9E, 0x0B),
                    Color::from_rgb8(0xEF, 0x44, 0x44),
                )
            } else {
                (
                    Color::from_rgb8(0x23, 0x86, 0x52),
                    Color::from_rgb8(0xD9, 0x77, 0x06),
                    Color::from_rgb8(0xDC, 0x26, 0x26),
                )
            }
        } else if is_liquid_glass || is_macos_glass {
            if is_dark {
                (
                    Color::from_rgb8(0x30, 0xD1, 0x58),
                    Color::from_rgb8(0xFF, 0x9F, 0x0A),
                    Color::from_rgb8(0xFF, 0x45, 0x3A),
                )
            } else {
                (
                    Color::from_rgb8(0x34, 0xC7, 0x59),
                    Color::from_rgb8(0xFF, 0x95, 0x00),
                    Color::from_rgb8(0xFF, 0x3B, 0x30),
                )
            }
        } else {
            (
                Color::from_rgb8(0x22, 0xC5, 0x5E),
                Color::from_rgb8(0xF5, 0x9E, 0x0B),
                Color::from_rgb8(0xEF, 0x44, 0x44),
            )
        };

        let sidebar_bg = panel;
        let toolbar_bg = with_alpha(
            if is_tactile {
                panel
            } else {
                mix(panel, card, if is_dark { 0.42 } else { 0.25 })
            },
            panel_alpha,
        );
        let graph_bg = if is_tactile {
            if is_dark {
                Color::from_rgb8(0x12, 0x13, 0x16)
            } else {
                Color::from_rgb8(0xC9, 0xCB, 0xD0)
            }
        } else if is_dark {
            mix(window_surface, Color::BLACK, 0.14)
        } else {
            mix(window_surface, Color::BLACK, 0.04)
        };
        let badge_bg = if is_tactile {
            if is_dark {
                Color::from_rgb8(0x28, 0x2B, 0x32)
            } else {
                Color::from_rgb8(0xCB, 0xCE, 0xD4)
            }
        } else if is_dark {
            mix(card, card_inner, 0.55)
        } else {
            mix(card_inner, Color::BLACK, 0.04)
        };
        let divider = with_alpha(card_border, if is_dark { 0.72 } else { 0.85 });
        let accent_vivid = if is_dark {
            mix(progress_fill, Color::WHITE, 0.14)
        } else {
            accent
        };

        AppearancePalette {
            is_dark,
            window_surface,
            sidebar_bg,
            toolbar_bg,
            panel,
            card,
            card_inner,
            graph_bg,
            badge_bg,
            card_border,
            divider,
            accent,
            accent_vivid,
            progress_fill,
            title_bar_start,
            title_bar_end,
            title_bar_text,
            text_primary,
            text_secondary,
            text_muted,
            success: apple_success,
            warning: apple_warning,
            danger: apple_danger,
            card_radius: card_radius.clamp(0.0, 24.0),
            button_radius: button_radius.clamp(0.0, 20.0),
            card_padding: 14.0,
            card_max_width: 980.0,
            sidebar_width: 236.0,
            settings_nav_width: 226.0,
            tab_padding_x: 12.0,
            font_scale: 1.0,
            font_family: "Noto Sans",
            glass_material,
            chrome_style: preset.chrome_style,
            has_gloss_highlight: preset.has_gloss_highlight || is_win7_aero || is_liquid_glass,
            has_classic_bevel: preset.has_classic_bevel,
        }
    }
}

pub fn mix(a: Color, b: Color, t: f32) -> Color {
    let c = t.clamp(0.0, 1.0);
    Color::from_rgba(
        a.r * (1.0 - c) + b.r * c,
        a.g * (1.0 - c) + b.g * c,
        a.b * (1.0 - c) + b.b * c,
        1.0,
    )
}

pub fn with_alpha(c: Color, alpha: f32) -> Color {
    Color::from_rgba(c.r, c.g, c.b, alpha.clamp(0.0, 1.0))
}

pub fn is_color_dark(c: Color) -> bool {
    let lum = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
    lum < 0.5
}

pub fn to_hex(c: Color) -> String {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u8;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u8;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub fn try_parse_hex(raw: &str) -> Option<Color> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    match hex.len() {
        6 => {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            Some(Color::from_rgb8(r, g, b))
        }
        8 => {
            // Support #AARRGGBB (WPF format) seamlessly.
            let a = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let r = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let g = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let b = u8::from_str_radix(&hex[6..8], 16).ok()?;
            Some(Color::from_rgba8(r, g, b, (a as f32) / 255.0))
        }
        _ => None,
    }
}

pub fn parse_hex(hex: &str) -> Color {
    try_parse_hex(hex).unwrap_or_else(|| Color::from_rgb8(0x25, 0x63, 0xEB))
}
