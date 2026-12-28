use jdi_core::models::DownloadPerformanceMode;

use crate::i18n::Localization;
use crate::widgets::brand::app_tray_icon;

#[cfg(target_os = "macos")]
use tray_icon::menu::{
    CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
#[cfg(target_os = "macos")]
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[cfg(any(windows, target_os = "linux"))]
use std::sync::{mpsc, Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowMain,
    AddDownload,
    SetPerformanceMode(DownloadPerformanceMode),
    PauseAll,
    ResumeAll,
    ToggleMiniWidget,
    ToggleDropZone,
    OpenSettings,
    OpenDonate,
    Quit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TrayLabels {
    tooltip: &'static str,
    show: &'static str,
    add: &'static str,
    mode_submenu: &'static str,
    mode_eco: &'static str,
    mode_balance: &'static str,
    mode_turbo: &'static str,
    mode_heavy: &'static str,
    mode_auto: &'static str,
    pause_all: &'static str,
    resume_all: &'static str,
    mini: &'static str,
    drop_zone: &'static str,
    settings: &'static str,
    donate: &'static str,
    quit: &'static str,
}

impl TrayLabels {
    fn from_loc(loc: &Localization) -> Self {
        Self {
            tooltip: loc.tr("Tray_Tooltip"),
            show: loc.tr("Tray_ShowMain"),
            add: loc.tr("Tray_AddDownload"),
            mode_submenu: loc.tr("Tray_ModeSubmenu"),
            mode_eco: loc.tr("Perf_Eco"),
            mode_balance: loc.tr("Perf_Balance"),
            mode_turbo: loc.tr("Perf_Turbo"),
            mode_heavy: loc.tr("Perf_Heavy"),
            mode_auto: loc.tr("Perf_Auto"),
            pause_all: loc.tr("Tray_PauseAll"),
            resume_all: loc.tr("Tray_ResumeAll"),
            mini: loc.tr("Tray_MiniWidget"),
            drop_zone: loc.tr("Tray_DropZone"),
            settings: loc.tr("Tray_Settings"),
            donate: loc.tr("Tray_Donate"),
            quit: loc.tr("Tray_Quit"),
        }
    }
}

#[cfg(any(windows, target_os = "linux"))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct TraySyncPayload {
    labels: TrayLabels,
    mode: DownloadPerformanceMode,
}

/// On macOS, `NSStatusItem` must live on the main AppKit thread.
#[cfg(target_os = "macos")]
pub struct TrayController {
    tray: TrayIcon,
    item_show: MenuItem,
    item_add: MenuItem,
    sub_mode: Submenu,
    item_eco: CheckMenuItem,
    item_balance: CheckMenuItem,
    item_turbo: CheckMenuItem,
    item_heavy: CheckMenuItem,
    item_auto: CheckMenuItem,
    item_pause_all: MenuItem,
    item_resume_all: MenuItem,
    item_mini: MenuItem,
    item_drop: MenuItem,
    item_settings: MenuItem,
    item_donate: MenuItem,
    item_quit: MenuItem,
    id_show: MenuId,
    id_add: MenuId,
    id_eco: MenuId,
    id_balance: MenuId,
    id_turbo: MenuId,
    id_heavy: MenuId,
    id_auto: MenuId,
    id_pause_all: MenuId,
    id_resume_all: MenuId,
    id_mini: MenuId,
    id_drop: MenuId,
    id_settings: MenuId,
    id_donate: MenuId,
    id_quit: MenuId,
}

#[cfg(target_os = "macos")]
impl TrayController {
    pub fn try_create(loc: &Localization, mode: DownloadPerformanceMode) -> Option<Self> {
        let labels = TrayLabels::from_loc(loc);
        std::panic::catch_unwind(|| {
            let menu = Menu::new();
            let item_show = MenuItem::new(labels.show, true, None);
            let item_add = MenuItem::new(labels.add, true, None);

            let sub_mode = Submenu::new(labels.mode_submenu, true);
            let item_eco = CheckMenuItem::new(
                labels.mode_eco,
                true,
                mode == DownloadPerformanceMode::Eco,
                None,
            );
            let item_balance = CheckMenuItem::new(
                labels.mode_balance,
                true,
                mode == DownloadPerformanceMode::Balance,
                None,
            );
            let item_turbo = CheckMenuItem::new(
                labels.mode_turbo,
                true,
                mode == DownloadPerformanceMode::Turbo,
                None,
            );
            let item_heavy = CheckMenuItem::new(
                labels.mode_heavy,
                true,
                mode == DownloadPerformanceMode::Heavy24x7,
                None,
            );
            let item_auto = CheckMenuItem::new(
                labels.mode_auto,
                true,
                mode == DownloadPerformanceMode::Auto,
                None,
            );
            let _ = sub_mode.append(&item_eco);
            let _ = sub_mode.append(&item_balance);
            let _ = sub_mode.append(&item_turbo);
            let _ = sub_mode.append(&item_heavy);
            let _ = sub_mode.append(&item_auto);

            let item_pause_all = MenuItem::new(labels.pause_all, true, None);
            let item_resume_all = MenuItem::new(labels.resume_all, true, None);
            let item_mini = MenuItem::new(labels.mini, true, None);
            let item_drop = MenuItem::new(labels.drop_zone, true, None);
            let item_settings = MenuItem::new(labels.settings, true, None);
            let item_donate = MenuItem::new(labels.donate, true, None);
            let item_quit = MenuItem::new(labels.quit, true, None);

            let _ = menu.append(&item_show);
            let _ = menu.append(&item_add);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&sub_mode);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&item_pause_all);
            let _ = menu.append(&item_resume_all);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&item_mini);
            let _ = menu.append(&item_drop);
            let _ = menu.append(&item_settings);
            let _ = menu.append(&item_donate);
            let _ = menu.append(&PredefinedMenuItem::separator());
            let _ = menu.append(&item_quit);

            let icon = app_tray_icon().ok()?;
            let tray = TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(false)
                .with_tooltip(labels.tooltip)
                .with_icon(icon)
                .build()
                .ok()?;

            Some(Self {
                tray,
                id_show: item_show.id().clone(),
                id_add: item_add.id().clone(),
                id_eco: item_eco.id().clone(),
                id_balance: item_balance.id().clone(),
                id_turbo: item_turbo.id().clone(),
                id_heavy: item_heavy.id().clone(),
                id_auto: item_auto.id().clone(),
                id_pause_all: item_pause_all.id().clone(),
                id_resume_all: item_resume_all.id().clone(),
                id_mini: item_mini.id().clone(),
                id_drop: item_drop.id().clone(),
                id_settings: item_settings.id().clone(),
                id_donate: item_donate.id().clone(),
                id_quit: item_quit.id().clone(),
                item_show,
                item_add,
                sub_mode,
                item_eco,
                item_balance,
                item_turbo,
                item_heavy,
                item_auto,
                item_pause_all,
                item_resume_all,
                item_mini,
                item_drop,
                item_settings,
                item_donate,
                item_quit,
            })
        })
        .ok()
        .flatten()
    }

    pub fn sync(&self, loc: &Localization, mode: DownloadPerformanceMode) {
        let labels = TrayLabels::from_loc(loc);
        let _ = self.tray.set_tooltip(Some(labels.tooltip));
        self.item_show.set_text(labels.show);
        self.item_add.set_text(labels.add);
        self.sub_mode.set_text(labels.mode_submenu);
        self.item_eco.set_text(labels.mode_eco);
        self.item_eco
            .set_checked(mode == DownloadPerformanceMode::Eco);
        self.item_balance.set_text(labels.mode_balance);
        self.item_balance
            .set_checked(mode == DownloadPerformanceMode::Balance);
        self.item_turbo.set_text(labels.mode_turbo);
        self.item_turbo
            .set_checked(mode == DownloadPerformanceMode::Turbo);
        self.item_heavy.set_text(labels.mode_heavy);
        self.item_heavy
            .set_checked(mode == DownloadPerformanceMode::Heavy24x7);
        self.item_auto.set_text(labels.mode_auto);
        self.item_auto
            .set_checked(mode == DownloadPerformanceMode::Auto);
        self.item_pause_all.set_text(labels.pause_all);
        self.item_resume_all.set_text(labels.resume_all);
        self.item_mini.set_text(labels.mini);
        self.item_drop.set_text(labels.drop_zone);
        self.item_settings.set_text(labels.settings);
        self.item_donate.set_text(labels.donate);
        self.item_quit.set_text(labels.quit);
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        let mut actions = Vec::new();

        while let Ok(ev) = MenuEvent::receiver().try_recv() {
            if ev.id == self.id_show {
                actions.push(TrayAction::ShowMain);
            } else if ev.id == self.id_add {
                actions.push(TrayAction::AddDownload);
            } else if ev.id == self.id_eco {
                actions.push(TrayAction::SetPerformanceMode(DownloadPerformanceMode::Eco));
            } else if ev.id == self.id_balance {
                actions.push(TrayAction::SetPerformanceMode(
                    DownloadPerformanceMode::Balance,
                ));
            } else if ev.id == self.id_turbo {
                actions.push(TrayAction::SetPerformanceMode(
                    DownloadPerformanceMode::Turbo,
                ));
            } else if ev.id == self.id_heavy {
                actions.push(TrayAction::SetPerformanceMode(
                    DownloadPerformanceMode::Heavy24x7,
                ));
            } else if ev.id == self.id_auto {
                actions.push(TrayAction::SetPerformanceMode(
                    DownloadPerformanceMode::Auto,
                ));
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
            } else if ev.id == self.id_donate {
                actions.push(TrayAction::OpenDonate);
            } else if ev.id == self.id_quit {
                actions.push(TrayAction::Quit);
            }
        }

        while let Ok(ev) = TrayIconEvent::receiver().try_recv() {
            if matches!(
                ev,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } | TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                }
            ) {
                actions.push(TrayAction::ShowMain);
            }
        }

        actions
    }

    pub fn shutdown(&self) {}
}

