use crate::{account::config_dir, deepl};
use std::{
    fs,
    io::{self, Write},
};

/// Persistent user preferences for target language, UI language, and portal restore token.
#[derive(Clone, Debug)]
pub struct AppConfig {
    pub target: usize,
    pub ui_lang: String,
    pub remote_desktop_token: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            target: 0,
            ui_lang: "EN".to_owned(),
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
        config.remote_desktop_token = read_trimmed("remote_desktop_token").filter(|s| !s.is_empty());
        config
    }

    pub fn save_target(&self) -> io::Result<()> {
        let code = deepl::TARGET_LANGUAGES[self.target].code;
        write_atomic("target_lang", code.as_bytes())
    }

    pub fn save_ui_lang(&self) -> io::Result<()> {
        write_atomic("ui_lang", self.ui_lang.as_bytes())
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
    fs::create_dir_all(&dir)?;
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(bytes)?;
    file.persist(dir.join(name))?;
    Ok(())
}
