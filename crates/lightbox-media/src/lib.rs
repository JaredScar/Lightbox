//! Media paths, checksums, thumbnails, exiftool, and ffmpeg.
//!
//! Directory layout matches Immich v3.4.2 `StorageCore` (AGPL-3.0, immich-app/immich):
//! `{media}/{folder}/{ownerId}/{name[0..2]}/{name[2..4]}/{file}`.

mod exiftool;
mod ffmpeg;
mod render;

use std::path::{Path, PathBuf};

use base64::Engine;

pub use exiftool::{ExifData, ExifTool};
pub use ffmpeg::{tool_version, transcode_video, TranscodeOptions};
pub use render::{render_image, RenderedImage};

/// Extensions Immich v3.4.2 accepts. The server media-types endpoint returns the keys.
pub mod formats {
    pub const IMAGE: &[&str] = &[
        ".avif", ".bmp", ".gif", ".jfif", ".jpeg", ".jpg", ".png", ".webp", ".3fr", ".ari", ".arw",
        ".cap", ".cin", ".cr2", ".cr3", ".crw", ".dcr", ".dng", ".erf", ".fff", ".iiq", ".k25",
        ".kdc", ".mrw", ".nef", ".nrw", ".orf", ".ori", ".pef", ".psd", ".raf", ".raw", ".rw2",
        ".rwl", ".sr2", ".srf", ".srw", ".x3f", ".heic", ".heif", ".hif", ".insp", ".jp2", ".jpe",
        ".jxl", ".mpo", ".svg", ".tif", ".tiff",
    ];
    pub const VIDEO: &[&str] = &[
        ".3gp", ".3gpp", ".avi", ".flv", ".insv", ".m2t", ".m2ts", ".m4v", ".mkv", ".mov", ".mp4",
        ".mpe", ".mpeg", ".mpg", ".mts", ".mxf", ".ts", ".vob", ".webm", ".wmv",
    ];
    pub const SIDECAR: &[&str] = &[".xmp"];
    pub const AUDIO: &[&str] = &[".aac", ".flac", ".m4a", ".mp3", ".ogg", ".wav"];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    Image,
    Video,
    Audio,
    Other,
}

impl AssetKind {
    pub fn as_db(self) -> &'static str {
        match self {
            Self::Image => "IMAGE",
            Self::Video => "VIDEO",
            Self::Audio => "AUDIO",
            Self::Other => "OTHER",
        }
    }
}

pub fn extension_of(file_name: &str) -> String {
    Path::new(file_name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| format!(".{}", ext.to_ascii_lowercase()))
        .filter(|ext| ext.len() <= 9 && ext.chars().skip(1).all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_default()
}

pub fn kind_of(file_name: &str) -> AssetKind {
    let ext = extension_of(file_name);
    if formats::IMAGE.contains(&ext.as_str()) {
        AssetKind::Image
    } else if formats::VIDEO.contains(&ext.as_str()) {
        AssetKind::Video
    } else if formats::AUDIO.contains(&ext.as_str()) {
        AssetKind::Audio
    } else {
        AssetKind::Other
    }
}

pub fn sanitize_filename(name: &str) -> String {
    // Both separators, on every OS. `Path::file_name` only treats `\` as a
    // separator on Windows, so a Linux build would keep `..\secret.jpg`.
    let base = name
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or("asset");
    let cleaned: String = base
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '/' | '\\' | '\0' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
            )
        })
        .take(255)
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "asset".to_string()
    } else {
        cleaned
    }
}

/// `{media}/{folder}/{owner}/{bucket_a}/{bucket_b}`.
///
/// Buckets are the first four characters of `bucket_key`, matching Immich's
/// `filename.slice(0, 2)` / `filename.slice(2, 4)` split.
pub fn nested_dir(media: &Path, folder: &str, owner_id: &str, bucket_key: &str) -> PathBuf {
    let a = bucket_key.get(..2).unwrap_or("00");
    let b = bucket_key.get(2..4).unwrap_or("00");
    media.join(folder).join(owner_id).join(a).join(b)
}

pub fn upload_path(media: &Path, owner_id: &str, file_id: &str, ext: &str) -> PathBuf {
    nested_dir(media, "upload", owner_id, file_id).join(format!("{file_id}{ext}"))
}

pub fn profile_dir(media: &Path, owner_id: &str) -> PathBuf {
    media.join("profile").join(owner_id)
}

pub fn thumbnail_path(media: &Path, owner_id: &str, asset_id: &str, edited: bool) -> PathBuf {
    let edited = if edited { "_edited" } else { "" };
    nested_dir(media, "thumbs", owner_id, asset_id)
        .join(format!("{asset_id}_thumbnail{edited}.webp"))
}

pub fn preview_path(media: &Path, owner_id: &str, asset_id: &str, edited: bool) -> PathBuf {
    let edited = if edited { "_edited" } else { "" };
    nested_dir(media, "thumbs", owner_id, asset_id).join(format!("{asset_id}_preview{edited}.jpeg"))
}

