use std::{
    collections::HashMap,
    error::Error,
    io,
    sync::atomic::{AtomicU64, Ordering},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use image::{ImageFormat, ImageReader, Limits};
use resvg::{
    tiny_skia,
    usvg::{self, roxmltree},
};

type AssetError = Box<dyn Error + Send + Sync>;
const MAX_IMAGE_DIMENSION: u32 = 2048;
const MAX_SVG_BYTES: usize = 512 * 1024;
const MAX_SVG_NODES: u32 = 8192;
const MAX_SVG_DEPTH: u32 = 24;
const SVG_NS: &str = "http://www.w3.org/2000/svg";

pub struct Image {
    pub(crate) id: u64,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) rgba: Vec<u8>,
}

impl Image {
    pub fn size(&self) -> [u32; 2] {
        [self.width, self.height]
    }

    fn new([width, height]: [u32; 2], rgba: Vec<u8>) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(0);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            width,
            height,
            rgba,
        }
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AssetError> {
        let mut reader = ImageReader::new(io::Cursor::new(bytes)).with_guessed_format()?;
        if !matches!(
            reader.format(),
            Some(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP)
        ) {
            return Err(io::Error::other("expected a PNG, JPEG or WebP image").into());
        }
        let mut limits = Limits::default();
        limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
        limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
        limits.max_alloc = Some(32 * 1024 * 1024);
        reader.limits(limits);
        let buffer = reader.decode()?.into_rgba8();
        Ok(Self::new(
            [buffer.width(), buffer.height()],
            buffer.into_raw(),
        ))
    }

    /// Load a Vite inlined image, including percent-encoded SVG data URLs.
    pub fn decode_inline(source: &str) -> Result<Vec<u8>, AssetError> {
        let Some((_, data)) = source
            .strip_prefix("data:")
            .and_then(|source| source.split_once(','))
            .filter(|(meta, _)| {
                !meta.ends_with(";base64")
                    && meta
                        .split(';')
                        .next()
                        .is_some_and(|mime| mime.eq_ignore_ascii_case("image/svg+xml"))
            })
        else {
            return decode_data_url(source);
        };
        if data.len() > MAX_SVG_BYTES * 3 {
            return Err(io::Error::other("SVG is larger than 512 KiB").into());
        }
        let mut encoded = data.bytes();
        let mut bytes = Vec::with_capacity(data.len().min(MAX_SVG_BYTES));
        while let Some(byte) = encoded.next() {
            if bytes.len() == MAX_SVG_BYTES {
                return Err(io::Error::other("SVG is larger than 512 KiB").into());
            }
            let byte = if byte == b'%' {
                let hex = |byte: u8| (byte as char).to_digit(16);
                match (encoded.next().and_then(hex), encoded.next().and_then(hex)) {
                    (Some(high), Some(low)) => ((high << 4) | low) as u8,
                    _ => {
                        return Err(
                            io::Error::other("invalid percent escape in SVG data URL").into()
                        );
                    }
                }
            } else {
                byte
            };
            bytes.push(byte);
        }
        Ok(bytes)
    }

    pub fn parse_svg(bytes: &[u8]) -> Result<usvg::Tree, AssetError> {
        if bytes.len() > MAX_SVG_BYTES {
            return Err(io::Error::other("SVG is larger than 512 KiB").into());
        }
        let xml = roxmltree::Document::parse_with_options(
            std::str::from_utf8(bytes)?,
            roxmltree::ParsingOptions {
                nodes_limit: MAX_SVG_NODES,
                ..Default::default()
            },
        )?;
        check_svg_expansion(&xml)?;
        let tree = usvg::Tree::from_xmltree(
            &xml,
            &usvg::Options {
                max_depth: MAX_SVG_DEPTH,
                ..Default::default()
            },
            &usvg::Resolvers {
                // In particular, the default string resolver tries to read local files.
                // Ignore nested image sources, including data URIs, to bound decoding.
                image_href: usvg::ImageHrefResolver {
                    resolve_data: Box::new(|_, _, _, _| None),
                    resolve_string: Box::new(|_, _, _| None),
                },
            },
        )?;
        if [tree.size().width(), tree.size().height()]
            .into_iter()
            .any(|dimension| !(0.001..=16_384.0).contains(&dimension))
        {
            return Err(io::Error::other("SVG viewport dimensions are out of range").into());
        }
        Ok(tree)
    }

    /// Quantize the longer edge for cache reuse while retaining the SVG's aspect ratio.
    pub fn svg_bucket(tree: &usvg::Tree, [width, height]: [u32; 2]) -> u32 {
        let size = tree.size();
        let longest = size.width().max(size.height());
        let scale = (width as f32 / size.width()).max(height as f32 / size.height());
        ((scale * longest).ceil() as u32)
            .clamp(32, MAX_IMAGE_DIMENSION)
            .next_power_of_two()
    }

    pub fn from_svg(tree: &usvg::Tree, bucket: u32) -> Result<Self, AssetError> {
        let size = tree.size();
        let scale = bucket.clamp(1, MAX_IMAGE_DIMENSION) as f32 / size.width().max(size.height());
        let width = (size.width() * scale).round().max(1.0) as u32;
        let height = (size.height() * scale).round().max(1.0) as u32;
        let mut pixmap = tiny_skia::Pixmap::new(width, height)
            .ok_or_else(|| io::Error::other("could not allocate SVG raster"))?;
        let transform = tiny_skia::Transform::from_scale(
            width as f32 / size.width(),
            height as f32 / size.height(),
        );
        resvg::render(tree, transform, &mut pixmap.as_mut());
        Ok(Self::new([width, height], pixmap.take_demultiplied()))
    }
}

