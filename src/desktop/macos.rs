use crate::hotkey::HotkeyHandle;
use objc2_core_foundation::{
    CFMachPort, CFRetained, CFRunLoop, CFRunLoopSource, kCFRunLoopCommonModes,
};
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation,
    CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType,
    CGPreflightListenEventAccess, CGPreflightPostEventAccess, CGRequestListenEventAccess,
    CGRequestPostEventAccess,
};
use std::{
    ffi::c_void,
    ptr::{NonNull, null_mut},
    sync::Arc,
};

const C_KEY: i64 = 8;
const V_KEY: u16 = 9;

pub struct KeyboardWatcher {
    tap: CFRetained<CFMachPort>,
    source: CFRetained<CFRunLoopSource>,
    run_loop: CFRetained<CFRunLoop>,
}

impl KeyboardWatcher {
    pub fn new(hotkey: Arc<HotkeyHandle>) -> Option<Self> {
        if !CGPreflightListenEventAccess() && !CGRequestListenEventAccess() {
            return None;
        }
        // This listen-only tap does not change or consume the copy shortcut.
        let tap = unsafe {
            CGEvent::tap_create(
                CGEventTapLocation::SessionEventTap,
                CGEventTapPlacement::HeadInsertEventTap,
                CGEventTapOptions::ListenOnly,
                1 << CGEventType::KeyDown.0,
                Some(keyboard_event),
                null_mut(),
            )
        }?;
        let run_loop = CFRunLoop::current()?;
        let source = CFMachPort::new_run_loop_source(None, Some(&tap), 0)?;
        super::set_hotkey(Some(hotkey));
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
        CGEvent::tap_enable(&tap, true);
        Some(Self {
            tap,
            source,
            run_loop,
        })
    }
}

impl Drop for KeyboardWatcher {
    fn drop(&mut self) {
        self.run_loop
            .remove_source(Some(&self.source), unsafe { kCFRunLoopCommonModes });
        self.tap.invalidate();
        super::set_hotkey(None);
    }
}

unsafe extern "C-unwind" fn keyboard_event(
    _proxy: CGEventTapProxy,
    kind: CGEventType,
    event: NonNull<CGEvent>,
    _data: *mut c_void,
) -> *mut CGEvent {
    if kind == CGEventType::KeyDown {
        // Core Graphics retains the event while this callback runs.
        let key = Some(unsafe { event.as_ref() });
        let flags = CGEvent::flags(key);
        let unwanted =
            CGEventFlags::MaskControl | CGEventFlags::MaskAlternate | CGEventFlags::MaskShift;
        if flags.contains(CGEventFlags::MaskCommand)
            && !flags.intersects(unwanted)
            && CGEvent::integer_value_field(key, CGEventField::KeyboardEventKeycode) == C_KEY
            && CGEvent::integer_value_field(key, CGEventField::KeyboardEventAutorepeat) == 0
        {
            super::copy_pressed();
        }
    }
    event.as_ptr()
}

pub fn copy_modifier_held() -> bool {
    CGEventSource::flags_state(CGEventSourceStateID::CombinedSessionState)
        .contains(CGEventFlags::MaskCommand)
}

pub fn paste() -> anyhow::Result<()> {
    anyhow::ensure!(
        CGPreflightPostEventAccess() || CGRequestPostEventAccess(),
        "Allow DeepL Basic in macOS Accessibility settings to paste automatically. The translation was copied to the clipboard."
    );
    let down = CGEvent::new_keyboard_event(None, V_KEY, true)
        .ok_or_else(|| anyhow::anyhow!("Could not create the paste key press."))?;
    let up = CGEvent::new_keyboard_event(None, V_KEY, false)
        .ok_or_else(|| anyhow::anyhow!("Could not create the paste key release."))?;
    for event in [&*down, &*up] {
        CGEvent::set_flags(Some(event), CGEventFlags::MaskCommand);
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(event));
    }
    Ok(())
}
