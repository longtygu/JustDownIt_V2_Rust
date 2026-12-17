pub mod importer;

use iced::widget::{button, checkbox, container, progress_bar, scrollable, text_input};
use iced::{Background, Border, Color, Shadow, Theme, Vector};
use jdi_core::models::PortableSettings;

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
}

impl OsChromeStyle {
    pub fn is_left_traffic_lights(self) -> bool {
        matches!(
            self,
            Self::MacOsAqua | Self::MacOsGraphite | Self::AppleLiquidGlass
        )
    }

    pub fn is_classic_os(self) -> bool {
        matches!(
            self,
            Self::WinXP | Self::WinXPOlive | Self::WinXPRoyale | Self::Win98Classic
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
    pub panel: Color,
    pub card: Color,
    pub card_inner: Color,
    pub card_border: Color,
    pub accent: Color,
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
    pub chrome_style: OsChromeStyle,
    pub has_gloss_highlight: bool,
    pub has_classic_bevel: bool,
}

impl AppearancePalette {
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
        container::Style {
            background: Some(Background::Color(self.window_surface)),
            text_color: Some(self.text_primary),
            border: Border {
                color: self.card_border,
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
            border: Border {
                color: self.card_border,
                width: 1.0,
                radius: 0.0.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn card_container(&self) -> container::Style {
        container::Style {
            background: Some(Background::Color(self.card)),
            text_color: Some(self.text_primary),
            border: Border {
                color: self.card_border,
                width: if self.has_classic_bevel { 2.0 } else { 1.0 },
                radius: self.card_radius.into(),
            },
            shadow: if self.has_classic_bevel {
                Shadow::default()
            } else {
                Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, if self.is_dark { 0.22 } else { 0.08 }),
                    offset: Vector::new(0.0, 2.0),
                    blur_radius: 6.0,
                }
            },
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

    pub fn primary_button(&self, status: button::Status) -> button::Style {
        let base_bg = match status {
            button::Status::Hovered => mix(self.accent, Color::WHITE, 0.14),
            button::Status::Pressed => mix(self.accent, Color::BLACK, 0.16),
            button::Status::Disabled => with_alpha(self.accent, 0.45),
            button::Status::Active => self.accent,
        };
        let fg = if is_color_dark(self.accent) {
            Color::WHITE
        } else {
            Color::from_rgb8(0x11, 0x18, 0x27)
        };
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
        let bg = match status {
            button::Status::Hovered => mix(fill, Color::WHITE, 0.14),
            button::Status::Pressed => mix(fill, Color::BLACK, 0.18),
            button::Status::Disabled => with_alpha(fill, 0.4),
            button::Status::Active => fill,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: Color::WHITE,
            border: Border {
                color: with_alpha(Color::WHITE, 0.15),
                width: 1.0,
                radius: self.button_radius.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn secondary_button(&self, selected: bool, status: button::Status) -> button::Style {
        let base = if selected {
            with_alpha(self.accent, if self.is_dark { 0.24 } else { 0.16 })
        } else {
            self.card_inner
        };
        let bg = match status {
            button::Status::Hovered => mix(base, self.accent, if selected { 0.12 } else { 0.15 }),
            button::Status::Pressed => mix(base, self.accent, 0.24),
            button::Status::Disabled => with_alpha(base, 0.4),
            button::Status::Active => base,
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: if selected {
                if self.is_dark {
                    mix(self.accent, Color::WHITE, 0.55)
                } else {
                    mix(self.accent, Color::BLACK, 0.25)
                }
            } else {
                self.text_primary
            },
            border: Border {
                color: if selected {
                    with_alpha(self.accent, 0.65)
                } else {
                    self.card_border
                },
                width: 1.0,
                radius: self.button_radius.into(),
            },
            shadow: Shadow::default(),
        }
    }

    pub fn sidebar_item_button(&self, selected: bool, status: button::Status) -> button::Style {
        let bg = if selected {
            Some(Background::Color(with_alpha(
                self.accent,
                if self.is_dark { 0.24 } else { 0.16 },
            )))
        } else if matches!(status, button::Status::Hovered) {
            Some(Background::Color(with_alpha(
                self.text_primary,
                if self.is_dark { 0.08 } else { 0.06 },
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
        let border_color = match status {
            text_input::Status::Focused => self.accent,
            text_input::Status::Hovered => with_alpha(self.accent, 0.55),
            _ => self.card_border,
        };
        text_input::Style {
            background: Background::Color(self.card_inner),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: self.button_radius.into(),
            },
            icon: self.text_muted,
            placeholder: self.text_muted,
            value: self.text_primary,
            selection: with_alpha(self.accent, 0.35),
        }
    }

    pub fn progress_bar_style(&self) -> progress_bar::Style {
        progress_bar::Style {
            background: Background::Color(self.card_inner),
            bar: Background::Color(self.progress_fill),
            border: Border {
                color: self.card_border,
                width: 0.0,
                radius: (self.button_radius * 0.5).max(0.0).into(),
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
        dark_surface_hex: "#1B1D22",
        dark_panel_hex: "#22252C",
        dark_card_hex: "#2A2D35",
        dark_card_inner_hex: "#33373F",
        light_surface_hex: "#F3F4F7",
        light_panel_hex: "#FAFAFC",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#F2F4F8",
        accent_hex: "#2563EB",
        progress_hex: "#38BDF8",
        card_corner_radius: 10.0,
        button_corner_radius: 8.0,
        recommended_backdrop: "None",
        category: "OS Skin",
        chrome_style: OsChromeStyle::Fluent,
        recommended_font: "Segoe UI",
        dark_title_bar_start_hex: "#1B1D22",
        dark_title_bar_end_hex: "#1B1D22",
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
        recommended_backdrop: "Acrylic",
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
        recommended_backdrop: "Acrylic",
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
        dark_surface_hex: "#1E1E1F",
        dark_panel_hex: "#262628",
        dark_card_hex: "#2D2D30",
        dark_card_inner_hex: "#38383C",
        light_surface_hex: "#F5F5F7",
        light_panel_hex: "#ECECEF",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E5E5EA",
        accent_hex: "#007AFF",
        progress_hex: "#0A84FF",
        card_corner_radius: 12.0,
        button_corner_radius: 8.0,
        recommended_backdrop: "Acrylic",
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
        display_name: "Apple — Liquid Glass (macOS 26)",
        description:
            "Translucent liquid glass aesthetic with specular border & left traffic lights",
        recommended_mode: "Light",
        dark_surface_hex: "#141822",
        dark_panel_hex: "#1C2230",
        dark_card_hex: "#242C3D",
        dark_card_inner_hex: "#2E384D",
        light_surface_hex: "#EAF0F8",
        light_panel_hex: "#F4F7FC",
        light_card_hex: "#FFFFFF",
        light_card_inner_hex: "#E9EFF7",
        accent_hex: "#007AFF",
        progress_hex: "#38BDF8",
        card_corner_radius: 16.0,
        button_corner_radius: 12.0,
        recommended_backdrop: "Acrylic",
        category: "OS Skin",
        chrome_style: OsChromeStyle::AppleLiquidGlass,
        recommended_font: "SF Pro",
        dark_title_bar_start_hex: "#242B3A",
        dark_title_bar_end_hex: "#181D29",
        light_title_bar_start_hex: "#F8FAFE",
        light_title_bar_end_hex: "#E7EEF8",
        title_bar_text_dark_hex: "#F5F7FA",
        title_bar_text_light_hex: "#1D1D1F",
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
    // ==================== 10 CURATED MODERN & DEVELOPER STYLES ====================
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
        Self::build(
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
        )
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
        let is_liquid_glass = preset.chrome_style == OsChromeStyle::AppleLiquidGlass;

        let solid = window_opacity >= 0.995;
        let has_backdrop = backdrop_type
            .map(str::trim)
            .is_some_and(|b| !b.is_empty() && !b.eq_ignore_ascii_case("None"));
        let blur_factor = if has_backdrop && !solid {
            (backdrop_blur_strength.clamp(0, 100) as f32) / 100.0
        } else {
            0.0
        };

        let o = window_opacity.clamp(0.30, 1.0) as f32;
        let card_alpha = card_opacity.clamp(0.40, 1.0) as f32;
        let tint = if is_classic_os {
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

        let frost_color = if is_dark {
            Color::from_rgb8(0x2D, 0x34, 0x42)
        } else {
            Color::WHITE
        };
        let mut surface_rgb = if is_high_contrast || is_classic_os {
            base_surface
        } else {
            mix(base_surface, accent, 0.035)
        };
        if blur_factor > 0.0 {
            surface_rgb = mix(surface_rgb, frost_color, blur_factor * 0.16);
        }

        let surface_alpha = if solid { 1.0 } else { o };
        let panel_alpha = if solid {
            if is_liquid_glass {
                0.90
            } else {
                1.0
            }
        } else if is_liquid_glass {
            (o * 0.48).clamp(0.24, 0.62)
        } else {
            (o * 0.30).clamp(0.08, 0.45)
        };
        let effective_card_alpha = if is_liquid_glass && !solid {
            card_alpha.clamp(0.56, 0.88)
        } else {
            card_alpha
        };

        let window_surface = with_alpha(surface_rgb, surface_alpha);
        let panel = with_alpha(
            if is_high_contrast || is_classic_os {
                base_panel
            } else {
                mix(base_panel, accent, tint * 0.45)
            },
            panel_alpha,
        );
        let card = with_alpha(
            if is_high_contrast || is_classic_os {
                base_card
            } else {
                mix(base_card, accent, tint)
            },
            effective_card_alpha,
        );
        let card_inner = with_alpha(
            if is_high_contrast || is_classic_os {
                base_inner
            } else {
                mix(base_inner, accent, (tint * 1.4).min(0.5))
            },
            effective_card_alpha.max(0.45),
        );

        let card_border = if is_high_contrast {
            with_alpha(if is_dark { Color::WHITE } else { Color::BLACK }, 0.72)
        } else if preset.has_classic_bevel {
            if is_dark {
                Color::from_rgb8(0x52, 0x58, 0x62)
            } else {
                Color::from_rgb8(0x80, 0x80, 0x80)
            }
        } else if is_liquid_glass {
            with_alpha(Color::WHITE, if is_dark { 0.22 } else { 0.72 })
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

        let title_bar_start = parse_hex(if is_dark {
            preset.dark_title_bar_start_hex
        } else {
            preset.light_title_bar_start_hex
        });
        let title_bar_end = parse_hex(if is_dark {
            preset.dark_title_bar_end_hex
        } else {
            preset.light_title_bar_end_hex
        });
        let title_bar_text = parse_hex(if is_dark {
            preset.title_bar_text_dark_hex
        } else {
            preset.title_bar_text_light_hex
        });

        let (text_primary, text_secondary, text_muted) = if is_dark {
            (
                Color::from_rgb8(0xF3, 0xF6, 0xFC),
                Color::from_rgb8(0xB4, 0xBE, 0xCE),
                Color::from_rgb8(0x7D, 0x88, 0x9B),
            )
        } else {
            (
                Color::from_rgb8(0x11, 0x18, 0x27),
                Color::from_rgb8(0x4B, 0x55, 0x63),
                Color::from_rgb8(0x6B, 0x72, 0x80),
            )
        };

        AppearancePalette {
            is_dark,
            window_surface,
            panel,
            card,
            card_inner,
            card_border,
            accent,
            progress_fill,
            title_bar_start,
            title_bar_end,
            title_bar_text,
            text_primary,
            text_secondary,
            text_muted,
            success: Color::from_rgb8(0x22, 0xC5, 0x5E),
            warning: Color::from_rgb8(0xF5, 0x9E, 0x0B),
            danger: Color::from_rgb8(0xEF, 0x44, 0x44),
            card_radius: card_radius.clamp(0.0, 24.0),
            button_radius: button_radius.clamp(0.0, 20.0),
            chrome_style: preset.chrome_style,
            has_gloss_highlight: preset.has_gloss_highlight,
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
