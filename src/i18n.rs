use crate::{account::config_dir, appearance::Appearance, config::TransferMode, deepl};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    future::Future,
    io::Write as _,
    pin::Pin,
};

const CORE_COUNT: usize = 46;

#[derive(Clone, Debug)]
pub struct UiStrings {
    pub settings: String,
    pub appearance: String,
    pub language: String,
    pub english: String,
    pub ctrl_cc_menu: String,
    pub mode_popup: String,
    pub mode_direct: String,
    pub mode_off: String,
    pub sign_out: String,
    pub quit: String,
    pub connect_heading: String,
    pub connect_subtitle: String,
    pub connecting: String,
    pub cancel: String,
    pub remember_me: String,
    pub sign_in: String,
    pub restore_session: String,
    pub forget_session: String,
    pub auto_detect: String,
    pub detected: String,
    pub clear: String,
    pub paste: String,
    pub paste_tooltip: String,
    pub source_hint: String,
    pub source_hint_transfer: String,
    pub target_tooltip: String,
    pub copy: String,
    pub copied: String,
    pub transfer: String,
    pub transferring: String,
    pub transfer_tooltip: String,
    pub translating: String,
    pub translation: String,
    pub retry: String,
    pub sign_in_again: String,
    pub translating_ui: String,
    pub sign_in_required_for_lang: String,
    pub empty_clipboard: String,
    pub tray_open: String,
    pub tray_capture: String,
    pub tray_quit: String,
    pub theme_system: String,
    pub theme_paper: String,
    pub theme_ink: String,
    pub theme_sage: String,
    pub theme_ocean: String,
    pub target_languages: Vec<String>,
}

impl Default for UiStrings {
    fn default() -> Self {
        Self::english()
    }
}

impl UiStrings {
    pub fn english() -> Self {
        Self {
            settings: "Settings".into(),
            appearance: "Appearance".into(),
            language: "Language".into(),
            english: "English".into(),
            ctrl_cc_menu: "Ctrl+C+C".into(),
            mode_popup: "Open window".into(),
            mode_direct: "Replace directly in background".into(),
            mode_off: "Off".into(),
            sign_out: "Sign out of this device".into(),
            quit: "Quit DeepL Basic".into(),
            connect_heading: "Connect your DeepL account".into(),
            connect_subtitle: "Sign in through your browser to translate here.".into(),
            connecting: "Connecting to DeepL…".into(),
            cancel: "Cancel".into(),
            remember_me: "Remember me on this device".into(),
            sign_in: "Sign in with DeepL".into(),
            restore_session: "Restore session".into(),
            forget_session: "Forget session".into(),
            auto_detect: "Auto-detect".into(),
            detected: "Detected".into(),
            clear: "Clear".into(),
            paste: "Paste".into(),
            paste_tooltip: "Read text from clipboard or selection and translate".into(),
            source_hint: "Type or paste text…".into(),
            source_hint_transfer: "Type or paste text… (Enter: Transfer, Shift+Enter: New line)"
                .into(),
            target_tooltip: "Translation language".into(),
            copy: "Copy".into(),
            copied: "Copied".into(),
            transfer: "Transfer".into(),
            transferring: "Transferring…".into(),
            transfer_tooltip:
                "Copy translation, hide to background, and replace selected text (Enter)".into(),
            translating: "Translating…".into(),
            translation: "Translation".into(),
            retry: "Retry".into(),
            sign_in_again: "Please sign in to DeepL again.".into(),
            translating_ui: "Translating interface…".into(),
            sign_in_required_for_lang:
                "Sign in with DeepL first to translate the interface.".into(),
            empty_clipboard: "No text found in clipboard.".into(),
            tray_open: "Open DeepL Basic".into(),
            tray_capture: "Translate clipboard".into(),
            tray_quit: "Quit".into(),
            theme_system: "System".into(),
            theme_paper: "Paper".into(),
            theme_ink: "Ink".into(),
            theme_sage: "Sage".into(),
            theme_ocean: "Ocean".into(),
            target_languages: deepl::TARGET_LANGUAGES
                .iter()
                .map(|lang| lang.name.to_owned())
                .collect(),
        }
    }

