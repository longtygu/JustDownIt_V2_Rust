use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use iced::Color;
use jdi_core::models::PortableSettings;
use jdi_core::{CoreError, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::theme::{is_color_dark, mix, to_hex, try_parse_hex};

static YAML_KV_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?P<key>[A-Za-z0-9_-]+)\s*:\s*(?P<val>.+)$").expect("yaml re"));

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportedThemePayload {
    pub name: String,
    pub theme_mode: String,
    pub theme_preset: Option<String>,
    pub accent_color_hex: Option<String>,
    pub custom_surface_color_hex: Option<String>,
    pub custom_card_color_hex: Option<String>,
    pub custom_progress_color_hex: Option<String>,
    pub font_family_name: Option<String>,
    pub base_font_size: Option<f64>,
    pub card_corner_radius: Option<f64>,
    pub button_corner_radius: Option<f64>,
    pub card_padding: Option<f64>,
    pub window_backdrop: Option<String>,
    pub backdrop_blur_strength: Option<i32>,
    pub window_opacity: Option<f64>,
    pub card_opacity: Option<f64>,
    pub card_tint_strength: Option<f64>,
    pub ui_density: Option<String>,
}

impl ImportedThemePayload {
    pub fn apply_to(&self, settings: &mut PortableSettings) {
        settings.theme = self.theme_mode.clone();
        if let Some(p) = &self.theme_preset {
            settings.theme_preset = p.clone();
        }
        if let Some(a) = &self.accent_color_hex {
            settings.accent_color_hex = a.clone();
        }
        if let Some(s) = &self.custom_surface_color_hex {
            settings.custom_surface_color_hex = s.clone();
        }
        if let Some(c) = &self.custom_card_color_hex {
            settings.custom_card_color_hex = c.clone();
        }
        if let Some(pr) = &self.custom_progress_color_hex {
            settings.custom_progress_color_hex = pr.clone();
        }
        if let Some(f) = &self.font_family_name {
            settings.font_family_name = f.clone();
        }
        if let Some(sz) = self.base_font_size {
            settings.base_font_size = sz.clamp(10.0, 22.0);
        }
        if let Some(cr) = self.card_corner_radius {
            settings.card_corner_radius = cr.clamp(0.0, 24.0);
        }
        if let Some(br) = self.button_corner_radius {
            settings.button_corner_radius = br.clamp(0.0, 20.0);
        }
        if let Some(cp) = self.card_padding {
            settings.card_padding = cp.clamp(4.0, 32.0);
        }
        if let Some(wb) = &self.window_backdrop {
            settings.window_backdrop = wb.clone();
        }
        if let Some(bs) = self.backdrop_blur_strength {
            settings.backdrop_blur_strength = bs.clamp(0, 100);
        }
        if let Some(wo) = self.window_opacity {
            settings.window_opacity = wo.clamp(0.30, 1.0);
        }
        if let Some(co) = self.card_opacity {
            settings.card_opacity = co.clamp(0.40, 1.0);
        }
        if let Some(ts) = self.card_tint_strength {
            settings.card_tint_strength = ts.clamp(0.0, 0.40);
        }
        if let Some(d) = &self.ui_density {
            settings.ui_density = d.clone();
        }
    }
}

pub struct ExternalThemeImporter;

