use crate::clipboard::ClipboardBridge;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};

pub const DOUBLE_COPY_WINDOW: Duration = Duration::from_millis(650);
const DEDUP_WINDOW: Duration = Duration::from_millis(750);

pub struct HotkeyHandle {
    #[cfg(target_os = "linux")]
    ctrl_held: AtomicBool,
    #[cfg(not(target_os = "linux"))]
    runtime: tokio::runtime::Handle,
    last_trigger: Mutex<Option<Instant>>,
    clipboard: Arc<ClipboardBridge>,
    on_double_copy: Arc<dyn Fn(Option<String>) + Send + Sync>,
}

impl HotkeyHandle {
    pub fn spawn(
        runtime: &tokio::runtime::Handle,
        clipboard: Arc<ClipboardBridge>,
        on_double_copy: Arc<dyn Fn(Option<String>) + Send + Sync>,
    ) -> Arc<Self> {
        let handle = Arc::new(Self {
            #[cfg(target_os = "linux")]
            ctrl_held: AtomicBool::new(false),
            #[cfg(not(target_os = "linux"))]
            runtime: runtime.clone(),
            last_trigger: Mutex::new(None),
            clipboard,
            on_double_copy,
        });

        #[cfg(target_os = "linux")]
        {
            spawn_evdev_watcher(runtime, Arc::clone(&handle));
            if crate::clipboard::is_wayland_session() {
                spawn_wayland_watcher(Arc::clone(&handle));
            } else {
                spawn_x11_watcher(Arc::clone(&handle));
            }
        }
        handle
    }

    pub async fn wait_copy_modifier_released(&self, max_wait: Duration) {
        let deadline = Instant::now() + max_wait;
        while self.copy_modifier_held() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }

    fn copy_modifier_held(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.ctrl_held.load(Ordering::Relaxed);
        #[cfg(not(target_os = "linux"))]
        crate::desktop::copy_modifier_held()
    }

    #[cfg(not(target_os = "linux"))]
    pub fn capture_after_copy(self: &Arc<Self>) {
        let hotkey = Arc::clone(self);
        self.runtime.spawn(async move {
            tokio::time::sleep(Duration::from_millis(45)).await;
            let text = hotkey.clipboard.read_background().ok();
            if text
                .as_ref()
                .is_some_and(|text| hotkey.clipboard.is_recent_self_write(text))
            {
                return;
            }
            hotkey.fire_if_new(text);
        });
    }

    fn fire_if_new(&self, pre_read_text: Option<String>) {
        if let Ok(mut guard) = self.last_trigger.lock() {
            let now = Instant::now();
            if guard.is_some_and(|prev| now.duration_since(prev) < DEDUP_WINDOW) {
                return;
            }
            *guard = Some(now);
        }
        (self.on_double_copy)(pre_read_text);
    }
}

