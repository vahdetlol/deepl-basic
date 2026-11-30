use crate::{
    DeepLApp,
    controller::AppController,
    ipc::{Instance, InstanceCommand},
    window_viewport,
};
use anyhow::{Context as _, Result};
use egui::{
    Context, ViewportCommand, ViewportId,
    epaint::text::{FallbackRequest, FontProvider},
};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use egui_system_font_provider::SystemFontProvider;
use raw_window_handle::HasDisplayHandle as _;
use softbuffer::Surface;
use std::{
    num::NonZeroU32,
    sync::{Arc, OnceLock},
    time::Instant,
};
use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy, OwnedDisplayHandle},
    window::{Window, WindowId},
};

#[cfg(target_os = "linux")]
use winit::{event::StartCause, platform::run_on_demand::EventLoopExtRunOnDemand};

pub enum AppEvent {
    #[cfg(not(target_os = "linux"))]
    Wake,
    Repaint {
        window_id: WindowId,
        at: Instant,
    },
    #[cfg(not(target_os = "linux"))]
    Tray(crate::tray::TrayAction),
    #[cfg(not(target_os = "linux"))]
    TrayLabels,
}

#[cfg(target_os = "linux")]
pub fn run(instance: &mut Instance, cmd: InstanceCommand, start_background: bool) -> Result<()> {
    let controller = AppController::new(instance)?;
    if cmd == InstanceCommand::Translate {
        controller.trigger_explicit_capture();
    }
    let mut event_loop = None;
    let mut show = !start_background;
    let result = (|| -> Result<()> {
        while !controller.should_quit() {
            if show {
                if event_loop.is_none() {
                    event_loop = Some(EventLoop::with_user_event().build()?);
                }
                let event_loop = event_loop.as_mut().unwrap();
                let mut app = WindowApp::new(Arc::clone(&controller), event_loop.create_proxy());
                event_loop.run_app_on_demand(&mut app)?;
                if let Some(err) = app.error {
                    return Err(err);
                }
                controller.on_window_closed();
                controller.run_pending_paste_if_any();
            }
            if !controller.wait_for_wakeup() {
                break;
            }
            show = true;
        }
        Ok(())
    })();
    controller.shutdown();
    result
}

#[cfg(not(target_os = "linux"))]
pub fn run(instance: &mut Instance, cmd: InstanceCommand, start_background: bool) -> Result<()> {
    let event_loop = EventLoop::with_user_event().build()?;
    let proxy = event_loop.create_proxy();
    let controller = AppController::new(proxy.clone(), instance)?;
    if !start_background {
        controller.show_window();
    }
    if cmd == InstanceCommand::Translate {
        controller.trigger_explicit_capture();
    }

    let mut app = WindowApp::new(controller, proxy);
    let result = event_loop.run_app(&mut app);
    app.controller.shutdown();
    result?;
    app.error.map_or(Ok(()), Err)
}

struct WindowApp {
    controller: Arc<AppController>,
    proxy: EventLoopProxy<AppEvent>,
    window: Option<WindowState>,
    closing: Option<WindowId>,
    destroyed: bool,
    error: Option<anyhow::Error>,
    #[cfg(not(target_os = "linux"))]
    tray: Option<crate::desktop::Tray>,
    #[cfg(not(target_os = "linux"))]
    keyboard: Option<crate::desktop::KeyboardWatcher>,
}

impl WindowApp {
    fn new(controller: Arc<AppController>, proxy: EventLoopProxy<AppEvent>) -> Self {
        Self {
            controller,
            proxy,
            window: None,
            closing: None,
            destroyed: false,
            error: None,
            #[cfg(not(target_os = "linux"))]
            tray: None,
            #[cfg(not(target_os = "linux"))]
            keyboard: None,
        }
    }

    fn open_window(&mut self, event_loop: &ActiveEventLoop) {
        match WindowState::new(event_loop, &self.proxy, Arc::clone(&self.controller)) {
            Ok(window) => self.window = Some(window),
            Err(err) => {
                self.error = Some(err);
                event_loop.exit();
            }
        }
    }
}

