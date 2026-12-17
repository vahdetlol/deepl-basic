use egui::IconData;

const WIDTH: u32 = 38;
const HEIGHT: u32 = 38;
// Raw RGBA pixels from assets/logo.png, shared by the window and tray.
const LOGO_RGBA: &[u8; (WIDTH * HEIGHT * 4) as usize] = include_bytes!("../assets/logo.rgba");

pub fn window_icon() -> IconData {
    IconData {
        width: WIDTH,
        height: HEIGHT,
        rgba: LOGO_RGBA.to_vec(),
    }
}

#[cfg(target_os = "linux")]
pub fn tray_icon() -> ksni::Icon {
    let mut data = LOGO_RGBA.to_vec();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.rotate_right(1);
    }
    ksni::Icon {
        width: WIDTH as i32,
        height: HEIGHT as i32,
        data,
    }
}
