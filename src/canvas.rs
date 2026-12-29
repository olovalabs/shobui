use std::sync::Arc;

use crate::{Font, Image, TextLayout};

pub(crate) enum Draw {
    Solid {
        bounds: [f32; 4],
        color: [u8; 4],
        radius: f32,
    },
    Text {
        baseline: [f32; 2],
        font: Arc<Font>,
        layout: Arc<TextLayout>,
        size: f32,
        color: [u8; 4],
    },
    Image {
        bounds: [f32; 4],
        uv: [f32; 4],
        image: Arc<Image>,
        radius: f32,
    },
}

#[derive(Default)]
pub struct Canvas {
    pub(crate) draws: Vec<([f32; 4], Draw)>,
    clip: [f32; 4],
    pub(crate) clip_scale: [f32; 2],
    pub(crate) pixel_ratio: f32,
}

impl Canvas {
    pub(crate) fn begin(&mut self, width: f32, height: f32, pixel_ratio: f32) {
        self.draws.clear();
        self.clip_scale = [2.0 / width, -2.0 / height];
        self.pixel_ratio = pixel_ratio;
        self.clip = [0.0, 0.0, width, height];
    }

    pub fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, color: [u8; 4]) {
        self.rounded_rect([x, y, width, height], 0.0, color);
    }

    pub fn rounded_rect(&mut self, bounds: [f32; 4], radius: f32, color: [u8; 4]) {
        if bounds[2] > 0.0 && bounds[3] > 0.0 {
            self.draws.push((
                self.clip,
                Draw::Solid {
                    bounds,
                    color,
                    radius,
                },
            ));
        }
    }

    pub fn pixel_ratio(&self) -> f32 {
        self.pixel_ratio
    }

    pub fn with_clip<T>(&mut self, [x, y, w, h]: [f32; 4], draw: impl FnOnce(&mut Self) -> T) -> T {
        let original = self.clip;
        self.clip = [
            x.max(original[0]),
            y.max(original[1]),
            (x + w).min(original[2]),
            (y + h).min(original[3]),
        ];
        let result = draw(self);
        self.clip = original;
        result
    }

    pub fn text(&mut self, x: f32, y: f32, text: &str, size: f32, color: [u8; 4]) {
        let font = Font::builtin();
        let layout = Arc::new(font.layout(text, size));
        self.shaped_text([x, y + layout.ascent], &font, &layout, size, color);
    }

    pub fn shaped_text(
        &mut self,
        baseline: [f32; 2],
        font: &Arc<Font>,
        layout: &Arc<TextLayout>,
        size: f32,
        color: [u8; 4],
    ) {
        if !layout.glyphs.is_empty() {
            self.draws.push((
                self.clip,
                Draw::Text {
                    baseline,
                    font: font.clone(),
                    layout: layout.clone(),
                    size,
                    color,
                },
            ));
        }
    }

    /// Draw an image using a normalized `[u, v, width, height]` source rectangle.
    pub fn image(&mut self, bounds: [f32; 4], uv: [f32; 4], image: &Arc<Image>) {
        self.rounded_image(bounds, uv, 0.0, image);
    }

    pub fn rounded_image(
        &mut self,
        bounds: [f32; 4],
        uv: [f32; 4],
        radius: f32,
        image: &Arc<Image>,
    ) {
        if bounds[2] > 0.0 && bounds[3] > 0.0 {
            self.draws.push((
                self.clip,
                Draw::Image {
                    bounds,
                    uv,
                    image: image.clone(),
                    radius,
                },
            ));
        }
    }
}
