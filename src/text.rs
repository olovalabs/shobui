use std::{
    fmt,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicU64, Ordering},
    },
};

use fontdue::FontSettings;
use rustybuzz::{Face, UnicodeBuffer, shape};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
// ABeeZee from https://github.com/google/fonts/tree/main/ofl/abeezee (SIL OFL).
static BUILTIN: LazyLock<Arc<Font>> = LazyLock::new(|| {
    Font::from_bytes(include_bytes!("../assets/ABeeZee-Regular.ttf").to_vec())
        .expect("embedded ABeeZee is valid")
});

#[derive(Debug)]
pub struct FontError;

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("invalid or unsupported OpenType outline font")
    }
}

impl std::error::Error for FontError {}

pub struct Font {
    id: u64,
    bytes: Vec<u8>,
    raster: fontdue::Font,
}

pub struct TextLayout {
    pub glyphs: Vec<PositionedGlyph>,
    pub advance: f32,
    pub ascent: f32,
    pub descent: f32,
}

pub struct PositionedGlyph {
    pub id: u16,
    pub x: f32,
    pub y: f32,
}

pub(crate) struct GlyphBitmap {
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub alpha: Vec<u8>,
}

impl Font {
    pub fn builtin() -> Arc<Self> {
        Arc::clone(&BUILTIN)
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Arc<Self>, FontError> {
        Face::from_slice(&bytes, 0).ok_or(FontError)?;
        let raster = fontdue::Font::from_bytes(bytes.as_slice(), FontSettings::default())
            .map_err(|_| FontError)?;
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        Ok(Arc::new(Self { id, bytes, raster }))
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// Shape one line, including kerning and OpenType substitutions.
    pub fn layout(&self, text: &str, size: f32) -> TextLayout {
        let face = Face::from_slice(&self.bytes, 0).expect("validated font");
        let scale = size / face.units_per_em() as f32;
        let mut unicode = UnicodeBuffer::new();
        unicode.push_str(text);
        unicode.guess_segment_properties();
        let shaped = shape(&face, &[], unicode);
        let mut x = 0;
        let mut y = 0;
        let glyphs = shaped
            .glyph_infos()
            .iter()
            .zip(shaped.glyph_positions())
            .map(|(glyph, pos)| {
                let result = PositionedGlyph {
                    id: glyph.glyph_id as u16,
                    x: (x + pos.x_offset) as f32 * scale,
                    y: -(y + pos.y_offset) as f32 * scale,
                };
                x += pos.x_advance;
                y += pos.y_advance;
                result
            })
            .collect();
        TextLayout {
            glyphs,
            advance: x as f32 * scale,
            ascent: face.ascender() as f32 * scale,
            descent: -face.descender() as f32 * scale,
        }
    }

    pub(crate) fn rasterize(&self, glyph: u16, pixels: f32) -> GlyphBitmap {
        let (metrics, alpha) = self.raster.rasterize_indexed(glyph, pixels);
        GlyphBitmap {
            width: metrics.width as u32,
            height: metrics.height as u32,
            left: metrics.xmin,
            top: -metrics.ymin - metrics.height as i32,
            alpha,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shapes_proportional_advances_and_rasterizes_coverage() {
        let font = Font::builtin();
        let wide = font.layout("WWW", 22.0);
        assert!(wide.advance > font.layout("iii", 22.0).advance * 2.0);
        assert!((font.layout("WWW", 44.0).advance - wide.advance * 2.0).abs() < 0.01);
        let bitmap = font.rasterize(wide.glyphs[0].id, 22.0);
        assert_eq!(bitmap.alpha.len(), (bitmap.width * bitmap.height) as usize);
        assert!(bitmap.alpha.iter().any(|&alpha| (1..255).contains(&alpha)));
    }
}
