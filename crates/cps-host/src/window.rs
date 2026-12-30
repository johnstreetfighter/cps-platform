//! Shared GPU window built on `winit` and `wgpu` (ADR 0002).
//!
//! Every driver reports its board's exact [`FrameRate`]; there is no default
//! 60 Hz rate. Both the layered canvas+shell interface ([`run`] / [`Driver`])
//! and the keyboard+panel+tuning interface ([`run_argb`] / [`ArgbDriver`])
//! share the same GPU swapchain, pacing, look loader, and compositing logic.

use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{Fullscreen, Window, WindowId};

use crate::keys::{Keyboard, Keys};
use crate::look::{wanted_features, Loader, Look, LookEvent, LookParam, LookRequest, LookTuning};
use crate::pacing::{refresh_period, FrameRate, Pacer, Pacing, PresentStats};
use crate::pads::{PadFrame, PadReader};
use crate::panel::{beside_panel, Panel, PanelLayer, MIN_SURFACE_SIZE};
use crate::picture::{
    fit_scale_for, picture_rect_for, picture_width_for, Aspect, PictureRect, DEFAULT_CANVAS,
    DEFAULT_SCREEN, MAX_SCALE,
};

/// A game picture for the canvas layer: `width` by `height` RGBX pixels.
#[derive(Clone, Copy, Debug)]
pub struct Canvas<'a> {
    pub width: u32,
    pub height: u32,
    pub rgbx: &'a [u8],
    pub screen: (u32, u32),
}

/// An ARGB `u32` game frame (`0xAARRGGBB`).
#[derive(Clone, Copy, Debug)]
pub struct ArgbFrame<'a> {
    pub width: u32,
    pub height: u32,
    pub argb: &'a [u32],
    pub screen: (u32, u32),
}

/// Window-sized RGBA overlay drawn above the canvas and any CRT Look.
#[derive(Clone, Copy, Debug)]
pub struct Shell<'a> {
    pub width: u32,
    pub height: u32,
    pub rgba: &'a [u8],
    pub serial: u64,
}

/// Per-step context passed to [`Driver::step`].
pub struct Step<'a> {
    pub keys: &'a Keys,
    pub pads: &'a PadFrame,
    pub size: (u32, u32),
    pub elapsed: Duration,
}

/// Driver for the canvas+shell window mode.
pub trait Driver {
    /// Board refresh rate. Required so no game defaults to 60 Hz.
    fn frame_rate(&self) -> FrameRate;
    /// Advance one game frame. `false` closes the window.
    fn step(&mut self, step: &Step) -> bool;
    /// Game picture to show, if any.
    fn canvas(&self) -> Option<Canvas<'_>>;
    /// Shell overlay to draw above the canvas, if any.
    fn shell(&self) -> Option<Shell<'_>>;
    fn note(&mut self, _line: &str) {}
    /// Optional `(fullscreen, vsync)` override.
    fn video(&self) -> Option<(bool, bool)> {
        None
    }
    fn fullscreen_switched(&mut self, _fullscreen: bool) {}
    fn aspect(&self) -> Aspect {
        Aspect::default()
    }
    fn look(&self) -> Option<LookRequest> {
        None
    }
    fn look_event(&mut self, _event: LookEvent) {}
}

/// Window opening mode for [`run`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoMode {
    pub size: (u32, u32),
    pub fullscreen: bool,
    pub vsync: bool,
}

/// Video configuration for [`run_argb`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArgbVideoMode {
    pub scale: u32,
    pub fullscreen: bool,
    pub aspect: Aspect,
    pub vsync: bool,
    pub frame_delay_ms: u32,
    pub canvas: (u32, u32),
    pub screen: (u32, u32),
}

impl ArgbVideoMode {
    pub fn arcade(scale: u32, fullscreen: bool, aspect: Aspect, vsync: bool, frame_delay_ms: u32) -> Self {
        ArgbVideoMode {
            scale,
            fullscreen,
            aspect,
            vsync,
            frame_delay_ms,
            canvas: DEFAULT_CANVAS,
            screen: DEFAULT_SCREEN,
        }
    }
}

/// Per-frame window report passed to [`ArgbDriver::step`].
#[derive(Clone, Copy, Debug)]
pub struct WindowState {
    pub surface: (u32, u32),
    pub picture: PictureRect,
    pub fullscreen: bool,
    pub monitor: Option<(u32, u32)>,
    pub refresh_hz: Option<f64>,
    pub max_scale: u32,
    pub pacing: Pacing,
    pub stats: PresentStats,
    pub elapsed: Duration,
    #[cfg(windows)]
    win32_hwnd: Option<std::num::NonZeroIsize>,
}

impl WindowState {
    #[cfg(windows)]
    pub fn win32_hwnd(&self) -> Option<std::num::NonZeroIsize> {
        self.win32_hwnd
    }
}

/// Driver for the keyboard+panel+tuning window mode.
pub trait ArgbDriver {
    /// Board refresh rate. Required so no game defaults to 60 Hz.
    fn frame_rate(&self) -> FrameRate;
    fn step(&mut self, keyboard: &mut Keyboard, window: &WindowState) -> bool;
    fn frame(&self) -> ArgbFrame<'_>;
    fn video(&self) -> ArgbVideoMode;
    fn note(&mut self, _line: &str) {}
    fn look(&self) -> Option<&LookRequest> {
        None
    }
    fn take_look_reload(&mut self) -> bool {
        false
    }
    fn look_event(&mut self, _event: LookEvent) {}
    fn look_parameters(&mut self, _id: &str, _params: Vec<LookParam>) {}
    fn look_tuning(&self) -> Option<&LookTuning> {
        None
    }
    fn panel(&self) -> Option<&Panel> {
        None
    }
}