#[cfg(target_os = "linux")]
fn spawn_evdev_watcher(runtime: &tokio::runtime::Handle, handle: Arc<HotkeyHandle>) {
    use evdev::{EventSummary, KeyCode};
    use std::collections::HashSet;
    use std::path::PathBuf;

    let rt = runtime.clone();
    runtime.spawn(async move {
        let opened: Arc<Mutex<HashSet<PathBuf>>> = Arc::new(Mutex::new(HashSet::new()));
        loop {
            let snapshot = opened.lock().unwrap().clone();
            let new_devices = tokio::task::spawn_blocking(move || {
                let mut found = Vec::new();
                for (path, dev) in evdev::enumerate() {
                    if snapshot.contains(&path) {
                        continue;
                    }
                    let is_kbd = dev.supported_keys().is_some_and(|keys| {
                        keys.contains(KeyCode::KEY_C)
                            && (keys.contains(KeyCode::KEY_LEFTCTRL)
                                || keys.contains(KeyCode::KEY_RIGHTCTRL))
                    });
                    if is_kbd {
                        found.push((path, dev));
                    }
                }
                found
            })
            .await
            .unwrap_or_default();

            for (path, dev) in new_devices {
                let h = Arc::clone(&handle);
                let opened_ref = Arc::clone(&opened);
                if let Ok(mut stream) = dev.into_event_stream() {
                    opened.lock().unwrap().insert(path.clone());
                    rt.spawn(async move {
                        let mut left_ctrl = false;
                        let mut right_ctrl = false;
                        let mut last_ctrl_c: Option<Instant> = None;

                        while let Ok(ev) = stream.next_event().await {
                            let EventSummary::Key(_, code, value) = ev.destructure() else {
                                continue;
                            };
                            match code {
                                KeyCode::KEY_LEFTCTRL => {
                                    left_ctrl = value != 0;
                                    h.ctrl_held
                                        .store(left_ctrl || right_ctrl, Ordering::Relaxed);
                                }
                                KeyCode::KEY_RIGHTCTRL => {
                                    right_ctrl = value != 0;
                                    h.ctrl_held
                                        .store(left_ctrl || right_ctrl, Ordering::Relaxed);
                                }
                                KeyCode::KEY_C if value == 1 => {
                                    if left_ctrl || right_ctrl {
                                        let now = Instant::now();
                                        if last_ctrl_c.is_some_and(|prev| {
                                            now.duration_since(prev) <= DOUBLE_COPY_WINDOW
                                        }) {
                                            last_ctrl_c = None;
                                            let h2 = Arc::clone(&h);
                                            tokio::spawn(async move {
                                                tokio::time::sleep(Duration::from_millis(45)).await;
                                                let text = h2.clipboard.read_background().ok();
                                                if let Some(ref t) = text
                                                    && h2.clipboard.is_recent_self_write(t)
                                                {
                                                    return;
                                                }
                                                h2.fire_if_new(text);
                                            });
                                        } else {
                                            last_ctrl_c = Some(now);
                                        }
                                    } else {
                                        last_ctrl_c = None;
                                    }
                                }
                                _ if value == 1 => {
                                    last_ctrl_c = None;
                                }
                                _ => {}
                            }
                        }
                        h.ctrl_held.store(false, Ordering::Relaxed);
                        opened_ref.lock().unwrap().remove(&path);
                    });
                }
            }

            tokio::time::sleep(Duration::from_secs(30)).await;
        }
    });
}

