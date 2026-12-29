mod canvas;
mod gpu;
mod image_asset;
pub mod paragraph;
pub mod scroll;
mod text;
mod textures;

use std::{error::Error, sync::Arc, time::Instant};
use winit::{
    application::ApplicationHandler,
    dpi::{LogicalSize, PhysicalPosition},
    event::{ElementState, MouseButton, MouseScrollDelta, TouchPhase, WindowEvent},
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop},
    keyboard::{Key, NamedKey},
    window::{Window, WindowId},
};

pub use canvas::Canvas;
use gpu::Gpu;
pub use image_asset::{Image, decode_data_url};
use scroll::{ScrollInput, ScrollKey, ScrollMotion, ScrollOptions, ScrollPhase, Scrollbar};
pub use text::{Font, TextLayout};

pub const INITIAL_WIDTH: f32 = 640.0;

pub struct Viewport {
    pub width: f32,
    pub height: f32,
    pub scroll: f32,
}

#[derive(Clone, Copy)]
pub enum PointerEvent {
    Press([f32; 2]),
    Move([f32; 2]),
    Release([f32; 2]),
    Cancel,
}

pub trait View {
    fn content_height(&self, width: f32) -> f32;
    /// Return `Some` if a nested scroll view owns the input; the value requests a frame.
    fn scroll(
        &mut self,
        _input: ScrollInput,
        _cursor: Option<[f32; 2]>,
        _viewport: &Viewport,
        _now: Instant,
    ) -> Option<bool> {
        None
    }
    /// Advance native nested motion before requesting visible list ranges.
    fn advance_scroll(&mut self, _now: Instant) -> bool {
        false
    }
    /// Commit any layout-dependent updates before drawing the current viewport.
    fn prepare(&mut self, _viewport: &Viewport) -> Result<(), Box<dyn Error>> {
        Ok(())
    }
    /// Register a wake callback for work completed off the UI thread.
    fn set_redraw(&mut self, _redraw: std::sync::Arc<dyn Fn() + Send + Sync>) {}
    /// Paint the visible view and return true if another animation frame is needed.
    fn paint(&mut self, canvas: &mut Canvas, viewport: Viewport, now: Instant) -> bool;
    /// Handle a primary mouse button event. Return true to request a redraw.
    fn pointer(
        &mut self,
        _event: PointerEvent,
        _viewport: Viewport,
    ) -> Result<bool, Box<dyn Error>> {
        Ok(false)
    }
}

pub fn run(title: &str, view: impl View) -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::<()>::with_user_event().build()?;
    event_loop.set_control_flow(ControlFlow::Wait);
    let proxy = event_loop.create_proxy();
    let mut view = view;
    view.set_redraw(Arc::new(move || {
        let _ = proxy.send_event(());
    }));
    let mut app = App {
        title,
        view,
        gpu: None,
        canvas: Canvas::default(),
        scroll: ScrollMotion::default(),
        scroll_drag: None,
        cursor: None,
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.error.map_or(Ok(()), Err)
}

struct App<'a, V> {
    title: &'a str,
    view: V,
    gpu: Option<Gpu>,
    canvas: Canvas,
    scroll: ScrollMotion,
    scroll_drag: Option<f32>,
    cursor: Option<PhysicalPosition<f64>>,
    error: Option<Box<dyn Error>>,
}