/// Convert monitor refresh in millihertz to Hz, restoring NTSC fractional rates
/// that Windows reports truncated (59 -> 59.94, 119 -> 119.88).
pub fn monitor_hz(millihertz: u32) -> Option<f64> {
    if millihertz == 0 {
        return None;
    }
    if millihertz.is_multiple_of(1000) && (millihertz / 1000 + 1).is_multiple_of(60) {
        return Some(f64::from(millihertz / 1000 + 1) * 1000.0 / 1001.0);
    }
    Some(f64::from(millihertz) / 1000.0)
}

/// Wait briefly for frame-delay spin without relying on coarse OS sleeps.
fn wait_until(deadline: Instant) {
    while Instant::now() < deadline {
        std::thread::yield_now();
    }
}

fn present_mode(vsync: bool, modes: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    if vsync {
        return wgpu::PresentMode::Fifo;
    }
    [wgpu::PresentMode::Immediate, wgpu::PresentMode::Mailbox]
        .into_iter()
        .find(|m| modes.contains(m))
        .unwrap_or(wgpu::PresentMode::Fifo)
}

fn frame_latency(look: bool) -> u32 {
    if look {
        3
    } else {
        2
    }
}

fn windowed_size(
    scale: u32,
    canvas: (u32, u32),
    screen: (u32, u32),
    aspect: Aspect,
    max_scale: u32,
) -> PhysicalSize<u32> {
    let scale = scale.clamp(1, max_scale.clamp(1, u32::from(MAX_SCALE)));
    PhysicalSize::new(
        picture_width_for(scale, canvas, screen, aspect).max(MIN_SURFACE_SIZE.0),
        (canvas.1.max(1) * scale).max(MIN_SURFACE_SIZE.1),
    )
}

/// Open the window titled `title` and run a [`Driver`] at its board rate.
pub fn run(
    title: &str,
    video: VideoMode,
    driver: &mut dyn Driver,
    limit: Option<Duration>,
) -> Result<(), String> {
    let rate = driver.frame_rate();
    let event_loop = EventLoop::new().map_err(|e| format!("event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = ShellApp {
        title: title.to_owned(),
        driver,
        video,
        limit,
        gpu: None,
        keys: Keys::default(),
        pads: PadReader::open(),
        pad_frame: PadFrame::default(),
        alt: false,
        rate,
        pacer: Pacer::new(Pacing::Clock, rate),
        idle: None,
        refresh_hz: None,
        start: Instant::now(),
        error: None,
        quit: false,
        loader: Loader::default(),
        look_id: None,
    };
    for line in app.pads.take_notes() {
        app.driver.note(&line);
    }
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event loop: {e}"))?;
    app.error.map_or(Ok(()), Err)
}

/// Open the window titled `title` and run an [`ArgbDriver`] at its board rate.
/// `win32_icon` names an optional Windows executable icon resource.
pub fn run_argb(
    title: &str,
    video: ArgbVideoMode,
    driver: &mut dyn ArgbDriver,
    limit: Option<Duration>,
    win32_icon: Option<&str>,
) -> Result<(), String> {
    let rate = driver.frame_rate();
    let event_loop = EventLoop::new().map_err(|e| format!("event loop: {e}"))?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = ArgbApp {
        title: title.to_owned(),
        win32_icon: win32_icon.map(str::to_owned),
        driver,
        video,
        limit,
        gpu: None,
        keyboard: Keyboard::focused(),
        rate,
        pacer: Pacer::new(Pacing::Clock, rate),
        idle: None,
        stats: PresentStats::default(),
        monitor: None,
        refresh_hz: None,
        start: Instant::now(),
        error: None,
        quit: false,
        loader: Loader::default(),
        look_id: None,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("event loop: {e}"))?;
    app.error.map_or(Ok(()), Err)
}

struct ShellApp<'d> {
    title: String,
    driver: &'d mut dyn Driver,
    video: VideoMode,
    limit: Option<Duration>,
    gpu: Option<Gpu>,
    keys: Keys,
    pads: PadReader,
    pad_frame: PadFrame,
    alt: bool,
    rate: FrameRate,
    pacer: Pacer,
    idle: Option<Pacer>,
    refresh_hz: Option<f64>,
    start: Instant,
    error: Option<String>,
    quit: bool,
    loader: Loader,
    look_id: Option<String>,
}

