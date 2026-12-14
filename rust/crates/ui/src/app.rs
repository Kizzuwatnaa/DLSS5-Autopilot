//! Opening the window: DPI, size and place, the renderer, the fonts, the
//! dark title bar - Shell.__init__'s window half and win.py's calls.

use std::future::Future;
use std::sync::Arc;

use eframe::egui::{self, Vec2};
use eframe::egui_wgpu::{self, wgpu};

use dlss5_core::py::json::J;

use crate::shell::{Shell, TITLE};
use crate::theme::{self as T, px};
use crate::{fonts, win};

/// How the window is opened. Everything None/false is the tool's own start.
#[derive(Clone, Debug, Default)]
pub struct RunOptions {
    /// theme.SCALE, instead of the display's (a capture draws 350% on a 100% display)
    pub scale: Option<f64>,
    /// the client area in physical pixels, instead of the remembered/default one
    pub size: Option<(f32, f32)>,
    /// the window's top-left in physical pixels
    pub pos: Option<(f32, f32)>,
    pub title: Option<String>,
    /// remember size/place/log height in settings.json (off for a capture)
    pub no_persist: bool,
    /// every animation already at its end (a capture)
    pub frozen_motion: bool,
}

pub type Frame = Box<dyn FnMut(&mut Shell, &egui::Context)>;

static OFFSCREEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A harness window opened with DLSS5_OFFSCREEN=1: it must never take focus.
pub fn offscreen() -> bool {
    OFFSCREEN.load(std::sync::atomic::Ordering::Relaxed)
}

struct App {
    shell: Shell,
    styled: bool,
    on_frame: Frame,
    after: Option<Frame>,
    frames: u64,
}

/// Where the window opens. Put the window back the way it was closed (#641:
/// it opened maximised every time, across the whole of a 32:9 display).
/// Maximised is also the answer when nothing was remembered.
///
/// LIMITS: the size is kept only while it fits the desktop, and the place
/// only while the title bar would still be on it - a display that was
/// unplugged since must not leave the window where nobody can reach it.
/// (size, place, maximised)
pub type Placement = (Option<(i64, i64)>, Option<(i64, i64)>, bool);

pub fn restore(was: &J, sw: i32, sh: i32, desk: (i32, i32, i32, i32)) -> Placement {
    let J::Dict(d) = was else { return (None, None, true) };
    let zoomed = |default: bool| d.get_str("zoomed").map(|v| v.truthy()).unwrap_or(default);
    let mut vals = [0i64; 4];
    for (i, k) in ["w", "h", "x", "y"].iter().enumerate() {
        match d.get_str(k).map(|v| v.to_int()) {
            Some(Ok(n)) => match n.to_i64() {
                Some(v) => vals[i] = v,
                None => return (None, None, zoomed(true)), // OverflowError
            },
            _ => return (None, None, zoomed(true)), // KeyError, TypeError, ValueError
        }
    }
    let [w, h, x, y] = vals;
    let (vx, vy) = (desk.0 as i64, desk.1 as i64);
    let (vw, vh) = ((sw as i64).max(desk.2 as i64), (sh as i64).max(desk.3 as i64));
    let (mut size, mut pos) = (None, None);
    if (200..=vw).contains(&w) && (200..=vh).contains(&h) {
        size = Some((w, h));
        let reachable = vx <= x + w - 120 && x + 120 <= vx + vw && vy <= y && y + 40 <= vy + vh;
        if reachable {
            pos = Some((x, y));
        }
    }
    (size, pos, zoomed(false))
}

/// Open the window and run until it closes. `setup` adds the pages;
/// `on_frame` runs before every frame (route the shell's events there).
pub fn run(opts: RunOptions, setup: impl FnOnce(&mut Shell, &egui::Context) + 'static, on_frame: Frame) -> eframe::Result {
    run_with(opts, setup, on_frame, None)
}

