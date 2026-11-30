use crate::{DeepLApp, controller::AppController, window_viewport};
use anyhow::{Context as _, Result};
use egui::{Context, ViewportCommand, ViewportId};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use raw_window_handle::HasDisplayHandle as _;
use softbuffer::Surface;
use std::{cell::RefCell, num::NonZeroU32, sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    event::{StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, OwnedDisplayHandle},
    platform::run_on_demand::EventLoopExtRunOnDemand,
    window::{Window, WindowId},
};

struct Repaint {
    window_id: WindowId,
    at: Instant,
}

thread_local! {
    // Winit allows one event loop per process. Each opening gets a fresh window and surface.
    static EVENT_LOOP: RefCell<Option<EventLoop<Repaint>>> = const { RefCell::new(None) };
}

pub fn run_window(controller: Arc<AppController>) -> Result<()> {
    EVENT_LOOP.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            *slot = Some(EventLoop::with_user_event().build()?);
        }

        let event_loop = slot.as_mut().unwrap();
        let mut app = WindowApp {
            controller,
            proxy: event_loop.create_proxy(),
            window: None,
            closing: None,
            destroyed: false,
            error: None,
        };
        event_loop.run_app_on_demand(&mut app)?;
        app.error.map_or(Ok(()), Err)
    })
}

struct WindowApp {
    controller: Arc<AppController>,
    proxy: winit::event_loop::EventLoopProxy<Repaint>,
    window: Option<WindowState>,
    closing: Option<WindowId>,
    destroyed: bool,
    error: Option<anyhow::Error>,
}

impl ApplicationHandler<Repaint> for WindowApp {
    fn new_events(&mut self, event_loop: &ActiveEventLoop, _cause: StartCause) {
        // Wayland flushes the destruction requests before the next iteration.
        if self.destroyed {
            event_loop.exit();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        match WindowState::new(event_loop, &self.proxy, Arc::clone(&self.controller)) {
            Ok(window) => self.window = Some(window),
            Err(err) => {
                self.error = Some(err);
                event_loop.exit();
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
            event_loop.exit();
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

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: Repaint) {
        if self.closing.is_none() && self.controller.should_quit() {
            event_loop.exit();
            return;
        }
        if let Some(window) = self
            .window
            .as_mut()
            .filter(|window| window.native.id() == event.window_id)
        {
            // A hidden Wayland window can be waiting for a frame callback.
            // Process activation without waiting for a redraw.
            if self.controller.take_window_activation() {
                activate(&window.native);
            }
            window.repaint_at = Some(window.repaint_at.map_or(event.at, |at| at.min(event.at)));
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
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
        proxy: &winit::event_loop::EventLoopProxy<Repaint>,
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
                let _ = proxy.send_event(Repaint { window_id: id, at });
            }
        });
        ctx.add_font_provider(Arc::new(
            egui_system_font_provider::SystemFontProvider::new(),
        ));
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
