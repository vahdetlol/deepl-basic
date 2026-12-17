#[cfg(not(target_os = "linux"))]
use crate::window::AppEvent;
use crate::{
    account,
    appearance::Appearance,
    clipboard::ClipboardBridge,
    config::{AppConfig, CloseAction, TransferMode},
    deepl,
    hotkey::HotkeyHandle,
    i18n::{self, UiStrings},
    ipc::{Instance, InstanceCommand},
    paste::PasteInjector,
    tray::TrayAction,
};
#[cfg(target_os = "linux")]
use std::sync::Condvar;
#[cfg(not(target_os = "linux"))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::runtime::Runtime;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PendingKind {
    Connecting,
    Translating,
}

pub struct AppSnapshot {
    pub connected: bool,
    pub remember: bool,
    pub has_session_file: bool,
    pub has_saved_session: bool,
    pub appearance: Appearance,
    pub config: AppConfig,
    pub ui: Arc<UiStrings>,
    pub ui_translating: Option<String>,
    pub source: Arc<String>,
    pub source_rev: u64,
    pub result: Option<Arc<deepl::TranslationResult>>,
    pub pending: Option<PendingKind>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub copied: bool,
    pub can_transfer: bool,
    pub transfer_waiting: bool,
    pub focus_source: bool,
}

#[cfg(target_os = "linux")]
struct WakeState {
    show_window: bool,
    quit: bool,
}

#[cfg(target_os = "linux")]
struct WakeSignal {
    state: Mutex<WakeState>,
    cv: Condvar,
}

#[cfg(target_os = "linux")]
impl WakeSignal {
    fn new() -> Self {
        Self {
            state: Mutex::new(WakeState {
                show_window: false,
                quit: false,
            }),
            cv: Condvar::new(),
        }
    }

    fn signal_show(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.show_window = true;
            self.cv.notify_all();
        }
    }

    fn signal_quit(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.quit = true;
            self.cv.notify_all();
        }
    }

    fn clear_show(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.show_window = false;
        }
    }

    fn should_quit(&self) -> bool {
        self.state.lock().map(|g| g.quit).unwrap_or(true)
    }

    fn wait(&self) -> bool {
        let Ok(mut guard) = self.state.lock() else {
            return false;
        };
        while !guard.quit && !guard.show_window {
            guard = match self.cv.wait(guard) {
                Ok(g) => g,
                Err(_) => return false,
            };
        }
        if guard.quit {
            return false;
        }
        guard.show_window = false;
        true
    }
}

struct AppState {
    translator: Option<Arc<deepl::Translator>>,
    session_file: Option<account::SessionFile>,
    appearance: Appearance,
    config: AppConfig,
    ui: Arc<UiStrings>,
    ui_translating: Option<String>,
    ui_lang_request_id: u64,
    remember: bool,
    source: Arc<String>,
    source_rev: u64,
    result: Option<Arc<deepl::TranslationResult>>,
    pending_id: u64,
    pending_kind: Option<PendingKind>,
    translate_at: Option<Instant>,
    can_transfer: bool,
    transfer_when_ready: bool,
    pending_clipboard_pull: Option<Instant>,
    focus_source: bool,
    bring_to_front: bool,
    window_focused: bool,
    pending_paste: bool,
    error: Option<String>,
    notice: Option<(String, Instant)>,
    copied: bool,
    egui_ctx: Option<egui::Context>,
}

pub struct AppController {
    runtime: Runtime,
    state: Mutex<AppState>,
    clipboard: Arc<ClipboardBridge>,
    paste: Arc<PasteInjector>,
    #[cfg(target_os = "linux")]
    wake: WakeSignal,
    #[cfg(not(target_os = "linux"))]
    proxy: winit::event_loop::EventLoopProxy<AppEvent>,
    #[cfg(not(target_os = "linux"))]
    quitting: AtomicBool,
    hotkey: Mutex<Option<Arc<HotkeyHandle>>>,
    #[cfg(target_os = "linux")]
    tray: Mutex<Option<crate::tray::TrayController>>,
}

