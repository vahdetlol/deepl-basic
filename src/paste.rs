use anyhow::Result;
#[cfg(target_os = "linux")]
use anyhow::{Context, anyhow};
use std::sync::Arc;

#[cfg(target_os = "linux")]
use crate::config::AppConfig;

#[derive(Default)]
pub struct PasteInjector {
    #[cfg(target_os = "linux")]
    uinput: Arc<std::sync::Mutex<Option<evdev::uinput::VirtualDevice>>>,
    #[cfg(target_os = "linux")]
    portal: tokio::sync::Mutex<Option<PortalSession>>,
}

#[cfg(target_os = "linux")]
struct PortalSession {
    proxy: ashpd::desktop::remote_desktop::RemoteDesktop,
    session: ashpd::desktop::Session<ashpd::desktop::remote_desktop::RemoteDesktop>,
}

impl PasteInjector {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub async fn paste_into_active_window(&self) -> Result<()> {
        #[cfg(target_os = "linux")]
        {
            if !crate::clipboard::is_wayland_session() {
                // XWayland can route XTEST through the remote desktop portal.
                // Use the local virtual keyboard when running under Wayland.
                if std::env::var("XDG_SESSION_TYPE").as_deref() == Ok("wayland") {
                    return self
                        .paste_uinput()
                        .await
                        .context("Automatic paste unavailable. Translation copied to clipboard.");
                }
                return tokio::task::spawn_blocking(paste_x11)
                    .await
                    .context("X11 paste task failed")?;
            }

            let vk_err = tokio::task::spawn_blocking(paste_wayland_virtual_keyboard)
                .await
                .context("Virtual keyboard task failed")?;
            if vk_err.is_ok() {
                return Ok(());
            }

            let uinput_res = self.paste_uinput().await;
            if uinput_res.is_ok() {
                return Ok(());
            }

            let portal_res = self.paste_portal().await;
            if portal_res.is_ok() {
                return Ok(());
            }

            Err(anyhow!(
                "Could not send automatic Ctrl+V (translation copied to clipboard). virtual-keyboard: {}; uinput: {}; portal: {}",
                vk_err.unwrap_err(),
                uinput_res.unwrap_err(),
                portal_res.unwrap_err()
            ))
        }
        #[cfg(not(target_os = "linux"))]
        {
            crate::desktop::paste()
        }
    }

    #[cfg(target_os = "linux")]
    async fn paste_uinput(&self) -> Result<()> {
        use evdev::{AttributeSet, KeyCode, KeyEvent, uinput::VirtualDevice};

        let uinput = Arc::clone(&self.uinput);
        tokio::task::spawn_blocking(move || -> Result<()> {
            let mut guard = uinput.lock().map_err(|_| anyhow!("uinput lock poisoned"))?;
            if guard.is_none() {
                let mut keys = AttributeSet::<KeyCode>::new();
                keys.insert(KeyCode::KEY_LEFTCTRL);
                keys.insert(KeyCode::KEY_V);
                let device = VirtualDevice::builder()?
                    .name("deepl-basic virtual keyboard")
                    .with_keys(&keys)?
                    .build()
                    .context("Could not open /dev/uinput")?;
                *guard = Some(device);
                std::thread::sleep(std::time::Duration::from_millis(90));
            }
            let device = guard
                .as_mut()
                .context("uinput virtual keyboard unavailable")?;
            device.emit(&[*KeyEvent::new(KeyCode::KEY_LEFTCTRL, 1)])?;
            std::thread::sleep(std::time::Duration::from_millis(12));
            device.emit(&[*KeyEvent::new(KeyCode::KEY_V, 1)])?;
            std::thread::sleep(std::time::Duration::from_millis(12));
            device.emit(&[*KeyEvent::new(KeyCode::KEY_V, 0)])?;
            std::thread::sleep(std::time::Duration::from_millis(12));
            device.emit(&[*KeyEvent::new(KeyCode::KEY_LEFTCTRL, 0)])?;
            Ok(())
        })
        .await
        .context("uinput task failed")?
    }