impl ExternalThemeImporter {
    /// Parses JustDownIt `.json`, Base16/Base24 `.yaml`/`.yml`, or `pywal` `colors.json`.
    pub fn parse_file_content(file_name: &str, content: &str) -> Result<ImportedThemePayload> {
        if content.trim().is_empty() {
            return Err(CoreError::InvalidArgument(
                "theme file content is empty".into(),
            ));
        }

        let ext = Path::new(file_name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if ext == "yaml" || ext == "yml" {
            return Self::parse_base16_yaml(file_name, content);
        }

        let root: Value = serde_json::from_str(content)?;
        if let (Some(special), Some(colors)) = (root.get("special"), root.get("colors")) {
            return Ok(Self::parse_pywal_json(file_name, &root, special, colors));
        }

        Ok(Self::parse_justdownit_json(file_name, &root))
    }

    pub fn export_justdownit_json(settings: &PortableSettings) -> Result<String> {
        let obj = json!({
            "Theme": settings.theme,
            "ThemePreset": settings.theme_preset,
            "AccentColorHex": settings.accent_color_hex,
            "CustomSurfaceColorHex": settings.custom_surface_color_hex,
            "CustomCardColorHex": settings.custom_card_color_hex,
            "CustomProgressColorHex": settings.custom_progress_color_hex,
            "FontFamilyName": settings.font_family_name,
            "BaseFontSize": settings.base_font_size,
            "CardCornerRadius": settings.card_corner_radius,
            "ButtonCornerRadius": settings.button_corner_radius,
            "CardPadding": settings.card_padding,
            "WindowBackdrop": settings.window_backdrop,
            "BackdropBlurStrength": settings.backdrop_blur_strength,
            "WindowOpacity": settings.window_opacity,
            "CardOpacity": settings.card_opacity,
            "CardTintStrength": settings.card_tint_strength,
            "UiDensity": settings.ui_density,
        });
        Ok(serde_json::to_string_pretty(&obj)?)
    }

    fn parse_base16_yaml(fallback_name: &str, yaml: &str) -> Result<ImportedThemePayload> {
        let mut map: HashMap<String, String> = HashMap::new();
        let mut name: Option<String> = None;

        for raw_line in yaml.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some(caps) = YAML_KV_RE.captures(line) else {
                continue;
            };
            let key = caps["key"].trim().to_ascii_lowercase();
            let mut val = caps["val"].trim().trim_matches(['"', '\'']).to_string();
            if let Some(comment_idx) = val.find(" #") {
                val = val[..comment_idx]
                    .trim()
                    .trim_matches(['"', '\''])
                    .to_string();
            }

            if key == "scheme" || key == "name" {
                if !val.is_empty() {
                    name = Some(val);
                }
            } else if key.starts_with("base") && val.len() >= 6 {
                map.insert(key, ensure_hash_prefix(&val));
            }
        }

        let Some(base00) = map.get("base00").cloned() else {
            return Err(CoreError::InvalidArgument(
                "Not a valid Base16 YAML scheme (missing base00).".into(),
            ));
        };
        let base01 = map.get("base01").cloned();
        let base0d = map.get("base0d").cloned();
        let base0b = map.get("base0b").cloned();

        let dark = try_parse_hex(&base00).map(is_color_dark).unwrap_or(true);
        let fallback_stem = Path::new(fallback_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Base16")
            .to_string();

        Ok(ImportedThemePayload {
            name: name.unwrap_or(fallback_stem),
            theme_mode: if dark { "Dark" } else { "Light" }.to_string(),
            theme_preset: Some("Default".to_string()),
            accent_color_hex: Some(base0d.clone().unwrap_or_else(|| "#2563EB".to_string())),
            custom_surface_color_hex: Some(base00.clone()),
            custom_card_color_hex: Some(base01.unwrap_or(base00)),
            custom_progress_color_hex: Some(base0b.or(base0d).unwrap_or_else(|| "#22C55E".into())),
            font_family_name: None,
            base_font_size: None,
            card_corner_radius: None,
            button_corner_radius: None,
            card_padding: None,
            window_backdrop: None,
            backdrop_blur_strength: None,
            window_opacity: None,
            card_opacity: None,
            card_tint_strength: None,
            ui_density: None,
        })
    }

    fn parse_pywal_json(
        fallback_name: &str,
        root: &Value,
        special: &Value,
        colors: &Value,
    ) -> ImportedThemePayload {
        let bg = special
            .get("background")
            .and_then(Value::as_str)
            .map(ensure_hash_prefix)
            .unwrap_or_else(|| "#1B1D22".to_string());
        let accent = colors
            .get("color4")
            .and_then(Value::as_str)
            .map(ensure_hash_prefix)
            .unwrap_or_else(|| "#2563EB".to_string());
        let progress = colors
            .get("color2")
            .and_then(Value::as_str)
            .map(ensure_hash_prefix)
            .unwrap_or_else(|| accent.clone());

        let dark = try_parse_hex(&bg).map(is_color_dark).unwrap_or(true);
        let card = try_parse_hex(&bg)
            .map(|c| to_hex(mix(c, if dark { Color::WHITE } else { Color::BLACK }, 0.08)))
            .unwrap_or_else(|| bg.clone());

        let wp_name = root
            .get("wallpaper")
            .and_then(Value::as_str)
            .and_then(|p| Path::new(p).file_stem().and_then(|s| s.to_str()))
            .or_else(|| {
                Path::new(fallback_name)
                    .file_stem()
                    .and_then(|s| s.to_str())
            })
            .filter(|s| !s.trim().is_empty());

        ImportedThemePayload {
            name: match wp_name {
                Some(n) => format!("pywal ({n})"),
                None => "pywal".to_string(),
            },
            theme_mode: if dark { "Dark" } else { "Light" }.to_string(),
            theme_preset: Some("Default".to_string()),
            accent_color_hex: Some(accent),
            custom_surface_color_hex: Some(bg),
            custom_card_color_hex: Some(card),
            custom_progress_color_hex: Some(progress),
            font_family_name: None,
            base_font_size: None,
            card_corner_radius: None,
            button_corner_radius: None,
            card_padding: None,
            window_backdrop: None,
            backdrop_blur_strength: None,
            window_opacity: None,
            card_opacity: None,
            card_tint_strength: None,
            ui_density: None,
        }
    }

    fn parse_justdownit_json(fallback_name: &str, root: &Value) -> ImportedThemePayload {
        let get_str = |pascal: &str, camel: &str| -> Option<String> {
            root.get(pascal)
                .or_else(|| root.get(camel))
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
        };
        let get_f64 = |pascal: &str, camel: &str| -> Option<f64> {
            root.get(pascal)
                .or_else(|| root.get(camel))
                .and_then(Value::as_f64)
        };
        let get_i32 = |pascal: &str, camel: &str| -> Option<i32> {
            root.get(pascal)
                .or_else(|| root.get(camel))
                .and_then(Value::as_i64)
                .and_then(|v| i32::try_from(v).ok())
        };

        let name = Path::new(fallback_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Custom")
            .to_string();

        ImportedThemePayload {
            name,
            theme_mode: get_str("Theme", "theme").unwrap_or_else(|| "Dark".to_string()),
            theme_preset: get_str("ThemePreset", "themePreset"),
            accent_color_hex: get_str("AccentColorHex", "accentColorHex"),
            custom_surface_color_hex: get_str("CustomSurfaceColorHex", "customSurfaceColorHex"),
            custom_card_color_hex: get_str("CustomCardColorHex", "customCardColorHex"),
            custom_progress_color_hex: get_str("CustomProgressColorHex", "customProgressColorHex"),
            font_family_name: get_str("FontFamilyName", "fontFamilyName"),
            base_font_size: get_f64("BaseFontSize", "baseFontSize"),
            card_corner_radius: get_f64("CardCornerRadius", "cardCornerRadius"),
            button_corner_radius: get_f64("ButtonCornerRadius", "buttonCornerRadius"),
            card_padding: get_f64("CardPadding", "cardPadding"),
            window_backdrop: get_str("WindowBackdrop", "windowBackdrop"),
            backdrop_blur_strength: get_i32("BackdropBlurStrength", "backdropBlurStrength"),
            window_opacity: get_f64("WindowOpacity", "windowOpacity"),
            card_opacity: get_f64("CardOpacity", "cardOpacity"),
            card_tint_strength: get_f64("CardTintStrength", "cardTintStrength"),
            ui_density: get_str("UiDensity", "uiDensity"),
        }
    }
}

fn ensure_hash_prefix(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return "#2563EB".to_string();
    }
    if t.starts_with('#') {
        t.to_ascii_uppercase()
    } else {
        format!("#{}", t.to_ascii_uppercase())
    }
}