/// On Windows, running `TrayIconBuilder` on its own Win32 message-pump thread isolates
/// `TrackPopupMenu`'s modal loop completely off Iced's winit UI thread so opening the tray
/// right-click menu NEVER freezes Iced redraws, ticks, or downloads, while applying Windows 11
/// Dark Mode menus and syncing live language/performance-mode updates every 250ms.
#[cfg(windows)]
pub struct TrayController {
    actions: Arc<Mutex<Vec<TrayAction>>>,
    pending_sync: Arc<Mutex<Option<TraySyncPayload>>>,
    thread_id: Arc<std::sync::atomic::AtomicU32>,
}

#[cfg(windows)]
impl TrayController {
    pub fn try_create(loc: &Localization, mode: DownloadPerformanceMode) -> Option<Self> {
        use std::sync::atomic::{AtomicU32, Ordering};
        use tray_icon::menu::{
            CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
        };
        use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

        let init_labels = TrayLabels::from_loc(loc);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
        let actions: Arc<Mutex<Vec<TrayAction>>> = Arc::new(Mutex::new(Vec::new()));
        let actions_for_thread = Arc::clone(&actions);
        let pending_sync: Arc<Mutex<Option<TraySyncPayload>>> = Arc::new(Mutex::new(None));
        let sync_for_thread = Arc::clone(&pending_sync);
        let thread_id = Arc::new(AtomicU32::new(0));
        let tid_for_thread = Arc::clone(&thread_id);

        let spawn_ok = std::thread::Builder::new()
            .name("jdi-win-tray".into())
            .spawn(move || {
                tid_for_thread.store(
                    jdi_platform::os_integration::current_win32_thread_id(),
                    Ordering::Release,
                );
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    jdi_platform::os_integration::enable_win32_dark_mode_menus();

                    let menu = Menu::new();
                    let show = MenuItem::new(init_labels.show, true, None);
                    let add = MenuItem::new(init_labels.add, true, None);

                    let sub_mode = Submenu::new(init_labels.mode_submenu, true);
                    let item_eco = CheckMenuItem::new(
                        init_labels.mode_eco,
                        true,
                        mode == DownloadPerformanceMode::Eco,
                        None,
                    );
                    let item_balance = CheckMenuItem::new(
                        init_labels.mode_balance,
                        true,
                        mode == DownloadPerformanceMode::Balance,
                        None,
                    );
                    let item_turbo = CheckMenuItem::new(
                        init_labels.mode_turbo,
                        true,
                        mode == DownloadPerformanceMode::Turbo,
                        None,
                    );
                    let item_heavy = CheckMenuItem::new(
                        init_labels.mode_heavy,
                        true,
                        mode == DownloadPerformanceMode::Heavy24x7,
                        None,
                    );
                    let item_auto = CheckMenuItem::new(
                        init_labels.mode_auto,
                        true,
                        mode == DownloadPerformanceMode::Auto,
                        None,
                    );
                    let _ = sub_mode.append(&item_eco);
                    let _ = sub_mode.append(&item_balance);
                    let _ = sub_mode.append(&item_turbo);
                    let _ = sub_mode.append(&item_heavy);
                    let _ = sub_mode.append(&item_auto);

                    let pause_all = MenuItem::new(init_labels.pause_all, true, None);
                    let resume_all = MenuItem::new(init_labels.resume_all, true, None);
                    let mini = MenuItem::new(init_labels.mini, true, None);
                    let drop_zone = MenuItem::new(init_labels.drop_zone, true, None);
                    let settings = MenuItem::new(init_labels.settings, true, None);
                    let donate = MenuItem::new(init_labels.donate, true, None);
                    let quit = MenuItem::new(init_labels.quit, true, None);

                    let _ = menu.append(&show);
                    let _ = menu.append(&add);
                    let _ = menu.append(&PredefinedMenuItem::separator());
                    let _ = menu.append(&sub_mode);
                    let _ = menu.append(&PredefinedMenuItem::separator());
                    let _ = menu.append(&pause_all);
                    let _ = menu.append(&resume_all);
                    let _ = menu.append(&PredefinedMenuItem::separator());
                    let _ = menu.append(&mini);
                    let _ = menu.append(&drop_zone);
                    let _ = menu.append(&settings);
                    let _ = menu.append(&donate);
                    let _ = menu.append(&PredefinedMenuItem::separator());
                    let _ = menu.append(&quit);

                    let Ok(icon) = app_tray_icon() else {
                        let _ = ready_tx.send(false);
                        return;
                    };

                    let Ok(tray) = TrayIconBuilder::new()
                        .with_menu(Box::new(menu))
                        .with_menu_on_left_click(false)
                        .with_tooltip(init_labels.tooltip)
                        .with_icon(icon)
                        .build()
                    else {
                        let _ = ready_tx.send(false);
                        return;
                    };

                    let id_show = show.id().clone();
                    let id_add = add.id().clone();
                    let id_eco = item_eco.id().clone();
                    let id_balance = item_balance.id().clone();
                    let id_turbo = item_turbo.id().clone();
                    let id_heavy = item_heavy.id().clone();
                    let id_auto = item_auto.id().clone();
                    let id_pause = pause_all.id().clone();
                    let id_resume = resume_all.id().clone();
                    let id_mini = mini.id().clone();
                    let id_drop = drop_zone.id().clone();
                    let id_settings = settings.id().clone();
                    let id_donate = donate.id().clone();
                    let id_quit = quit.id().clone();

                    let menu_actions = Arc::clone(&actions_for_thread);
                    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
                        let act = if ev.id == id_show {
                            Some(TrayAction::ShowMain)
                        } else if ev.id == id_add {
                            Some(TrayAction::AddDownload)
                        } else if ev.id == id_eco {
                            Some(TrayAction::SetPerformanceMode(DownloadPerformanceMode::Eco))
                        } else if ev.id == id_balance {
                            Some(TrayAction::SetPerformanceMode(
                                DownloadPerformanceMode::Balance,
                            ))
                        } else if ev.id == id_turbo {
                            Some(TrayAction::SetPerformanceMode(
                                DownloadPerformanceMode::Turbo,
                            ))
                        } else if ev.id == id_heavy {
                            Some(TrayAction::SetPerformanceMode(
                                DownloadPerformanceMode::Heavy24x7,
                            ))
                        } else if ev.id == id_auto {
                            Some(TrayAction::SetPerformanceMode(
                                DownloadPerformanceMode::Auto,
                            ))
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
                        } else if ev.id == id_donate {
                            Some(TrayAction::OpenDonate)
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
                            TrayIconEvent::Click {
                                button: MouseButton::Left,
                                button_state: MouseButtonState::Up,
                                ..
                            } | TrayIconEvent::DoubleClick {
                                button: MouseButton::Left,
                                ..
                            }
                        ) {
                            if let Ok(mut guard) = icon_actions.lock() {
                                guard.push(TrayAction::ShowMain);
                            }
                        }
                    }));

