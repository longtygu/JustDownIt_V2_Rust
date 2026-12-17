#[cfg(not(target_os = "linux"))]
use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
#[cfg(not(target_os = "linux"))]
use tray_icon::{TrayIcon, TrayIconBuilder, TrayIconEvent};

#[cfg(target_os = "linux")]
use std::sync::{mpsc, Arc, Mutex};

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

#[cfg(not(target_os = "linux"))]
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

#[cfg(not(target_os = "linux"))]
impl TrayController {
    pub fn try_create() -> Option<Self> {
        std::panic::catch_unwind(|| {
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
        })
        .ok()
        .flatten()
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

/// Linux tray controller runs `gtk::init()` + `TrayIconBuilder` + `gtk::main()` on a dedicated
/// GTK thread wrapped in `catch_unwind` so Iced's winit main thread never panics on
/// `gtk::assert_initialized_main_thread!` or missing `libayatana-appindicator3.so.1`.
#[cfg(target_os = "linux")]
pub struct TrayController {
    actions: Arc<Mutex<Vec<TrayAction>>>,
}

#[cfg(target_os = "linux")]
impl TrayController {
    pub fn try_create() -> Option<Self> {
        use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
        use tray_icon::{TrayIconBuilder, TrayIconEvent};

        let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
        let actions: Arc<Mutex<Vec<TrayAction>>> = Arc::new(Mutex::new(Vec::new()));
        let actions_for_thread = Arc::clone(&actions);

        let spawn_ok = std::thread::Builder::new()
            .name("jdi-linux-tray".into())
            .spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    if gtk::init().is_err() {
                        let _ = ready_tx.send(false);
                        return;
                    }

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

                    let Ok(icon) = build_brand_icon_rgba() else {
                        let _ = ready_tx.send(false);
                        return;
                    };

                    let Ok(_tray) = TrayIconBuilder::new()
                        .with_menu(Box::new(menu))
                        .with_tooltip("JustDownIt V2 — High-Speed Download Manager")
                        .with_icon(icon)
                        .build()
                    else {
                        let _ = ready_tx.send(false);
                        return;
                    };

                    let id_show = show.id().clone();
                    let id_add = add.id().clone();
                    let id_pause = pause_all.id().clone();
                    let id_resume = resume_all.id().clone();
                    let id_mini = mini.id().clone();
                    let id_drop = drop_zone.id().clone();
                    let id_settings = settings.id().clone();
                    let id_quit = quit.id().clone();

                    let menu_actions = Arc::clone(&actions_for_thread);
                    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
                        let act = if ev.id == id_show {
                            Some(TrayAction::ShowMain)
                        } else if ev.id == id_add {
                            Some(TrayAction::AddDownload)
                        } else if ev.id == id_pause {
                            Some(TrayAction::PauseAll)
                        } else if ev.id == id_resume {
                            Some(TrayAction::ResumeAll)
                        } else if ev.id == id_mini {
                            Some(TrayAction::ToggleMiniWidget)
                        } else if ev.id == id_drop {
                            Some(TrayAction::ToggleDropZone)
                        } else if ev.id == id_settings {
                            Some(TrayAction::OpenSettings)
                        } else if ev.id == id_quit {
                            Some(TrayAction::Quit)
                        } else {
                            None
                        };
                        if let Some(a) = act {
                            if let Ok(mut guard) = menu_actions.lock() {
                                guard.push(a);
                            }
                        }
                    }));

                    let icon_actions = actions_for_thread;
                    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| {
                        if matches!(
                            ev,
                            TrayIconEvent::DoubleClick { .. } | TrayIconEvent::Click { .. }
                        ) {
                            if let Ok(mut guard) = icon_actions.lock() {
                                guard.push(TrayAction::ShowMain);
                            }
                        }
                    }));

                    let _ = ready_tx.send(true);
                    gtk::main();
                }));

                if res.is_err() {
                    tracing::warn!("Linux tray icon initialization failed (missing GTK/AppIndicator); running without tray");
                }
            });

        if spawn_ok.is_err() {
            return None;
        }
        match ready_rx.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(true) => Some(Self { actions }),
            _ => None,
        }
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        self.actions
            .lock()
            .map(|mut guard| std::mem::take(&mut *guard))
            .unwrap_or_default()
    }
}

/// Generates a crisp 16x16 RGBA branded blue rounded-square download-arrow icon with zero asset IO.
fn build_brand_icon_rgba() -> std::result::Result<tray_icon::Icon, tray_icon::BadIcon> {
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
                let t = (y as f32) / (H as f32);
                rgba[idx] = (37.0 * (1.0 - t) + 14.0 * t) as u8;
                rgba[idx + 1] = (99.0 * (1.0 - t) + 165.0 * t) as u8;
                rgba[idx + 2] = (235.0 * (1.0 - t) + 233.0 * t) as u8;
                rgba[idx + 3] = 0xFF;
            }
        }
    }

    tray_icon::Icon::from_rgba(rgba, W, H)
}