impl ShellApp<'_> {
    fn want_look(&mut self) {
        let Some(gpu) = &mut self.gpu else { return };
        let wanted = self.driver.look();
        if wanted.as_ref().map(|w| &w.id) == self.look_id.as_ref() {
            return;
        }
        self.look_id = wanted.as_ref().map(|w| w.id.clone());
        match wanted {
            Some(request) => self
                .loader
                .request(&request, &gpu.device, &gpu.queue, &gpu.adapter_info),
            None => {
                self.loader.cancel();
                gpu.look = None;
            }
        }
    }

    fn take_look(&mut self) {
        let Some((id, result, took)) = self.loader.poll() else {
            return;
        };
        let Some(gpu) = &mut self.gpu else { return };
        if self.look_id.as_deref() != Some(id.as_str()) {
            return;
        }
        match result {
            Ok(chain) => {
                gpu.look = Some(Look::new(&id, chain, &gpu.device, gpu.config.format));
                self.driver.look_event(LookEvent::Loaded { id, took });
            }
            Err(error) => {
                gpu.look = None;
                self.driver.look_event(LookEvent::Failed { id, error });
            }
        }
    }

    fn choose_pacing(&mut self, force: bool) {
        let Some(gpu) = &self.gpu else { return };
        let next_rate = self.driver.frame_rate();
        let hz = gpu
            .window
            .current_monitor()
            .and_then(|m| m.refresh_rate_millihertz())
            .and_then(monitor_hz);
        if hz != self.refresh_hz || next_rate != self.rate || force {
            self.refresh_hz = hz;
            self.rate = next_rate;
            self.pacer = Pacer::for_display(self.video.vsync, hz, self.rate);
            let rate = hz.map_or("unknown".to_owned(), |hz| format!("{hz:.2} Hz"));
            let line = format!(
                "refresh {rate} (board {:.6} Hz): pacing {:?}",
                self.rate.hz(),
                self.pacer.pacing()
            );
            self.driver.note(&line);
        }
    }

    fn step(&mut self, steps: u32) -> bool {
        for _ in 0..steps {
            self.pad_frame = self.pads.poll();
            for line in self.pads.take_notes() {
                self.driver.note(&line);
            }
            let size = self
                .gpu
                .as_ref()
                .map_or((0, 0), |g| (g.config.width, g.config.height));
            let step = Step {
                keys: &self.keys,
                pads: &self.pad_frame,
                size,
                elapsed: self.start.elapsed(),
            };
            let go_on = self.driver.step(&step);
            self.keys.end_step();
            if !go_on {
                self.quit = true;
                return false;
            }
        }
        if steps > 0 {
            self.follow_driver();
        }
        self.want_look();
        true
    }

    fn follow_driver(&mut self) {
        let mut repace = self.driver.frame_rate() != self.rate;
        if let Some((fullscreen, vsync)) = self.driver.video() {
            if fullscreen != self.video.fullscreen {
                self.video.fullscreen = fullscreen;
                if let Some(gpu) = &self.gpu {
                    let mode = fullscreen.then_some(Fullscreen::Borderless(None));
                    gpu.window.set_fullscreen(mode);
                }
            }
            if vsync != self.video.vsync {
                self.video.vsync = vsync;
                if let Some(gpu) = &mut self.gpu {
                    gpu.set_vsync(vsync);
                }
                repace = true;
            }
        }
        if repace {
            self.choose_pacing(true);
        }
    }

    fn toggle_fullscreen(&mut self) {
        let Some(gpu) = &self.gpu else { return };
        self.video.fullscreen = gpu.window.fullscreen().is_none();
        if self.video.fullscreen {
            gpu.window
                .set_fullscreen(Some(Fullscreen::Borderless(None)));
        } else {
            gpu.window.set_fullscreen(None);
        }
        self.driver.fullscreen_switched(self.video.fullscreen);
    }

    fn redraw(&mut self) {
        let Some(gpu) = &mut self.gpu else { return };
        if gpu.config.width == 0 || gpu.config.height == 0 {
            return;
        }
        let latency = frame_latency(gpu.look.is_some());
        if latency != gpu.config.desired_maximum_frame_latency {
            gpu.config.desired_maximum_frame_latency = latency;
            gpu.configure();
        }
        let texture = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gpu.configure();
                return;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => {
                let rate = self.rate;
                let idle = self
                    .idle
                    .get_or_insert_with(|| Pacer::new(Pacing::Clock, rate));
                let steps = idle.steps(self.start.elapsed());
                self.step(steps);
                return;
            }
        };
        if self.idle.take().is_some() {
            self.pacer = Pacer::new(self.pacer.pacing(), self.rate);
        }
        let steps = self.pacer.steps(self.start.elapsed());
        if !self.step(steps) {
            return;
        }
        self.take_look();
        let Some(gpu) = &mut self.gpu else { return };
        gpu.aspect = self.driver.aspect();
        gpu.upload_rgbx_and_shell(self.driver.canvas(), self.driver.shell());
        if let Err(error) = gpu.draw(texture, false) {
            let id = gpu.look.take().map(|l| l.id).unwrap_or_default();
            self.driver.look_event(LookEvent::Failed { id, error });
        }
    }
}

impl ApplicationHandler for ShellApp<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        match Gpu::open(
            event_loop,
            &self.title,
            self.video.fullscreen,
            self.video.vsync,
            PhysicalSize::new(self.video.size.0, self.video.size.1),
            None,
            false,
        ) {
            Ok(gpu) => {
                let line = format!("adapter {}", gpu.adapter);
                self.gpu = Some(gpu);
                self.driver.note(&line);
                self.choose_pacing(true);
                if let Some(gpu) = &self.gpu {
                    gpu.window.request_redraw();
                }
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size);
                }
                self.choose_pacing(false);
            }
            WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.choose_pacing(false)
            }
            WindowEvent::Focused(focused) => {
                if !focused {
                    self.keys.lose_focus();
                    self.alt = false;
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                if let PhysicalKey::Code(code) = event.physical_key {
                    if matches!(code, KeyCode::AltLeft | KeyCode::AltRight) {
                        self.alt = down;
                    }
                    let switch = code == KeyCode::F11 || (code == KeyCode::Enter && self.alt);
                    if switch {
                        if down && !event.repeat {
                            self.toggle_fullscreen();
                        }
                    } else {
                        self.keys.key(code, down, event.repeat);
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                if let Some(gpu) = &self.gpu {
                    gpu.window.request_redraw();
                }
            }
            _ => {}
        }
        if self.quit || self.limit.is_some_and(|l| self.start.elapsed() >= l) {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let minimised = self
            .gpu
            .as_ref()
            .is_some_and(|g| g.config.width == 0 || g.config.height == 0);
        if minimised {
            let rate = self.rate;
            let idle = self
                .idle
                .get_or_insert_with(|| Pacer::new(Pacing::Clock, rate));
            let steps = idle.steps(self.start.elapsed());
            self.step(steps);
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(4),
            ));
        } else {
            event_loop.set_control_flow(ControlFlow::Poll);
        }
        if self.quit || self.limit.is_some_and(|l| self.start.elapsed() >= l) {
            event_loop.exit();
        }
    }
}

