use crate::{account::config_dir, deepl};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TransferMode {
    #[default]
    Popup,
    DirectReplace,
    Disabled,
}

impl TransferMode {
    pub const ALL: [Self; 3] = [Self::Popup, Self::DirectReplace, Self::Disabled];

    pub fn id(self) -> &'static str {
        match self {
            Self::Popup => "popup",
            Self::DirectReplace => "direct",
            Self::Disabled => "disabled",
        }
    }

    fn from_id(value: &str) -> Self {
        match value.trim() {
            "direct" => Self::DirectReplace,
            "disabled" => Self::Disabled,
            _ => Self::Popup,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CloseAction {
    #[default]
    Ask,
    Background,
    Quit,
}

impl CloseAction {
    pub const CHOICES: [Self; 2] = [Self::Background, Self::Quit];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ask => "Choose on first close",
            Self::Background => "Keep running in background",
            Self::Quit => "Quit DeepL Basic",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::Background => "background",
            Self::Quit => "quit",
        }
    }

    pub fn save(self) -> io::Result<()> {
        write_atomic("close_action", self.id().as_bytes())
    }
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub target: usize,
    pub close_action: CloseAction,
    pub ui_lang: String,
    pub transfer_mode: TransferMode,
    pub remote_desktop_token: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            target: 0,
            close_action: CloseAction::Ask,
            ui_lang: "EN".to_owned(),
            transfer_mode: TransferMode::Popup,
            remote_desktop_token: None,
        }
    }
}

impl AppConfig {
    pub fn load() -> Self {
        let mut config = Self::default();
        if let Some(code) = read_trimmed("target_lang")
            && let Some(index) = deepl::TARGET_LANGUAGES
                .iter()
                .position(|lang| lang.code.eq_ignore_ascii_case(&code))
        {
            config.target = index;
        }
        if let Some(code) = read_trimmed("ui_lang")
            && !code.is_empty()
        {
            config.ui_lang = code;
        }
        if let Some(mode) = read_trimmed("transfer_mode") {
            config.transfer_mode = TransferMode::from_id(&mode);
        }
        if let Some(action) = read_trimmed("close_action") {
            config.close_action = CloseAction::CHOICES
                .into_iter()
                .find(|choice| choice.id() == action)
                .unwrap_or_default();
        }
        config.remote_desktop_token =
            read_trimmed("remote_desktop_token").filter(|s| !s.is_empty());
        config
    }

    pub fn save_target(&self) -> io::Result<()> {
        let code = deepl::TARGET_LANGUAGES[self.target].code;
        write_atomic("target_lang", code.as_bytes())
    }

    pub fn save_ui_lang(&self) -> io::Result<()> {
        write_atomic("ui_lang", self.ui_lang.as_bytes())
    }

    pub fn save_transfer_mode(&self) -> io::Result<()> {
        write_atomic("transfer_mode", self.transfer_mode.id().as_bytes())
    }

    pub fn save_remote_desktop_token(token: &str) -> io::Result<()> {
        write_atomic("remote_desktop_token", token.as_bytes())
    }
}

fn read_trimmed(name: &str) -> Option<String> {
    let dir = config_dir()?;
    let raw = fs::read_to_string(dir.join(name)).ok()?;
    Some(raw.trim().to_owned())
}

fn write_atomic(name: &str, bytes: &[u8]) -> io::Result<()> {
    let dir = config_dir().ok_or_else(|| io::Error::other("No user configuration directory."))?;
    write_file_atomic(&dir.join(name), bytes)
}

pub(crate) fn write_file_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("No parent directory."))?;
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.persist(path)?;
    Ok(())
}
