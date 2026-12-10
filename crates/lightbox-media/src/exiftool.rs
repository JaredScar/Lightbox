use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;

use anyhow::Context;
use serde_json::Value;

/// Long-running `exiftool -stay_open` process, the same mode Immich uses.
pub struct ExifTool {
    inner: Mutex<Option<Session>>,
    bin: String,
}

struct Session {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
}

#[derive(Debug, Clone, Default)]
pub struct ExifData {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens_model: Option<String>,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub orientation: Option<String>,
    pub date_time_original: Option<String>,
    pub modify_date: Option<String>,
    pub time_zone: Option<String>,
    pub f_number: Option<f64>,
    pub focal_length: Option<f64>,
    pub iso: Option<i32>,
    pub exposure_time: Option<String>,
    pub latitude: Option<f64>,
    pub longitude: Option<f64>,
    pub city: Option<String>,
    pub state: Option<String>,
    pub country: Option<String>,
    pub description: Option<String>,
    pub projection_type: Option<String>,
    pub rating: Option<i32>,
    pub duration_ms: Option<i32>,
    pub file_size: Option<i64>,
    pub fps: Option<f64>,
}

impl ExifTool {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(None),
            bin: "exiftool".to_string(),
        }
    }

    pub fn read(&self, path: &Path) -> anyhow::Result<ExifData> {
        let mut guard = self.inner.lock().expect("exiftool lock");
        if guard.is_none() {
            match Session::spawn(&self.bin) {
                Ok(session) => *guard = Some(session),
                Err(error) => {
                    tracing::warn!(%error, "exiftool stay_open unavailable, trying one-shot");
                    drop(guard);
                    return read_oneshot(&self.bin, path);
                }
            }
        }
        let session = guard.as_mut().expect("session");
        match session.read(path) {
            Ok(data) => Ok(data),
            Err(error) => {
                tracing::warn!(%error, "exiftool session failed, restarting once");
                *guard = None;
                drop(guard);
                read_oneshot(&self.bin, path)
            }
        }
    }

    pub fn write_tags(&self, path: &Path, tags: &[(String, String)]) -> anyhow::Result<()> {
        if tags.is_empty() {
            return Ok(());
        }
        let mut command = Command::new(&self.bin);
        command.arg("-overwrite_original");
        for (name, value) in tags {
            command.arg(format!("-{name}={value}"));
        }
        let status = command
            .arg(path)
            .status()
            .with_context(|| format!("run exiftool write {}", path.display()))?;
        if !status.success() {
            anyhow::bail!("exiftool could not write {}", path.display());
        }
        Ok(())
    }
}

impl Default for ExifTool {
    fn default() -> Self {
        Self::new()
    }
}

impl Session {
    fn spawn(bin: &str) -> anyhow::Result<Self> {
        let mut child = Command::new(bin)
            .args([
                "-stay_open",
                "True",
                "-@",
                "-",
                "-common_args",
                "-json",
                "-n",
                "-charset",
                "filename=UTF8",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .with_context(|| format!("spawn {bin}"))?;
        let stdin = child.stdin.take().context("exiftool stdin")?;
        let stdout = BufReader::new(child.stdout.take().context("exiftool stdout")?);
        Ok(Self {
            child,
            stdin,
            stdout,
        })
    }

    fn read(&mut self, path: &Path) -> anyhow::Result<ExifData> {
        let path = absolute(path)?;
        writeln!(self.stdin, "{}", path.display())?;
        writeln!(self.stdin, "-execute")?;
        self.stdin.flush()?;
        let mut json = String::new();
        loop {
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line)?;
            if n == 0 {
                anyhow::bail!("exiftool closed stdout");
            }
            if line.trim() == "{ready}" {
                break;
            }
            json.push_str(&line);
        }
        parse_exif_json(&json)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "-stay_open\nFalse");
        let _ = self.child.kill();
    }
}