// Translation and clipboard ownership changes can both outlive the request.
async fn paste_translation(
    clipboard: &ClipboardBridge,
    source: &str,
    translation: &str,
    is_current: impl Fn() -> bool,
    paste: impl AsyncFnOnce() -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let still_current = |expected: &str| -> anyhow::Result<bool> {
        // Reading can block while the clipboard owner supplies the text.
        Ok(is_current() && clipboard.read_background()? == expected && is_current())
    };
    if !still_current(source)? {
        return Ok(());
    }
    clipboard.write_persistent(translation)?;
    tokio::time::sleep(Duration::from_millis(35)).await;
    if still_current(translation)? {
        paste().await?;
    }
    Ok(())
}

impl AppController {
    pub fn new(
        #[cfg(not(target_os = "linux"))] proxy: winit::event_loop::EventLoopProxy<AppEvent>,
        instance: &mut Instance,
    ) -> anyhow::Result<Arc<Self>> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;

        let appearance = Appearance::load();
        let mut config = AppConfig::load();
        let ui = if let Some(cached) = i18n::load_cached_ui(&config.ui_lang) {
            cached
        } else {
            config.ui_lang = "EN".to_owned();
            UiStrings::english()
        };
        let ui = Arc::new(ui);
        let session_file = account::SessionFile::location();
        let remember = session_file.is_some();

        let controller = Arc::new(Self {
            runtime,
            state: Mutex::new(AppState {
                translator: None,
                session_file,
                appearance,
                config,
                ui: ui.clone(),
                ui_translating: None,
                ui_lang_request_id: 0,
                remember,
                source: Arc::default(),
                source_rev: 0,
                result: None,
                pending_id: 0,
                pending_kind: None,
                translate_at: None,
                can_transfer: false,
                transfer_when_ready: false,
                pending_clipboard_pull: None,
                focus_source: true,
                bring_to_front: false,
                window_focused: false,
                pending_paste: false,
                error: None,
                notice: None,
                copied: false,
                egui_ctx: None,
            }),
            clipboard: ClipboardBridge::new(),
            paste: PasteInjector::new(),
            #[cfg(target_os = "linux")]
            wake: WakeSignal::new(),
            #[cfg(not(target_os = "linux"))]
            proxy,
            #[cfg(not(target_os = "linux"))]
            quitting: AtomicBool::new(false),
            hotkey: Mutex::new(None),
            #[cfg(target_os = "linux")]
            tray: Mutex::new(None),
        });

        let saved = controller.saved_session();
        if let Some(file) = saved {
            controller.restore_session(file);
        }

        let ctrl = Arc::downgrade(&controller);
        instance.listen(controller.runtime.handle(), move |cmd| {
            if let Some(ctrl) = ctrl.upgrade() {
                match cmd {
                    InstanceCommand::Show => ctrl.show_window(),
                    InstanceCommand::Translate => ctrl.trigger_explicit_capture(),
                    InstanceCommand::Background => {}
                }
            }
        })?;

        #[cfg(target_os = "linux")]
        {
            let ctrl = Arc::downgrade(&controller);
            let tray = crate::tray::TrayController::spawn(
                controller.runtime.handle(),
                ui.tray_open.clone(),
                ui.tray_capture.clone(),
                ui.tray_quit.clone(),
                Arc::new(move |action| {
                    if let Some(ctrl) = ctrl.upgrade() {
                        ctrl.handle_tray_action(action);
                    }
                }),
            );
            *controller.tray.lock().unwrap() = Some(tray);
        }

        let ctrl = Arc::downgrade(&controller);
        let hotkey = HotkeyHandle::spawn(
            controller.runtime.handle(),
            Arc::clone(&controller.clipboard),
            Arc::new(move |text| {
                if let Some(ctrl) = ctrl.upgrade() {
                    ctrl.handle_double_copy(text);
                }
            }),
        );
        *controller.hotkey.lock().unwrap() = Some(hotkey);

