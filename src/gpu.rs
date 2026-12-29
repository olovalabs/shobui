use std::{error::Error, mem::size_of, sync::Arc};

use bytemuck::{Pod, Zeroable};
use wgpu::CurrentSurfaceTexture;
use winit::{dpi::PhysicalSize, event_loop::OwnedDisplayHandle, window::Window};

use crate::{
    Canvas,
    canvas::Draw,
    textures::{TextureKey, Textures},
};

fn intersects([x, y, width, height]: [f32; 4], [left, top, right, bottom]: [f32; 4]) -> bool {
    x < right && y < bottom && x + width > left && y + height > top
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Quad {
    bounds: [f32; 4],
    uv: [f32; 4],
    clip: [f32; 4],
    shape: [f32; 4],
    color: [u8; 4],
    mode: u32,
}

#[derive(Default)]
struct Batch {
    quads: Vec<Quad>,
    textures: Vec<(TextureKey, u32)>,
}

impl Batch {
    fn push(&mut self, quad: Quad, texture: Option<TextureKey>) {
        let key = texture
            .or_else(|| self.textures.last().map(|(key, _)| *key))
            .unwrap_or(TextureKey::Atlas(0));
        if self
            .textures
            .last()
            .is_none_or(|(previous, _)| *previous != key)
        {
            self.textures.push((key, self.quads.len() as u32));
        }
        self.quads.push(quad);
    }
}

pub(crate) struct Gpu {
    pub window: Arc<Window>,
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    pipeline: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
    textures: Textures,
    batch: Batch,
}

impl Gpu {
    pub async fn new(
        window: Arc<Window>,
        display: OwnedDisplayHandle,
    ) -> Result<Self, Box<dyn Error>> {
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(display)),
        );
        let surface = instance.create_surface(window.clone())?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                required_limits: wgpu::Limits::downlevel_defaults()
                    .using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                ..Default::default()
            })
            .await?;

        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or("GPU does not support this window surface")?;
        let linear = config.format.remove_srgb_suffix();
        if surface.get_capabilities(&adapter).formats.contains(&linear) {
            config.format = linear;
        }
        config.desired_maximum_frame_latency = 1;
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("UI quads"),
            source: wgpu::ShaderSource::Wgsl(include_str!("ui.wgsl").into()),
        });
        let textures = Textures::new(&device);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("UI pipeline layout"),
            bind_group_layouts: &[Some(&textures.layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("UI quads"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: size_of::<Quad>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4, 4 => Unorm8x4, 5 => Uint32],
                })],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: config.format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::TriangleStrip, ..Default::default() },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let instances = Self::instance_buffer(&device, 256 * size_of::<Quad>() as u64);
        Ok(Self {
            window,
            instance,
            surface,
            device,
            queue,
            config,
            pipeline,
            instances,
            textures,
            batch: Batch::default(),
        })
    }

    fn instance_buffer(device: &wgpu::Device, size: u64) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("UI instances"),
            size,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    pub fn resize(&mut self, size: PhysicalSize<u32>) {
        let PhysicalSize { width, height } = size;
        if width != 0 && height != 0 && (width, height) != (self.config.width, self.config.height) {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    fn prepare(&mut self, canvas: &Canvas) {
        self.textures.begin(&self.device);
        self.batch.quads.clear();
        self.batch.textures.clear();
        let [sx, sy] = canvas.clip_scale;
        let ratio = canvas.pixel_ratio;
        for &(bounds, ref draw) in &canvas.draws {
            let [left, top, right, bottom] = bounds;
            if left >= right || top >= bottom {
                continue;
            }
            let clip = [
                left * sx - 1.0,
                bottom * sy + 1.0,
                right * sx - 1.0,
                top * sy + 1.0,
            ];
            let quad = |[x, y, width, height]: [f32; 4], uv, color, mode, radius: f32| {
                let radius = radius.clamp(0.0, width.min(height) * 0.5);
                Quad {
                    bounds: [x * sx - 1.0, y * sy + 1.0, width * sx, height * sy],
                    uv,
                    color,
                    mode,
                    clip,
                    shape: [width, height, radius, 0.5 / ratio],
                }
            };
            match draw {
                Draw::Solid {
                    bounds,
                    color,
                    radius,
                } => {
                    if intersects(*bounds, [left, top, right, bottom]) {
                        self.batch
                            .push(quad(*bounds, [0.0; 4], *color, 0, *radius), None);
                    }
                }
                Draw::Image {
                    bounds,
                    uv,
                    image,
                    radius,
                } => {
                    if !intersects(*bounds, [left, top, right, bottom]) {
                        continue;
                    }
                    let key = self.textures.image(&self.device, &self.queue, image);
                    self.batch
                        .push(quad(*bounds, *uv, [255; 4], 2, *radius), Some(key));
                }
                Draw::Text {
                    baseline: [x, y],
                    font,
                    layout,
                    size,
                    color,
                } => {
                    let ppem = (size * ratio).round().clamp(1.0, 256.0) as u16;
                    let physical = ratio.recip();
                    let raster_scale = if size * ratio > 256.0 {
                        size / 256.0
                    } else {
                        physical
                    };
                    let x = (x * ratio).round() * physical;
                    let y = (y * ratio).round() * physical;
                    for position in &layout.glyphs {
                        let glyph =
                            self.textures
                                .glyph(&self.device, &self.queue, font, position.id, ppem);
                        let [_, _, w, h] = glyph.region;
                        if w == 0 {
                            continue;
                        }
                        let left = x + position.x + glyph.left as f32 * raster_scale;
                        let top = y + position.y + glyph.top as f32 * raster_scale;
                        let glyph_bounds =
                            [left, top, w as f32 * raster_scale, h as f32 * raster_scale];
                        if !intersects(glyph_bounds, bounds) {
                            continue;
                        }
                        self.batch.push(
                            quad(glyph_bounds, glyph.uv(), *color, 1, 0.0),
                            Some(TextureKey::Atlas(glyph.page)),
                        );
                    }
                }
            }
        }
    }

    pub fn draw(&mut self, canvas: &Canvas, animate: bool) -> Result<(), Box<dyn Error>> {
        let frame = match self.surface.get_current_texture() {
            // A suboptimal image is still presentable. Resize and Outdated handle
            // reconfiguration; discarding every such image can starve redraws.
            CurrentSurfaceTexture::Success(frame) | CurrentSurfaceTexture::Suboptimal(frame) => {
                frame
            }
            CurrentSurfaceTexture::Occluded => return Ok(()),
            CurrentSurfaceTexture::Timeout => {
                self.window.request_redraw();
                return Ok(());
            }
            CurrentSurfaceTexture::Outdated => {
                self.surface.configure(&self.device, &self.config);
                self.window.request_redraw();
                return Ok(());
            }
            CurrentSurfaceTexture::Lost => {
                self.surface = self.instance.create_surface(self.window.clone())?;
                self.surface.configure(&self.device, &self.config);
                self.window.request_redraw();
                return Ok(());
            }
            CurrentSurfaceTexture::Validation => return Err("GPU surface validation failed".into()),
        };
        self.prepare(canvas);
        self.textures.trim_images();
        let bytes = bytemuck::cast_slice(&self.batch.quads);
        if bytes.len() as u64 > self.instances.size() {
            self.instances =
                Self::instance_buffer(&self.device, bytes.len().next_power_of_two() as u64);
        }
        if !bytes.is_empty() {
            self.queue.write_buffer(&self.instances, 0, bytes);
        }

        let view = frame.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            for (i, &(texture, start)) in self.batch.textures.iter().enumerate() {
                let end = self
                    .batch
                    .textures
                    .get(i + 1)
                    .map_or(self.batch.quads.len() as u32, |&(_, start)| start);
                pass.set_bind_group(0, self.textures.bind(texture), &[]);
                pass.draw(0..4, start..end);
            }
        }
        self.queue.submit(Some(encoder.finish()));
        self.window.pre_present_notify();
        self.queue.present(frame);
        if animate {
            self.window.request_redraw();
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::intersects;

    #[test]
    fn viewport_culls_fully_clipped_quads_but_keeps_partial_coverage() {
        let clip = [10.0, 20.0, 60.0, 55.0];
        assert!(!intersects([0.0, 0.0, 9.0, 25.0], clip));
        assert!(!intersects([10.0, 55.0, 50.0, 22.0], clip));
        assert!(intersects([0.0, 52.0, 30.0, 22.0], clip));
        assert!(intersects([55.0, 15.0, 35.0, 12.0], clip));
    }
}
