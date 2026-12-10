//! Client for the official `immich-machine-learning` container.
//!
//! `POST /predict` takes multipart field `entries` (JSON model config) plus `image` or `text`.
//! `GET /ping` is the health check.

use std::path::Path;
use std::time::Duration;

use anyhow::Context;
use serde_json::{json, Value};

#[derive(Clone)]
pub struct MlClient {
    http: reqwest::Client,
    base_url: String,
    pub clip_model: String,
    pub face_model: String,
    pub face_min_score: f32,
}

impl MlClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .expect("ml http client");
        Self {
            http,
            base_url: base_url.into().trim_end_matches('/').to_string(),
            clip_model: "ViT-B-32__openai".into(),
            face_model: "buffalo_l".into(),
            face_min_score: 0.7,
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub async fn ping(&self) -> bool {
        let url = format!("{}/ping", self.base_url);
        match self
            .http
            .get(url)
            .timeout(Duration::from_secs(2))
            .send()
            .await
        {
            Ok(response) => response.status().is_success(),
            Err(error) => {
                tracing::warn!(%error, url = %self.base_url, "machine learning ping failed");
                false
            }
        }
    }

    pub async fn encode_text(&self, text: &str, language: &str) -> anyhow::Result<String> {
        let entries = json!({
            "clip": { "textual": { "modelName": self.clip_model, "options": { "language": language } } }
        });
        let body = self.predict(entries, None, Some(text)).await?;
        vector_literal(&body["clip"]).context("clip text embedding missing")
    }

    pub async fn encode_image(&self, path: &Path) -> anyhow::Result<String> {
        let entries = json!({
            "clip": { "visual": { "modelName": self.clip_model } }
        });
        let body = self.predict(entries, Some(path), None).await?;
        vector_literal(&body["clip"]).context("clip image embedding missing")
    }

    pub async fn ocr(
        &self,
        path: &Path,
        model: &str,
        min_detection: f32,
        min_recognition: f32,
        max_resolution: u32,
    ) -> anyhow::Result<Vec<OcrBox>> {
        let entries = json!({
            "ocr": {
                "detection": { "modelName": model, "options": { "minScore": min_detection, "maxResolution": max_resolution } },
                "recognition": { "modelName": model, "options": { "minScore": min_recognition } }
            }
        });
        let body = self.predict(entries, Some(path), None).await?;
        let ocr = &body["ocr"];
        let texts = ocr["text"].as_array().cloned().unwrap_or_default();
        let box_scores = ocr["boxScore"].as_array().cloned().unwrap_or_default();
        let text_scores = ocr["textScore"].as_array().cloned().unwrap_or_default();
        let flat = ocr["box"]
            .as_array()
            .map(|items| items.iter().filter_map(|v| v.as_f64()).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut boxes = Vec::new();
        for (index, text) in texts.iter().enumerate() {
            let start = index * 8;
            if flat.len() < start + 8 {
                break;
            }
            boxes.push(OcrBox {
                text: text.as_str().unwrap_or("").to_string(),
                box_score: box_scores
                    .get(index)
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0) as f32,
                text_score: text_scores
                    .get(index)
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0) as f32,
                points: [
                    flat[start] as f32,
                    flat[start + 1] as f32,
                    flat[start + 2] as f32,
                    flat[start + 3] as f32,
                    flat[start + 4] as f32,
                    flat[start + 5] as f32,
                    flat[start + 6] as f32,
                    flat[start + 7] as f32,
                ],
            });
        }
        Ok(boxes)
    }

    pub async fn detect_faces(&self, path: &Path) -> anyhow::Result<FaceDetection> {
        let entries = json!({
            "facial-recognition": {
                "detection": { "modelName": self.face_model, "options": { "minScore": self.face_min_score } },
                "recognition": { "modelName": self.face_model }
            }
        });
        let body = self.predict(entries, Some(path), None).await?;
        let faces = body["facial-recognition"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|face| parse_face(&face, self.face_min_score))
            .collect();
        Ok(FaceDetection {
            image_width: body["imageWidth"].as_u64().unwrap_or(0) as u32,
            image_height: body["imageHeight"].as_u64().unwrap_or(0) as u32,
            faces,
        })
    }

    async fn predict(
        &self,
        entries: Value,
        image: Option<&Path>,
        text: Option<&str>,
    ) -> anyhow::Result<Value> {
        let url = format!("{}/predict", self.base_url);
        let mut form = reqwest::multipart::Form::new().text("entries", entries.to_string());
        if let Some(path) = image {
            let bytes = tokio::fs::read(path)
                .await
                .with_context(|| format!("read {}", path.display()))?;
            let part = reqwest::multipart::Part::bytes(bytes)
                .file_name("image")
                .mime_str("application/octet-stream")?;
            form = form.part("image", part);
        }
        if let Some(text) = text {
            form = form.text("text", text.to_string());
        }
        let response = self
            .http
            .post(url)
            .multipart(form)
            .send()
            .await
            .context("ml predict")?;
        let status = response.status();
        let body = response.text().await.context("ml body")?;
        if !status.is_success() {
            anyhow::bail!("machine learning returned {status}: {body}");
        }
        serde_json::from_str(&body).context("ml json")
    }
}

#[derive(Debug, Clone)]
pub struct OcrBox {
    pub text: String,
    pub box_score: f32,
    pub text_score: f32,
    pub points: [f32; 8],
}

#[derive(Debug, Clone)]
pub struct FaceDetection {
    pub image_width: u32,
    pub image_height: u32,
    pub faces: Vec<Face>,
}

#[derive(Debug, Clone)]
pub struct Face {
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
    pub embedding: String,
    pub score: Option<f32>,
}

fn parse_face(value: &Value, min_score: f32) -> Option<Face> {
    let score = value
        .get("score")
        .and_then(|s| s.as_f64())
        .map(|s| s as f32);
    if score.is_some_and(|score| score < min_score) {
        return None;
    }
    let box_value = value.get("boundingBox")?;
    let embedding = vector_literal(value.get("embedding")?)?;
    Some(Face {
        x1: box_value.get("x1")?.as_f64()? as i32,
        y1: box_value.get("y1")?.as_f64()? as i32,
        x2: box_value.get("x2")?.as_f64()? as i32,
        y2: box_value.get("y2")?.as_f64()? as i32,
        embedding,
        score,
    })
}

pub fn vector_literal(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => {
            let trimmed = text.trim();
            if trimmed.starts_with('[') {
                Some(trimmed.to_string())
            } else {
                None
            }
        }
        Value::Array(items) => {
            let nums: Vec<String> = items
                .iter()
                .filter_map(|item| item.as_f64())
                .map(|n| format!("{n:.8}"))
                .collect();
            if nums.is_empty() {
                None
            } else {
                Some(format!("[{}]", nums.join(",")))
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::vector_literal;
    use serde_json::json;

    #[test]
    fn vector_from_array_or_string() {
        assert_eq!(
            vector_literal(&json!([0.5, 1.0])).unwrap(),
            "[0.50000000,1.00000000]"
        );
        assert_eq!(vector_literal(&json!("[1,2]")).unwrap(), "[1,2]");
        assert!(vector_literal(&json!("nope")).is_none());
    }
}