struct ArgbApp<'d> {
    title: String,
    win32_icon: Option<String>,
    driver: &'d mut dyn ArgbDriver,
    video: ArgbVideoMode,
    limit: Option<Duration>,
    gpu: Option<Gpu>,
    keyboard: Keyboard,
    rate: FrameRate,
    pacer: Pacer,
    idle: Option<Pacer>,
    stats: PresentStats,
    monitor: Option<(u32, u32)>,
    refresh_hz: Option<f64>,
    start: Instant,
    error: Option<String>,
    quit: bool,
    loader: Loader,
    look_id: Option<String>,
}

impl ArgbApp<'_> {
    fn want_look(&mut self) {
        let reload = self.driver.take_look_reload();
        let wanted = self.driver.look();
        if !reload && wanted.map(|l| &l.id) == self.look_id.as_ref() {
            return;
        }
        self.look_id = wanted.map(|l| l.id.clone());
        let Some(gpu) = &mut self.gpu else { return };
        match wanted {
            None => {
                self.loader.cancel();
                gpu.look = None;
            }
            Some(request)
                if !reload && gpu.look.as_ref().is_some_and(|l| l.id == request.id) =>
            {
                self.loader.cancel()
            }
            Some(request) => self
                .loader
                .request(request, &gpu.device, &gpu.queue, &gpu.adapter_info),
        }
    }

    fn take_look(&mut self) {
        let Some((id, result, took)) = self.loader.poll() else {
            return;
        };
        let params = self
            .loader
            .take_parameters()
            .map(|(_, p)| p)
            .unwrap_or_default();
        let Some(gpu) = &mut self.gpu else { return };
        let event = match result {
            Ok(chain) => {
                let mut look = Look::new(&id, chain, &gpu.device, gpu.config.format);
                look.set_defaults(&params);
                let frame = self.driver.frame();
                look.upload_argb(
                    &gpu.device,
                    &gpu.queue,
                    (frame.width, frame.height),
                    frame.argb,
                );
                gpu.look = Some(look);
                self.driver.look_parameters(&id, params);
                LookEvent::Loaded { id, took }
            }
            Err(error) => LookEvent::Failed { id, error },
        };
        self.look_event(event);
        self.tune_look();
    }

    fn tune_look(&mut self) {
        let Some(look) = self.gpu.as_mut().and_then(|g| g.look.as_mut()) else {
            return;
        };
        let values = self
            .driver
            .look_tuning()
            .filter(|t| t.look == look.id)
            .map_or(&[][..], |t| &t.values[..]);
        look.tune(values);
    }

    fn look_event(&mut self, event: LookEvent) {
        let line = match &event {
            LookEvent::Loaded { id, took } => {
                format!("look {id} loaded in {:.2} s", took.as_secs_f64())
            }
            LookEvent::Failed { id, error } => {
                format!("look {id} failed, showing the sharp picture: {error}")
            }
        };
        self.driver.note(&line);
        self.driver.look_event(event);
    }

    fn state(&self) -> WindowState {
        let (surface, fullscreen) = match &self.gpu {
            Some(g) => (
                (g.config.width, g.config.height),
                g.window.fullscreen().is_some(),
            ),
            None => ((0, 0), false),
        };
        WindowState {
            surface,
            picture: picture_rect_for(surface, self.video.canvas, self.video.screen, self.video.aspect),
            fullscreen,
            monitor: self.monitor,
            refresh_hz: self.refresh_hz,
            max_scale: fit_scale_for(
                self.monitor,
                self.video.canvas,
                self.video.screen,
                self.video.aspect,
            ),
            pacing: self.pacer.pacing(),
            stats: self.stats,
            elapsed: self.start.elapsed(),
            #[cfg(windows)]
            win32_hwnd: self.gpu.as_ref().and_then(|gpu| {
                use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
                match gpu.window.window_handle().ok()?.as_raw() {
                    RawWindowHandle::Win32(handle) => Some(handle.hwnd),
                    _ => None,
                }
            }),
        }
    }

    fn choose_pacing(&mut self, force: bool) {
        let Some(gpu) = &self.gpu else { return };
        let next_rate = self.driver.frame_rate();
        let monitor = gpu.window.current_monitor();
        self.monitor = monitor
            .as_ref()
            .map(|m| (m.size().width, m.size().height));
        let hz = monitor
            .and_then(|m| m.refresh_rate_millihertz())
            .and_then(monitor_hz);
        if hz != self.refresh_hz || next_rate != self.rate || force {
            self.refresh_hz = hz;
            self.rate = next_rate;
            self.pacer = Pacer::for_display(self.video.vsync, hz, self.rate);
            let rate = hz.map_or("unknown".to_owned(), |hz| format!("{hz:.2} Hz"));
            let line = format!(
                "refresh {rate} (board {:.6} Hz): pacing {:?}",
                self.rate.hz(),
                self.pacer.pacing()
            );
            self.driver.note(&line);
        }
    }

    fn step(&mut self, steps: u32) -> bool {
        for _ in 0..steps {
            let state = self.state();
            if !self.driver.step(&mut self.keyboard, &state) {
                self.quit = true;
                return false;
            }
        }
        let video = self.driver.video();
        let rate_changed = self.driver.frame_rate() != self.rate;
        if video != self.video || rate_changed {
            let repace = video.vsync != self.video.vsync || rate_changed;
            self.video = video;
            let max_scale = fit_scale_for(self.monitor, video.canvas, video.screen, video.aspect);
            if let Some(gpu) = &mut self.gpu {
                gpu.apply_argb(video, max_scale);
            }
            self.choose_pacing(repace);
        }
        self.want_look();
        self.tune_look();
        if steps > 0 {
            if let Some(gpu) = &mut self.gpu {
                gpu.set_panel(self.driver.panel());
            }
        }
        true
    }

    fn redraw(&mut self) {
        let Some(gpu) = &mut self.gpu else { return };
        if gpu.config.width == 0 || gpu.config.height == 0 {
            return;
        }
        let latency = frame_latency(gpu.look.is_some());
        if latency != gpu.config.desired_maximum_frame_latency {
            gpu.config.desired_maximum_frame_latency = latency;
            gpu.reconfigure = true;
        }
        if std::mem::take(&mut gpu.reconfigure) {
            gpu.configure();
        }
        let texture = match gpu.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                gpu.configure();
                return;
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => {
                let rate = self.rate;
                let idle = self
                    .idle
                    .get_or_insert_with(|| Pacer::new(Pacing::Clock, rate));
                let steps = idle.steps(self.start.elapsed());
                self.step(steps);
                return;
            }
        };
        if self.idle.take().is_some() {
            self.pacer = Pacer::new(self.pacer.pacing(), self.rate);
        }
        let acquired = Instant::now();
        let now = self.start.elapsed();
        let steps = self.pacer.steps(now);
        self.stats
            .present(now, steps, self.refresh_hz.and_then(refresh_period));
        if steps > 0 && self.video.vsync && self.video.frame_delay_ms > 0 {
            wait_until(acquired + Duration::from_millis(u64::from(self.video.frame_delay_ms)));
        }
        let worked = Instant::now();
        if !self.step(steps) {
            return;
        }
        self.take_look();
        let Some(gpu) = &mut self.gpu else { return };
        if steps > 0 {
            gpu.upload_argb(self.driver.frame());
        }
        let drawn = gpu.draw(texture, true);
        self.stats.work(worked.elapsed());
        if let Err(error) = drawn {
            let id = self
                .gpu
                .as_mut()
                .and_then(|g| g.look.take())
                .map(|l| l.id)
                .unwrap_or_default();
            self.look_event(LookEvent::Failed { id, error });
        }
    }
}

