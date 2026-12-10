//! OAuth logout-token checks from Immich v3.4.2 `oauth.repository.ts`.
//!
//! The token must be signed, carry the back-channel logout event, and omit `nonce`.

use base64::Engine;
use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug)]
pub struct LogoutClaims {
    pub sub: Option<String>,
    pub sid: Option<String>,
}

#[derive(Debug, Deserialize)]
struct TokenClaims {
    #[serde(default)]
    sub: Option<String>,
    #[serde(default)]
    sid: Option<String>,
    #[serde(default)]
    nonce: Option<String>,
    #[serde(default)]
    events: Option<Value>,
    #[serde(default)]
    iat: Option<u64>,
}

pub async fn logout_claims(
    token: &str,
    issuer: &str,
    client_id: &str,
    client_secret: &str,
    jwks_uri: &str,
) -> Result<LogoutClaims, String> {
    let header = decode_header(token).map_err(|error| error.to_string())?;
    let key = if header.alg == Algorithm::HS256
        || header.alg == Algorithm::HS384
        || header.alg == Algorithm::HS512
    {
        DecodingKey::from_secret(client_secret.as_bytes())
    } else {
        jwks_key(jwks_uri, header.kid.as_deref(), header.alg).await?
    };
    let mut validation = Validation::new(header.alg);
    validation.set_issuer(&[issuer]);
    validation.set_audience(&[client_id]);
    validation.leeway = 5;
    validation.validate_exp = true;
    let data =
        decode::<TokenClaims>(token, &key, &validation).map_err(|error| error.to_string())?;
    let claims = data.claims;
    if claims.nonce.is_some() {
        return Err("logout token must not contain a nonce".into());
    }
    let events = claims.events.unwrap_or(Value::Null);
    if events
        .get("http://schemas.openid.net/event/backchannel-logout")
        .is_none()
    {
        return Err("missing backchannel-logout event claim".into());
    }
    if let Some(iat) = claims.iat {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        if now.saturating_sub(iat) > 125 {
            return Err("logout token is older than two minutes".into());
        }
    }
    if claims.sub.is_none() && claims.sid.is_none() {
        return Err("logout token must contain sub or sid".into());
    }
    Ok(LogoutClaims {
        sub: claims.sub,
        sid: claims.sid,
    })
}

async fn jwks_key(
    jwks_uri: &str,
    kid: Option<&str>,
    alg: Algorithm,
) -> Result<DecodingKey, String> {
    let body: Value = reqwest::Client::new()
        .get(jwks_uri)
        .send()
        .await
        .map_err(|error| error.to_string())?
        .json()
        .await
        .map_err(|error| error.to_string())?;
    let keys = body["keys"].as_array().ok_or("jwks has no keys")?;
    let key = keys
        .iter()
        .find(|key| kid.is_none_or(|expected| key["kid"].as_str() == Some(expected)))
        .ok_or("jwks has no matching key")?;
    match alg {
        Algorithm::RS256
        | Algorithm::RS384
        | Algorithm::RS512
        | Algorithm::PS256
        | Algorithm::PS384
        | Algorithm::PS512 => {
            let n = key["n"].as_str().ok_or("jwk is missing n")?;
            let e = key["e"].as_str().ok_or("jwk is missing e")?;
            DecodingKey::from_rsa_components(n, e).map_err(|error| error.to_string())
        }
        Algorithm::ES256 | Algorithm::ES384 => {
            let x = key["x"].as_str().ok_or("jwk is missing x")?;
            let y = key["y"].as_str().ok_or("jwk is missing y")?;
            DecodingKey::from_ec_components(x, y).map_err(|error| error.to_string())
        }
        other => Err(format!("unsupported logout token algorithm {other:?}")),
    }
}

pub fn jwt_payload(token: &str) -> Option<Value> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(payload)
        .ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[cfg(test)]
mod tests {
    use base64::Engine;

    use super::jwt_payload;

    #[test]
    fn jwt_payload_reads_the_middle_segment() {
        let payload = serde_json::json!({"sid": "session-1", "sub": "user-1"});
        let bytes = serde_json::to_vec(&payload).unwrap();
        let middle = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        let token = format!("eyJhbGciOiJub25lIn0.{middle}.sig");
        let read = jwt_payload(&token).unwrap();
        assert_eq!(read["sid"], "session-1");
    }
}