                    let _ = ready_tx.send(true);
                    jdi_platform::os_integration::run_win32_tray_message_loop_with_tick(|| {
                        let next = sync_for_thread.lock().ok().and_then(|mut g| g.take());
                        if let Some(payload) = next {
                            let l = payload.labels;
                            let m = payload.mode;
                            let _ = tray.set_tooltip(Some(l.tooltip));
                            show.set_text(l.show);
                            add.set_text(l.add);
                            sub_mode.set_text(l.mode_submenu);
                            item_eco.set_text(l.mode_eco);
                            item_eco.set_checked(m == DownloadPerformanceMode::Eco);
                            item_balance.set_text(l.mode_balance);
                            item_balance.set_checked(m == DownloadPerformanceMode::Balance);
                            item_turbo.set_text(l.mode_turbo);
                            item_turbo.set_checked(m == DownloadPerformanceMode::Turbo);
                            item_heavy.set_text(l.mode_heavy);
                            item_heavy.set_checked(m == DownloadPerformanceMode::Heavy24x7);
                            item_auto.set_text(l.mode_auto);
                            item_auto.set_checked(m == DownloadPerformanceMode::Auto);
                            pause_all.set_text(l.pause_all);
                            resume_all.set_text(l.resume_all);
                            mini.set_text(l.mini);
                            drop_zone.set_text(l.drop_zone);
                            settings.set_text(l.settings);
                            donate.set_text(l.donate);
                            quit.set_text(l.quit);
                        }
                    });
                }));

                if res.is_err() {
                    tracing::warn!("Windows tray icon thread panicked; continuing without tray");
                }
            });

        if spawn_ok.is_err() {
            return None;
        }
        match ready_rx.recv_timeout(std::time::Duration::from_secs(2)) {
            Ok(true) => Some(Self {
                actions,
                pending_sync,
                thread_id,
            }),
            _ => None,
        }
    }

    pub fn shutdown(&self) {
        let tid = self.thread_id.swap(0, std::sync::atomic::Ordering::AcqRel);
        if tid != 0 {
            jdi_platform::os_integration::post_win32_thread_quit(tid);
        }
    }

    pub fn sync(&self, loc: &Localization, mode: DownloadPerformanceMode) {
        if let Ok(mut guard) = self.pending_sync.lock() {
            *guard = Some(TraySyncPayload {
                labels: TrayLabels::from_loc(loc),
                mode,
            });
        }
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        self.actions
            .lock()
            .map(|mut guard| std::mem::take(&mut *guard))
            .unwrap_or_default()
    }
}