impl ApplicationHandler for ArgbApp<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let monitor = event_loop
            .primary_monitor()
            .map(|m| (m.size().width, m.size().height));
        let size = windowed_size(
            self.video.scale,
            self.video.canvas,
            self.video.screen,
            self.video.aspect,
            fit_scale_for(monitor, self.video.canvas, self.video.screen, self.video.aspect),
        );
        match Gpu::open(
            event_loop,
            &self.title,
            self.video.fullscreen,
            self.video.vsync,
            size,
            self.win32_icon.as_deref(),
            true,
        ) {
            Ok(mut gpu) => {
                gpu.aspect = self.video.aspect;
                gpu.canvas_size = self.video.canvas;
                gpu.canvas_screen = self.video.screen;
                let line = format!("adapter {}", gpu.adapter);
                self.gpu = Some(gpu);
                self.driver.note(&line);
                self.choose_pacing(true);
                self.want_look();
                if let Some(gpu) = &self.gpu {
                    gpu.window.request_redraw();
                }
            }
            Err(e) => {
                self.error = Some(e);
                event_loop.exit();
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &mut self.gpu {
                    gpu.resize(size);
                }
                self.choose_pacing(false);
            }
            WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. } => {
                self.choose_pacing(false)
            }
            WindowEvent::Focused(focused) => self.keyboard.focus(focused),
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => {
                let pressed = event.state == ElementState::Pressed;
                if pressed
                    && !is_synthetic
                    && self.keyboard.room_code_key(&event.logical_key, event.repeat)
                {
                    return;
                }
                self.keyboard
                    .key(event.physical_key, pressed, event.repeat);
                if pressed {
                    self.keyboard
                        .text(&event.logical_key, event.text.as_deref(), event.repeat);
                }
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                if let Some(gpu) = &self.gpu {
                    gpu.window.request_redraw();
                }
            }
            _ => {}
        }
        if self.quit || self.limit.is_some_and(|l| self.start.elapsed() >= l) {
            event_loop.exit();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let minimised = self
            .gpu
            .as_ref()
            .is_some_and(|g| g.config.width == 0 || g.config.height == 0);
        if minimised {
            let rate = self.rate;
            let idle = self
                .idle
                .get_or_insert_with(|| Pacer::new(Pacing::Clock, rate));
            let steps = idle.steps(self.start.elapsed());
            self.step(steps);
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(4),
            ));
        } else {
            event_loop.set_control_flow(ControlFlow::Poll);
        }
        if self.quit || self.limit.is_some_and(|l| self.start.elapsed() >= l) {
            event_loop.exit();
        }
    }
}

const CANVAS_SHADER: &str = r#"
struct Place { rect: vec4<f32> };
@group(0) @binding(0) var frame: texture_2d<f32>;
@group(0) @binding(1) var<uniform> place: Place;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i & 2u) * 2 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn span(at: f32, size: f32, extent: f32) -> vec3<f32> {
    let left = at * size / extent;
    let right = (at + 1.0) * size / extent;
    let last = size - 1.0;
    let first = min(floor(left), last);
    let edge = first + 1.0;
    if (right <= edge) {
        return vec3<f32>(first, first, 1.0);
    }
    return vec3<f32>(first, min(edge, last), (edge - left) / (right - left));
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(frame));
    let inside = floor(at.xy) - place.rect.xy;
    if (any(inside < vec2<f32>(0.0)) || any(inside >= place.rect.zw)) {
        return vec4<f32>(0.0, 0.0, 0.0, 1.0);
    }
    let sx = span(inside.x, size.x, place.rect.z);
    let sy = span(inside.y, size.y, place.rect.w);
    let a = textureLoad(frame, vec2<i32>(i32(sx.x), i32(sy.x)), 0).rgb;
    if (sx.z >= 1.0 && sy.z >= 1.0) {
        return vec4<f32>(a, 1.0);
    }
    let b = textureLoad(frame, vec2<i32>(i32(sx.y), i32(sy.x)), 0).rgb;
    let c = textureLoad(frame, vec2<i32>(i32(sx.x), i32(sy.y)), 0).rgb;
    let d = textureLoad(frame, vec2<i32>(i32(sx.y), i32(sy.y)), 0).rgb;
    let top = mix(b, a, sx.z);
    let bottom = mix(d, c, sx.z);
    return vec4<f32>(mix(bottom, top, sy.z), 1.0);
}
"#;

