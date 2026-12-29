use std::{
    collections::HashMap,
    sync::{Arc, Weak},
};

use crate::{Font, Image};

const ATLAS: u32 = 1024;
const IMAGE_CACHE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextureKey {
    Atlas(usize),
    Image(u64),
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Glyph {
    pub(crate) page: usize,
    pub(crate) region: [u32; 4],
    pub(crate) left: i32,
    pub(crate) top: i32,
}

impl Glyph {
    pub(crate) fn uv(self) -> [f32; 4] {
        self.region.map(|v| v as f32 / ATLAS as f32)
    }
}

struct Texture {
    texture: wgpu::Texture,
    bind: wgpu::BindGroup,
}

struct Page {
    gpu: Texture,
    x: u32,
    y: u32,
    row: u32,
}

impl Page {
    fn place(&mut self, width: u32, height: u32) -> Option<[u32; 4]> {
        let w = width + 2;
        let h = height + 2;
        if w > ATLAS || h > ATLAS {
            return None;
        }
        if self.x + w > ATLAS {
            self.x = 0;
            self.y += self.row;
            self.row = 0;
        }
        if self.y + h > ATLAS {
            return None;
        }
        let result = [self.x + 1, self.y + 1, width, height];
        self.x += w;
        self.row = self.row.max(h);
        Some(result)
    }
}

struct CachedImage {
    owner: Weak<Image>,
    gpu: Texture,
    used: u64,
    bytes: usize,
}

pub(crate) struct Textures {
    pub(crate) layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    pages: Vec<Page>,
    glyphs: HashMap<(u64, u16, u16), Glyph>,
    images: HashMap<u64, CachedImage>,
    image_bytes: usize,
    frame: u64,
}

impl Textures {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("UI texture layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let mut textures = Self {
            layout,
            sampler,
            pages: Vec::new(),
            glyphs: HashMap::new(),
            images: HashMap::new(),
            image_bytes: 0,
            frame: 0,
        };
        textures.add_page(device);
        textures
    }

    pub(crate) fn begin(&mut self, device: &wgpu::Device) {
        self.frame += 1;
        self.retain_images(|image| image.owner.strong_count() > 0);
        // Keep the usual working set. Unusually large frames may add pages, but
        // never leave that peak resident after the next redraw.
        if self.pages.len() > 4 || self.glyphs.len() > 20_000 {
            self.glyphs.clear();
            self.pages.clear();
            self.add_page(device);
        }
    }

    fn retain_images(&mut self, keep: impl Fn(&CachedImage) -> bool) {
        self.images.retain(|_, image| {
            if keep(image) {
                true
            } else {
                self.image_bytes -= image.bytes;
                false
            }
        });
    }

    pub(crate) fn trim_images(&mut self) {
        if self.image_bytes <= IMAGE_CACHE_BYTES {
            return;
        }
        let frame = self.frame;
        // Within budget, retain offscreen images for fast back-scrolling.
        // Under pressure drop only cold images; never evict this frame's quads.
        self.retain_images(|image| image.used == frame);
    }

    fn make_texture(
        &self,
        device: &wgpu::Device,
        width: u32,
        height: u32,
        format: wgpu::TextureFormat,
    ) -> Texture {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("UI texture"),
            size: extent(width, height),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            texture_binding_view_dimension: None,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("UI texture"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        });
        Texture { texture, bind }
    }

    fn add_page(&mut self, device: &wgpu::Device) {
        let gpu = self.make_texture(device, ATLAS, ATLAS, wgpu::TextureFormat::R8Unorm);
        self.pages.push(Page {
            gpu,
            x: 0,
            y: 0,
            row: 0,
        });
    }

    pub(crate) fn glyph(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        font: &Font,
        id: u16,
        size: u16,
    ) -> Glyph {
        let key = (font.id(), id, size);
        if let Some(&glyph) = self.glyphs.get(&key) {
            return glyph;
        }
        let glyph = font.rasterize(id, size as f32);
        let result = if glyph.width == 0
            || glyph.height == 0
            || glyph.width > ATLAS - 2
            || glyph.height > ATLAS - 2
        {
            Glyph::default()
        } else {
            let region = match self
                .pages
                .last_mut()
                .expect("atlas page")
                .place(glyph.width, glyph.height)
            {
                Some(region) => region,
                None => {
                    self.add_page(device);
                    self.pages
                        .last_mut()
                        .unwrap()
                        .place(glyph.width, glyph.height)
                        .unwrap()
                }
            };
            let page = self.pages.len() - 1;
            upload(
                queue,
                &self.pages[page].gpu.texture,
                region,
                1,
                &glyph.alpha,
            );
            Glyph {
                page,
                region,
                left: glyph.left,
                top: glyph.top,
            }
        };
        self.glyphs.insert(key, result);
        result
    }

    pub(crate) fn image(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: &Arc<Image>,
    ) -> TextureKey {
        if let Some(cached) = self.images.get_mut(&image.id) {
            cached.used = self.frame;
        } else {
            let gpu = self.make_texture(
                device,
                image.width,
                image.height,
                wgpu::TextureFormat::Rgba8Unorm,
            );
            upload(
                queue,
                &gpu.texture,
                [0, 0, image.width, image.height],
                4,
                &image.rgba,
            );
            let bytes = image.rgba.len();
            self.image_bytes += bytes;
            self.images.insert(
                image.id,
                CachedImage {
                    owner: Arc::downgrade(image),
                    gpu,
                    bytes,
                    used: self.frame,
                },
            );
        }
        TextureKey::Image(image.id)
    }

    pub(crate) fn bind(&self, key: TextureKey) -> &wgpu::BindGroup {
        match key {
            TextureKey::Atlas(i) => &self.pages[i].gpu.bind,
            TextureKey::Image(i) => &self.images[&i].gpu.bind,
        }
    }
}

fn extent(width: u32, height: u32) -> wgpu::Extent3d {
    wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    }
}

fn upload(
    queue: &wgpu::Queue,
    texture: &wgpu::Texture,
    [x, y, width, height]: [u32; 4],
    bpp: u32,
    data: &[u8],
) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d { x, y, z: 0 },
            aspect: wgpu::TextureAspect::All,
        },
        data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * bpp),
            rows_per_image: None,
        },
        extent(width, height),
    );
}