#[cfg(windows)]
impl Drop for TrayController {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Linux tray controller runs `gtk::init()` + `TrayIconBuilder` + `gtk::main()` on a dedicated
/// GTK thread wrapped in `catch_unwind` so Iced's winit main thread never panics on
/// `gtk::assert_initialized_main_thread!` or missing `libayatana-appindicator3.so.1`.
#[cfg(target_os = "linux")]
pub struct TrayController {
    actions: Arc<Mutex<Vec<TrayAction>>>,
    pending_sync: Arc<Mutex<Option<TraySyncPayload>>>,
}

#[cfg(target_os = "linux")]
impl TrayController {
    pub fn try_create(loc: &Localization, mode: DownloadPerformanceMode) -> Option<Self> {
        use tray_icon::menu::{
            CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
        };
        use tray_icon::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

        let init_labels = TrayLabels::from_loc(loc);
        let (ready_tx, ready_rx) = mpsc::sync_channel::<bool>(1);
        let actions: Arc<Mutex<Vec<TrayAction>>> = Arc::new(Mutex::new(Vec::new()));
        let actions_for_thread = Arc::clone(&actions);
        let pending_sync: Arc<Mutex<Option<TraySyncPayload>>> = Arc::new(Mutex::new(None));
        let sync_for_thread = Arc::clone(&pending_sync);

        let spawn_ok = std::thread::Builder::new()
            .name("jdi-linux-tray".into())
            .spawn(move || {
                let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    if gtk::init().is_err() {
                        let _ = ready_tx.send(false);
                        return;
                    }

                    let menu = Menu::new();
                    let show = MenuItem::new(init_labels.show, true, None);
                    let add = MenuItem::new(init_labels.add, true, None);

                    let sub_mode = Submenu::new(init_labels.mode_submenu, true);
                    let item_eco = CheckMenuItem::new(
                        init_labels.mode_eco,
                        true,
                        mode == DownloadPerformanceMode::Eco,
                        None,
                    );
                    let item_balance = CheckMenuItem::new(
                        init_labels.mode_balance,
                        true,
                        mode == DownloadPerformanceMode::Balance,
                        None,
                    );
                    let item_turbo = CheckMenuItem::new(
                        init_labels.mode_turbo,
                        true,
                        mode == DownloadPerformanceMode::Turbo,
                        None,
                    );
                    let item_heavy = CheckMenuItem::new(
                        init_labels.mode_heavy,
                        true,
                        mode == DownloadPerformanceMode::Heavy24x7,
                        None,
                    );
                    let item_auto = CheckMenuItem::new(
                        init_labels.mode_auto,
                        true,
                        mode == DownloadPerformanceMode::Auto,
                        None,
                    );
                    let _ = sub_mode.append(&item_eco);
                    let _ = sub_mode.append(&item_balance);
                    let _ = sub_mode.append(&item_turbo);
                    let _ = sub_mode.append(&item_heavy);
                    let _ = sub_mode.append(&item_auto);

                    let pause_all = MenuItem::new(init_labels.pause_all, true, None);
                    let resume_all = MenuItem::new(init_labels.resume_all, true, None);
                    let mini = MenuItem::new(init_labels.mini, true, None);
                    let drop_zone = MenuItem::new(init_labels.drop_zone, true, None);
                    let settings = MenuItem::new(init_labels.settings, true, None);
                    let donate = MenuItem::new(init_labels.donate, true, None);
                    let quit = MenuItem::new(init_labels.quit, true, None);

                    let _ = menu.append(&show);
                    let _ = menu.append(&add);
                    let _ = menu.append(&PredefinedMenuItem::separator());
                    let _ = menu.append(&sub_mode);
                    let _ = menu.append(&PredefinedMenuItem::separator());
                    let _ = menu.append(&pause_all);
                    let _ = menu.append(&resume_all);
                    let _ = menu.append(&PredefinedMenuItem::separator());
                    let _ = menu.append(&mini);
                    let _ = menu.append(&drop_zone);
                    let _ = menu.append(&settings);
                    let _ = menu.append(&donate);
                    let _ = menu.append(&PredefinedMenuItem::separator());
                    let _ = menu.append(&quit);

                    let Ok(icon) = app_tray_icon() else {
                        let _ = ready_tx.send(false);
                        return;
                    };

                    let Ok(tray) = TrayIconBuilder::new()
                        .with_menu(Box::new(menu))
                        .with_menu_on_left_click(false)
                        .with_tooltip(init_labels.tooltip)
                        .with_icon(icon)
                        .build()
                    else {
                        let _ = ready_tx.send(false);
                        return;
                    };

                    let id_show = show.id().clone();
                    let id_add = add.id().clone();
                    let id_eco = item_eco.id().clone();
                    let id_balance = item_balance.id().clone();
                    let id_turbo = item_turbo.id().clone();
                    let id_heavy = item_heavy.id().clone();
                    let id_auto = item_auto.id().clone();
                    let id_pause = pause_all.id().clone();
                    let id_resume = resume_all.id().clone();
                    let id_mini = mini.id().clone();
                    let id_drop = drop_zone.id().clone();
                    let id_settings = settings.id().clone();
                    let id_donate = donate.id().clone();
                    let id_quit = quit.id().clone();

                    let menu_actions = Arc::clone(&actions_for_thread);
                    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
                        let act = if ev.id == id_show {
                            Some(TrayAction::ShowMain)
                        } else if ev.id == id_add {
                            Some(TrayAction::AddDownload)
                        } else if ev.id == id_eco {
                            Some(TrayAction::SetPerformanceMode(DownloadPerformanceMode::Eco))
                        } else if ev.id == id_balance {
                            Some(TrayAction::SetPerformanceMode(
                                DownloadPerformanceMode::Balance,
                            ))
                        } else if ev.id == id_turbo {
                            Some(TrayAction::SetPerformanceMode(
                                DownloadPerformanceMode::Turbo,
                            ))
                        } else if ev.id == id_heavy {
                            Some(TrayAction::SetPerformanceMode(
                                DownloadPerformanceMode::Heavy24x7,
                            ))
                        } else if ev.id == id_auto {
                            Some(TrayAction::SetPerformanceMode(
                                DownloadPerformanceMode::Auto,
                            ))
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
                        } else if ev.id == id_donate {
                            Some(TrayAction::OpenDonate)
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
                            TrayIconEvent::Click {
                                button: MouseButton::Left,
                                button_state: MouseButtonState::Up,
                                ..
                            } | TrayIconEvent::DoubleClick {
                                button: MouseButton::Left,
                                ..
                            }
                        ) {
                            if let Ok(mut guard) = icon_actions.lock() {
                                guard.push(TrayAction::ShowMain);
                            }
                        }
                    }));

