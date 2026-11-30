use crate::hotkey::HotkeyHandle;
use std::{cell::Cell, ptr::null_mut, sync::Arc};
use windows_sys::Win32::{
    Foundation::{LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
            SendInput, VIRTUAL_KEY, VK_C, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT, VK_V,
        },
        WindowsAndMessaging::{
            CallNextHookEx, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT, LLKHF_INJECTED, SetWindowsHookExW,
            UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
        },
    },
};

thread_local! {
    static COPY_KEY_DOWN: Cell<bool> = const { Cell::new(false) };
}

pub struct KeyboardWatcher(HHOOK);

impl KeyboardWatcher {
    pub fn new(hotkey: Arc<HotkeyHandle>) -> Option<Self> {
        // A low-level keyboard hook is called on the thread that installs it.
        // Winit pumps messages there even when the translation window is closed.
        let hook = unsafe {
            SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(keyboard_event),
                GetModuleHandleW(null_mut()),
                0,
            )
        };
        if hook.is_null() {
            eprintln!(
                "Could not listen for the copy shortcut: {}",
                std::io::Error::last_os_error()
            );
            return None;
        }
        super::set_hotkey(Some(hotkey));
        Some(Self(hook))
    }
}

impl Drop for KeyboardWatcher {
    fn drop(&mut self) {
        unsafe { UnhookWindowsHookEx(self.0) };
        super::set_hotkey(None);
    }
}

unsafe extern "system" fn keyboard_event(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // The hook supplies a live KBDLLHOOKSTRUCT for HC_ACTION.
        let info = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        if info.vkCode == u32::from(VK_C) && info.flags & LLKHF_INJECTED == 0 {
            match message as u32 {
                WM_KEYDOWN | WM_SYSKEYDOWN => {
                    let first_press = COPY_KEY_DOWN.with(|key| !key.replace(true));
                    if first_press
                        && copy_modifier_held()
                        && ![VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN]
                            .into_iter()
                            .any(key_held)
                    {
                        super::copy_pressed();
                    }
                }
                WM_KEYUP | WM_SYSKEYUP => COPY_KEY_DOWN.with(|key| key.set(false)),
                _ => {}
            }
        }
    }
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}

fn key_held(key: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(i32::from(key)) }) < 0
}

pub fn copy_modifier_held() -> bool {
    key_held(VK_CONTROL)
}

pub fn paste() -> anyhow::Result<()> {
    fn key(code: VIRTUAL_KEY, up: bool) -> INPUT {
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: code,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    ..Default::default()
                },
            },
        }
    }

    let inputs = [
        key(VK_CONTROL, false),
        key(VK_V, false),
        key(VK_V, true),
        key(VK_CONTROL, true),
    ];
    let inputs = if copy_modifier_held() {
        &inputs[1..3]
    } else {
        &inputs[..]
    };
    let count = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    anyhow::ensure!(
        count as usize == inputs.len(),
        "Could not send automatic Ctrl+V. The translation was copied to the clipboard."
    );
    Ok(())
}
