use egui::IconData;
use std::sync::OnceLock;

const LOGO_PNG: &[u8] = include_bytes!("../assets/logo.png");
static DECODED_ICON: OnceLock<IconData> = OnceLock::new();

fn decoded_icon() -> &'static IconData {
    DECODED_ICON.get_or_init(|| {
        let rgba = image::load_from_memory_with_format(LOGO_PNG, image::ImageFormat::Png)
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