const SHELL_SHADER: &str = r#"
@group(0) @binding(0) var shell: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i & 2u) * 2 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let size = vec2<i32>(textureDimensions(shell));
    let p = vec2<i32>(floor(at.xy));
    if (p.x >= size.x || p.y >= size.y) {
        return vec4<f32>(0.0);
    }
    return textureLoad(shell, p, 0);
}
"#;

struct Gpu {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    adapter: String,
    adapter_info: wgpu::AdapterInfo,
    modes: Vec<wgpu::PresentMode>,
    reconfigure: bool,
    look: Option<Look>,
    aspect: Aspect,
    canvas_size: (u32, u32),
    canvas_screen: (u32, u32),
    canvas: Layer,
    canvas_place: wgpu::Buffer,
    canvas_shown: bool,
    argb_bytes: Vec<u8>,
    shell: Layer,
    shell_serial: Option<u64>,
    shell_shown: bool,
    panel: PanelLayer,
    panel_open: bool,
}

impl Gpu {
    fn open(
        event_loop: &ActiveEventLoop,
        title: &str,
        fullscreen: bool,
        vsync: bool,
        windowed: PhysicalSize<u32>,
        win32_icon: Option<&str>,
        bgra_canvas: bool,
    ) -> Result<Gpu, String> {
        let mut attributes = Window::default_attributes()
            .with_title(title)
            .with_min_inner_size(PhysicalSize::new(MIN_SURFACE_SIZE.0, MIN_SURFACE_SIZE.1));
        #[cfg(target_os = "windows")]
        if let Some(icon_name) = win32_icon {
            use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
            use winit::window::Icon;
            let caption = Icon::from_resource_name(icon_name, Some(PhysicalSize::new(16, 16)));
            let taskbar = Icon::from_resource_name(icon_name, None);
            attributes = attributes
                .with_window_icon(caption.ok())
                .with_taskbar_icon(taskbar.ok());
        }
        #[cfg(not(target_os = "windows"))]
        let _ = win32_icon;

        attributes = if fullscreen {
            attributes.with_fullscreen(Some(Fullscreen::Borderless(None)))
        } else {
            attributes.with_inner_size(windowed)
        };
        let window = Arc::new(
            event_loop
                .create_window(attributes)
                .map_err(|e| format!("window: {e}"))?,
        );
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .map_err(|e| format!("graphics adapter: {e}"))?;
        let info = adapter.get_info();
        let adapter_name = format!("{} ({:?})", info.name, info.backend);
        let mut limits = wgpu::Limits::default();
        limits.max_inter_stage_shader_variables = adapter.limits().max_inter_stage_shader_variables;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("cps-host"),
            required_features: wanted_features() & adapter.features(),
            required_limits: limits,
            ..wgpu::DeviceDescriptor::default()
        }))
        .map_err(|e| format!("graphics device: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .or_else(|| caps.formats.first().copied())
            .ok_or("the surface offers no format")?;
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: Default::default(),
            width: size.width,
            height: size.height,
            present_mode: present_mode(vsync, &caps.present_modes),
            desired_maximum_frame_latency: frame_latency(false),
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
        };
        if size.width > 0 && size.height > 0 {
            surface.configure(&device, &config);
        }
        let canvas_place = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("canvas place"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let canvas_fmt = match (bgra_canvas, format.is_srgb()) {
            (true, true) => wgpu::TextureFormat::Bgra8UnormSrgb,
            (true, false) => wgpu::TextureFormat::Bgra8Unorm,
            (false, true) => wgpu::TextureFormat::Rgba8UnormSrgb,
            (false, false) => wgpu::TextureFormat::Rgba8Unorm,
        };
        let canvas = Layer::new(
            &device,
            format,
            canvas_fmt,
            CANVAS_SHADER,
            None,
            Some(&canvas_place),
            DEFAULT_CANVAS,
        );
        let shell_fmt = if format.is_srgb() {
            wgpu::TextureFormat::Rgba8UnormSrgb
        } else {
            wgpu::TextureFormat::Rgba8Unorm
        };
        let shell = Layer::new(
            &device,
            format,
            shell_fmt,
            SHELL_SHADER,
            Some(wgpu::BlendState::ALPHA_BLENDING),
            None,
            (1, 1),
        );
        let panel = PanelLayer::new(&device, format);
        panel.place(&queue, (size.width, size.height));
        Ok(Gpu {
            window,
            surface,
            device,
            queue,
            config,
            adapter: adapter_name,
            adapter_info: info,
            modes: caps.present_modes,
            reconfigure: false,
            look: None,
            aspect: Aspect::default(),
            canvas_size: DEFAULT_CANVAS,
            canvas_screen: DEFAULT_SCREEN,
            canvas,
            canvas_place,
            canvas_shown: false,
            argb_bytes: Vec::new(),
            shell,
            shell_serial: None,
            shell_shown: false,
            panel,
            panel_open: false,
        })
    }

    fn set_vsync(&mut self, vsync: bool) {
        let mode = present_mode(vsync, &self.modes);
        if mode != self.config.present_mode {
            self.config.present_mode = mode;
            self.configure();
        }
    }

    fn apply_argb(&mut self, video: ArgbVideoMode, max_scale: u32) {
        let mode = present_mode(video.vsync, &self.modes);
        if mode != self.config.present_mode {
            self.config.present_mode = mode;
            self.reconfigure = true;
        }
        let changed = self.aspect != video.aspect
            || self.canvas_size != video.canvas
            || self.canvas_screen != video.screen;
        self.aspect = video.aspect;
        self.canvas_size = video.canvas;
        self.canvas_screen = video.screen;
        if video.fullscreen {
            if self.window.fullscreen().is_none() {
                self.window.set_fullscreen(Some(Fullscreen::Borderless(None)));
            }
        } else {
            if self.window.fullscreen().is_some() {
                self.window.set_fullscreen(None);
            }
            let size = windowed_size(video.scale, video.canvas, video.screen, video.aspect, max_scale);
            if let Some(size) = self.window.request_inner_size(size) {
                self.resize(size);
                return;
            }
        }
        if changed {
            self.place();
        }
    }

    fn resize(&mut self, size: PhysicalSize<u32>) {
        self.config.width = size.width;
        self.config.height = size.height;
        self.configure();
    }

    fn configure(&mut self) {
        if self.config.width > 0 && self.config.height > 0 {
            self.surface.configure(&self.device, &self.config);
            self.place();
        }
    }

    fn rect(&self) -> PictureRect {
        let r = picture_rect_for(
            (self.config.width, self.config.height),
            self.canvas_size,
            self.canvas_screen,
            self.aspect,
        );
        if self.panel_open {
            beside_panel(r, self.config.width, self.panel.side())
        } else {
            r
        }
    }

    fn place(&self) {
        place_canvas(&self.queue, &self.canvas_place, self.rect());
        self.panel.place(&self.queue, (self.config.width, self.config.height));
    }

    fn set_panel(&mut self, panel: Option<&Panel>) {
        let (size, side) = (self.panel.size(), self.panel.side());
        if let Some(panel) = panel {
            self.panel.upload(&self.device, &self.queue, panel);
        }
        let moved = panel.is_some() && (self.panel.size(), self.panel.side()) != (size, side);
        if panel.is_some() != self.panel_open || moved {
            self.panel_open = panel.is_some();
            self.place();
        }
    }

    fn upload_rgbx_and_shell(&mut self, canvas: Option<Canvas>, shell: Option<Shell>) {
        self.canvas_shown = canvas.is_some();
        if let Some(c) = canvas {
            if c.rgbx.len() == (c.width * c.height * 4) as usize && c.width > 0 && c.height > 0 {
                self.canvas.upload(
                    &self.device,
                    &self.queue,
                    (c.width, c.height),
                    c.rgbx,
                    Some(&self.canvas_place),
                );
                self.canvas_size = (c.width, c.height);
                self.canvas_screen = c.screen;
                self.place();
                if let Some(look) = &mut self.look {
                    look.upload_rgbx(&self.device, &self.queue, (c.width, c.height), c.rgbx);
                }
            } else {
                self.canvas_shown = false;
            }
        }
        self.shell_shown = shell.is_some();
        if let Some(s) = shell {
            if s.rgba.len() != (s.width * s.height * 4) as usize || s.width == 0 || s.height == 0 {
                self.shell_shown = false;
            } else if self.shell_serial != Some(s.serial) || self.shell.size != (s.width, s.height)
            {
                self.shell
                    .upload(&self.device, &self.queue, (s.width, s.height), s.rgba, None);
                self.shell_serial = Some(s.serial);
            }
        }
    }

    fn upload_argb(&mut self, frame: ArgbFrame) {
        self.canvas_shown = true;
        self.argb_bytes.resize(frame.argb.len() * 4, 0);
        for (out, px) in self.argb_bytes.as_chunks_mut::<4>().0.iter_mut().zip(frame.argb) {
            *out = px.to_le_bytes();
        }
        self.canvas.upload(
            &self.device,
            &self.queue,
            (frame.width, frame.height),
            &self.argb_bytes,
            Some(&self.canvas_place),
        );
        self.canvas_size = (frame.width, frame.height);
        self.canvas_screen = frame.screen;
        self.place();
        if let Some(look) = &mut self.look {
            look.upload_argb(&self.device, &self.queue, (frame.width, frame.height), frame.argb);
        }
    }

    fn draw(&mut self, texture: wgpu::SurfaceTexture, draw_panel: bool) -> Result<(), String> {
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let shell = self.shell_shown.then_some(&self.shell);
        let mut failed = None;
        let rect = self.rect();
        if let Some(look) = self
            .look
            .as_mut()
            .filter(|l| self.canvas_shown && l.has_picture())
        {
            let scope = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
            let mut through = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("look"),
                });
            let drawn = look.draw(&self.device, &self.queue, &mut through, &view, rect);
            if shell.is_some() {
                draw_layers(&mut through, &view, None, shell, false);
            }
            if draw_panel && self.panel_open {
                self.panel.draw(&mut through, &view);
            }
            let commands = through.finish();
            let error = pollster::block_on(scope.pop());
            match (drawn, error) {
                (Ok(()), None) => {
                    self.queue.submit([commands]);
                    self.window.pre_present_notify();
                    self.queue.present(texture);
                    return Ok(());
                }
                (Err(e), _) => failed = Some(e),
                (Ok(()), Some(e)) => failed = Some(format!("drawing the look: {e}")),
            }
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("picture"),
            });
        draw_layers(
            &mut encoder,
            &view,
            self.canvas_shown.then_some(&self.canvas),
            shell,
            true,
        );
        if draw_panel && self.panel_open {
            self.panel.draw(&mut encoder, &view);
        }
        self.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        self.queue.present(texture);
        failed.map_or(Ok(()), Err)
    }
}