/// `run`, with `after` called once the shell has drawn the frame (overlays
/// that must register their controls after the kit's begin()).
pub fn run_with(opts: RunOptions, setup: impl FnOnce(&mut Shell, &egui::Context) + 'static, on_frame: Frame,
                after: Option<Frame>) -> eframe::Result {
    win::dpi_aware();
    let native = win::system_dpi() as f64 / 96.0;
    T::set_scale(opts.scale.map(|s| s * 96.0).unwrap_or(win::system_dpi() as f64));
    let (sw, sh) = win::screen();
    let (swf, shf) = (sw as f32, sh as f32);
    let mut size = Vec2::new(px(1400.0).min((swf * 0.95).floor()), px(900.0).min((shf * 0.9).floor()));
    let min = Vec2::new(px(900.0).min((swf * 0.6).floor()), px(620.0).min((shf * 0.5).floor()));
    let mut pos = None;
    let mut zoomed = false;
    if let Some((w, h)) = opts.size {
        size = Vec2::new(w, h);
    } else {
        let was = dlss5_prefs::get("window", J::Null).unwrap_or(J::Null);
        let (s, p, z) = restore(&was, sw, sh, win::desktop());
        if let Some((w, h)) = s {
            size = Vec2::new(w as f32, h as f32);
        }
        pos = p.map(|(x, y)| egui::pos2(x as f32, y as f32));
        zoomed = z;
    }
    if let Some((x, y)) = opts.pos {
        pos = Some(egui::pos2(x, y));
    }
    // DLSS5_OFFSCREEN=1, honoured only by a harness start (no_persist): the
    // window opens at -30000,-30000 and never activates, so a check run does
    // not pop up over the person's screen. PrintWindow still captures it.
    let offscreen = opts.no_persist && std::env::var("DLSS5_OFFSCREEN").as_deref() == Ok("1");
    OFFSCREEN.store(offscreen, std::sync::atomic::Ordering::Relaxed);
    if offscreen {
        pos = Some(egui::pos2(-30000.0, -30000.0));
    }
    // the builder takes logical sizes; the window is laid out in physical ones
    let l = |v: f32| v / native as f32;
    let mut vb = egui::ViewportBuilder::default()
        .with_title(opts.title.clone().unwrap_or_else(|| TITLE.to_string()))
        .with_inner_size(Vec2::new(l(size.x), l(size.y)))
        .with_min_inner_size(Vec2::new(l(min.x.min(size.x)), l(min.y.min(size.y))))
        .with_maximized(zoomed)
        .with_active(!offscreen);
    if let Some(p) = pos {
        vb = vb.with_position(egui::pos2(l(p.x), l(p.y)));
    }
    if let Some((rgba, w, h)) = win::icon_rgba() {
        vb = vb.with_icon(Arc::new(egui::IconData { rgba, width: w, height: h }));
    }
    let mut wgpu_options = egui_wgpu::WgpuConfiguration::default();
    if let egui_wgpu::WgpuSetup::CreateNew(c) = &mut wgpu_options.wgpu_setup {
        // OpenGL first, then Direct3D 12 (WARP, Windows' software device,
        // where there is no working driver). Measured on the 4060 Ti, idle /
        // with the scanned library, working set / private MB: D3D12 181/221
        // and 195/233, wgpu's OpenGL 95/131 and 107/131 (glow 85/94, but no
        // fallback once its context fails). Never Vulkan: this tool installs
        // a global Vulkan layer (ReShade) and must not hook its own window.
        // DLSS5_WGPU_BACKEND=dx12|gl keeps one of the two (a driver whose
        // OpenGL draws wrong).
        // One backend per instance: an instance holding both loads both
        // drivers (D3D12 + OpenGL together measured 153/207).
        c.instance_descriptor.backends = match std::env::var("DLSS5_WGPU_BACKEND").unwrap_or_default().as_str() {
            "dx12" => wgpu::Backends::DX12,
            "gl" => wgpu::Backends::GL,
            _ if std::env::var_os("WGPU_ADAPTER_NAME").is_none() && hardware_gl() => wgpu::Backends::GL,
            _ => wgpu::Backends::DX12,
        };
        c.power_preference = wgpu::PowerPreference::None;
        // a window of flat shapes and a few covers: the allocator's small
        // blocks, not its large ones (DLSS5_WGPU_PERF=1 gives the default back)
        if std::env::var_os("DLSS5_WGPU_PERF").is_none() {
            let base = c.device_descriptor.clone();
            c.device_descriptor = Arc::new(move |a: &wgpu::Adapter| wgpu::DeviceDescriptor {
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                ..base(a)
            });
        }
        // wgpu's own convention: WGPU_ADAPTER_NAME picks the adapter by name
        // (a check forces WARP, "Microsoft Basic Render Driver", with it)
        let want = std::env::var("WGPU_ADAPTER_NAME").ok().filter(|s| !s.is_empty()).map(|s| s.to_lowercase());
        c.native_adapter_selector = Some(Arc::new(move |adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>| {
            let names: Vec<String> = adapters.iter().map(|a| a.get_info().name).collect();
            let hit = match &want {
                Some(w) => adapters.iter().find(|a| a.get_info().name.to_lowercase().contains(w.as_str())).cloned(),
                None => adapters
                    .iter()
                    .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
                    .filter_map(|a| {
                        let i = a.get_info();
                        adapter_rank(i.backend, i.device_type).map(|r| (r, a))
                    })
                    .min_by_key(|(r, _)| *r)
                    .map(|(_, a)| a.clone()),
            };
            match hit {
                Some(a) => {
                    let i = a.get_info();
                    crate::rt_log(&format!("window adapter: {} ({:?}, {:?})", i.name, i.backend, i.device_type));
                    Ok(a)
                }
                None => Err(format!("no adapter to draw the window with among {names:?}")),
            }
        }));
    }
    let options = eframe::NativeOptions {
        viewport: vb,
        renderer: eframe::Renderer::Wgpu,
        wgpu_options,
        persist_window: false,
        centered: pos.is_none() && !zoomed,
        ..Default::default()
    };
    let no_persist = opts.no_persist;
    let frozen = opts.frozen_motion;
    eframe::run_native(
        "dlss5-autopilot",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            fonts::install(&ctx);
            style(&ctx);
            ctx.set_pixels_per_point(1.0);
            win::write_ico(); // beside settings.json, wherever that was pointed
            let mut shell = Shell::new();
            shell.persist = !no_persist;
            shell.kit.motion.frozen = frozen;
            setup(&mut shell, &ctx);
            Ok(Box::new(App { shell, styled: false, on_frame, after, frames: 0 }))
        }),
    )
}

