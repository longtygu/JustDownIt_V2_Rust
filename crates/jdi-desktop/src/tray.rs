use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowMain,
    AddDownload,
    PauseAll,
    ResumeAll,
    ToggleMiniWidget,
    ToggleDropZone,
    OpenSettings,
    Quit,
}

pub struct TrayController {
    _tray: TrayIcon,
    id_show: MenuId,
    id_add: MenuId,
    id_pause_all: MenuId,
    id_resume_all: MenuId,
    id_mini: MenuId,
    id_drop: MenuId,
    id_settings: MenuId,
    id_quit: MenuId,
}

impl TrayController {
    pub fn try_create() -> Option<Self> {
        let menu = Menu::new();
        let show = MenuItem::new("Show JustDownIt V2", true, None);
        let add = MenuItem::new("Add Download URL...", true, None);
        let pause_all = MenuItem::new("Pause All", true, None);
        let resume_all = MenuItem::new("Resume All", true, None);
        let mini = MenuItem::new("Toggle Mini Widget", true, None);
        let drop_zone = MenuItem::new("Toggle Drop Zone", true, None);
        let settings = MenuItem::new("Settings...", true, None);
        let quit = MenuItem::new("Quit JustDownIt V2", true, None);

        let _ = menu.append(&show);
        let _ = menu.append(&add);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&pause_all);
        let _ = menu.append(&resume_all);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&mini);
        let _ = menu.append(&drop_zone);
        let _ = menu.append(&settings);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit);

        let icon = build_brand_icon_rgba().ok()?;
        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("JustDownIt V2 — High-Speed Download Manager")
            .with_icon(icon)
            .build()
            .ok()?;

        Some(Self {
            _tray: tray,
            id_show: show.id().clone(),
            id_add: add.id().clone(),
            id_pause_all: pause_all.id().clone(),
            id_resume_all: resume_all.id().clone(),
            id_mini: mini.id().clone(),
            id_drop: drop_zone.id().clone(),
            id_settings: settings.id().clone(),
            id_quit: quit.id().clone(),
        })
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        let mut actions = Vec::new();

        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.id_show {
                actions.push(TrayAction::ShowMain);
            } else if ev.id == self.id_add {
                actions.push(TrayAction::AddDownload);
            } else if ev.id == self.id_pause_all {
                actions.push(TrayAction::PauseAll);
            } else if ev.id == self.id_resume_all {
                actions.push(TrayAction::ResumeAll);
            } else if ev.id == self.id_mini {
                actions.push(TrayAction::ToggleMiniWidget);
            } else if ev.id == self.id_drop {
                actions.push(TrayAction::ToggleDropZone);
            } else if ev.id == self.id_settings {
                actions.push(TrayAction::OpenSettings);
            } else if ev.id == self.id_quit {
                actions.push(TrayAction::Quit);
            }
        }

        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if matches!(
                ev,
                TrayIconEvent::DoubleClick { .. } | TrayIconEvent::Click { .. }
            ) {
                actions.push(TrayAction::ShowMain);
            }
        }

        actions
    }
}

/// Generates a crisp 16x16 RGBA branded blue rounded-square download-arrow icon with zero asset IO.
fn build_brand_icon_rgba() -> std::result::Result<Icon, tray_icon::BadIcon> {
    const W: u32 = 16;
    const H: u32 = 16;
    let mut rgba = vec![0u8; (W * H * 4) as usize];

    for y in 0..H {
        for x in 0..W {
            let idx = ((y * W + x) * 4) as usize;
            let corner = (x == 0 || x == W - 1) && (y == 0 || y == H - 1);
            if corner {
                continue;
            }
            // Arrow shaft + chevron + tray baseline in crisp white
            let is_shaft = (x == 7 || x == 8) && (3..=9).contains(&y);
            let is_head = (y == 8 && (5..=10).contains(&x))
                || (y == 9 && (6..=9).contains(&x))
                || (y == 10 && (7..=8).contains(&x));
            let is_bar = y == 12 && (4..=11).contains(&x);

            if is_shaft || is_head || is_bar {
                rgba[idx] = 0xFF;
                rgba[idx + 1] = 0xFF;
                rgba[idx + 2] = 0xFF;
                rgba[idx + 3] = 0xFF;
            } else {
                // Royal Blue -> Cyan vertical gradient
                let t = (y as f32) / (H as f32);
                rgba[idx] = (37.0 * (1.0 - t) + 14.0 * t) as u8;
                rgba[idx + 1] = (99.0 * (1.0 - t) + 165.0 * t) as u8;
                rgba[idx + 2] = (235.0 * (1.0 - t) + 233.0 * t) as u8;
                rgba[idx + 3] = 0xFF;
            }
        }
    }

    Icon::from_rgba(rgba, W, H)
}