fn draw_layers(
    encoder: &mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    canvas: Option<&Layer>,
    shell: Option<&Layer>,
    clear: bool,
) {
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("picture"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: if clear {
                    wgpu::LoadOp::Clear(wgpu::Color::BLACK)
                } else {
                    wgpu::LoadOp::Load
                },
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    for layer in [canvas, shell].into_iter().flatten() {
        layer.draw(&mut pass);
    }
}

fn place_canvas(queue: &wgpu::Queue, place: &wgpu::Buffer, rect: PictureRect) {
    let values = [
        rect.origin.0 as f32,
        rect.origin.1 as f32,
        rect.size.0 as f32,
        rect.size.1 as f32,
    ];
    let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
    queue.write_buffer(place, 0, &bytes);
}

/// Render a [`Canvas`] off-screen into an RGBX byte buffer of `surface` pixels.
pub fn draw_off_screen(
    surface: (u32, u32),
    canvas: Canvas,
    aspect: Aspect,
    look: Option<&std::path::Path>,
) -> Result<Vec<u8>, String> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN | wgpu::Backends::DX12,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .map_err(|e| format!("graphics adapter: {e}"))?;
    let mut limits = wgpu::Limits::default();
    limits.max_inter_stage_shader_variables = adapter.limits().max_inter_stage_shader_variables;
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("off screen"),
        required_features: wanted_features() & adapter.features(),
        required_limits: limits,
        ..wgpu::DeviceDescriptor::default()
    }))
    .map_err(|e| format!("graphics device: {e}"))?;

    let format = wgpu::TextureFormat::Rgba8Unorm;
    let (w, h) = (surface.0.max(1), surface.1.max(1));
    let row = (w * 4).div_ceil(256) * 256;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("off screen"),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(row * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let size = (canvas.width, canvas.height);
    let rect = picture_rect_for((w, h), size, canvas.screen, aspect);
    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("off screen"),
    });
    match look {
        Some(preset) => {
            let chain = crate::look::load(preset, &device, &queue, &adapter.get_info())?;
            let mut look = Look::new("off screen", chain, &device, format);
            look.upload_rgbx(&device, &queue, size, canvas.rgbx);
            look.draw(&device, &queue, &mut encoder, &view, rect)?;
        }
        None => {
            let place = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("canvas place"),
                size: 16,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut layer = Layer::new(
                &device,
                format,
                format,
                CANVAS_SHADER,
                None,
                Some(&place),
                size,
            );
            layer.upload(&device, &queue, size, canvas.rgbx, Some(&place));
            place_canvas(&queue, &place, rect);
            draw_layers(&mut encoder, &view, Some(&layer), None, true);
        }
    }
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &target,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([encoder.finish()]);
    readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .map_err(|e| format!("waiting for the picture: {e}"))?;
    let bytes = readback
        .slice(..)
        .get_mapped_range()
        .map_err(|e| format!("reading the picture back: {e}"))?
        .to_vec();
    Ok(bytes
        .chunks_exact(row as usize)
        .flat_map(|line| line[..(w * 4) as usize].to_vec())
        .collect())
}

