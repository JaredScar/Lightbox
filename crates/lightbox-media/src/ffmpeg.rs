use std::path::Path;
use std::process::Command;

use anyhow::Context;

#[derive(Debug, Clone)]
pub struct TranscodeOptions {
    pub crf: u32,
    pub preset: String,
    pub target_height: u32,
    pub video_codec: String,
    pub audio_codec: String,
    pub accel: String,
}

impl Default for TranscodeOptions {
    fn default() -> Self {
        Self {
            crf: 23,
            preset: "ultrafast".into(),
            target_height: 720,
            video_codec: "libx264".into(),
            audio_codec: "aac".into(),
            accel: "disabled".into(),
        }
    }
}

pub fn transcode_video(input: &Path, output: &Path, opts: &TranscodeOptions) -> anyhow::Result<()> {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let video_codec = match opts.accel.as_str() {
        "nvenc" => "h264_nvenc",
        "qsv" | "quicksync" => "h264_qsv",
        "vaapi" => "h264_vaapi",
        _ => opts.video_codec.as_str(),
    };
    let scale = format!("scale=-2:min({},ih)", opts.target_height.max(1));
    let crf = opts.crf.to_string();
    let status = Command::new("ffmpeg")
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-y")
        .arg("-i")
        .arg(input)
        .arg("-vf")
        .arg(&scale)
        .arg("-c:v")
        .arg(video_codec)
        .arg("-preset")
        .arg(&opts.preset)
        .arg("-crf")
        .arg(&crf)
        .arg("-c:a")
        .arg(&opts.audio_codec)
        .arg("-ac")
        .arg("2")
        .arg(output)
        .status()
        .context("spawn ffmpeg")?;
    if !status.success() {
        anyhow::bail!("ffmpeg exited {status}");
    }
    Ok(())
}

pub fn tool_version(bin: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(bin).args(args).output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let fallback = String::from_utf8_lossy(&output.stderr);
    let line = text
        .lines()
        .chain(fallback.lines())
        .find(|line| !line.trim().is_empty())?;
    Some(line.trim().to_string())
}