impl ApplicationHandler<AppEvent> for WindowApp {
    #[cfg(target_os = "linux")]
    fn new_events(&mut self, event_loop: &ActiveEventLoop, _cause: StartCause) {
        // Let Wayland commit and flush the destruction requests before stopping the loop.
        if self.destroyed {
            event_loop.exit();
        }
    }

    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        #[cfg(target_os = "linux")]
        if self.window.is_none() && self.closing.is_none() {
            self.open_window(_event_loop);
        }
        #[cfg(not(target_os = "linux"))]
        {
            if self.tray.is_none() {
                match crate::desktop::Tray::new(&self.proxy, &self.controller.snapshot().ui) {
                    Ok(tray) => self.tray = Some(tray),
                    Err(err) => eprintln!("Could not create the DeepL Basic tray icon: {err}"),
                }
            }
            if self.keyboard.is_none() {
                self.keyboard = crate::desktop::KeyboardWatcher::new(self.controller.hotkey());
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.closing == Some(id) && matches!(event, WindowEvent::Destroyed) {
            self.destroyed = true;
            return;
        }
        let Some(window) = self
            .window
            .as_mut()
            .filter(|window| window.native.id() == id)
        else {
            return;
        };

        if matches!(event, WindowEvent::Destroyed) {
            self.window = None;
            self.destroyed = true;
            return;
        }

        if matches!(event, WindowEvent::CloseRequested) {
            window
                .input
                .egui_input_mut()
                .viewports
                .entry(ViewportId::ROOT)
                .or_default()
                .events
                .push(egui::ViewportEvent::Close);
            window.native.request_redraw();
            return;
        }

        let response = window.input.on_window_event(&window.native, &event);
        if matches!(event, WindowEvent::RedrawRequested) {
            match window.redraw(event_loop) {
                Ok(true) => {
                    // Winit processes Wayland window drops on the running event loop.
                    self.closing = Some(id);
                    self.window = None;
                }
                Ok(false) => {}
                Err(err) => {
                    self.error = Some(err);
                    event_loop.exit();
                }
            }
        } else if response.repaint {
            window.native.request_redraw();
        }
    }

    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            #[cfg(not(target_os = "linux"))]
            AppEvent::Wake => {}
            AppEvent::Repaint { window_id, at } => {
                if let Some(window) = self
                    .window
                    .as_mut()
                    .filter(|window| window.native.id() == window_id)
                {
                    window.repaint_at =
                        Some(window.repaint_at.map_or(at, |previous| previous.min(at)));
                }
            }
            #[cfg(not(target_os = "linux"))]
            AppEvent::Tray(action) => self.controller.handle_tray_action(action),
            #[cfg(not(target_os = "linux"))]
            AppEvent::TrayLabels => {
                if let Some(tray) = &self.tray {
                    tray.sync_labels(&self.controller.snapshot().ui);
                }
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.controller.should_quit() {
            event_loop.exit();
            return;
        }
        #[cfg(not(target_os = "linux"))]
        if self.destroyed {
            self.destroyed = false;
            self.closing = None;
            self.controller.on_window_closed();
            self.controller.run_pending_paste_if_any();
        }

        if let Some(window) = &self.window {
            if self.controller.take_window_activation() {
                activate(&window.native);
                window.native.request_redraw();
            }
        }
        #[cfg(not(target_os = "linux"))]
        if self.window.is_none() && self.closing.is_none() && self.controller.window_requested() {
            self.open_window(event_loop);
        }

        let mut flow = if self.destroyed {
            ControlFlow::Poll
        } else {
            ControlFlow::Wait
        };
        if let Some(window) = self.window.as_mut()
            && let Some(at) = window.repaint_at
        {
            if at <= Instant::now() {
                window.repaint_at = None;
                window.native.request_redraw();
            } else {
                flow = ControlFlow::WaitUntil(at);
            }
        }
        event_loop.set_control_flow(flow);
    }
}

fn activate(window: &Window) {
    window.set_minimized(false);
    window.focus_window();
}

struct WindowState {
    surface: Surface<OwnedDisplayHandle, Arc<Window>>,
    display: softbuffer::Context<OwnedDisplayHandle>,
    backing_pixels: u64,
    native: Arc<Window>,
    input: egui_winit::State,
    renderer: EguiSoftwareRender,
    app: DeepLApp,
    repaint_at: Option<Instant>,
}

impl WindowState {
    fn new(
        event_loop: &ActiveEventLoop,
        proxy: &EventLoopProxy<AppEvent>,
        controller: Arc<AppController>,
    ) -> Result<Self> {
        let ctx = Context::default();
        let native = Arc::new(egui_winit::create_window(
            &ctx,
            event_loop,
            &window_viewport(),
        )?);
        let display = softbuffer::Context::new(event_loop.owned_display_handle())
            .map_err(|err| anyhow::anyhow!("Could not open display buffer: {err}"))?;
        let surface = Surface::new(&display, Arc::clone(&native))
            .map_err(|err| anyhow::anyhow!("Could not create window buffer: {err}"))?;
        let mut input = egui_winit::State::new(
            ctx.clone(),
            ViewportId::ROOT,
            native.as_ref(),
            Some(native.scale_factor() as f32),
            native.theme(),
            Some(2048),
        );
        let viewport = input
            .egui_input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default();
        egui_winit::update_viewport_info(viewport, &ctx, &native, true);

        let id = native.id();
        let proxy = proxy.clone();
        ctx.set_request_repaint_callback(move |info| {
            if let Some(at) = Instant::now().checked_add(info.delay) {
                let _ = proxy.send_event(AppEvent::Repaint { window_id: id, at });
            }
        });
        // Keep the system font catalogue out of memory until the bundled fonts miss a glyph.
        let system_fonts = OnceLock::new();
        ctx.add_font_provider(Arc::new(move |request: &FallbackRequest<'_>| {
            system_fonts
                .get_or_init(SystemFontProvider::new)
                .font_for(request)
        }));
        controller.on_window_opened(&ctx, native.display_handle().ok());
        if controller.take_window_activation() {
            activate(&native);
        }
        native.request_redraw();