/// Real input, through egui's own event path, one event per frame: what a
/// check sends instead of calling a handler (the Tk lesson: a handler
/// called by hand proves the handler, not the behaviour).
pub fn inject(ctx: &egui::Context, events: Vec<egui::Event>) {
    let key = egui::Id::unique("dlss5-injected");
    let mut q: std::collections::VecDeque<egui::Event> = ctx.data_mut(|d| d.get_temp(key).unwrap_or_default());
    q.extend(events);
    ctx.data_mut(|d| d.insert_temp(key, q));
    ctx.request_repaint();
}

/// egui's own widgets in the window's look: the text box's caret and
/// selection, the log's scrollbar.
fn style(ctx: &egui::Context) {
    ctx.global_style_mut(|s| {
        let v = &mut s.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = T::BG.c();
        v.window_fill = T::SURF2.c();
        v.extreme_bg_color = T::SURF.c();
        v.text_cursor.stroke = egui::Stroke::new(px(2.0).max(1.0), T::AMBER.c());
        v.selection.bg_fill = T::AMBER.c();
        v.selection.stroke = egui::Stroke::new(1.0, T::BG.c());
        v.override_text_color = None;
        v.widgets.inactive.bg_fill = T::LINE.c();
        v.widgets.inactive.fg_stroke.color = T::LINE.c();
        v.widgets.hovered.bg_fill = T::MUTED.c();
        v.widgets.hovered.fg_stroke.color = T::MUTED.c();
        v.widgets.active.bg_fill = T::MUTED.c();
        v.widgets.active.fg_stroke.color = T::MUTED.c();
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        s.spacing.scroll.bar_width = px(3.0);
        s.spacing.scroll.floating_width = px(3.0);
        s.spacing.scroll.floating_allocated_width = 0.0;
        s.spacing.scroll.foreground_color = false;
        s.interaction.tooltip_delay = 0.45;
    });
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if (ctx.pixels_per_point() - 1.0).abs() > f32::EPSILON {
            // one point per physical pixel: every length is theme.px()'s
            ctx.set_pixels_per_point(1.0);
        }
        if !self.styled && self.frames > 0 {
            if let Some(hwnd) = win::own_window(&ctx.input(|i| i.viewport().title.clone()).unwrap_or_else(|| TITLE.into())) {
                win::dark_titlebar(hwnd);
                self.styled = true;
            }
        }
        self.frames += 1;
        if ctx.input(|i| i.viewport().close_requested()) {
            self.shell.closing();
        }
        (self.on_frame)(&mut self.shell, &ctx);
        self.shell.frame(ui);
        if let Some(a) = self.after.as_mut() {
            a(&mut self.shell, &ctx);
        }
    }

    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // one queued event per frame, as a person's input arrives
        let key = egui::Id::unique("dlss5-injected");
        let mut q: std::collections::VecDeque<egui::Event> = ctx.data_mut(|d| d.get_temp(key).unwrap_or_default());
        if let Some(e) = q.pop_front() {
            raw.events.push(e);
            ctx.request_repaint();
        }
        ctx.data_mut(|d| d.insert_temp(key, q));
    }

    fn clear_color(&self, _v: &egui::Visuals) -> [f32; 4] {
        T::BG.c().to_normalized_gamma_f32()
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

/// Whether this machine has an OpenGL driver wgpu can draw with (not GDI's
/// software 1.1, not llvmpipe). The probe instance is dropped before the
/// window's own is made.
fn hardware_gl() -> bool {
    let inst = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::GL,
        flags: wgpu::InstanceFlags::from_build_config(),
        backend_options: wgpu::BackendOptions::default(),
        memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
        display: None,
    });
    let mut fut = std::pin::pin!(inst.enumerate_adapters(wgpu::Backends::GL));
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    // native enumeration is synchronous: the future is ready on its first poll
    let std::task::Poll::Ready(adapters) = fut.as_mut().poll(&mut cx) else { return false };
    adapters.iter().any(|a| {
        let i = a.get_info();
        adapter_rank(i.backend, i.device_type) == Some(0)
    })
}