/// Limit local `<use>` expansion before usvg materializes a copy of each instance.
fn check_svg_expansion(xml: &roxmltree::Document<'_>) -> Result<(), AssetError> {
    let uses = |node: roxmltree::Node<'_, '_>| node.has_tag_name((SVG_NS, "use"));
    if !xml.descendants().any(uses) {
        return Ok(());
    }
    let mut ids = HashMap::new();
    for node in xml.descendants() {
        if let Some(id) = node.attribute("id") {
            ids.entry(id).or_insert(node);
        }
    }

    // Memoize by remaining depth as one definition can be reached at different depths.
    fn cost<'a, 'input: 'a>(
        node: roxmltree::Node<'a, 'input>,
        depth: u32,
        ids: &HashMap<&str, roxmltree::Node<'a, 'input>>,
        memo: &mut HashMap<(roxmltree::NodeId, u32), u32>,
    ) -> Option<u32> {
        if depth > MAX_SVG_DEPTH {
            return None;
        }
        let key = (node.id(), depth);
        if let Some(&value) = memo.get(&key) {
            return Some(value);
        }
        let mut value = 1;
        if node.has_tag_name((SVG_NS, "use")) {
            let href = node
                .attributes()
                .find(|attr| attr.name() == "href" && attr.namespace().is_none())
                .map(|attr| attr.value())
                .or_else(|| node.attribute(("http://www.w3.org/1999/xlink", "href")));
            if let Some(target) = href
                .and_then(|href| href.trim_start().strip_prefix('#'))
                .and_then(|id| ids.get(id.split(' ').next().unwrap_or_default()))
            {
                value += cost(*target, depth + 2, ids, memo)?;
            }
        } else {
            for child in node.children().filter(roxmltree::Node::is_element) {
                value += cost(child, depth + 1, ids, memo)?;
                if value > MAX_SVG_NODES {
                    return None;
                }
            }
        }
        if value > MAX_SVG_NODES {
            return None;
        }
        memo.insert(key, value);
        Some(value)
    }

    cost(xml.root_element(), 0, &ids, &mut HashMap::new())
        .map(|_| ())
        .ok_or_else(|| io::Error::other("SVG local references are too complex").into())
}

