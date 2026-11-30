use egui::IconData;
use std::sync::OnceLock;

pub const PNG_BASE64: &str = "iVBORw0KGgoAAAANSUhEUgAAACYAAAAmCAYAAACoPemuAAAAmklEQVR42u2YwQoAIQhE/f+ftsseN8Ic7QUJA12yt0uMmpku/BMmfCIc0FFADwoHVA7oYiGh0nDeJBxQGFB50N+6HEz9MRKw1T5b/MFjYL6Rt7TUYC9/Jkdb2UHbRSR3q8E+sJ171m4X6opQBqbaLzfYK2olBgzVj7WDGbF7Rff8+CkJP1eiJ/FrHlWyZowAfA94UUBcYMFSMQD5hN0/XfExygAAAABJRU5ErkJggg==";

static DECODED_ICON: OnceLock<IconData> = OnceLock::new();

fn decode_base64(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;

    for &b in input.as_bytes() {
        if b.is_ascii_whitespace() || b == b'=' {
            continue;
        }
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("invalid base64 byte in embedded logo"),
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }

    out
}

fn decoded_icon() -> &'static IconData {
    DECODED_ICON.get_or_init(|| {
        let png = decode_base64(PNG_BASE64);
        let rgba = image::load_from_memory_with_format(&png, image::ImageFormat::Png)
            .expect("embedded logo PNG must be valid")
            .into_rgba8();
        IconData {
            width: rgba.width(),
            height: rgba.height(),
            rgba: rgba.into_raw(),
        }
    })
}

pub fn window_icon() -> IconData {
    decoded_icon().clone()
}

#[cfg(target_os = "linux")]
pub fn tray_icon() -> ksni::Icon {
    let icon = decoded_icon();
    let mut data = icon.rgba.clone();
    for pixel in data.chunks_exact_mut(4) {
        pixel.rotate_right(1);
    }
    ksni::Icon {
        width: icon.width as i32,
        height: icon.height as i32,
        data,
    }
}