#[cfg(target_os = "linux")]
fn spawn_wayland_watcher(handle: Arc<HotkeyHandle>) {
    use crate::clipboard::text_fingerprint;
    use wayland_client::{
        Connection, Dispatch, QueueHandle, event_created_child,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_registry, wl_seat::WlSeat},
    };
    use wayland_protocols::ext::data_control::v1::client::{
        ext_data_control_device_v1::{self, ExtDataControlDeviceV1},
        ext_data_control_manager_v1::ExtDataControlManagerV1,
        ext_data_control_offer_v1::{self, ExtDataControlOfferV1},
    };
    use wayland_protocols_wlr::data_control::v1::client::{
        zwlr_data_control_device_v1::{self, ZwlrDataControlDeviceV1},
        zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
        zwlr_data_control_offer_v1::{self, ZwlrDataControlOfferV1},
    };

    struct WatchState {
        handle: Arc<HotkeyHandle>,
        last_copy: Option<(u64, Instant)>,
        primed: bool,
    }

    impl WatchState {
        fn on_selection(&mut self, has_offer: bool) {
            if !self.primed {
                self.primed = true;
                return;
            }
            if !has_offer {
                return;
            }
            let Ok(text) = self.handle.clipboard.read_background() else {
                return;
            };
            if text.trim().is_empty() || self.handle.clipboard.is_recent_self_write(&text) {
                return;
            }
            let now = Instant::now();
            let fingerprint = text_fingerprint(&text);
            if let Some((prev_fingerprint, prev_at)) = &self.last_copy
                && now.duration_since(*prev_at) <= DOUBLE_COPY_WINDOW
                && *prev_fingerprint == fingerprint
            {
                self.last_copy = None;
                self.handle.fire_if_new(Some(text));
            } else {
                self.last_copy = Some((fingerprint, now));
            }
        }
    }

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for WatchState {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<WlSeat, ()> for WatchState {
        fn event(
            _: &mut Self,
            _: &WlSeat,
            _: wayland_client::protocol::wl_seat::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<ExtDataControlManagerV1, ()> for WatchState {
        fn event(
            _: &mut Self,
            _: &ExtDataControlManagerV1,
            _: wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<ZwlrDataControlManagerV1, ()> for WatchState {
        fn event(
            _: &mut Self,
            _: &ZwlrDataControlManagerV1,
            _: wayland_protocols_wlr::data_control::v1::client::zwlr_data_control_manager_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<ExtDataControlOfferV1, ()> for WatchState {
        fn event(
            _: &mut Self,
            _: &ExtDataControlOfferV1,
            _: ext_data_control_offer_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<ZwlrDataControlOfferV1, ()> for WatchState {
        fn event(
            _: &mut Self,
            _: &ZwlrDataControlOfferV1,
            _: zwlr_data_control_offer_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<ExtDataControlDeviceV1, ()> for WatchState {
        fn event(
            state: &mut Self,
            _: &ExtDataControlDeviceV1,
            event: ext_data_control_device_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                ext_data_control_device_v1::Event::Selection { id } => {
                    let has_offer = id.is_some();
                    if let Some(offer) = id {
                        offer.destroy();
                    }
                    state.on_selection(has_offer);
                }
                ext_data_control_device_v1::Event::PrimarySelection { id } => {
                    if let Some(offer) = id {
                        offer.destroy();
                    }
                }
                _ => {}
            }
        }

        event_created_child!(WatchState, ExtDataControlDeviceV1, [
            ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
        ]);
    }
    impl Dispatch<ZwlrDataControlDeviceV1, ()> for WatchState {
        fn event(
            state: &mut Self,
            _: &ZwlrDataControlDeviceV1,
            event: zwlr_data_control_device_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            match event {
                zwlr_data_control_device_v1::Event::Selection { id } => {
                    let has_offer = id.is_some();
                    if let Some(offer) = id {
                        offer.destroy();
                    }
                    state.on_selection(has_offer);
                }
                zwlr_data_control_device_v1::Event::PrimarySelection { id } => {
                    if let Some(offer) = id {
                        offer.destroy();
                    }
                }
                _ => {}
            }
        }

        event_created_child!(WatchState, ZwlrDataControlDeviceV1, [
            zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ZwlrDataControlOfferV1, ()),
        ]);
    }

    std::thread::Builder::new()
        .name("wayland-clipboard-watch".into())
        .spawn(move || {
            let Ok(conn) = Connection::connect_to_env() else {
                return;
            };
            let Ok((globals, mut queue)) = registry_queue_init::<WatchState>(&conn) else {
                return;
            };
            let qh = queue.handle();
            let Ok(seat) = globals.bind::<WlSeat, _, _>(&qh, 1..=9, ()) else {
                return;
            };

            let mut state = WatchState {
                handle: Arc::clone(&handle),
                last_copy: None,
                primed: false,
            };

            let bound_ext = globals
                .bind::<ExtDataControlManagerV1, _, _>(&qh, 1..=1, ())
                .ok()
                .map(|mgr| mgr.get_data_device(&seat, &qh, ()));
            let bound_wlr = if bound_ext.is_none() {
                globals
                    .bind::<ZwlrDataControlManagerV1, _, _>(&qh, 1..=2, ())
                    .ok()
                    .map(|mgr| mgr.get_data_device(&seat, &qh, ()))
            } else {
                None
            };

            if bound_ext.is_none() && bound_wlr.is_none() {
                return;
            }
            if queue.roundtrip(&mut state).is_err() {
                return;
            }

            while queue.blocking_dispatch(&mut state).is_ok() {}
            drop((bound_ext, bound_wlr));
        })
        .ok();
}

#[cfg(target_os = "linux")]
fn spawn_x11_watcher(handle: Arc<HotkeyHandle>) {
    use crate::clipboard::text_fingerprint;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::{
        Event,
        xfixes::{self, ConnectionExt as _, SelectionEventMask},
        xproto::{self, ConnectionExt as _},
    };

    std::thread::Builder::new()
        .name("x11-hotkey-watch".into())
        .spawn(move || {
            let Ok((conn, screen_num)) = x11rb::connect(None) else {
                return;
            };
            if conn.xfixes_query_version(5, 0).is_err() {
                return;
            }
            let Ok(clipboard_atom) = conn.intern_atom(false, b"CLIPBOARD") else {
                return;
            };
            let Ok(clipboard_atom) = clipboard_atom.reply().map(|r| r.atom) else {
                return;
            };
            let root = conn.setup().roots[screen_num].root;
            if conn
                .xfixes_select_selection_input(
                    root,
                    clipboard_atom,
                    SelectionEventMask::SET_SELECTION_OWNER,
                )
                .is_err()
            {
                return;
            }

            let min_kc = conn.setup().min_keycode;
            let max_kc = conn.setup().max_keycode;
            let count = max_kc - min_kc + 1;
            let keycodes = conn
                .get_keyboard_mapping(min_kc, count)
                .ok()
                .and_then(|c| c.reply().ok());
            let find_kc = |sym: u32| -> Option<u8> {
                let map = keycodes.as_ref()?;
                let per = map.keysyms_per_keycode as usize;
                for offset in 0..count as usize {
                    if map.keysyms[offset * per..(offset + 1) * per].contains(&sym) {
                        return Some(min_kc + offset as u8);
                    }
                }
                None
            };
            let ctrl_l = find_kc(0xffe3);
            let ctrl_r = find_kc(0xffe4);
            let key_c = find_kc(0x0063);
            let _ = conn.flush();

            let mut last_copy: Option<(u64, Instant)> = None;
            let mut watch_until: Option<Instant> = None;
            let mut prev_c_down = true;

            let handle_selection = |last_copy: &mut Option<(u64, Instant)>,
                                    watch_until: &mut Option<Instant>,
                                    prev_c_down: &mut bool| {
                let Ok(text) = handle.clipboard.read_background() else {
                    return;
                };
                if text.trim().is_empty() || handle.clipboard.is_recent_self_write(&text) {
                    return;
                }
                let now = Instant::now();
                let fingerprint = text_fingerprint(&text);
                if let Some((prev_fingerprint, prev_at)) = last_copy
                    && now.duration_since(*prev_at) <= DOUBLE_COPY_WINDOW
                    && *prev_fingerprint == fingerprint
                {
                    *last_copy = None;
                    *watch_until = None;
                    handle.fire_if_new(Some(text));
                } else {
                    *last_copy = Some((fingerprint, now));
                    *watch_until = Some(now + DOUBLE_COPY_WINDOW);
                    *prev_c_down = true;
                }
            };

            loop {
                while let Ok(Some(ev)) = conn.poll_for_event() {
                    if let Event::XfixesSelectionNotify(notify) = ev
                        && notify.subtype == xfixes::SelectionEvent::SET_SELECTION_OWNER
                    {
                        handle_selection(&mut last_copy, &mut watch_until, &mut prev_c_down);
                    }
                }

                if let (Some(deadline), Some(kc_c)) = (watch_until, key_c) {
                    if Instant::now() > deadline {
                        watch_until = None;
                    } else if let Ok(keymap) = conn
                        .query_keymap()
                        .ok()
                        .and_then(|c| c.reply().ok())
                        .ok_or(())
                    {
                        let is_down = |kc: u8| -> bool {
                            (keymap.keys[(kc / 8) as usize] & (1 << (kc % 8))) != 0
                        };
                        let ctrl = ctrl_l.is_some_and(&is_down) || ctrl_r.is_some_and(&is_down);
                        handle.ctrl_held.store(ctrl, Ordering::Relaxed);
                        let c_down = is_down(kc_c);
                        if ctrl && c_down && !prev_c_down {
                            if let Ok(text) = handle.clipboard.read_background()
                                && !text.trim().is_empty()
                                && !handle.clipboard.is_recent_self_write(&text)
                            {
                                last_copy = None;
                                watch_until = None;
                                handle.fire_if_new(Some(text));
                            }
                        }
                        prev_c_down = c_down;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                } else {
                    match conn.wait_for_event() {
                        Ok(Event::XfixesSelectionNotify(notify))
                            if notify.subtype == xfixes::SelectionEvent::SET_SELECTION_OWNER =>
                        {
                            handle_selection(&mut last_copy, &mut watch_until, &mut prev_c_down);
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
            let _ = xproto::KEY_PRESS_EVENT;
        })
        .ok();
}