    #[cfg(target_os = "linux")]
    async fn paste_portal(&self) -> Result<()> {
        use ashpd::desktop::{
            PersistMode,
            remote_desktop::{DeviceType, KeyState, RemoteDesktop, SelectDevicesOptions},
        };

        const EVDEV_LEFTCTRL: i32 = 29;
        const EVDEV_V: i32 = 47;

        let mut slot = self.portal.lock().await;
        if slot.is_none() {
            let proxy = RemoteDesktop::new().await?;
            let session = proxy.create_session(Default::default()).await?;
            let token = AppConfig::load().remote_desktop_token;
            let devices = ashpd::enumflags2::BitFlags::from(DeviceType::Keyboard);
            let mut opts = SelectDevicesOptions::default()
                .set_devices(devices)
                .set_persist_mode(PersistMode::ExplicitlyRevoked);
            if let Some(ref t) = token {
                opts = opts.set_restore_token(t.as_str());
            }
            proxy.select_devices(&session, opts).await?;
            let selected = proxy
                .start(&session, None, Default::default())
                .await?
                .response()?;
            if !selected.devices().contains(DeviceType::Keyboard) {
                anyhow::bail!("RemoteDesktop keyboard permission denied");
            }
            if let Some(new_token) = selected.restore_token() {
                let _ = AppConfig::save_remote_desktop_token(new_token);
            }
            *slot = Some(PortalSession { proxy, session });
        }

        let active = slot.as_ref().unwrap();
        let send = async {
            active
                .proxy
                .notify_keyboard_keycode(
                    &active.session,
                    EVDEV_LEFTCTRL,
                    KeyState::Pressed,
                    Default::default(),
                )
                .await?;
            tokio::time::sleep(std::time::Duration::from_millis(12)).await;
            active
                .proxy
                .notify_keyboard_keycode(
                    &active.session,
                    EVDEV_V,
                    KeyState::Pressed,
                    Default::default(),
                )
                .await?;
            tokio::time::sleep(std::time::Duration::from_millis(12)).await;
            active
                .proxy
                .notify_keyboard_keycode(
                    &active.session,
                    EVDEV_V,
                    KeyState::Released,
                    Default::default(),
                )
                .await?;
            tokio::time::sleep(std::time::Duration::from_millis(12)).await;
            active
                .proxy
                .notify_keyboard_keycode(
                    &active.session,
                    EVDEV_LEFTCTRL,
                    KeyState::Released,
                    Default::default(),
                )
                .await?;
            Ok::<(), ashpd::Error>(())
        };

        if let Err(err) = send.await {
            *slot = None;
            return Err(err.into());
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
fn paste_x11() -> Result<()> {
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{self, ConnectionExt as _};
    use x11rb::protocol::xtest::ConnectionExt as _;
    use x11rb::wrapper::ConnectionExt as _;

    const XK_CONTROL_L: u32 = 0xffe3;
    const XK_V: u32 = 0x0076;

    let (conn, _) = x11rb::connect(None).context("Could not connect to X11")?;
    let min_kc = conn.setup().min_keycode;
    let max_kc = conn.setup().max_keycode;
    let count = max_kc - min_kc + 1;
    let map = conn
        .get_keyboard_mapping(min_kc, count)?
        .reply()
        .context("Could not fetch X11 keyboard mapping")?;
    let syms_per_kc = map.keysyms_per_keycode as usize;

    let find_kc = |target_sym: u32| -> Option<u8> {
        for offset in 0..count as usize {
            let slice = &map.keysyms[offset * syms_per_kc..(offset + 1) * syms_per_kc];
            if slice.contains(&target_sym) {
                return Some(min_kc + offset as u8);
            }
        }
        None
    };

    let ctrl_kc = find_kc(XK_CONTROL_L).context("X11 Control_L keycode not found")?;
    let v_kc = find_kc(XK_V).context("X11 'v' keycode not found")?;

    conn.xtest_fake_input(xproto::KEY_PRESS_EVENT, ctrl_kc, 0, x11rb::NONE, 0, 0, 0)?;
    conn.xtest_fake_input(xproto::KEY_PRESS_EVENT, v_kc, 0, x11rb::NONE, 0, 0, 0)?;
    conn.sync()?;
    std::thread::sleep(std::time::Duration::from_millis(12));
    conn.xtest_fake_input(xproto::KEY_RELEASE_EVENT, v_kc, 0, x11rb::NONE, 0, 0, 0)?;
    conn.xtest_fake_input(xproto::KEY_RELEASE_EVENT, ctrl_kc, 0, x11rb::NONE, 0, 0, 0)?;
    conn.sync()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn paste_wayland_virtual_keyboard() -> Result<()> {
    use std::io::Write as _;
    use std::os::fd::AsFd as _;
    use wayland_client::{
        Connection, Dispatch, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::{wl_keyboard::KeymapFormat, wl_registry, wl_seat::WlSeat},
    };
    use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
        zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
        zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    };

    struct VkState;

    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for VkState {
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
    impl Dispatch<WlSeat, ()> for VkState {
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
    impl Dispatch<ZwpVirtualKeyboardManagerV1, ()> for VkState {
        fn event(
            _: &mut Self,
            _: &ZwpVirtualKeyboardManagerV1,
            _: wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    impl Dispatch<ZwpVirtualKeyboardV1, ()> for VkState {
        fn event(
            _: &mut Self,
            _: &ZwpVirtualKeyboardV1,
            _: wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::Event,
            _: &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }

    const KEYMAP: &[u8] = b"xkb_keymap {\n\
        xkb_keycodes \"evdev\" { minimum = 8; maximum = 255; <LCTL> = 37; <AB04> = 55; };\n\
        xkb_types \"complete\" { type \"TWO_LEVEL\" { modifiers = Shift; map[Shift] = Level2; level_name[Level1] = \"Base\"; level_name[Level2] = \"Shift\"; }; };\n\
        xkb_compatibility \"complete\" {};\n\
        xkb_symbols \"pc\" { key <LCTL> { [ Control_L ] }; modifier_map Control { <LCTL> }; key <AB04> { [ v, V ] }; };\n\
    };\n\0";

    const EVDEV_LEFTCTRL: u32 = 29;
    const EVDEV_V: u32 = 47;
    const MOD_CTRL: u32 = 4;

    let conn = Connection::connect_to_env().context("Could not connect to Wayland")?;
    let (globals, mut queue) =
        registry_queue_init::<VkState>(&conn).context("Could not read Wayland registry")?;
    let qh = queue.handle();

    let seat: WlSeat = globals.bind(&qh, 1..=9, ()).context("wl_seat not found")?;
    let manager: ZwpVirtualKeyboardManagerV1 = globals
        .bind(&qh, 1..=1, ())
        .context("zwp_virtual_keyboard_manager_v1 not supported")?;

    let vk = manager.create_virtual_keyboard(&seat, &qh, ());
    let fd = rustix::fs::memfd_create("deepl-basic-keymap", rustix::fs::MemfdFlags::CLOEXEC)
        .context("memfd_create failed")?;
    let mut file = std::fs::File::from(fd);
    file.write_all(KEYMAP)?;
    file.flush()?;
    vk.keymap(
        KeymapFormat::XkbV1 as u32,
        file.as_fd(),
        KEYMAP.len() as u32,
    );
    queue
        .roundtrip(&mut VkState)
        .context("Virtual keyboard rejected")?;

    vk.key(0, EVDEV_LEFTCTRL, 1);
    vk.modifiers(MOD_CTRL, 0, 0, 0);
    vk.key(10, EVDEV_V, 1);
    queue.roundtrip(&mut VkState)?;
    std::thread::sleep(std::time::Duration::from_millis(18));

    vk.key(20, EVDEV_V, 0);
    vk.modifiers(0, 0, 0, 0);
    vk.key(30, EVDEV_LEFTCTRL, 0);
    queue.roundtrip(&mut VkState)?;
    std::thread::sleep(std::time::Duration::from_millis(12));

    vk.destroy();
    let _ = queue.roundtrip(&mut VkState);
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "requires isolated Xvfb"]
fn x11_paste_sends_one_balanced_ctrl_v() {
    use x11rb::connection::Connection;
    use x11rb::protocol::{Event, xproto::*};
    assert_eq!(std::env::var("DEEPL_TEST_XVFB").as_deref(), Ok("1"));
    let (conn, screen) = x11rb::connect(None).unwrap();
    let root = conn.setup().roots[screen].root;
    let events = EventMask::KEY_PRESS | EventMask::KEY_RELEASE;
    conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(events))
        .unwrap()
        .check()
        .unwrap();
    conn.set_input_focus(InputFocus::PARENT, root, x11rb::CURRENT_TIME)
        .unwrap()
        .check()
        .unwrap();
    paste_x11().unwrap();
    let mut keys = Vec::new();
    while let Some(event) = conn.poll_for_event().unwrap() {
        let (down, key) = match event {
            Event::KeyPress(ev) => (true, ev.detail),
            Event::KeyRelease(ev) => (false, ev.detail),
            _ => continue,
        };
        let sym = conn
            .get_keyboard_mapping(key, 1)
            .unwrap()
            .reply()
            .unwrap()
            .keysyms[0];
        keys.push((down, sym));
    }
    assert_eq!(
        keys,
        [(true, 0xffe3), (true, 0x76), (false, 0x76), (false, 0xffe3)]
    );
}
