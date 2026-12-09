use std::path::Path;

use anyhow::Context;
use image::imageops::FilterType;
use image::{DynamicImage, ImageEncoder, ImageReader};

use crate::encode_b64;

#[derive(Debug)]
pub struct RenderedImage {
    pub width: u32,
    pub height: u32,
    pub thumbhash: String,
}

pub fn render_image(
    input: &Path,
    thumbnail: &Path,
    preview: &Path,
    thumb_edge: u32,
    preview_edge: u32,
    jpeg_quality: u8,
    orientation: Option<u32>,
) -> anyhow::Result<RenderedImage> {
    let img = ImageReader::open(input)
        .with_context(|| format!("open {}", input.display()))?
        .with_guessed_format()
        .context("guess image format")?
        .decode()
        .context("decode image")?;
    let img = apply_orientation(img, orientation.unwrap_or(1));
    let (width, height) = (img.width(), img.height());

    if let Some(parent) = thumbnail.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if let Some(parent) = preview.parent() {
        std::fs::create_dir_all(parent)?;
    }

    let (tw, th) = fit(width, height, thumb_edge.max(1));
    let thumb = img.resize(tw, th, FilterType::Triangle);
    thumb
        .save(thumbnail)
        .with_context(|| format!("write thumbnail {}", thumbnail.display()))?;

    let (pw, ph) = fit(width, height, preview_edge.max(1));
    let preview_img = img.resize(pw, ph, FilterType::Triangle);
    write_jpeg(&preview_img, preview, jpeg_quality)?;

    let (hw, hh) = fit(width, height, 100);
    let hash_img = img.resize(hw, hh, FilterType::Triangle).to_rgba8();
    let hash = thumbhash::rgba_to_thumb_hash(
        hash_img.width() as usize,
        hash_img.height() as usize,
        hash_img.as_raw(),
    );
    Ok(RenderedImage {
        width,
        height,
        thumbhash: encode_b64(&hash),
    })
}

fn write_jpeg(img: &DynamicImage, path: &Path, quality: u8) -> anyhow::Result<()> {
    let rgb = img.to_rgb8();
    let file = std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(file, quality.clamp(1, 100));
    encoder
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            image::ExtendedColorType::Rgb8,
        )
        .context("encode jpeg")?;
    Ok(())
}

fn fit(width: u32, height: u32, max_edge: u32) -> (u32, u32) {
    let long = width.max(height).max(1);
    if long <= max_edge {
        return (width.max(1), height.max(1));
    }
    let scale = max_edge as f32 / long as f32;
    let w = ((width as f32) * scale).round().max(1.0) as u32;
    let h = ((height as f32) * scale).round().max(1.0) as u32;
    (w, h)
}

fn apply_orientation(img: DynamicImage, orientation: u32) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn fit_does_not_upscale() {
        assert_eq!(fit(100, 50, 250), (100, 50));
    }

    #[test]
    fn fit_limits_the_long_edge() {
        assert_eq!(fit(4000, 2000, 250), (250, 125));
        assert_eq!(fit(1440, 1440, 1440), (1440, 1440));
    }
}