/// Decode a Vite-inlined `data:` asset without reading files or making requests.
pub fn decode_data_url(source: &str) -> Result<Vec<u8>, AssetError> {
    let Some((meta, data)) = source
        .strip_prefix("data:")
        .and_then(|source| source.split_once(','))
    else {
        return Err(
            io::Error::other("expected a base64 data URL (import the asset through Vite)").into(),
        );
    };
    if !meta.ends_with(";base64") || data.len() > 8 * 1024 * 1024 {
        return Err(io::Error::other("asset must be base64 and at most 6 MiB decoded").into());
    }
    Ok(STANDARD.decode(data)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_and_oversized_assets() {
        assert!(decode_data_url("https://example.org/test.png").is_err());
        assert!(decode_data_url("data:image/png;base64,**").is_err());
        assert!(Image::from_bytes(b"this is not a PNG").is_err());
        assert!(Image::from_bytes(&png_with_oversized_width()).is_err());
        assert!(Image::parse_svg(b"<svg").is_err());
        assert!(Image::parse_svg(&vec![b' '; MAX_SVG_BYTES + 1]).is_err());
        assert!(
            Image::parse_svg(
                br#"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="1"/>"#
            )
            .is_err()
        );
        assert!(Image::parse_svg(br#"<!DOCTYPE svg [<!ENTITY ext SYSTEM "file:///unavailable">]><svg xmlns="http://www.w3.org/2000/svg">&ext;</svg>"#).is_err());
    }

    fn png_with_oversized_width() -> Vec<u8> {
        use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};
        let mut png = Vec::new();
        PngEncoder::new(&mut png)
            .write_image(
                &vec![0; (MAX_IMAGE_DIMENSION + 1) as usize],
                MAX_IMAGE_DIMENSION + 1,
                1,
                ExtendedColorType::L8,
            )
            .unwrap();
        png
    }

    #[test]
    fn decodes_base64_and_percent_encoded_inline_svgs() {
        let svg = b"<svg xmlns='http://www.w3.org/2000/svg' id='one+two'/>";
        let encoded = "data:image/svg+xml;charset=utf-8,%3csvg xmlns='http://www.w3.org/2000/svg' id='one+two'/%3E";
        assert_eq!(Image::decode_inline(encoded).unwrap(), svg);
        let base64 = format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg));
        assert_eq!(Image::decode_inline(&base64).unwrap(), svg);
        assert!(Image::decode_inline("data:image/svg+xml,%3").is_err());
    }

    #[test]
    fn rejects_exponentially_expanding_local_references() {
        use std::fmt::Write;
        let mut svg = format!(r#"<svg xmlns="{SVG_NS}" viewBox="0 0 10 10"><defs><g id="g0">"#);
        for _ in 0..32 {
            svg.push_str(r#"<rect width="1" height="1"/>"#);
        }
        svg.push_str("</g>");
        for index in 1..=5 {
            write!(svg, r##"<g id="g{index}">"##).unwrap();
            for _ in 0..4 {
                write!(svg, r##"<use href="#g{}"/>"##, index - 1).unwrap();
            }
            svg.push_str("</g>");
        }
        svg.push_str(r##"</defs><use href="#g5"/></svg>"##);
        assert!(Image::parse_svg(svg.as_bytes()).is_err());
    }

    #[test]
    fn vector_raster_preserves_alpha_and_local_fragments() {
        let tree = Image::parse_svg(
            br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 4 2">
            <defs><rect id="block" width="2" height="2" fill="#ff0000" fill-opacity="0.5"/></defs>
            <use href="#block"/>
        </svg>"##,
        )
        .unwrap();
        let image = Image::from_svg(&tree, 8).unwrap();
        assert_eq!(image.size(), [8, 4]);
        assert_eq!(&image.rgba[..3], &[255, 0, 0]);
        assert!((127..=128).contains(&image.rgba[3]));
        assert_eq!(&image.rgba[16..20], &[0, 0, 0, 0]);
    }

    #[test]
    fn vector_ignores_linked_and_nested_images() {
        let nested = STANDARD.encode(br#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2"><rect width="2" height="2"/></svg>"#);
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/ui/src/landscape.png")
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;");
        let source = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="2">
            <image href="{file}" width="2" height="2"/>
            <image href="https://example.org/not-an-svg-resource.svg" width="2" height="2"/>
            <image href="data:image/svg+xml;base64,{nested}" width="2" height="2"/>
        </svg>"#
        );
        let tree = Image::parse_svg(source.as_bytes()).unwrap();
        assert!(tree.root().children().is_empty());
        let image = Image::from_svg(&tree, 2).unwrap();
        assert_eq!(image.rgba, [0; 16]);
    }
}