struct Layer {
    pipeline: wgpu::RenderPipeline,
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    format: wgpu::TextureFormat,
    size: (u32, u32),
}

impl Layer {
    fn new(
        device: &wgpu::Device,
        target: wgpu::TextureFormat,
        format: wgpu::TextureFormat,
        shader: &str,
        blend: Option<wgpu::BlendState>,
        uniform: Option<&wgpu::Buffer>,
        size: (u32, u32),
    ) -> Layer {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("layer"),
            source: wgpu::ShaderSource::Wgsl(shader.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("layer"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let (texture, bind_group) = Layer::picture(device, &pipeline, format, uniform, size);
        Layer {
            pipeline,
            texture,
            bind_group,
            format,
            size,
        }
    }

    fn picture(
        device: &wgpu::Device,
        pipeline: &wgpu::RenderPipeline,
        format: wgpu::TextureFormat,
        uniform: Option<&wgpu::Buffer>,
        size: (u32, u32),
    ) -> (wgpu::Texture, wgpu::BindGroup) {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("layer"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(&view),
        }];
        if let Some(uniform) = uniform {
            entries.push(wgpu::BindGroupEntry {
                binding: 1,
                resource: uniform.as_entire_binding(),
            });
        }
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("layer"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &entries,
        });
        (texture, bind_group)
    }

    fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        size: (u32, u32),
        bytes: &[u8],
        uniform: Option<&wgpu::Buffer>,
    ) {
        if size != self.size {
            let (texture, bind_group) =
                Layer::picture(device, &self.pipeline, self.format, uniform, size);
            self.texture = texture;
            self.bind_group = bind_group;
            self.size = size;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size.0 * 4),
                rows_per_image: Some(size.1),
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
    }

    fn draw(&self, pass: &mut wgpu::RenderPass) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn monitor_hz_restores_truncated_ntsc_rates() {
        assert_eq!(monitor_hz(120_000), Some(120.0));
        assert_eq!(monitor_hz(60_000), Some(60.0));
        assert_eq!(monitor_hz(144_000), Some(144.0));
        assert_eq!(monitor_hz(0), None);
        let ntsc = monitor_hz(59_000).unwrap();
        assert!((ntsc - 59.94).abs() < 0.01);
        assert_eq!(
            Pacing::choose(true, Some(ntsc), FrameRate::from_hz(60)),
            Pacing::EveryNth(1)
        );
        assert_eq!(
            Pacing::choose(true, Some(ntsc), FrameRate::new(15_625, 262)),
            Pacing::Clock
        );
    }

    #[test]
    fn present_mode_prefers_immediate_then_mailbox_without_vsync() {
        use wgpu::PresentMode::*;
        assert_eq!(present_mode(true, &[Fifo, Immediate]), Fifo);
        assert_eq!(present_mode(false, &[Fifo, Mailbox, Immediate]), Immediate);
        assert_eq!(present_mode(false, &[Fifo, Mailbox]), Mailbox);
        assert_eq!(present_mode(false, &[Fifo]), Fifo);
    }
}