                    gtk::glib::timeout_add_local(std::time::Duration::from_millis(250), move || {
                        let next = sync_for_thread.lock().ok().and_then(|mut g| g.take());
                        if let Some(payload) = next {
                            let l = payload.labels;
                            let m = payload.mode;
                            let _ = tray.set_tooltip(Some(l.tooltip));
                            show.set_text(l.show);
                            add.set_text(l.add);
                            sub_mode.set_text(l.mode_submenu);
                            item_eco.set_text(l.mode_eco);
                            item_eco.set_checked(m == DownloadPerformanceMode::Eco);
                            item_balance.set_text(l.mode_balance);
                            item_balance.set_checked(m == DownloadPerformanceMode::Balance);
                            item_turbo.set_text(l.mode_turbo);
                            item_turbo.set_checked(m == DownloadPerformanceMode::Turbo);
                            item_heavy.set_text(l.mode_heavy);
                            item_heavy.set_checked(m == DownloadPerformanceMode::Heavy24x7);
                            item_auto.set_text(l.mode_auto);
                            item_auto.set_checked(m == DownloadPerformanceMode::Auto);
                            pause_all.set_text(l.pause_all);
                            resume_all.set_text(l.resume_all);
                            mini.set_text(l.mini);
                            drop_zone.set_text(l.drop_zone);
                            settings.set_text(l.settings);
                            donate.set_text(l.donate);
                            quit.set_text(l.quit);
                        }
                        gtk::glib::ControlFlow::Continue
                    });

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
            Ok(true) => Some(Self {
                actions,
                pending_sync,
            }),
            _ => None,
        }
    }

    pub fn shutdown(&self) {
        gtk::glib::idle_add_once(|| {
            gtk::main_quit();
        });
    }

    pub fn sync(&self, loc: &Localization, mode: DownloadPerformanceMode) {
        if let Ok(mut guard) = self.pending_sync.lock() {
            *guard = Some(TraySyncPayload {
                labels: TrayLabels::from_loc(loc),
                mode,
            });
        }
    }

    pub fn poll_actions(&self) -> Vec<TrayAction> {
        self.actions
            .lock()
            .map(|mut guard| std::mem::take(&mut *guard))
            .unwrap_or_default()
    }
}
