use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::task::{Context, Poll};

use axum::body::Body;
use axum::http::header::{
    ACCEPT_RANGES, CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_RANGE, CONTENT_TYPE,
    ETAG, IF_NONE_MATCH, RANGE,
};
use axum::http::{HeaderMap, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncSeekExt, ReadBuf};
use tokio_util::io::ReaderStream;

use crate::dto::str_at;
use crate::error::ApiError;
use crate::state::AppState;

pub async fn serve_path(
    path: &Path,
    headers: &HeaderMap,
    download_name: &str,
    cache: &str,
) -> Result<Response, ApiError> {
    let meta = tokio::fs::metadata(path)
        .await
        .map_err(|_| ApiError::not_found("file not found"))?;
    let len = meta.len();
    let modified = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let etag = format!("\"{len}-{modified}\"");
    if headers
        .get(IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|value| etag_matches(value, &etag))
    {
        return Ok((StatusCode::NOT_MODIFIED, [(ETAG, etag)]).into_response());
    }
    let mime = mime_guess::from_path(path)
        .first_or_octet_stream()
        .to_string();
    let name = download_name.replace(['"', '\\', '\r', '\n'], "_");
    let mut response_headers = HeaderMap::new();
    response_headers.insert(
        CONTENT_TYPE,
        mime.parse().unwrap_or(axum::http::HeaderValue::from_static(
            "application/octet-stream",
        )),
    );
    response_headers.insert(ACCEPT_RANGES, axum::http::HeaderValue::from_static("bytes"));
    response_headers.insert(
        ETAG,
        etag.parse()
            .unwrap_or(axum::http::HeaderValue::from_static("\"0\"")),
    );
    response_headers.insert(
        CACHE_CONTROL,
        cache
            .parse()
            .unwrap_or(axum::http::HeaderValue::from_static("private")),
    );
    if let Ok(value) = format!("inline; filename=\"{name}\"").parse() {
        response_headers.insert(CONTENT_DISPOSITION, value);
    }

    let range = headers
        .get(RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|value| parse_range(value, len));
    let (start, end) = match range {
        Some(Ok(bounds)) => bounds,
        Some(Err(())) => {
            response_headers.insert(
                CONTENT_RANGE,
                format!("bytes */{len}")
                    .parse()
                    .unwrap_or(axum::http::HeaderValue::from_static("bytes */0")),
            );
            return Ok((StatusCode::RANGE_NOT_SATISFIABLE, response_headers).into_response());
        }
        None => (0, len.saturating_sub(1)),
    };
    if len == 0 {
        response_headers.insert(CONTENT_LENGTH, axum::http::HeaderValue::from_static("0"));
        return Ok((StatusCode::OK, response_headers, Body::empty()).into_response());
    }
    let mut file = tokio::fs::File::open(path)
        .await
        .map_err(|_| ApiError::not_found("file not found"))?;
    file.seek(SeekFrom::Start(start))
        .await
        .map_err(|error| ApiError::internal(error.to_string()))?;
    let take = end - start + 1;
    let stream = ReaderStream::new(file.take(take));
    response_headers.insert(
        CONTENT_LENGTH,
        take.to_string()
            .parse()
            .unwrap_or(axum::http::HeaderValue::from_static("0")),
    );
    let status = if start == 0 && end + 1 == len {
        StatusCode::OK
    } else {
        response_headers.insert(
            CONTENT_RANGE,
            format!("bytes {start}-{end}/{len}")
                .parse()
                .unwrap_or(axum::http::HeaderValue::from_static("bytes 0-0/0")),
        );
        StatusCode::PARTIAL_CONTENT
    };
    Ok((status, response_headers, Body::from_stream(stream)).into_response())
}

fn parse_range(header: &str, len: u64) -> Option<Result<(u64, u64), ()>> {
    let rest = header.trim().strip_prefix("bytes=")?;
    let (start, end) = rest.split_once('-')?;
    if len == 0 {
        return Some(Err(()));
    }
    if start.is_empty() {
        let suffix: u64 = end.parse().ok()?;
        let start = len.saturating_sub(suffix);
        return Some(Ok((start, len - 1)));
    }
    let start: u64 = start.parse().ok()?;
    let end = if end.is_empty() {
        len - 1
    } else {
        end.parse().ok()?
    };
    if start >= len || start > end {
        return Some(Err(()));
    }
    Some(Ok((start, end.min(len - 1))))
}

fn etag_matches(header: &str, etag: &str) -> bool {
    let wanted = etag.trim_matches('"');
    header.split(',').any(|part| {
        let part = part
            .trim()
            .trim_start_matches("W/")
            .trim()
            .trim_matches('"');
        part == "*" || part == wanted
    })
}

struct TempRead {
    file: tokio::fs::File,
    path: PathBuf,
}

impl Drop for TempRead {
    fn drop(&mut self) {
        let path = self.path.clone();
        tokio::spawn(async move {
            let _ = tokio::fs::remove_file(path).await;
        });
    }
}

impl AsyncRead for TempRead {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        Pin::new(&mut self.get_mut().file).poll_read(cx, buf)
    }
}

pub async fn temporary_body(path: &Path) -> Result<Body, ApiError> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|_| ApiError::not_found("archive"))?;
    Ok(Body::from_stream(ReaderStream::new(TempRead {
        file,
        path: path.to_path_buf(),
    })))
}

pub async fn spa(state: &AppState, request: Request<Body>) -> Response {
    let path = request.uri().path();
    if path == "/custom.css" {
        let config = state.config().await;
        let css = str_at(&config, &["theme", "customCss"]);
        return ([(CONTENT_TYPE, "text/css")], css).into_response();
    }
    if path.starts_with("/api") || path.starts_with("/.well-known") {
        return ApiError::not_found(path).into_response();
    }
    let rel = path.trim_start_matches('/');
    let root = &state.settings.web_root;
    let candidate = root.join(rel);
    if !rel.is_empty() && candidate.is_file() && candidate.starts_with(root) {
        let cache = if rel.contains("_app/immutable") {
            "public, max-age=31536000, immutable"
        } else {
            "public, max-age=0"
        };
        return serve_path(&candidate, request.headers(), rel, cache)
            .await
            .unwrap_or_else(|error| error.into_response());
    }
    if rel.contains('.') {
        return StatusCode::NOT_FOUND.into_response();
    }
    let index = root.join("index.html");
    if index.is_file() {
        return serve_path(&index, request.headers(), "index.html", "no-cache")
            .await
            .unwrap_or_else(|e| e.into_response());
    }
    StatusCode::NOT_FOUND.into_response()
}

#[cfg(test)]
mod tests {
    use super::parse_range;

    #[test]
    fn range_parses_and_rejects() {
        assert_eq!(parse_range("bytes=0-1", 10), Some(Ok((0, 1))));
        assert_eq!(parse_range("bytes=8-", 10), Some(Ok((8, 9))));
        assert_eq!(parse_range("bytes=20-30", 10), Some(Err(())));
    }
}
