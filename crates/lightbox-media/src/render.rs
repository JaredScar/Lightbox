use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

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

#[allow(clippy::too_many_arguments)]
pub fn render_image(
    input: &Path,
    thumbnail: &Path,
    preview: &Path,
    fullsize: Option<&Path>,
    thumb_edge: u32,
    preview_edge: u32,
    thumb_quality: u8,
    jpeg_quality: u8,
    orientation: Option<u32>,
    thumb_progressive: bool,
    preview_progressive: bool,
) -> anyhow::Result<RenderedImage> {
    if vips_on_path() {
        match render_vips(
            input,
            thumbnail,
            preview,
            fullsize,
            thumb_edge,
            preview_edge,
            thumb_quality,
            jpeg_quality,
            thumb_progressive,
            preview_progressive,
        ) {
            Ok(rendered) => return Ok(rendered),
            Err(error) => {
                tracing::warn!(%error, "libvips failed; falling back to the image crate");
            }
        }
    }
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
    if let Some(path) = fullsize {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        write_jpeg(&img, path, jpeg_quality)?;
    }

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

fn vips_on_path() -> bool {
    static PRESENT: OnceLock<bool> = OnceLock::new();
    *PRESENT.get_or_init(|| Command::new("vips").arg("-v").output().is_ok())
}

#[allow(clippy::too_many_arguments)]
fn render_vips(
    input: &Path,
    thumbnail: &Path,
    preview: &Path,
    fullsize: Option<&Path>,
    thumb_edge: u32,
    preview_edge: u32,
    thumb_quality: u8,
    jpeg_quality: u8,
    thumb_progressive: bool,
    preview_progressive: bool,
) -> anyhow::Result<RenderedImage> {
    vips_thumbnail(
        input,
        thumbnail,
        thumb_edge,
        thumb_quality,
        thumb_progressive,
    )?;
    vips_thumbnail(
        input,
        preview,
        preview_edge,
        jpeg_quality,
        preview_progressive,
    )?;
    if let Some(path) = fullsize {
        let edge = vips_dimension(input, "width")
            .zip(vips_dimension(input, "height"))
            .map(|(width, height)| width.max(height).max(1))
            .unwrap_or(preview_edge.max(1));
        vips_thumbnail(input, path, edge, jpeg_quality, preview_progressive)?;
    }
    let (width, height) = image::image_dimensions(input)
        .or_else(|_| image::image_dimensions(preview))
        .unwrap_or((
            vips_dimension(input, "width").unwrap_or(0),
            vips_dimension(input, "height").unwrap_or(0),
        ));
    let hash_path = if thumbnail.is_file() {
        thumbnail
    } else {
        preview
    };
    let hash_img = ImageReader::open(hash_path)
        .with_context(|| format!("open {}", hash_path.display()))?
        .with_guessed_format()
        .context("guess thumbnail format")?
        .decode()
        .context("decode thumbnail for thumbhash")?;
    let (hw, hh) = fit(hash_img.width(), hash_img.height(), 100);
    let hash_img = hash_img.resize(hw, hh, FilterType::Triangle).to_rgba8();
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

fn vips_thumbnail(
    input: &Path,
    output: &Path,
    edge: u32,
    quality: u8,
    progressive: bool,
) -> anyhow::Result<()> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let quality_value = quality.clamp(1, 100);
    let (width, height) = match (
        vips_dimension(input, "width"),
        vips_dimension(input, "height"),
    ) {
        (Some(width), Some(height)) => cover(width, height, edge.max(1)),
        _ => (edge.max(1), edge.max(1)),
    };
    let mut target = output.display().to_string();
    let extension = output
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if extension == "jpg" || extension == "jpeg" {
        let subsample = if quality_value >= 80 { "off" } else { "on" };
        let interlace = if progressive { ",interlace" } else { "" };
        target = format!("{target}[Q={quality_value},subsample-mode={subsample}{interlace}]");
    }
    let width = width.to_string();
    let height = height.to_string();
    let quality = quality_value.to_string();
    let status = Command::new("vips")
        .arg("thumbnail")
        .arg(input)
        .arg(&target)
        .arg(&width)
        .arg("--height")
        .arg(&height)
        .args(["--size", "force", "--Q"])
        .arg(&quality)
        .status()
        .context("run vips thumbnail")?;
    if !status.success() {
        anyhow::bail!("vips thumbnail failed for {}", output.display());
    }
    Ok(())
}

fn vips_dimension(input: &Path, field: &str) -> Option<u32> {
    let output = Command::new("vipsheader")
        .args(["-f", field])
        .arg(input)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()?.trim().parse().ok()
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

/// Sharp `fit: 'outside'` with `withoutEnlargement`: the short edge becomes
/// `edge` when the image is larger, and a smaller image is left alone.
fn cover(width: u32, height: u32, edge: u32) -> (u32, u32) {
    let short = width.min(height).max(1);
    if short <= edge {
        return (width.max(1), height.max(1));
    }
    let scale = edge as f32 / short as f32;
    let next_width = ((width as f32) * scale).round().max(1.0) as u32;
    let next_height = ((height as f32) * scale).round().max(1.0) as u32;
    (next_width, next_height)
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