pub fn fullsize_path(media: &Path, owner_id: &str, asset_id: &str, edited: bool) -> PathBuf {
    let edited = if edited { "_edited" } else { "" };
    nested_dir(media, "thumbs", owner_id, asset_id)
        .join(format!("{asset_id}_fullsize{edited}.jpeg"))
}

pub fn encoded_video_path(media: &Path, owner_id: &str, asset_id: &str) -> PathBuf {
    nested_dir(media, "encoded-video", owner_id, asset_id).join(format!("{asset_id}.mp4"))
}

pub fn library_dir(media: &Path, owner_id: &str, storage_label: Option<&str>) -> PathBuf {
    media
        .join("library")
        .join(storage_label.filter(|s| !s.is_empty()).unwrap_or(owner_id))
}

/// Render a storage template. Unknown tokens are left intact.
/// Supported: `y` `MM` `dd` `HH` `mm` `ss` `filename` `ext` `assetId`.
pub fn render_template(
    template: &str,
    when: chrono::NaiveDateTime,
    file_name: &str,
    asset_id: &str,
) -> String {
    let ext = extension_of(file_name).trim_start_matches('.').to_string();
    let pairs = [
        ("{{y}}", when.format("%Y").to_string()),
        ("{{MM}}", when.format("%m").to_string()),
        ("{{dd}}", when.format("%d").to_string()),
        ("{{HH}}", when.format("%H").to_string()),
        ("{{mm}}", when.format("%M").to_string()),
        ("{{ss}}", when.format("%S").to_string()),
        ("{{filename}}", sanitize_filename(file_name)),
        ("{{ext}}", ext),
        ("{{assetId}}", asset_id.to_string()),
    ];
    let mut rendered = template.to_string();
    for (token, value) in pairs {
        rendered = rendered.replace(token, &value);
    }
    rendered
        .split(['/', '\\'])
        .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        .collect::<Vec<_>>()
        .join("/")
}

pub fn sha1_file(path: &Path) -> std::io::Result<[u8; 20]> {
    use sha1::{Digest, Sha1};
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha1::new();
    let mut buf = [0_u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().into())
}

pub fn decode_checksum(value: &str) -> Option<Vec<u8>> {
    let trimmed = value.trim();
    if trimmed.len() == 40 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
        return hex::decode(trimmed).ok();
    }
    let std = base64::engine::general_purpose::STANDARD
        .decode(trimmed)
        .ok();
    if let Some(bytes) = std.as_ref().filter(|b| b.len() == 20) {
        return Some(bytes.clone());
    }
    let url = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(trimmed)
        .ok()
        .or_else(|| {
            base64::engine::general_purpose::URL_SAFE
                .decode(trimmed)
                .ok()
        });
    url.filter(|b| b.len() == 20)
}

pub fn encode_b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn nested_upload_matches_immich_slices() {
        let id = "123e4567-e89b-12d3-a456-426614174000";
        let path = upload_path(Path::new("/data"), "user", id, ".jpg");
        assert_eq!(
            path,
            PathBuf::from("/data/upload/user/12/3e/123e4567-e89b-12d3-a456-426614174000.jpg")
        );
    }

    #[test]
    fn thumbnail_uses_asset_id_buckets() {
        let id = "123e4567-e89b-12d3-a456-426614174000";
        let path = thumbnail_path(Path::new("/data"), "user", id, false);
        assert_eq!(
            path,
            PathBuf::from(
                "/data/thumbs/user/12/3e/123e4567-e89b-12d3-a456-426614174000_thumbnail.webp"
            )
        );
    }

    #[test]
    fn template_renders_default_pattern() {
        let when = NaiveDate::from_ymd_opt(2024, 3, 5)
            .unwrap()
            .and_hms_opt(1, 2, 3)
            .unwrap();
        let rendered = render_template(
            "{{y}}/{{y}}-{{MM}}-{{dd}}/{{filename}}",
            when,
            "IMG_0001.JPG",
            "asset",
        );
        assert_eq!(rendered, "2024/2024-03-05/IMG_0001.JPG");
    }

    #[test]
    fn template_rejects_path_traversal() {
        let when = NaiveDate::from_ymd_opt(2024, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        for name in ["..\\secret.jpg", "../secret.jpg"] {
            assert_eq!(
                render_template("../{{filename}}", when, name, "id"),
                "secret.jpg"
            );
        }
        assert_eq!(
            render_template("../{{filename}}", when, "..", "id"),
            "asset"
        );
    }

    #[test]
    fn checksum_accepts_hex_and_base64() {
        let bytes = [0x11_u8; 20];
        let hex = hex::encode(bytes);
        let b64 = encode_b64(&bytes);
        assert_eq!(decode_checksum(&hex).unwrap(), bytes);
        assert_eq!(decode_checksum(&b64).unwrap(), bytes);
        assert!(decode_checksum("nope").is_none());
    }

    #[test]
    fn classifies_common_types() {
        assert_eq!(kind_of("a.JPG"), AssetKind::Image);
        assert_eq!(kind_of("a.HEIC"), AssetKind::Image);
        assert_eq!(kind_of("a.mov"), AssetKind::Video);
        assert_eq!(kind_of("a.mp3"), AssetKind::Audio);
        assert_eq!(kind_of("a.txt"), AssetKind::Other);
    }
}
