use eframe::egui::{self, FontData, FontDefinitions, FontFamily};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

struct FallbackFont {
    name: String,
    data: &'static [u8],
    index: u32,
}

static LOADED_FALLBACKS: OnceLock<Vec<FallbackFont>> = OnceLock::new();

/// Installs default egui fonts together with system Unicode, CJK, and RTL fallback fonts.
pub fn install(ctx: &egui::Context) {
    let fallbacks = LOADED_FALLBACKS.get_or_init(load_system_fallbacks);
    if fallbacks.is_empty() {
        return;
    }

    let mut defs = FontDefinitions::default();
    let mut names = Vec::with_capacity(fallbacks.len());
    for font in fallbacks {
        let mut data = FontData::from_static(font.data);
        data.index = font.index;
        defs.font_data.insert(font.name.clone(), data.into());
        names.push(font.name.clone());
    }

    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        if let Some(list) = defs.families.get_mut(&family) {
            let insert_at = usize::from(!list.is_empty());
            list.splice(insert_at..insert_at, names.iter().cloned());
        }
    }

    ctx.set_fonts(defs);
}

fn load_system_fallbacks() -> Vec<FallbackFont> {
    let mut loader = FontLoader::default();

    #[cfg(target_os = "linux")]
    {
        let sans_ok = loader.try_any(&[
            ("/usr/share/fonts/noto/NotoSans-Regular.ttf", 0),
            ("/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf", 0),
            ("/usr/share/fonts/TTF/DejaVuSans.ttf", 0),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 0),
            ("/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf", 0),
            ("/usr/share/fonts/liberation/LiberationSans-Regular.ttf", 0),
        ]);
        if !sans_ok {
            loader.try_fc_match("sans-serif");
        }

        // Index 2 in NotoSansCJK-Regular.ttc is Simplified Chinese (also covers TC, JP, KR).
        let cjk_ok = loader.try_any(&[
            ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 2),
            ("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc", 0),
            ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 2),
            ("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc", 0),
            ("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 2),
            ("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc", 0),
            ("/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc", 0),
            ("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc", 0),
        ]);
        if !cjk_ok {
            loader.try_fc_match(":lang=zh-cn");
            loader.try_fc_match(":lang=ja");
            loader.try_fc_match(":lang=ko");
        }

        let arabic_ok = loader.try_any(&[
            ("/usr/share/fonts/noto/NotoSansArabic-Regular.ttf", 0),
            ("/usr/share/fonts/noto/NotoNaskhArabic-Regular.ttf", 0),
            ("/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf", 0),
        ]);
        if !arabic_ok {
            loader.try_fc_match(":lang=ar");
        }

        for path in [
            "/usr/share/fonts/noto/NotoSansHebrew-Regular.ttf",
            "/usr/share/fonts/noto/NotoSansThai-Regular.ttf",
            "/usr/share/fonts/noto/NotoSansDevanagari-Regular.ttf",
            "/usr/share/fonts/noto/NotoSansSymbols-Regular.ttf",
            "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf",
        ] {
            loader.try_load(Path::new(path), 0);
        }
    }

    #[cfg(target_os = "windows")]
    {
        if let Some(root) = std::env::var_os("WINDIR").map(PathBuf::from) {
            let fonts = root.join("Fonts");
            for (file, index) in [
                ("segoeui.ttf", 0),
                ("msyh.ttc", 0),
                ("YuGothR.ttc", 0),
                ("malgun.ttf", 0),
                ("seguisym.ttf", 0),
            ] {
                loader.try_load(&fonts.join(file), index);
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        for (path, index) in [
            ("/System/Library/Fonts/PingFang.ttc", 0),
            ("/System/Library/Fonts/Hiragino Sans GB.ttc", 0),
            ("/System/Library/Fonts/Supplemental/AppleGothic.ttf", 0),
            ("/System/Library/Fonts/GeezaPro.ttc", 0),
            ("/System/Library/Fonts/Supplemental/Arial Unicode.ttf", 0),
        ] {
            loader.try_load(Path::new(path), index);
        }
    }

    loader.loaded
}

#[derive(Default)]
struct FontLoader {
    seen_faces: HashSet<(PathBuf, u32)>,
    loaded: Vec<FallbackFont>,
}

impl FontLoader {
    fn try_any(&mut self, candidates: &[(&str, u32)]) -> bool {
        for (path, index) in candidates {
            if self.try_load(Path::new(path), *index) {
                return true;
            }
        }
        false
    }

    #[cfg(target_os = "linux")]
    fn try_fc_match(&mut self, pattern: &str) -> bool {
        let Ok(out) = std::process::Command::new("fc-match")
            .args(["-f", "%{file}\n%{index}\n", pattern])
            .output()
        else {
            return false;
        };
        if !out.status.success() {
            return false;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut lines = text.lines();
        let Some(file) = lines.next().filter(|s| !s.is_empty()) else {
            return false;
        };
        let index = lines
            .next()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0);
        self.try_load(Path::new(file), index)
    }

    fn try_load(&mut self, path: &Path, index: u32) -> bool {
        if !path.is_file() {
            return false;
        }
        let key = (path.to_path_buf(), index);
        if self.seen_faces.contains(&key) {
            return true;
        }
        let Ok(bytes) = fs::read(path) else {
            return false;
        };
        if skrifa::FontRef::from_index(&bytes, index).is_err() {
            return false;
        }
        self.seen_faces.insert(key);
        let leaked: &'static [u8] = Box::leak(bytes.into_boxed_slice());
        let name = format!("sys-fallback-{}-{index}", self.loaded.len());
        self.loaded.push(FallbackFont {
            name,
            data: leaked,
            index,
        });
        true
    }
}