impl<V: View> ApplicationHandler for App<'_, V> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gpu.is_some() {
            return;
        }
        let init = || -> Result<Gpu, Box<dyn Error>> {
            let window = Arc::new(
                event_loop.create_window(
                    Window::default_attributes()
                        .with_title(self.title)
                        .with_inner_size(LogicalSize::new(INITIAL_WIDTH, 480.0))
                        .with_min_inner_size(LogicalSize::new(384, 200)),
                )?,
            );
            pollster::block_on(Gpu::new(window, event_loop.owned_display_handle()))
        };
        match init() {
            Ok(gpu) => {
                gpu.window.request_redraw();
                self.gpu = Some(gpu);
            }
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: ()) {
        if let Some(gpu) = &self.gpu {
            gpu.window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(gpu) = self.gpu.as_mut().filter(|gpu| gpu.window.id() == id) else {
            return;
        };
        let scale = gpu.window.scale_factor();
        let logical_size = gpu.window.inner_size().to_logical::<f32>(scale);
        let pointer = match event {
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(position);
                let p = position.to_logical::<f32>(scale);
                Some(PointerEvent::Move([p.x, p.y]))
            }
            WindowEvent::CursorLeft { .. } | WindowEvent::Focused(false) => {
                self.cursor = None;
                Some(PointerEvent::Cancel)
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => Some(match self.cursor.map(|p| p.to_logical::<f32>(scale)) {
                Some(p) if state == ElementState::Pressed => PointerEvent::Press([p.x, p.y]),
                Some(p) => PointerEvent::Release([p.x, p.y]),
                None => PointerEvent::Cancel,
            }),
            _ => None,
        };
        if let Some(pointer) = pointer {
            let viewport = Viewport {
                width: logical_size.width,
                height: logical_size.height,
                scroll: self.scroll.position(),
            };
            if root_scrollbar(
                &mut self.scroll,
                &mut self.scroll_drag,
                pointer,
                &self.view,
                &viewport,
            ) {
                gpu.window.request_redraw();
                return;
            }
            match self.view.pointer(pointer, viewport) {
                Ok(true) => gpu.window.request_redraw(),
                Ok(false) => {}
                Err(error) => {
                    self.error = Some(error);
                    event_loop.exit();
                }
            }
            return;
        }
        let mut viewport = Viewport {
            width: logical_size.width,
            height: logical_size.height,
            scroll: self.scroll.position(),
        };
        let cursor = self.cursor.map(|p| {
            let p = p.to_logical::<f32>(scale);
            [p.x, p.y]
        });
        let scroll_input = match &event {
            WindowEvent::MouseWheel { delta, phase, .. } => Some(match delta {
                MouseScrollDelta::LineDelta(_, y) => ScrollInput::Wheel(-y),
                MouseScrollDelta::PixelDelta(p) => ScrollInput::Pixels {
                    delta: -p.to_logical::<f32>(scale).y,
                    phase: match phase {
                        TouchPhase::Started => ScrollPhase::Start,
                        TouchPhase::Moved => ScrollPhase::Move,
                        TouchPhase::Ended | TouchPhase::Cancelled => ScrollPhase::End,
                    },
                },
            }),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.logical_key {
                    Key::Named(NamedKey::ArrowUp) => Some(ScrollKey::Up),
                    Key::Named(NamedKey::ArrowDown) => Some(ScrollKey::Down),
                    Key::Named(NamedKey::PageUp) => Some(ScrollKey::PageUp),
                    Key::Named(NamedKey::PageDown) => Some(ScrollKey::PageDown),
                    Key::Named(NamedKey::Home) => Some(ScrollKey::Home),
                    Key::Named(NamedKey::End) => Some(ScrollKey::End),
                    _ => None,
                }
                .map(ScrollInput::Key)
            }
            _ => None,
        };
        if let Some(input) = scroll_input {
            let now = Instant::now();
            let changed = self
                .view
                .scroll(input, cursor, &viewport, now)
                .unwrap_or_else(|| {
                    let max = (self.view.content_height(viewport.width) - viewport.height).max(0.0);
                    self.scroll.constrain(max);
                    self.scroll
                        .input(input, viewport.height, max, ROOT_SCROLL, now)
                });
            if changed {
                gpu.window.request_redraw();
            }
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                gpu.resize(size);
                gpu.window.request_redraw();
            }
            WindowEvent::Occluded(false) | WindowEvent::ScaleFactorChanged { .. } => {
                gpu.window.request_redraw()
            }
            WindowEvent::RedrawRequested
                if logical_size.width > 0.0 && logical_size.height > 0.0 =>
            {
                let now = Instant::now();
                let content = self.view.content_height(viewport.width);
                self.scroll.constrain((content - viewport.height).max(0.0));
                let scrolling = self.scroll.tick(now) | self.view.advance_scroll(now);
                viewport.scroll = self.scroll.position();
                if let Err(error) = self.view.prepare(&viewport) {
                    self.error = Some(error);
                    event_loop.exit();
                    return;
                }
                let content = self.view.content_height(viewport.width);
                self.scroll.constrain((content - viewport.height).max(0.0));
                viewport.scroll = self.scroll.position();
                let bar = Scrollbar::new(
                    [0.0, 0.0, viewport.width, viewport.height],
                    content,
                    viewport.scroll,
                );
                self.canvas
                    .begin(viewport.width, viewport.height, scale as f32);
                let animating = self.view.paint(&mut self.canvas, viewport, now);
                if let Some(bar) = bar {
                    bar.paint(&mut self.canvas);
                }
                match gpu.draw(&self.canvas, scrolling || animating) {
                    Ok(()) => {}
                    Err(error) => {
                        self.error = Some(error);
                        event_loop.exit();
                    }
                }
            }
            _ => {}
        }
    }
}

const ROOT_SCROLL: ScrollOptions = ScrollOptions {
    line_height: 52.0,
    smooth_wheel: true,
};

fn root_scrollbar(
    scroll: &mut ScrollMotion,
    drag: &mut Option<f32>,
    event: PointerEvent,
    view: &impl View,
    viewport: &Viewport,
) -> bool {
    let (point, anchor) = match event {
        PointerEvent::Press(point) if point[0] >= viewport.width - 12.0 => (point, None),
        PointerEvent::Move(point) if drag.is_some() => (point, *drag),
        PointerEvent::Release(_) if drag.is_some() => {
            *drag = None;
            return true;
        }
        PointerEvent::Cancel => {
            *drag = None;
            return false;
        }
        _ => return false,
    };
    let content = view.content_height(viewport.width);
    let bar = Scrollbar::new(
        [0.0, 0.0, viewport.width, viewport.height],
        content,
        viewport.scroll,
    );
    if let Some(bar) = bar
        && let Some(anchor) = anchor.or_else(|| bar.grab(point))
    {
        *drag = Some(anchor);
        scroll.jump(bar.offset(point[1], anchor), content - viewport.height);
        return true;
    }
    drag.take().is_some()
}