/// The window's adapter order: a hardware OpenGL driver (the least memory),
/// then a hardware Direct3D 12 one, then any other Direct3D 12 adapter
/// (WARP, Windows' software device, on a machine without a driver). A
/// software OpenGL (GDI's 1.1, llvmpipe) is never used.
pub fn adapter_rank(backend: wgpu::Backend, kind: wgpu::DeviceType) -> Option<u8> {
    let hw = !matches!(kind, wgpu::DeviceType::Cpu);
    match backend {
        wgpu::Backend::Gl if hw => Some(0),
        wgpu::Backend::Dx12 if hw => Some(1),
        wgpu::Backend::Dx12 => Some(2),
        _ => None,
    }
}

#[cfg(test)]
mod adapter_tests {
    use super::*;
    use wgpu::{Backend as B, DeviceType as D};

    #[test]
    fn opengl_first_then_d3d12_then_warp() {
        assert_eq!(adapter_rank(B::Gl, D::DiscreteGpu), Some(0));
        assert_eq!(adapter_rank(B::Dx12, D::DiscreteGpu), Some(1));
        assert_eq!(adapter_rank(B::Dx12, D::IntegratedGpu), Some(1));
        assert_eq!(adapter_rank(B::Dx12, D::Cpu), Some(2));
        assert_eq!(adapter_rank(B::Gl, D::Cpu), None);
        assert_eq!(adapter_rank(B::Vulkan, D::DiscreteGpu), None);
    }
}
