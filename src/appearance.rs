use crate::account::config_dir;
use egui::{self, Color32, ThemePreference};
use std::{
    fs,
    io::{self, Write},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Appearance {
    System,
    Paper,
    Ink,
    Sage,
    Ocean,
}

impl Appearance {
    pub const ALL: [Self; 5] = [
        Self::System,
        Self::Paper,
        Self::Ink,
        Self::Sage,
        Self::Ocean,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Paper => "Paper",
            Self::Ink => "Ink",
            Self::Sage => "Sage",
            Self::Ocean => "Ocean",
        }
    }

    pub fn load() -> Self {
        let saved = config_dir().and_then(|dir| fs::read_to_string(dir.join("appearance")).ok());
        Self::ALL
            .into_iter()
            .find(|theme| Some(theme.name()) == saved.as_deref().map(str::trim))
            .unwrap_or(Self::System)
    }

    pub fn save(self) -> io::Result<()> {
        let dir =
            config_dir().ok_or_else(|| io::Error::other("No user configuration directory."))?;
        fs::create_dir_all(&dir)?;
        let mut file = tempfile::NamedTempFile::new_in(&dir)?;
        file.write_all(self.name().as_bytes())?;
        file.persist(dir.join("appearance"))?;
        Ok(())
    }

    pub fn apply(self, ctx: &egui::Context) {
        let preference = match self {
            Self::System => ThemePreference::System,
            Self::Paper | Self::Sage => ThemePreference::Light,
            Self::Ink | Self::Ocean => ThemePreference::Dark,
        };
        ctx.set_theme(preference);
        ctx.all_styles_mut(|style| {
            let v = &mut style.visuals;
            let (base, field, accent) = match (self, v.dark_mode) {
                (Self::Sage, false) => ([223, 234, 218], [239, 245, 236], [49, 92, 56]),
                (Self::Ocean, true) => ([22, 42, 57], [30, 54, 72], [147, 211, 237]),
                (_, true) => ([30, 32, 34], [39, 42, 45], [183, 207, 197]),
                (_, false) => ([248, 247, 242], [255, 254, 250], [44, 86, 71]),
            };
            let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
            v.panel_fill = rgb(base);
            v.window_fill = rgb(field);
            v.extreme_bg_color = rgb(field);
            v.text_edit_bg_color = Some(rgb(field));
            v.hyperlink_color = rgb(accent);
            v.text_options.subpixel_binning = false;
            v.text_cursor.blink = false;
            v.selection.stroke.color = rgb(accent);
            v.selection.bg_fill = rgb(base).lerp_to_gamma(rgb(accent), 0.33);
            style.animation_time = 0.0;
            style.spacing.item_spacing = egui::vec2(10.0, 6.0);
            style.spacing.button_padding = egui::vec2(8.0, 4.0);
            style.spacing.interact_size.y = 30.0;
            style
                .text_styles
                .insert(egui::TextStyle::Heading, egui::FontId::proportional(26.0));
            style
                .text_styles
                .insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        });
    }
}
