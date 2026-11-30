use std::sync::Arc;

#[derive(Clone, Copy, Debug)]
pub enum TrayAction {
    ShowWindow,
    TriggerCapture,
    Quit,
}

#[derive(Clone)]
pub struct TrayController {
    #[cfg(target_os = "linux")]
    handle: Option<ksni::Handle<DeepLTray>>,
}

impl TrayController {
    pub fn spawn(
        runtime: &tokio::runtime::Handle,
        open_label: String,
        capture_label: String,
        quit_label: String,
        on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
    ) -> Self {
        #[cfg(target_os = "linux")]
        {
            use ksni::TrayMethods as _;
            let tray = DeepLTray {
                open_label,
                capture_label,
                quit_label,
                on_action,
            };
            let handle = runtime.block_on(async move {
                tray.disable_dbus_name(ashpd::is_sandboxed())
                    .assume_sni_available(true)
                    .spawn()
                    .await
                    .ok()
            });
            Self { handle }
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (runtime, open_label, capture_label, quit_label, on_action);
            Self {}
        }
    }

    pub fn sync_labels(
        &self,
        runtime: &tokio::runtime::Handle,
        open_label: String,
        capture_label: String,
        quit_label: String,
    ) {
        #[cfg(target_os = "linux")]
        if let Some(handle) = self.handle.clone() {
            runtime.spawn(async move {
                let _ = handle
                    .update(move |tray: &mut DeepLTray| {
                        tray.open_label = open_label;
                        tray.capture_label = capture_label;
                        tray.quit_label = quit_label;
                        true
                    })
                    .await;
            });
        }
        #[cfg(not(target_os = "linux"))]
        let _ = (runtime, open_label, capture_label, quit_label);
    }
}

#[cfg(target_os = "linux")]
struct DeepLTray {
    open_label: String,
    capture_label: String,
    quit_label: String,
    on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for DeepLTray {
    fn id(&self) -> String {
        "deepl-basic".into()
    }

    fn title(&self) -> String {
        "DeepL Basic".into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![crate::logo::tray_icon()]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "DeepL Basic".into(),
            description: self.open_label.clone(),
            ..Default::default()
        }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        (self.on_action)(TrayAction::ShowWindow);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::*;

        vec![
            StandardItem {
                label: self.open_label.clone(),
                activate: Box::new(|this: &mut Self| {
                    (this.on_action)(TrayAction::ShowWindow);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: self.capture_label.clone(),
                activate: Box::new(|this: &mut Self| {
                    (this.on_action)(TrayAction::TriggerCapture);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: self.quit_label.clone(),
                activate: Box::new(|this: &mut Self| {
                    (this.on_action)(TrayAction::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}
