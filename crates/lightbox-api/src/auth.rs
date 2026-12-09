use std::collections::HashMap;

use axum::extract::FromRequestParts;
use axum::http::header::SET_COOKIE;
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue};
use lightbox_db::{
    api_key_by_token, decode_share_key, session_by_token, sha256_bytes, share_cookie,
    shared_link_by_key, shared_link_by_slug, user_by_id, ApiKeyRow, SessionRow, SharedLinkRow,
    UserRecord,
};
use uuid::Uuid;

use crate::error::ApiError;
use crate::state::AppState;

#[derive(Debug, Clone)]
pub struct AuthUser {
    pub user: UserRecord,
    pub session: Option<SessionRow>,
    pub permissions: Option<Vec<String>>,
    pub link: Option<SharedLinkRow>,
    pub link_unlocked: bool,
}

impl AuthUser {
    pub fn allows(&self, permission: &str) -> bool {
        if self.link.is_some() {
            return false;
        }
        match &self.permissions {
            None => true,
            Some(perms) => perms.iter().any(|item| item == "all" || item == permission),
        }
    }

    pub fn require(&self, permission: &str) -> Result<(), ApiError> {
        if self.allows(permission) {
            Ok(())
        } else {
            Err(ApiError::forbidden("missing permission"))
        }
    }

    pub fn require_admin(&self) -> Result<(), ApiError> {
        if self.link.is_some() || !self.user.is_admin {
            return Err(ApiError::forbidden("admin only"));
        }
        if let Some(perms) = &self.permissions {
            if !perms.iter().any(|item| item == "all") {
                return Err(ApiError::forbidden("admin only"));
            }
        }
        Ok(())
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let query = query_map(parts.uri.query().unwrap_or(""));
        let cookies = cookie_map(&parts.headers);
        let header_token = header_token(&parts.headers);
        let cookie_token = cookies.get("immich_access_token").cloned();
        let cross_site = parts
            .headers
            .get("sec-fetch-site")
            .and_then(|value| value.to_str().ok())
            == Some("cross-site");
        if header_token.is_none()
            && cookie_token.is_some()
            && cross_site
            && query_token(&query).is_none()
        {
            return Err(ApiError::forbidden(
                "cross-site cookie authentication is not allowed",
            ));
        }

        if let Some(raw) = parts
            .headers
            .get("x-immich-share-key")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
            .or_else(|| query.get("key").cloned())
        {
            return link_auth(state, &cookies, &raw, true).await;
        }
        if let Some(slug) = parts
            .headers
            .get("x-immich-share-slug")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
            .or_else(|| query.get("slug").cloned())
        {
            let link = shared_link_by_slug(&state.pool, &slug)
                .await
                .map_err(crate::error::db)?;
            let Some(link) = link else {
                return Err(ApiError::unauthorized());
            };
            return finish_link(state, &cookies, link).await;
        }

        if let Some(token) = header_token.or(query_token(&query)).or(cookie_token) {
            if let Some(auth) = session_auth(state, &token).await? {
                return Ok(auth);
            }
        }
        if let Some(key) = parts
            .headers
            .get("x-api-key")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string)
            .or_else(|| query.get("apiKey").cloned())
        {
            if let Some(auth) = api_key_auth(state, &key).await? {
                return Ok(auth);
            }
        }
        Err(ApiError::unauthorized())
    }
}