    pub fn theme_name(&self, theme: Appearance) -> &str {
        match theme {
            Appearance::System => &self.theme_system,
            Appearance::Paper => &self.theme_paper,
            Appearance::Ink => &self.theme_ink,
            Appearance::Sage => &self.theme_sage,
            Appearance::Ocean => &self.theme_ocean,
        }
    }

    pub fn transfer_mode_name(&self, mode: TransferMode) -> &str {
        match mode {
            TransferMode::Popup => &self.mode_popup,
            TransferMode::DirectReplace => &self.mode_direct,
            TransferMode::Disabled => &self.mode_off,
        }
    }

    pub fn target_language_name(&self, index: usize) -> &str {
        self.target_languages
            .get(index)
            .map(String::as_str)
            .unwrap_or_else(|| deepl::TARGET_LANGUAGES[index].name)
    }

    fn as_vec(&self) -> Vec<&str> {
        let mut out = vec![
            self.settings.as_str(),
            self.appearance.as_str(),
            self.language.as_str(),
            self.english.as_str(),
            self.ctrl_cc_menu.as_str(),
            self.mode_popup.as_str(),
            self.mode_direct.as_str(),
            self.mode_off.as_str(),
            self.sign_out.as_str(),
            self.quit.as_str(),
            self.connect_heading.as_str(),
            self.connect_subtitle.as_str(),
            self.connecting.as_str(),
            self.cancel.as_str(),
            self.remember_me.as_str(),
            self.sign_in.as_str(),
            self.restore_session.as_str(),
            self.forget_session.as_str(),
            self.auto_detect.as_str(),
            self.detected.as_str(),
            self.clear.as_str(),
            self.paste.as_str(),
            self.paste_tooltip.as_str(),
            self.source_hint.as_str(),
            self.source_hint_transfer.as_str(),
            self.target_tooltip.as_str(),
            self.copy.as_str(),
            self.copied.as_str(),
            self.transfer.as_str(),
            self.transferring.as_str(),
            self.transfer_tooltip.as_str(),
            self.translating.as_str(),
            self.translation.as_str(),
            self.retry.as_str(),
            self.sign_in_again.as_str(),
            self.translating_ui.as_str(),
            self.sign_in_required_for_lang.as_str(),
            self.empty_clipboard.as_str(),
            self.tray_open.as_str(),
            self.tray_capture.as_str(),
            self.tray_quit.as_str(),
            self.theme_system.as_str(),
            self.theme_paper.as_str(),
            self.theme_ink.as_str(),
            self.theme_sage.as_str(),
            self.theme_ocean.as_str(),
        ];
        debug_assert_eq!(out.len(), CORE_COUNT);
        out.extend(self.target_languages.iter().map(String::as_str));
        out
    }

    fn from_vec(mut values: Vec<String>) -> Result<Self> {
        let expected = CORE_COUNT + deepl::TARGET_LANGUAGES.len();
        ensure!(
            values.len() == expected,
            "Unexpected translated string count ({} != {expected})",
            values.len()
        );
        let target_languages = values.split_off(CORE_COUNT);
        let mut it = values.into_iter();
        let mut next = || it.next().unwrap();
        Ok(Self {
            settings: next(),
            appearance: next(),
            language: next(),
            english: next(),
            ctrl_cc_menu: next(),
            mode_popup: next(),
            mode_direct: next(),
            mode_off: next(),
            sign_out: next(),
            quit: next(),
            connect_heading: next(),
            connect_subtitle: next(),
            connecting: next(),
            cancel: next(),
            remember_me: next(),
            sign_in: next(),
            restore_session: next(),
            forget_session: next(),
            auto_detect: next(),
            detected: next(),
            clear: next(),
            paste: next(),
            paste_tooltip: next(),
            source_hint: next(),
            source_hint_transfer: next(),
            target_tooltip: next(),
            copy: next(),
            copied: next(),
            transfer: next(),
            transferring: next(),
            transfer_tooltip: next(),
            translating: next(),
            translation: next(),
            retry: next(),
            sign_in_again: next(),
            translating_ui: next(),
            sign_in_required_for_lang: next(),
            empty_clipboard: next(),
            tray_open: next(),
            tray_capture: next(),
            tray_quit: next(),
            theme_system: next(),
            theme_paper: next(),
            theme_ink: next(),
            theme_sage: next(),
            theme_ocean: next(),
            target_languages,
        })
    }

