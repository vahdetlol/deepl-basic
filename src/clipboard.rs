use anyhow::{Context, Result, anyhow};
use std::{
    hash::{BuildHasher, RandomState},
    sync::{Arc, LazyLock, Mutex},
    time::{Duration, Instant},
};

#[cfg(target_os = "linux")]
use raw_window_handle::RawDisplayHandle;

const SELF_WRITE_TTL: Duration = Duration::from_secs(3);

struct SelfWriteGuard {
    fingerprint: u64,
    at: Instant,
}

// Clipboard matching keeps a fingerprint so large selections are not held in memory.
pub fn text_fingerprint(text: &str) -> u64 {
    static HASHER: LazyLock<RandomState> = LazyLock::new(RandomState::new);
    HASHER.hash_one(text)
}

#[derive(Default)]
struct PlatformClipboard {
    #[cfg(target_os = "linux")]
    smithay: Option<smithay_clipboard::Clipboard>,
    arboard: Option<arboard::Clipboard>,
}

pub struct ClipboardBridge {
    self_write: Mutex<Option<SelfWriteGuard>>,
    platform: Mutex<PlatformClipboard>,
}

impl ClipboardBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            self_write: Mutex::new(None),
            platform: Mutex::new(PlatformClipboard::default()),
        })
    }

    pub fn mark_self_write(&self, text: &str) {
        if let Ok(mut guard) = self.self_write.lock() {
            *guard = Some(SelfWriteGuard {
                fingerprint: text_fingerprint(text),
                at: Instant::now(),
            });
        }
    }

    pub fn is_recent_self_write(&self, text: &str) -> bool {
        let Ok(mut guard) = self.self_write.lock() else {
            return false;
        };
        if let Some(entry) = guard.as_ref() {
            if entry.at.elapsed() <= SELF_WRITE_TTL {
                return entry.fingerprint == text_fingerprint(text);
            }
            *guard = None;
        }
        false
    }

    pub fn attach_display(&self, display: Option<raw_window_handle::DisplayHandle<'_>>) {
        #[cfg(target_os = "linux")]
        {
            let Some(display) = display else { return };
            if let RawDisplayHandle::Wayland(wl) = display.as_raw()
                && let Ok(mut platform) = self.platform.lock()
                && platform.smithay.is_none()
            {
                let clipboard = unsafe { smithay_clipboard::Clipboard::new(wl.display.as_ptr()) };
                platform.smithay = Some(clipboard);
            }
        }
        #[cfg(not(target_os = "linux"))]
        let _ = display;
    }

    pub fn shutdown(&self) {
        if let Ok(mut platform) = self.platform.lock() {
            #[cfg(target_os = "linux")]
            {
                platform.smithay = None;
            }
            platform.arboard = None;
        }
    }

    pub fn read_background(&self) -> Result<String> {
        #[cfg(target_os = "linux")]
        {
            if is_wayland_session() {
                if let Ok(text) =
                    read_wl_data_control(wl_clipboard_rs::paste::ClipboardType::Regular)
                {
                    return Ok(text);
                }
                if std::env::var_os("DISPLAY").is_some()
                    && let Ok(text) = self.read_arboard()
                {
                    return Ok(text);
                }
                anyhow::bail!(
                    "This Wayland desktop does not expose the background clipboard. Paste into DeepL Basic directly."
                );
            }
            return self.read_arboard();
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.read_arboard()
        }
    }

    pub fn read_foreground(&self) -> Result<String> {
        if let Ok(text) = self.read_background()
            && !text.trim().is_empty()
        {
            return Ok(text);
        }

        #[cfg(target_os = "linux")]
        {
            if let Ok(platform) = self.platform.lock()
                && let Some(smithay) = platform.smithay.as_ref()
            {
                if let Ok(text) = smithay.load()
                    && !text.trim().is_empty()
                {
                    return Ok(text);
                }
                if let Ok(text) = smithay.load_primary()
                    && !text.trim().is_empty()
                {
                    return Ok(text);
                }
            }
            if is_wayland_session()
                && let Ok(text) =
                    read_wl_data_control(wl_clipboard_rs::paste::ClipboardType::Primary)
                && !text.trim().is_empty()
            {
                return Ok(text);
            }
        }

        self.read_arboard()
    }

    pub fn write_persistent(&self, text: &str) -> Result<()> {
        self.mark_self_write(text);

        #[cfg(target_os = "linux")]
        {
            if is_wayland_session() {
                if write_wl_data_control(text).is_ok() {
                    return Ok(());
                }
                if let Ok(platform) = self.platform.lock()
                    && let Some(smithay) = platform.smithay.as_ref()
                {
                    smithay.store(text.to_owned());
                    return Ok(());
                }
            }
        }

        self.write_arboard(text)
    }

    fn read_arboard(&self) -> Result<String> {
        let mut platform = self
            .platform
            .lock()
            .map_err(|_| anyhow!("Clipboard lock poisoned"))?;
        if platform.arboard.is_none() {
            platform.arboard =
                Some(arboard::Clipboard::new().context("Could not connect to system clipboard")?);
        }
        platform
            .arboard
            .as_mut()
            .unwrap()
            .get_text()
            .context("Could not read text from clipboard")
    }

    fn write_arboard(&self, text: &str) -> Result<()> {
        let mut platform = self
            .platform
            .lock()
            .map_err(|_| anyhow!("Clipboard lock poisoned"))?;
        if platform.arboard.is_none() {
            platform.arboard =
                Some(arboard::Clipboard::new().context("Could not connect to system clipboard")?);
        }
        platform
            .arboard
            .as_mut()
            .unwrap()
            .set_text(text.to_owned())
            .context("Could not write text to clipboard")
    }
}

#[cfg(target_os = "linux")]
pub fn is_wayland_session() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

#[cfg(target_os = "linux")]
fn read_wl_data_control(clipboard: wl_clipboard_rs::paste::ClipboardType) -> Result<String> {
    use std::io::Read as _;
    use wl_clipboard_rs::paste::{MimeType, Seat, get_contents};
    let (mut pipe, _) = get_contents(clipboard, Seat::Unspecified, MimeType::Text)?;
    let mut buf = Vec::new();
    pipe.read_to_end(&mut buf)?;
    String::from_utf8(buf).context("Clipboard contents are not valid UTF-8")
}

#[cfg(target_os = "linux")]
fn write_wl_data_control(text: &str) -> Result<()> {
    use wl_clipboard_rs::copy::{ClipboardType, MimeType, Options, ServeRequests, Source};
    let mut opts = Options::new();
    opts.clipboard(ClipboardType::Regular);
    opts.foreground(false);
    opts.serve_requests(ServeRequests::Unlimited);
    opts.copy(
        Source::Bytes(text.as_bytes().to_vec().into_boxed_slice()),
        MimeType::Text,
    )
    .context("Could not write to Wayland data-control clipboard")
}