fn header_token(headers: &HeaderMap) -> Option<String> {
    if let Some(value) = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
    {
        if let Some(token) = value
            .strip_prefix("Bearer ")
            .or_else(|| value.strip_prefix("bearer "))
        {
            let token = token.trim();
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    for name in ["x-immich-session-token", "x-immich-user-token"] {
        if let Some(value) = headers.get(name).and_then(|value| value.to_str().ok()) {
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

fn query_token(query: &HashMap<String, String>) -> Option<String> {
    query
        .get("sessionKey")
        .cloned()
        .filter(|value| !value.is_empty())
}

async fn session_auth(state: &AppState, token: &str) -> Result<Option<AuthUser>, ApiError> {
    let hash = sha256_bytes(token);
    let session = session_by_token(&state.pool, &hash)
        .await
        .map_err(crate::error::db)?;
    let Some(session) = session else {
        return Ok(None);
    };
    let user = user_by_id(&state.pool, session.user_id)
        .await
        .map_err(crate::error::db)?;
    let Some(user) = user.filter(|user| user.deleted_at.is_none() && user.status != "deleted")
    else {
        return Ok(None);
    };
    Ok(Some(AuthUser {
        user,
        session: Some(session),
        permissions: None,
        link: None,
        link_unlocked: false,
    }))
}

async fn api_key_auth(state: &AppState, token: &str) -> Result<Option<AuthUser>, ApiError> {
    let hash = sha256_bytes(token);
    let key: Option<ApiKeyRow> = api_key_by_token(&state.pool, &hash)
        .await
        .map_err(crate::error::db)?;
    let Some(key) = key else {
        return Ok(None);
    };
    let user = user_by_id(&state.pool, key.user_id)
        .await
        .map_err(crate::error::db)?;
    let Some(user) = user.filter(|user| user.deleted_at.is_none()) else {
        return Ok(None);
    };
    Ok(Some(AuthUser {
        user,
        session: None,
        permissions: Some(key.permissions),
        link: None,
        link_unlocked: false,
    }))
}

async fn link_auth(
    state: &AppState,
    cookies: &HashMap<String, String>,
    raw: &str,
    _from_key: bool,
) -> Result<AuthUser, ApiError> {
    let Some(bytes) = decode_share_key(raw) else {
        return Err(ApiError::unauthorized());
    };
    let link = shared_link_by_key(&state.pool, &bytes)
        .await
        .map_err(crate::error::db)?;
    let Some(link) = link else {
        return Err(ApiError::unauthorized());
    };
    finish_link(state, cookies, link).await
}

async fn finish_link(
    state: &AppState,
    cookies: &HashMap<String, String>,
    link: SharedLinkRow,
) -> Result<AuthUser, ApiError> {
    let unlocked = match &link.password {
        None => true,
        Some(hash) => cookies
            .get("immich_shared_link_token")
            .is_some_and(|cookie| cookie == &share_cookie(hash, &link.key)),
    };
    let user = user_by_id(&state.pool, link.user_id)
        .await
        .map_err(crate::error::db)?
        .ok_or_else(ApiError::unauthorized)?;
    Ok(AuthUser {
        user,
        session: None,
        permissions: None,
        link: Some(link),
        link_unlocked: unlocked,
    })
}

pub fn query_map(query: &str) -> HashMap<String, String> {
    query
        .split('&')
        .filter_map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            if key.is_empty() {
                None
            } else {
                Some((urlencoding_decode(key), urlencoding_decode(value)))
            }
        })
        .collect()
}

fn urlencoding_decode(value: &str) -> String {
    let mut out = String::new();
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(' '),
            b'%' if i + 2 < bytes.len() => {
                let hex = &value[i + 1..i + 3];
                if let Ok(byte) = u8::from_str_radix(hex, 16) {
                    out.push(byte as char);
                    i += 3;
                    continue;
                }
                out.push('%');
            }
            byte => out.push(byte as char),
        }
        i += 1;
    }
    out
}

pub fn cookie_map(headers: &HeaderMap) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Some(header) = headers.get("cookie").and_then(|value| value.to_str().ok()) else {
        return map;
    };
    for part in header.split(';') {
        if let Some((key, value)) = part.trim().split_once('=') {
            map.insert(key.to_string(), value.to_string());
        }
    }
    map
}

pub fn auth_cookies(token: &str, auth_type: &str, secure: bool) -> HeaderMap {
    let mut headers = HeaderMap::new();
    append_cookie(
        &mut headers,
        "immich_access_token",
        token,
        true,
        secure,
        None,
    );
    append_cookie(
        &mut headers,
        "immich_auth_type",
        auth_type,
        false,
        secure,
        None,
    );
    append_cookie(
        &mut headers,
        "immich_is_authenticated",
        "true",
        false,
        secure,
        None,
    );
    headers
}

pub fn clear_auth_cookies(secure: bool) -> HeaderMap {
    let mut headers = HeaderMap::new();
    for name in [
        "immich_access_token",
        "immich_auth_type",
        "immich_is_authenticated",
        "immich_shared_link_token",
    ] {
        append_cookie(&mut headers, name, "", true, secure, Some(0));
    }
    headers
}

pub fn append_cookie(
    headers: &mut HeaderMap,
    name: &str,
    value: &str,
    http_only: bool,
    secure: bool,
    max_age: Option<i64>,
) {
    let mut parts = vec![
        format!("{name}={value}"),
        "Path=/".into(),
        "SameSite=Lax".into(),
    ];
    if http_only {
        parts.push("HttpOnly".into());
    }
    if secure {
        parts.push("Secure".into());
    }
    if let Some(age) = max_age {
        parts.push(format!("Max-Age={age}"));
    }
    if let Ok(value) = HeaderValue::from_str(&parts.join("; ")) {
        headers.append(SET_COOKIE, value);
    }
}

pub fn is_https(headers: &HeaderMap) -> bool {
    headers
        .get("x-forwarded-proto")
        .and_then(|value| value.to_str().ok())
        == Some("https")
}

pub fn device(headers: &HeaderMap) -> (String, String, Option<String>) {
    let text = |name: &str| {
        headers
            .get(name)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    let version = headers
        .get("app-version")
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    (text("device-type"), text("device-os"), version)
}

pub async fn user_id_for_token(
    pool: &sqlx::PgPool,
    token: &str,
) -> Result<Option<String>, sqlx::Error> {
    let hash = sha256_bytes(token);
    if let Some(session) = session_by_token(pool, &hash).await? {
        return Ok(Some(session.user_id.to_string()));
    }
    if let Some(key) = api_key_by_token(pool, &hash).await? {
        return Ok(Some(key.user_id.to_string()));
    }
    Ok(None)
}

pub fn require_session(auth: &AuthUser) -> Result<Uuid, ApiError> {
    auth.session
        .as_ref()
        .map(|session| session.id)
        .ok_or_else(|| ApiError::bad_request("a session is required"))
}
