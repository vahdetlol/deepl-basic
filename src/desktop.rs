use crate::{
    hotkey::{DOUBLE_COPY_WINDOW, HotkeyHandle},
    i18n::UiStrings,
    tray::TrayAction,
    window::AppEvent,
};
use std::{cell::RefCell, sync::Arc, time::Instant};
use tray_icon::{
    Icon, TrayIcon, TrayIconBuilder,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
};
use winit::event_loop::EventLoopProxy;

#[cfg(target_os = "macos")]
#[path = "desktop/macos.rs"]
mod platform;
#[cfg(windows)]
#[path = "desktop/windows.rs"]
mod platform;

pub use platform::{KeyboardWatcher, copy_modifier_held, paste};

pub struct Tray {
    _icon: TrayIcon,
    open: MenuItem,
    capture: MenuItem,
    quit: MenuItem,
}

impl Tray {
    pub fn new(proxy: &EventLoopProxy<AppEvent>, ui: &UiStrings) -> anyhow::Result<Self> {
        let open = MenuItem::with_id("open", &ui.tray_open, true, None);
        let capture = MenuItem::with_id("capture", &ui.tray_capture, true, None);
        let quit = MenuItem::with_id("quit", &ui.tray_quit, true, None);
        let menu = Menu::with_items(&[&open, &capture, &PredefinedMenuItem::separator(), &quit])?;
        let logo = crate::logo::window_icon();
        let builder = TrayIconBuilder::new()
            .with_tooltip("DeepL Basic")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(true)
            .with_icon(Icon::from_rgba(logo.rgba, logo.width, logo.height)?);
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_as_template(true);
        let icon = builder.build()?;

        let proxy = proxy.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let action = match event.id.as_ref() {
                "open" => TrayAction::ShowWindow,
                "capture" => TrayAction::TriggerCapture,
                "quit" => TrayAction::Quit,
                _ => return,
            };
            let _ = proxy.send_event(AppEvent::Tray(action));
        }));

        Ok(Self {
            _icon: icon,
            open,
            capture,
            quit,
        })
    }

    pub fn sync_labels(&self, ui: &UiStrings) {
        self.open.set_text(&ui.tray_open);
        self.capture.set_text(&ui.tray_capture);
        self.quit.set_text(&ui.tray_quit);
    }
}

struct DoubleCopy {
    hotkey: Arc<HotkeyHandle>,
    last_copy: Option<Instant>,
}

thread_local! {
    static DOUBLE_COPY: RefCell<Option<DoubleCopy>> = const { RefCell::new(None) };
}

fn set_hotkey(hotkey: Option<Arc<HotkeyHandle>>) {
    DOUBLE_COPY.with(|slot| {
        *slot.borrow_mut() = hotkey.map(|hotkey| DoubleCopy {
            hotkey,
            last_copy: None,
        });
    });
}

fn copy_pressed() {
    DOUBLE_COPY.with(|slot| {
        let mut slot = slot.borrow_mut();
        let Some(watcher) = slot.as_mut() else { return };
        let now = Instant::now();
        if watcher
            .last_copy
            .is_some_and(|previous| now.duration_since(previous) <= DOUBLE_COPY_WINDOW)
        {
            watcher.last_copy = None;
            watcher.hotkey.capture_after_copy();
        } else {
            watcher.last_copy = Some(now);
        }
    });
}