        Ok(Self {
            surface,
            display,
            backing_pixels: 0,
            native,
            input,
            renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra).with_caching(false),
            app: DeepLApp::new(controller),
            repaint_at: None,
        })
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) -> Result<bool> {
        let ctx = self.input.egui_ctx().clone();
        let viewport = self
            .input
            .egui_input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default();
        egui_winit::update_viewport_info(viewport, &ctx, &self.native, false);
        let input = self.input.take_egui_input(&self.native);
        let mut output = ctx.run_ui(input, |ui| self.app.ui(ui));
        let result = self.present(event_loop, &ctx, &mut output);
        // The software renderer borrows the deltas. A close or surface error
        // discards the frame together with its renderer.
        output.textures_delta.clear();
        result
    }

    fn present(
        &mut self,
        event_loop: &ActiveEventLoop,
        ctx: &Context,
        output: &mut egui::FullOutput,
    ) -> Result<bool> {
        let viewport = output
            .viewport_output
            .get(&ViewportId::ROOT)
            .context("Missing root viewport")?;
        if viewport.commands.contains(&ViewportCommand::Close) {
            return Ok(true);
        }
        let info = self
            .input
            .egui_input_mut()
            .viewports
            .entry(ViewportId::ROOT)
            .or_default();
        egui_winit::process_viewport_commands(
            ctx,
            info,
            viewport.commands.iter().cloned(),
            &self.native,
            &mut Vec::new(),
        );
        self.input.handle_platform_output_with_event_loop(
            &self.native,
            event_loop,
            std::mem::take(&mut output.platform_output),
        );

        let size = self.native.inner_size();
        let (Some(width), Some(height)) =
            (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
        else {
            // Keep the renderer's textures in sync even when there is no drawable area.
            let mut pixel = [[0; 4]];
            self.renderer.render(
                &mut BufferMutRef::new(&mut pixel, 1, 1),
                &[],
                &output.textures_delta,
                output.pixels_per_point,
            );
            return Ok(false);
        };
        let pixels = u64::from(size.width) * u64::from(size.height);
        // Wayland shared-memory pools grow with the window and keep their largest allocation.
        if self.backing_pixels / 2 > pixels {
            self.surface = Surface::new(&self.display, Arc::clone(&self.native))
                .map_err(|err| anyhow::anyhow!("Could not replace window buffer: {err}"))?;
            self.backing_pixels = 0;
        }
        self.backing_pixels = self.backing_pixels.max(pixels);
        self.surface
            .resize(width, height)
            .map_err(|err| anyhow::anyhow!("Could not resize window buffer: {err}"))?;
        let mut buffer = self
            .surface
            .buffer_mut()
            .map_err(|err| anyhow::anyhow!("Could not acquire window buffer: {err}"))?;
        let background = ctx.global_style().visuals.panel_fill;
        buffer.fill(u32::from_ne_bytes([
            background.b(),
            background.g(),
            background.r(),
            255,
        ]));
        let primitives =
            ctx.tessellate(std::mem::take(&mut output.shapes), output.pixels_per_point);
        self.renderer.render(
            &mut BufferMutRef::new(
                bytemuck::cast_slice_mut(&mut buffer),
                size.width as usize,
                size.height as usize,
            ),
            &primitives,
            &output.textures_delta,
            output.pixels_per_point,
        );
        for pixel in buffer.iter_mut() {
            *pixel = u32::from_le(*pixel) & 0x00ff_ffff;
        }
        self.native.pre_present_notify();
        buffer
            .present()
            .map_err(|err| anyhow::anyhow!("Could not present window buffer: {err}"))?;
        Ok(false)
    }
}