        Ok(controller)
    }

    pub fn shutdown(&self) {
        self.clipboard.shutdown();
    }

    pub fn should_quit(&self) -> bool {
        #[cfg(target_os = "linux")]
        return self.wake.should_quit();
        #[cfg(not(target_os = "linux"))]
        self.quitting.load(Ordering::Relaxed)
    }

    pub fn is_closing_for_transfer(&self) -> bool {
        self.state.lock().unwrap().pending_paste
    }

    #[cfg(target_os = "linux")]
    pub fn wait_for_wakeup(&self) -> bool {
        self.wake.wait()
    }

    #[cfg(not(target_os = "linux"))]
    pub fn window_requested(&self) -> bool {
        self.state.lock().unwrap().bring_to_front
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    pub fn hotkey(&self) -> Arc<HotkeyHandle> {
        Arc::clone(self.hotkey.lock().unwrap().as_ref().unwrap())
    }

    pub fn on_window_opened(
        &self,
        ctx: &egui::Context,
        display: Option<raw_window_handle::DisplayHandle<'_>>,
    ) {
        self.clipboard.attach_display(display);
        let mut st = self.state.lock().unwrap();
        st.appearance.apply(ctx);
        st.egui_ctx = Some(ctx.clone());
    }

    pub fn on_window_closed(&self) {
        let mut st = self.state.lock().unwrap();
        st.egui_ctx = None;
        st.window_focused = false;
        st.can_transfer = false;
    }

    pub fn set_window_focused(&self, focused: bool) {
        if let Ok(mut st) = self.state.lock() {
            st.window_focused = focused;
        }
    }

    pub fn run_pending_paste_if_any(&self) {
        let do_paste = {
            let mut st = self.state.lock().unwrap();
            std::mem::take(&mut st.pending_paste)
        };
        if !do_paste {
            return;
        }
        let result = self.runtime.block_on(async {
            tokio::time::sleep(Duration::from_millis(130)).await;
            self.paste.paste_into_active_window().await
        });
        if let Err(err) = result {
            let mut st = self.state.lock().unwrap();
            st.notice = Some((format!("{err:#}"), Instant::now()));
        }
    }

    pub fn show_window(&self) {
        {
            let mut st = self.state.lock().unwrap();
            st.bring_to_front = true;
            st.focus_source = true;
            self.wake_window();
            if let Some(ctx) = &st.egui_ctx {
                ctx.request_repaint();
            }
        }
    }

    fn wake_window(&self) {
        #[cfg(target_os = "linux")]
        self.wake.signal_show();
        #[cfg(not(target_os = "linux"))]
        let _ = self.proxy.send_event(AppEvent::Wake);
    }

    pub fn quit(&self) {
        #[cfg(target_os = "linux")]
        {
            self.wake.signal_quit();
            if let Some(ctx) = &self.state.lock().unwrap().egui_ctx {
                ctx.request_repaint();
            }
        }
        #[cfg(not(target_os = "linux"))]
        {
            self.quitting.store(true, Ordering::Relaxed);
            let _ = self.proxy.send_event(AppEvent::Wake);
        }
    }

    pub fn trigger_explicit_capture(self: &Arc<Self>) {
        let text = self.clipboard.read_background().ok();
        self.dispatch_capture(text, false);
    }

    fn handle_double_copy(self: &Arc<Self>, pre_read_text: Option<String>) {
        if self
            .state
            .lock()
            .map(|st| st.window_focused)
            .unwrap_or(false)
        {
            return;
        }
        self.dispatch_capture(pre_read_text, true);
    }

    fn dispatch_capture(self: &Arc<Self>, pre_read_text: Option<String>, from_double_copy: bool) {
        let (mode, translator, target_idx) = {
            let st = self.state.lock().unwrap();
            (
                st.config.transfer_mode,
                st.translator.clone(),
                st.config.target,
            )
        };

        let effective_mode = match mode {
            TransferMode::Disabled if !from_double_copy => TransferMode::Popup,
            TransferMode::Disabled => return,
            other => other,
        };

        let captured = pre_read_text.filter(|t| !t.trim().is_empty()).or_else(|| {
            self.clipboard
                .read_background()
                .ok()
                .filter(|t| !t.trim().is_empty())
        });

        let captured = match (effective_mode, translator, captured) {
            (TransferMode::DirectReplace, Some(translator), Some(text)) => {
                self.run_direct_background_replace(translator, Arc::new(text), target_idx);
                return;
            }
            (_, _, captured) => captured,
        };

        let ctx = {
            let mut st = self.state.lock().unwrap();
            st.can_transfer = from_double_copy;
            if let Some(text) = captured {
                st.source = Arc::new(text);
                st.source_rev += 1;
                st.pending_clipboard_pull = None;
                st.focus_source = true;
                st.bring_to_front = true;
                self.schedule_translation_locked(&mut st, Duration::ZERO);
            } else {
                st.pending_clipboard_pull = Some(Instant::now() + Duration::from_millis(900));
                st.focus_source = true;
                st.bring_to_front = true;
            }
            self.wake_window();
            st.egui_ctx.clone()
        };

        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }

    fn run_direct_background_replace(
        self: &Arc<Self>,
        translator: Arc<deepl::Translator>,
        source: Arc<String>,
        target_idx: usize,
    ) {
        let target_code = deepl::TARGET_LANGUAGES[target_idx].code;
        let id = {
            let mut st = self.state.lock().unwrap();
            st.source = source.clone();
            st.source_rev += 1;
            st.can_transfer = false;
            st.result = None;
            st.error = None;
            st.copied = false;
            st.translate_at = None;
            st.transfer_when_ready = false;
            st.pending_id += 1;
            st.pending_kind = Some(PendingKind::Translating);
            st.pending_clipboard_pull = None;
            st.pending_id
        };

        let ctrl = Arc::clone(self);
        self.runtime.spawn(async move {
            let outcome = account::timed(
                Duration::from_secs(90),
                translator.translate(&source, target_code),
            )
            .await;

            match outcome {
                Ok(res) => {
                    let hotkey = ctrl.hotkey.lock().unwrap().clone();
                    if let Some(hotkey) = hotkey {
                        hotkey
                            .wait_copy_modifier_released(Duration::from_millis(450))
                            .await;
                    }
                    let paste_res = paste_translation(
                        &ctrl.clipboard,
                        &source,
                        &res.text,
                        || {
                            let st = ctrl.state.lock().unwrap();
                            st.pending_id == id
                                && st.config.transfer_mode == TransferMode::DirectReplace
                        },
                        || ctrl.paste.paste_into_active_window(),
                    )
                    .await;

                    let mut st = ctrl.state.lock().unwrap();
                    if st.pending_id == id {
                        st.pending_kind = None;
                        st.result = Some(Arc::new(res));
                        if let Err(err) = paste_res {
                            st.notice = Some((format!("{err:#}"), Instant::now()));
                        }
                        if let Some(ctx) = &st.egui_ctx {
                            ctx.request_repaint();
                        }
                    }
                }
                Err(err) => {
                    let needs_login = account::needs_login(&err);
                    let ctx = {
                        let mut st = ctrl.state.lock().unwrap();
                        if st.pending_id != id {
                            return;
                        }
                        st.pending_kind = None;
                        if needs_login {
                            st.translator = None;
                            st.error = Some(st.ui.sign_in_again.clone());
                        } else {
                            st.error = Some(format!("{err:#}"));
                        }
                        st.bring_to_front = true;
                        ctrl.wake_window();
                        st.egui_ctx.clone()
                    };
                    if let Some(ctx) = ctx {
                        ctx.request_repaint();
                    }
                }
            }
        });
    }

    pub fn handle_tray_action(self: &Arc<Self>, action: TrayAction) {
        match action {
            TrayAction::ShowWindow => self.show_window(),
            TrayAction::TriggerCapture => self.trigger_explicit_capture(),
            TrayAction::Quit => self.quit(),
        }
    }

    pub fn snapshot(&self) -> AppSnapshot {
        let mut st = self.state.lock().unwrap();
        if let Some((_, at)) = &st.notice
            && at.elapsed() > Duration::from_secs(6)
        {
            st.notice = None;
        }
        let has_saved = st.translator.is_none()
            && st.pending_kind != Some(PendingKind::Connecting)
            && st.session_file.as_ref().is_some_and(|f| f.exists());
        AppSnapshot {
            connected: st.translator.is_some(),
            remember: st.remember,
            has_session_file: st.session_file.is_some(),
            has_saved_session: has_saved,
            appearance: st.appearance,
            config: st.config.clone(),
            ui: st.ui.clone(),
            ui_translating: st.ui_translating.clone(),
            source: st.source.clone(),
            source_rev: st.source_rev,
            result: st.result.clone(),
            pending: st.pending_kind,
            error: st.error.clone(),
            notice: st.notice.as_ref().map(|(m, _)| m.clone()),
            copied: st.copied,
            can_transfer: st.can_transfer,
            transfer_waiting: st.transfer_when_ready,
            focus_source: st.focus_source,
        }
    }

    pub fn clear_source_focus(&self) {
        self.state.lock().unwrap().focus_source = false;
    }

    pub fn take_window_activation(&self) -> bool {
        let mut st = self.state.lock().unwrap();
        let activate = std::mem::take(&mut st.bring_to_front);
        #[cfg(target_os = "linux")]
        if activate {
            self.wake.clear_show();
        }
        activate
    }

    pub fn saved_session(&self) -> Option<account::SessionFile> {
        self.state
            .lock()
            .unwrap()
            .session_file
            .as_ref()
            .filter(|f| f.exists())
            .cloned()
    }

    pub fn restore_session(self: &Arc<Self>, file: account::SessionFile) {
        self.spawn_request(PendingKind::Connecting, 45, async move {
            Ok(TaskReply::Connected(account::restore(file).await?))
        });
    }

    pub fn login(self: &Arc<Self>) {
        let file = {
            let st = self.state.lock().unwrap();
            st.session_file.clone().filter(|_| st.remember)
        };
        self.spawn_request(PendingKind::Connecting, 300, async move {
            Ok(TaskReply::Connected(account::login(file).await?))
        });
    }

    pub fn cancel_pending(&self) {
        let mut st = self.state.lock().unwrap();
        st.pending_id += 1;
        st.pending_kind = None;
        st.transfer_when_ready = false;
    }

    pub fn set_remember(&self, remember: bool) {
        self.state.lock().unwrap().remember = remember;
    }

    pub fn set_appearance(&self, ctx: &egui::Context, theme: Appearance) {
        theme.apply(ctx);
        let mut st = self.state.lock().unwrap();
        st.appearance = theme;
        if let Err(err) = theme.save() {
            st.error = Some(format!("Could not save your appearance preference. {err}"));
        }
    }

    pub fn set_close_action(&self, action: CloseAction) -> std::io::Result<()> {
        action.save()?;
        self.state.lock().unwrap().config.close_action = action;
        Ok(())
    }

    pub fn set_transfer_mode(&self, mode: TransferMode) {
        let mut st = self.state.lock().unwrap();
        st.config.transfer_mode = mode;
        if let Err(err) = st.config.save_transfer_mode() {
            st.error = Some(format!("Could not save shortcut mode. {err}"));
        }
    }

    pub fn set_ui_language(self: &Arc<Self>, code: String, display_name: String) {
        if code.eq_ignore_ascii_case("EN") {
            let english = Arc::new(UiStrings::english());
            let ctx = {
                let mut st = self.state.lock().unwrap();
                st.ui_lang_request_id += 1;
                st.ui_translating = None;
                st.config.ui_lang = "EN".to_owned();
                let _ = st.config.save_ui_lang();
                st.ui = english.clone();
                st.error = None;
                st.egui_ctx.clone()
            };
            self.sync_tray_labels(&english);
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
            return;
        }

        let (translator, req_id, ctx) = {
            let mut st = self.state.lock().unwrap();
            let Some(translator) = st.translator.clone() else {
                let msg = st.ui.sign_in_required_for_lang.clone();
                st.notice = Some((msg, Instant::now()));
                return;
            };
            st.ui_lang_request_id += 1;
            st.ui_translating = Some(display_name);
            st.error = None;
            if let Some(ctx) = &st.egui_ctx {
                ctx.request_repaint();
            }
            (translator, st.ui_lang_request_id, st.egui_ctx.clone())
        };
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }

        let ctrl = Arc::clone(self);
        self.runtime.spawn(async move {
            let outcome = account::timed(
                Duration::from_secs(90),
                i18n::translate_ui(&translator, &code),
            )
            .await;

            let mut tray_labels = None;
            let ctx = {
                let mut st = ctrl.state.lock().unwrap();
                if st.ui_lang_request_id != req_id {
                    return;
                }
                st.ui_translating = None;
                match outcome {
                    Ok(translated) => {
                        st.config.ui_lang = code.clone();
                        let _ = st.config.save_ui_lang();
                        let _ = i18n::save_cached_ui(&code, &translated);
                        let translated = Arc::new(translated);
                        st.ui = Arc::clone(&translated);
                        tray_labels = Some(translated);
                    }
                    Err(err) if account::needs_login(&err) => {
                        st.translator = None;
                        st.error = Some(st.ui.sign_in_again.clone());
                    }
                    Err(err) => {
                        st.error = Some(format!("{err:#}"));
                    }
                }
                st.egui_ctx.clone()
            };
            if let Some(labels) = tray_labels {
                ctrl.sync_tray_labels(&labels);
            }
            if let Some(ctx) = ctx {
                ctx.request_repaint();
            }
        });
    }

    #[cfg(target_os = "linux")]
    fn sync_tray_labels(&self, ui: &UiStrings) {
        if let Some(tray) = self.tray.lock().unwrap().as_ref() {
            tray.sync_labels(
                self.runtime.handle(),
                ui.tray_open.clone(),
                ui.tray_capture.clone(),
                ui.tray_quit.clone(),
            );
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn sync_tray_labels(&self, _ui: &UiStrings) {
        let _ = self.proxy.send_event(AppEvent::TrayLabels);
    }

    pub fn set_target(self: &Arc<Self>, target: usize) {
        let mut st = self.state.lock().unwrap();
        if st.config.target == target {
            return;
        }
        st.config.target = target;
        let _ = st.config.save_target();
        self.schedule_translation_locked(&mut st, Duration::ZERO);
    }

    pub fn set_source_from_ui(&self, source: String, delay: Duration) -> u64 {
        let mut st = self.state.lock().unwrap();
        st.source = Arc::new(source);
        st.source_rev += 1;
        if st.source.trim().is_empty() {
            st.can_transfer = false;
        }
        st.pending_clipboard_pull = None;
        self.schedule_translation_locked(&mut st, delay);
        st.source_rev
    }

    pub fn schedule_immediate_translation(&self) {
        let mut st = self.state.lock().unwrap();
        self.schedule_translation_locked(&mut st, Duration::ZERO);
    }

    pub fn copy_result(&self) {
        let result = self.state.lock().unwrap().result.clone();
        if let Some(result) = result {
            match self.clipboard.write_persistent(&result.text) {
                Ok(()) => {
                    self.state.lock().unwrap().copied = true;
                }
                Err(err) => {
                    self.state.lock().unwrap().error = Some(format!("{err:#}"));
                }
            }
        }
    }

    pub fn tick_clipboard_pull_on_focus(&self, focused: bool) {
        let should_try = {
            let mut st = self.state.lock().unwrap();
            let Some(deadline) = st.pending_clipboard_pull else {
                return;
            };
            if Instant::now() > deadline {
                st.pending_clipboard_pull = None;
                return;
            }
            if !focused {
                if let Some(ctx) = &st.egui_ctx {
                    ctx.request_repaint_after(Duration::from_millis(35));
                }
                return;
            }
            true
        };

        if should_try {
            match self.clipboard.read_foreground() {
                Ok(text) if !text.trim().is_empty() => {
                    let mut st = self.state.lock().unwrap();
                    st.pending_clipboard_pull = None;
                    if !self.clipboard.is_recent_self_write(&text) {
                        st.source = Arc::new(text);
                        st.source_rev += 1;
                        self.schedule_translation_locked(&mut st, Duration::ZERO);
                    }
                }
                _ => {
                    let st = self.state.lock().unwrap();
                    if let Some(ctx) = &st.egui_ctx {
                        ctx.request_repaint_after(Duration::from_millis(40));
                    }
                }
            }
        }
    }

    pub fn pull_clipboard_into_source(&self) {
        match self.clipboard.read_foreground() {
            Ok(text) if !text.trim().is_empty() => {
                let mut st = self.state.lock().unwrap();
                st.source = Arc::new(text);
                st.source_rev += 1;
                st.can_transfer = false;
                st.focus_source = true;
                self.schedule_translation_locked(&mut st, Duration::ZERO);
            }
            Ok(_) => {
                let mut st = self.state.lock().unwrap();
                let msg = st.ui.empty_clipboard.clone();
                st.notice = Some((msg, Instant::now()));
            }
            Err(err) => {
                let mut st = self.state.lock().unwrap();
                st.error = Some(format!("{err:#}"));
            }
        }
    }

    pub fn request_transfer(self: &Arc<Self>, ctx: &egui::Context) {
        let (ready_result, should_flush) = {
            let mut st = self.state.lock().unwrap();
            if st.translator.is_none() || st.source.trim().is_empty() {
                return;
            }
            if st.pending_kind.is_none()
                && st.translate_at.is_none()
                && let Some(res) = &st.result
            {
                (Some(Arc::clone(res)), false)
            } else {
                st.transfer_when_ready = true;
                let flush = st.pending_kind.is_none();
                if flush {
                    st.translate_at = Some(Instant::now());
                }
                (None, flush)
            }
        };

        if let Some(result) = ready_result {
            self.finish_transfer_and_close(ctx, &result.text);
        } else if should_flush {
            self.tick(ctx);
        }
    }

    fn finish_transfer_and_close(&self, ctx: &egui::Context, text: &str) {
        if let Err(err) = self.clipboard.write_persistent(text) {
            let mut st = self.state.lock().unwrap();
            st.transfer_when_ready = false;
            st.error = Some(format!("{err:#}"));
            return;
        }
        {
            let mut st = self.state.lock().unwrap();
            st.transfer_when_ready = false;
            st.can_transfer = false;
            st.copied = true;
            st.pending_paste = true;
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    pub fn disconnect(&self) {
        let mut st = self.state.lock().unwrap();
        if let Some(file) = &st.session_file
            && let Err(err) = file.forget()
        {
            st.error = Some(format!("Could not remove the saved session. {err}"));
            return;
        }
        st.translator = None;
        st.pending_id += 1;
        st.pending_kind = None;
        st.translate_at = None;
        st.can_transfer = false;
        st.transfer_when_ready = false;
        st.result = None;
        st.source = Arc::default();
        st.source_rev += 1;
        st.copied = false;
        st.error = None;
    }

    pub fn tick(self: &Arc<Self>, ctx: &egui::Context) {
        let work = {
            let mut st = self.state.lock().unwrap();
            let Some(deadline) = st.translate_at else {
                return;
            };
            let wait = deadline.saturating_duration_since(Instant::now());
            if !wait.is_zero() {
                ctx.request_repaint_after(wait);
                return;
            }
            st.translate_at = None;
            let Some(translator) = st.translator.clone() else {
                return;
            };
            let source = st.source.clone();
            let target = deepl::TARGET_LANGUAGES[st.config.target].code;
            (translator, source, target)
        };

        let (translator, source, target) = work;
        self.spawn_request(PendingKind::Translating, 90, async move {
            translator
                .translate(&source, target)
                .await
                .map(TaskReply::Translation)
        });
    }

    fn schedule_translation_locked(&self, st: &mut AppState, delay: Duration) {
        st.pending_id += 1;
        if st.pending_kind == Some(PendingKind::Translating) {
            st.pending_kind = None;
        }
        st.result = None;
        st.error = None;
        st.copied = false;
        st.translate_at = None;
        if !st.source.trim().is_empty() {
            let deadline = Instant::now() + delay;
            st.translate_at = Some(deadline);
            if let Some(ctx) = &st.egui_ctx {
                ctx.request_repaint_after(delay);
            }
        } else {
            st.transfer_when_ready = false;
        }
    }

    fn spawn_request(
        self: &Arc<Self>,
        kind: PendingKind,
        seconds: u64,
        work: impl Future<Output = anyhow::Result<TaskReply>> + Send + 'static,
    ) {
        let id = {
            let mut st = self.state.lock().unwrap();
            st.pending_id += 1;
            st.pending_kind = Some(kind);
            st.error = None;
            if let Some(ctx) = &st.egui_ctx {
                ctx.request_repaint();
            }
            st.pending_id
        };

        let ctrl = Arc::clone(self);
        self.runtime.spawn(async move {
            let reply = account::timed(Duration::from_secs(seconds), work).await;
            ctrl.apply_reply(id, reply);
        });
    }

    fn apply_reply(&self, id: u64, reply: anyhow::Result<TaskReply>) {
        let mut close_and_paste = None;
        let ctx_to_repaint = {
            let mut st = self.state.lock().unwrap();
            if st.pending_id != id {
                return;
            }
            st.pending_kind = None;
            match reply {
                Ok(TaskReply::Translation(result)) => {
                    let result = Arc::new(result);
                    if st.transfer_when_ready
                        && let Some(ctx) = st.egui_ctx.clone()
                    {
                        close_and_paste = Some((ctx, Arc::clone(&result)));
                    }
                    st.result = Some(result);
                }
                Ok(TaskReply::Connected(client)) => {
                    st.translator = Some(Arc::new(deepl::Translator::new(client)));
                    self.schedule_translation_locked(&mut st, Duration::ZERO);
                }
                Err(err) if account::needs_login(&err) => {
                    st.translator = None;
                    st.translate_at = None;
                    st.transfer_when_ready = false;
                    st.error = Some(st.ui.sign_in_again.clone());
                }
                Err(err) => {
                    st.transfer_when_ready = false;
                    st.error = Some(format!("{err:#}"));
                }
            }
            st.egui_ctx.clone()
        };

        if let Some((ctx, result)) = close_and_paste {
            self.finish_transfer_and_close(&ctx, &result.text);
        }
        if let Some(ctx) = ctx_to_repaint {
            ctx.request_repaint();
        }
    }
}

enum TaskReply {
    Connected(account::Client),
    Translation(deepl::TranslationResult),
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[ignore = "requires isolated Xvfb"]
fn direct_paste_respects_cancellation_and_clipboard_changes() {
    assert_eq!(std::env::var("DEEPL_TEST_XVFB").as_deref(), Ok("1"));
    assert!(!crate::clipboard::is_wayland_session());
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let clipboard = ClipboardBridge::new();
        let pasted = std::cell::Cell::new(0);
        let paste = async || {
            pasted.set(pasted.get() + 1);
            Ok(())
        };
        clipboard.write_persistent("new").unwrap();
        paste_translation(&clipboard, "old", "stale", || true, paste)
            .await
            .unwrap();
        paste_translation(&clipboard, "new", "cancelled", || false, paste)
            .await
            .unwrap();
        assert_eq!(clipboard.read_background().unwrap(), "new");
        assert_eq!(pasted.get(), 0);

        let other = clipboard.clone();
        let change = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(5)).await;
            other.write_persistent("changed").unwrap();
        });
        paste_translation(&clipboard, "new", "translated", || true, paste)
            .await
            .unwrap();
        change.await.unwrap();
        assert_eq!(clipboard.read_background().unwrap(), "changed");
        assert_eq!(pasted.get(), 0);
        paste_translation(&clipboard, "changed", "final", || true, paste)
            .await
            .unwrap();
        assert_eq!(clipboard.read_background().unwrap(), "final");
        assert_eq!(pasted.get(), 1);
    });
}