fn read_oneshot(bin: &str, path: &Path) -> anyhow::Result<ExifData> {
    let path = absolute(path)?;
    let output = Command::new(bin)
        .args(["-json", "-n", "-charset", "filename=UTF8"])
        .arg(&path)
        .output()
        .with_context(|| format!("run {bin}"))?;
    if !output.status.success() {
        anyhow::bail!("exiftool exited {}", output.status);
    }
    let json = String::from_utf8_lossy(&output.stdout);
    parse_exif_json(&json)
}

fn absolute(path: &Path) -> anyhow::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        std::fs::canonicalize(path)
            .or_else(|_| std::env::current_dir().map(|cwd| cwd.join(path)))
            .context("absolute path")
    }
}

fn parse_exif_json(json: &str) -> anyhow::Result<ExifData> {
    let value: Value = serde_json::from_str(json.trim()).context("parse exiftool json")?;
    let obj = value
        .as_array()
        .and_then(|items| items.first())
        .cloned()
        .unwrap_or(value);
    Ok(ExifData {
        make: string_field(&obj, &["Make"]),
        model: string_field(&obj, &["Model"]),
        lens_model: string_field(&obj, &["LensModel"]),
        width: int_field(&obj, &["ExifImageWidth", "ImageWidth"]),
        height: int_field(&obj, &["ExifImageHeight", "ImageHeight"]),
        orientation: string_field(&obj, &["Orientation"]),
        date_time_original: string_field(&obj, &["DateTimeOriginal", "CreateDate"]),
        modify_date: string_field(&obj, &["ModifyDate"]),
        time_zone: string_field(&obj, &["OffsetTimeOriginal", "TimeZone"]),
        f_number: float_field(&obj, &["FNumber"]),
        focal_length: float_field(&obj, &["FocalLength"]),
        iso: int_field(&obj, &["ISO"]),
        exposure_time: string_field(&obj, &["ExposureTime"]),
        latitude: float_field(&obj, &["GPSLatitude"]),
        longitude: float_field(&obj, &["GPSLongitude"]),
        city: string_field(&obj, &["City"]),
        state: string_field(&obj, &["State", "Province-State"]),
        country: string_field(&obj, &["Country"]),
        description: string_field(&obj, &["ImageDescription", "Description", "UserComment"]),
        projection_type: string_field(&obj, &["ProjectionType"]),
        rating: int_field(&obj, &["Rating"]),
        duration_ms: duration_ms(&obj),
        file_size: int_field(&obj, &["FileSize"]).map(i64::from),
        fps: float_field(&obj, &["VideoFrameRate"]),
    })
}

fn string_field(obj: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| match obj.get(*key)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    })
}

fn int_field(obj: &Value, keys: &[&str]) -> Option<i32> {
    keys.iter().find_map(|key| match obj.get(*key)? {
        Value::Number(n) => n
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .or_else(|| n.as_f64().map(|n| n as i32)),
        Value::String(s) => s.parse().ok(),
        _ => None,
    })
}

fn float_field(obj: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|key| match obj.get(*key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.parse().ok(),
        _ => None,
    })
}

fn duration_ms(obj: &Value) -> Option<i32> {
    let seconds = float_field(obj, &["Duration", "MediaDuration", "TrackDuration"])?;
    Some((seconds * 1000.0).round() as i32)
}

#[cfg(test)]
mod tests {
    use super::parse_exif_json;

    #[test]
    fn parses_numeric_exiftool_json() {
        let json = r#"[{"Make":"Canon","Model":"R5","ImageWidth":100,"ImageHeight":50,"ISO":200,"GPSLatitude":40.7,"GPSLongitude":-74.0,"Duration":1.5}]"#;
        let data = parse_exif_json(json).unwrap();
        assert_eq!(data.make.as_deref(), Some("Canon"));
        assert_eq!(data.width, Some(100));
        assert_eq!(data.iso, Some(200));
        assert_eq!(data.duration_ms, Some(1500));
        assert_eq!(data.latitude, Some(40.7));
    }
}
