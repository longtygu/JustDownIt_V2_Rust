use std::sync::OnceLock;

use iced::widget::image;
use iced::window;

const APP_ICON_PNG: &[u8] = include_bytes!("../../../../assets/AppIconSource.png");
const QR_10K_JPG: &[u8] = include_bytes!("../../../../assets/Donate/qr-10k.jpg");
const QR_50K_JPG: &[u8] = include_bytes!("../../../../assets/Donate/qr-50k.jpg");
const QR_100K_JPG: &[u8] = include_bytes!("../../../../assets/Donate/qr-100k.jpg");
const QR_200K_JPG: &[u8] = include_bytes!("../../../../assets/Donate/qr-200k.jpg");
const QR_500K_JPG: &[u8] = include_bytes!("../../../../assets/Donate/qr-500k.jpg");

/// Cached pre-decoded 64x64 RGBA app icon handle for Titlebar, About Hero, and branding cards.
/// Pre-decoding avoids per-frame CPU downscaling of the 387 KB full-res PNG in `tiny-skia`.
pub fn app_icon_handle() -> image::Handle {
    static HANDLE: OnceLock<image::Handle> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            if let Some(rgba) = decode_resized_rgba(64) {
                image::Handle::from_rgba(64, 64, rgba)
            } else {
                image::Handle::from_bytes(APP_ICON_PNG)
            }
        })
        .clone()
}

/// Decoded RGBA 64x64 window icon for OS Taskbar, Alt+Tab switcher, and window caption.
pub fn app_window_icon() -> Option<window::Icon> {
    static RGBA_64: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    let bytes = RGBA_64.get_or_init(|| decode_resized_rgba(64)).as_ref()?;
    window::icon::from_rgba(bytes.clone(), 64, 64).ok()
}

/// Decoded RGBA 32x32 tray icon matching the exact brand AppIcon.
pub fn app_tray_icon() -> std::result::Result<tray_icon::Icon, tray_icon::BadIcon> {
    static RGBA_32: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    if let Some(bytes) = RGBA_32.get_or_init(|| decode_resized_rgba(32)) {
        return tray_icon::Icon::from_rgba(bytes.clone(), 32, 32);
    }
    Err(tray_icon::BadIcon::OsError(std::io::Error::other(
        "failed to decode embedded AppIconSource.png",
    )))
}

fn decode_resized_rgba(size: u32) -> Option<Vec<u8>> {
    let img = ::image::load_from_memory(APP_ICON_PNG).ok()?;
    let resized = img.resize_exact(size, size, ::image::imageops::FilterType::Lanczos3);
    Some(resized.to_rgba8().into_raw())
}

/// Cached VietQR image handles for all 5 donation tiers (10k / 50k / 100k / 200k / 500k),
/// pre-decoded to crisp 260px RGBA once to eliminate repeated JPEG decoding on CPU renderers.
pub fn donate_qr_handle(tier_index: usize) -> image::Handle {
    static HANDLES: OnceLock<[image::Handle; 5]> = OnceLock::new();
    let arr = HANDLES.get_or_init(|| {
        [
            decode_qr_handle(QR_10K_JPG),
            decode_qr_handle(QR_50K_JPG),
            decode_qr_handle(QR_100K_JPG),
            decode_qr_handle(QR_200K_JPG),
            decode_qr_handle(QR_500K_JPG),
        ]
    });
    arr[tier_index.min(4)].clone()
}

fn decode_qr_handle(raw: &'static [u8]) -> image::Handle {
    if let Ok(img) = ::image::load_from_memory(raw) {
        let resized = img.thumbnail(260, 320).to_rgba8();
        let (w, h) = resized.dimensions();
        return image::Handle::from_rgba(w, h, resized.into_raw());
    }
    image::Handle::from_bytes(raw)
}