    fn source_signature() -> u64 {
        let base = Self::english();
        let mut hash: u64 = 0xcbf29ce484222325;
        for item in base.as_vec() {
            for b in item.as_bytes() {
                hash ^= u64::from(*b);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            hash ^= 0xff;
            hash = hash.wrapping_mul(0x100000001b3);
        }
        hash
    }
}

pub async fn translate_ui(translator: &deepl::Translator, target_code: &str) -> Result<UiStrings> {
    let base = UiStrings::english();
    let all = base.as_vec();
    let mut core = translate_slice(translator, &all[..CORE_COUNT], target_code).await?;
    let langs = translate_slice(translator, &all[CORE_COUNT..], target_code).await?;
    core.extend(langs);
    UiStrings::from_vec(core)
}

pub fn load_cached_ui(code: &str) -> Option<UiStrings> {
    if code.eq_ignore_ascii_case("EN") {
        return Some(UiStrings::english());
    }
    let path = config_dir()?.join("ui_lang_cache.json");
    let raw = fs::read_to_string(path).ok()?;
    let json: Value = serde_json::from_str(&raw).ok()?;
    if json.get("code")?.as_str()? != code {
        return None;
    }
    if json.get("sig")?.as_u64()? != UiStrings::source_signature() {
        return None;
    }
    let items: Vec<String> = json
        .get("strings")?
        .as_array()?
        .iter()
        .map(|v| v.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    UiStrings::from_vec(items).ok()
}

pub fn save_cached_ui(code: &str, strings: &UiStrings) -> std::io::Result<()> {
    let dir = config_dir().ok_or_else(|| std::io::Error::other("No configuration directory."))?;
    fs::create_dir_all(&dir)?;
    let payload = json!({
        "code": code,
        "sig": UiStrings::source_signature(),
        "strings": strings.as_vec(),
    });
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    serde_json::to_writer(&mut tmp, &payload)
        .map_err(|err| std::io::Error::other(err.to_string()))?;
    tmp.flush()?;
    tmp.persist(dir.join("ui_lang_cache.json"))?;
    Ok(())
}

fn translate_slice<'a>(
    translator: &'a deepl::Translator,
    items: &'a [&'a str],
    target: &'a str,
) -> Pin<Box<dyn Future<Output = Result<Vec<String>>> + Send + 'a>> {
    Box::pin(async move {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        if items.len() == 1 {
            let res = translator.translate(items[0], target).await?;
            return Ok(vec![res.text.replace('\n', " ").trim().to_owned()]);
        }
        let joined = items.join("\n");
        let res = translator.translate(&joined, target).await?;
        let lines: Vec<String> = res
            .text
            .lines()
            .map(|line| line.trim().to_owned())
            .collect();
        if lines.len() == items.len() && lines.iter().all(|line| !line.is_empty()) {
            return Ok(lines);
        }
        let mid = items.len() / 2;
        let mut left = translate_slice(translator, &items[..mid], target)
            .await
            .context("Failed while translating interface batch")?;
        let right = translate_slice(translator, &items[mid..], target)
            .await
            .context("Failed while translating interface batch")?;
        left.extend(right);
        Ok(left)
    })
}
