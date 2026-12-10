//! WebAuthn relying party for Immich v3.4.2 passkeys.
//!
//! Verification accepts ES256, Ed25519, and RS256. Public keys are stored as the
//! COSE bytes the authenticator returned, which is the same column upstream writes.
//! Registration accepts attestation format `none`. Authentication checks the
//! signature over `authenticatorData || SHA-256(clientDataJSON)`.

use base64::Engine;
use ciborium::Value;
use ed25519_dalek::ed25519::signature::Verifier as EdVerifier;
use p256::ecdsa::{Signature, VerifyingKey};
use p256::EncodedPoint;
use rsa::pkcs1v15::Signature as RsaSignature;
use rsa::pkcs1v15::VerifyingKey as RsaVerifyingKey;
use rsa::signature::Verifier as RsaVerifier;
use rsa::{BigUint, RsaPublicKey};
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// Official Immich mobile relying party, used when the client sends no Origin.
pub const MOBILE_RP_ID: &str = "my.immich.app";

pub struct RelyingParty {
    pub id: String,
    pub origins: Vec<String>,
}

#[derive(Debug)]
pub struct NewCredential {
    pub credential_id: String,
    pub public_key: Vec<u8>,
    pub counter: u32,
    pub transports: Vec<String>,
    pub backed_up: bool,
    pub device_type: String,
}

pub fn mobile_origins() -> Vec<String> {
    let mut origins = vec![format!("https://{MOBILE_RP_ID}")];
    for fingerprint in [
        "86C5C455DFAF4985923A8F35ADB31D0C9E0B957D7F94C2D2AF6A2438AA960020",
        "5A22C183475405F549C4EB9FB26C2E93A3EF9C5766150A7AF38C8D3FE515CCD6",
    ] {
        let bytes = hex::decode(fingerprint).unwrap_or_default();
        origins.push(format!("android:apk-key-hash:{}", B64.encode(bytes)));
    }
    origins
}

pub fn registration_options(
    rp: &RelyingParty,
    user_id: &str,
    email: &str,
    display_name: &str,
    challenge: &str,
    exclude: &[String],
) -> Json {
    let exclude_credentials: Vec<Json> = exclude
        .iter()
        .map(|id| json!({ "id": id, "type": "public-key", "transports": [] }))
        .collect();
    json!({
        "rp": { "name": "Immich", "id": rp.id },
        "user": {
            "id": B64.encode(user_id.as_bytes()),
            "name": email,
            "displayName": display_name,
        },
        "challenge": challenge,
        "pubKeyCredParams": [
            { "alg": -8, "type": "public-key" },
            { "alg": -7, "type": "public-key" },
            { "alg": -257, "type": "public-key" },
        ],
        "timeout": 60000,
        "attestation": "none",
        "excludeCredentials": exclude_credentials,
        "authenticatorSelection": {
            "residentKey": "required",
            "requireResidentKey": true,
            "userVerification": "required",
        },
    })
}

pub fn authentication_options(rp: &RelyingParty, challenge: &str) -> Json {
    json!({
        "challenge": challenge,
        "timeout": 60000,
        "rpId": rp.id,
        "userVerification": "required",
    })
}

pub fn verify_registration(
    rp: &RelyingParty,
    expected_challenge: &str,
    credential: &Json,
) -> Result<NewCredential, String> {
    let response = credential
        .get("response")
        .ok_or("missing authenticator response")?;
    let client_raw = b64_field(response, "clientDataJSON")?;
    check_client_data(&client_raw, "webauthn.create", expected_challenge, rp)?;
    let attestation = b64_field(response, "attestationObject")?;
    let auth_data = attestation_auth_data(&attestation)?;
    let parsed = parse_auth_data(&auth_data, &rp.id, true)?;
    let cose = parsed
        .cose
        .ok_or("registration did not include a public key")?;
    verifying_key(&cose)?;
    verify_attestation(&attestation, &auth_data, &client_raw, &cose)?;
    let credential_id = parsed
        .credential_id
        .ok_or("registration did not include a credential id")?;
    Ok(NewCredential {
        credential_id: B64.encode(credential_id),
        public_key: cose,
        counter: parsed.counter,
        transports: string_list(response.get("transports")),
        backed_up: parsed.backed_up,
        device_type: if parsed.backup_eligible {
            "multi_device"
        } else {
            "single_device"
        }
        .to_string(),
    })
}

pub fn verify_authentication(
    rp: &RelyingParty,
    expected_challenge: &str,
    public_key: &[u8],
    previous_counter: u32,
    credential: &Json,
) -> Result<u32, String> {
    let response = credential
        .get("response")
        .ok_or("missing authenticator response")?;
    let client_raw = b64_field(response, "clientDataJSON")?;
    check_client_data(&client_raw, "webauthn.get", expected_challenge, rp)?;
    let auth_data = b64_field(response, "authenticatorData")?;
    let parsed = parse_auth_data(&auth_data, &rp.id, false)?;
    if previous_counter > 0 && parsed.counter <= previous_counter {
        return Err("authenticator counter did not increase".into());
    }
    let signature = b64_field(response, "signature")?;
    let mut message = auth_data;
    message.extend_from_slice(&Sha256::digest(&client_raw));
    verifying_key(public_key)?.verify(&message, &signature)?;
    Ok(parsed.counter)
}

pub fn client_challenge(credential: &Json) -> Result<String, String> {
    let response = credential
        .get("response")
        .ok_or("missing authenticator response")?;
    let client_raw = b64_field(response, "clientDataJSON")?;
    let client: Json = serde_json::from_slice(&client_raw).map_err(|e| e.to_string())?;
    client
        .get("challenge")
        .and_then(Json::as_str)
        .map(str::to_string)
        .ok_or_else(|| "client data has no challenge".into())
}

fn check_client_data(
    raw: &[u8],
    expected_type: &str,
    expected_challenge: &str,
    rp: &RelyingParty,
) -> Result<(), String> {
    let client: Json = serde_json::from_slice(raw).map_err(|e| e.to_string())?;
    if client.get("type").and_then(Json::as_str) != Some(expected_type) {
        return Err("unexpected client data type".into());
    }
    if client.get("challenge").and_then(Json::as_str) != Some(expected_challenge) {
        return Err("challenge does not match".into());
    }
    let origin = client.get("origin").and_then(Json::as_str).unwrap_or("");
    if !rp.origins.iter().any(|allowed| allowed == origin) {
        return Err("origin is not trusted".into());
    }
    Ok(())
}

struct AuthData {
    counter: u32,
    backup_eligible: bool,
    backed_up: bool,
    credential_id: Option<Vec<u8>>,
    cose: Option<Vec<u8>>,
}

fn parse_auth_data(data: &[u8], rp_id: &str, require_attested: bool) -> Result<AuthData, String> {
    if data.len() < 37 {
        return Err("authenticator data is too short".into());
    }
    let rp_hash = Sha256::digest(rp_id.as_bytes());
    if data[..32] != rp_hash[..] {
        return Err("relying party id hash does not match".into());
    }
    let flags = data[32];
    if flags & 0x01 == 0 {
        return Err("user presence was not set".into());
    }
    if flags & 0x04 == 0 {
        return Err("user verification was not set".into());
    }
    let counter = u32::from_be_bytes([data[33], data[34], data[35], data[36]]);
    let attested = flags & 0x40 != 0;
    if require_attested && !attested {
        return Err("registration is missing attested credential data".into());
    }
    let (credential_id, cose) = if attested {
        if data.len() < 55 {
            return Err("attested credential data is too short".into());
        }
        let id_len = u16::from_be_bytes([data[53], data[54]]) as usize;
        let id_end = 55 + id_len;
        if data.len() < id_end {
            return Err("credential id is truncated".into());
        }
        (
            Some(data[55..id_end].to_vec()),
            Some(data[id_end..].to_vec()),
        )
    } else {
        (None, None)
    };
    Ok(AuthData {
        counter,
        backup_eligible: flags & 0x08 != 0,
        backed_up: flags & 0x10 != 0,
        credential_id,
        cose,
    })
}

fn verify_attestation(
    cbor: &[u8],
    auth_data: &[u8],
    client_raw: &[u8],
    cose: &[u8],
) -> Result<(), String> {
    let value: Value = ciborium::from_reader(cbor).map_err(|e| e.to_string())?;
    let map = value.as_map().ok_or("attestation object is not a map")?;
    let fmt = map_text(map, "fmt").unwrap_or_default();
    if fmt == "none" {
        return Ok(());
    }
    if fmt != "packed" {
        return Err(format!("unsupported attestation format {fmt}"));
    }
    let statement = map
        .iter()
        .find(|(key, _)| key.as_text() == Some("attStmt"))
        .and_then(|(_, value)| value.as_map())
        .ok_or("packed attestation has no attStmt")?;
    let signature =
        map_named_bytes(statement, "sig").ok_or("packed attestation has no signature")?;
    let mut message = auth_data.to_vec();
    message.extend_from_slice(&Sha256::digest(client_raw));
    if let Some(certs) = statement
        .iter()
        .find(|(key, _)| key.as_text() == Some("x5c"))
        .and_then(|(_, value)| value.as_array())
    {
        let der = certs
            .first()
            .and_then(Value::as_bytes)
            .ok_or("packed x5c is empty")?;
        return p256_from_cert(der)?.verify(&message, &signature);
    }
    verifying_key(cose)?.verify(&message, &signature)
}

fn p256_from_cert(der: &[u8]) -> Result<PasskeyKey, String> {
    let (_, cert) = x509_parser::parse_x509_certificate(der).map_err(|error| error.to_string())?;
    let bits = cert.public_key().subject_public_key.data.as_ref();
    if bits.first() != Some(&0x04) || bits.len() != 65 {
        return Err("attestation certificate is not a P-256 key".into());
    }
    let point =
        EncodedPoint::from_affine_coordinates(bits[1..33].into(), bits[33..65].into(), false);
    VerifyingKey::from_encoded_point(&point)
        .map(PasskeyKey::P256)
        .map_err(|_| "attestation certificate is not on the P-256 curve".into())
}

fn attestation_auth_data(cbor: &[u8]) -> Result<Vec<u8>, String> {
    let value: Value = ciborium::from_reader(cbor).map_err(|e| e.to_string())?;
    let map = value.as_map().ok_or("attestation object is not a map")?;
    let fmt = map_text(map, "fmt").unwrap_or_default();
    if fmt != "none" && fmt != "packed" {
        return Err(format!("unsupported attestation format {fmt}"));
    }
    map_named_bytes(map, "authData").ok_or_else(|| "attestation object has no authData".into())
}

enum PasskeyKey {
    P256(VerifyingKey),
    Ed25519(ed25519_dalek::VerifyingKey),
    Rsa(RsaPublicKey),
}

impl PasskeyKey {
    fn verify(&self, message: &[u8], signature: &[u8]) -> Result<(), String> {
        match self {
            Self::P256(key) => {
                let sig = Signature::from_der(signature)
                    .or_else(|_| Signature::from_slice(signature))
                    .map_err(|_| "signature is not a P-256 signature".to_string())?;
                key.verify(message, &sig)
                    .map_err(|_| "passkey signature did not verify".to_string())
            }
            Self::Ed25519(key) => {
                let sig = ed25519_dalek::Signature::from_slice(signature)
                    .map_err(|_| "signature is not an Ed25519 signature".to_string())?;
                EdVerifier::verify(key, message, &sig)
                    .map_err(|_| "passkey signature did not verify".to_string())
            }
            Self::Rsa(key) => {
                let sig = RsaSignature::try_from(signature)
                    .map_err(|_| "signature is not an RSA signature".to_string())?;
                RsaVerifier::verify(&RsaVerifyingKey::<Sha256>::new(key.clone()), message, &sig)
                    .map_err(|_| "passkey signature did not verify".to_string())
            }
        }
    }
}

fn verifying_key(cose: &[u8]) -> Result<PasskeyKey, String> {
    let value: Value = ciborium::from_reader(cose).map_err(|e| e.to_string())?;
    let map = value.as_map().ok_or("public key is not a COSE map")?;
    let kty = map_int(map, 1).ok_or("COSE key has no kty")?;
    let alg = map_int(map, 3);
    if kty == 2 {
        if alg.is_some_and(|alg| alg != -7) {
            return Err("COSE key is not ES256".into());
        }
        if map_int(map, -1) != Some(1) {
            return Err("COSE key is not P-256".into());
        }
        let x = map_bytes(map, -2).ok_or("COSE key has no x coordinate")?;
        let y = map_bytes(map, -3).ok_or("COSE key has no y coordinate")?;
        if x.len() != 32 || y.len() != 32 {
            return Err("P-256 coordinates must be 32 bytes".into());
        }
        let point =
            EncodedPoint::from_affine_coordinates(x.as_slice().into(), y.as_slice().into(), false);
        return VerifyingKey::from_encoded_point(&point)
            .map(PasskeyKey::P256)
            .map_err(|_| "COSE key is not on the P-256 curve".into());
    }
    if kty == 1 {
        if alg.is_some_and(|alg| alg != -8) || map_int(map, -1) != Some(6) {
            return Err("COSE key is not Ed25519".into());
        }
        let x = map_bytes(map, -2).ok_or("COSE key has no x coordinate")?;
        let bytes: [u8; 32] = x
            .as_slice()
            .try_into()
            .map_err(|_| "Ed25519 keys are 32 bytes".to_string())?;
        return ed25519_dalek::VerifyingKey::from_bytes(&bytes)
            .map(PasskeyKey::Ed25519)
            .map_err(|_| "COSE key is not a valid Ed25519 point".into());
    }
    if kty == 3 {
        if alg.is_some_and(|alg| alg != -257) {
            return Err("COSE key is not RS256".into());
        }
        let modulus = map_bytes(map, -1).ok_or("COSE key has no modulus")?;
        let exponent = map_bytes(map, -2).ok_or("COSE key has no exponent")?;
        return RsaPublicKey::new(
            BigUint::from_bytes_be(&modulus),
            BigUint::from_bytes_be(&exponent),
        )
        .map(PasskeyKey::Rsa)
        .map_err(|error| error.to_string());
    }
    Err(format!("unsupported COSE key type {kty}"))
}

fn map_int(map: &[(Value, Value)], key: i128) -> Option<i128> {
    map.iter()
        .find(|(item, _)| value_int(item) == Some(key))
        .and_then(|(_, value)| value_int(value))
}

fn map_bytes(map: &[(Value, Value)], key: i128) -> Option<Vec<u8>> {
    map.iter()
        .find(|(item, _)| value_int(item) == Some(key))
        .and_then(|(_, value)| value.as_bytes().map(|bytes| bytes.to_vec()))
}

fn map_named_bytes(map: &[(Value, Value)], key: &str) -> Option<Vec<u8>> {
    map.iter()
        .find(|(item, _)| item.as_text() == Some(key))
        .and_then(|(_, value)| value.as_bytes().map(|bytes| bytes.to_vec()))
}

fn map_text(map: &[(Value, Value)], key: &str) -> Option<String> {
    map.iter()
        .find(|(item, _)| item.as_text() == Some(key))
        .and_then(|(_, value)| value.as_text().map(str::to_string))
}

fn value_int(value: &Value) -> Option<i128> {
    let Value::Integer(integer) = value else {
        return None;
    };
    Some(i128::from(*integer))
}

fn b64_field(value: &Json, key: &str) -> Result<Vec<u8>, String> {
    let text = value
        .get(key)
        .and_then(Json::as_str)
        .ok_or_else(|| format!("missing {key}"))?;
    B64.decode(text).map_err(|e| e.to_string())
}

fn string_list(value: Option<&Json>) -> Vec<String> {
    value
        .and_then(Json::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Json::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use p256::ecdsa::signature::Signer;
    use p256::ecdsa::SigningKey;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    use super::{
        authentication_options, registration_options, verify_authentication, verify_registration,
        RelyingParty,
    };

    fn b64(bytes: &[u8]) -> String {
        use base64::Engine;
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
    }

    fn cose_of(signing: &SigningKey) -> Vec<u8> {
        let point = signing.verifying_key().to_encoded_point(false);
        let map = ciborium::Value::Map(vec![
            (
                ciborium::Value::Integer(1.into()),
                ciborium::Value::Integer(2.into()),
            ),
            (
                ciborium::Value::Integer(3.into()),
                ciborium::Value::Integer((-7i64).into()),
            ),
            (
                ciborium::Value::Integer((-1i64).into()),
                ciborium::Value::Integer(1.into()),
            ),
            (
                ciborium::Value::Integer((-2i64).into()),
                ciborium::Value::Bytes(point.x().unwrap().to_vec()),
            ),
            (
                ciborium::Value::Integer((-3i64).into()),
                ciborium::Value::Bytes(point.y().unwrap().to_vec()),
            ),
        ]);
        let mut bytes = Vec::new();
        ciborium::into_writer(&map, &mut bytes).unwrap();
        bytes
    }

    fn auth_data(rp_id: &str, counter: u32, credential: Option<(&[u8], &[u8])>) -> Vec<u8> {
        let mut data = Sha256::digest(rp_id.as_bytes()).to_vec();
        data.push(if credential.is_some() { 0x45 } else { 0x05 });
        data.extend_from_slice(&counter.to_be_bytes());
        if let Some((id, cose)) = credential {
            data.extend_from_slice(&[0; 16]);
            data.extend_from_slice(&(id.len() as u16).to_be_bytes());
            data.extend_from_slice(id);
            data.extend_from_slice(cose);
        }
        data
    }

    fn client_data(kind: &str, challenge: &str, origin: &str) -> Vec<u8> {
        json!({ "type": kind, "challenge": challenge, "origin": origin })
            .to_string()
            .into_bytes()
    }

    #[test]
    fn registration_and_authentication_round_trip() {
        let signing = SigningKey::random(&mut rand::thread_rng());
        let cose = cose_of(&signing);
        let rp = RelyingParty {
            id: "photos.example".into(),
            origins: vec!["https://photos.example".into()],
        };
        let challenge = "challenge-value";
        let credential_id = b"cred-id-0123456789";
        let auth = auth_data(&rp.id, 1, Some((credential_id, &cose)));
        let client = client_data("webauthn.create", challenge, "https://photos.example");
        let attestation = {
            let map = ciborium::Value::Map(vec![
                (
                    ciborium::Value::Text("fmt".into()),
                    ciborium::Value::Text("none".into()),
                ),
                (
                    ciborium::Value::Text("attStmt".into()),
                    ciborium::Value::Map(vec![]),
                ),
                (
                    ciborium::Value::Text("authData".into()),
                    ciborium::Value::Bytes(auth.clone()),
                ),
            ]);
            let mut bytes = Vec::new();
            ciborium::into_writer(&map, &mut bytes).unwrap();
            bytes
        };
        let registered = verify_registration(
            &rp,
            challenge,
            &json!({
                "id": b64(credential_id),
                "type": "public-key",
                "response": {
                    "clientDataJSON": b64(&client),
                    "attestationObject": b64(&attestation),
                    "transports": ["internal"],
                }
            }),
        )
        .unwrap();
        assert_eq!(registered.credential_id, b64(credential_id));
        assert_eq!(registered.device_type, "single_device");
        assert!(!registered.backed_up);

        let auth_data = auth_data(&rp.id, 2, None);
        let client = client_data("webauthn.get", "login-challenge", "https://photos.example");
        let mut signed = auth_data.clone();
        signed.extend_from_slice(&Sha256::digest(&client));
        let signature: p256::ecdsa::Signature = signing.sign(&signed);
        let counter = verify_authentication(
            &RelyingParty {
                id: rp.id.clone(),
                origins: rp.origins.clone(),
            },
            "login-challenge",
            &registered.public_key,
            1,
            &json!({
                "id": registered.credential_id,
                "type": "public-key",
                "response": {
                    "clientDataJSON": b64(&client),
                    "authenticatorData": b64(&auth_data),
                    "signature": b64(signature.to_der().as_bytes()),
                }
            }),
        )
        .unwrap();
        assert_eq!(counter, 2);
        let options = registration_options(&rp, "user", "a@b.c", "Ada", challenge, &[]);
        assert_eq!(options["rp"]["id"], "photos.example");
        assert_eq!(
            authentication_options(&rp, challenge)["rpId"],
            "photos.example"
        );
    }

    #[test]
    fn a_wrong_origin_is_rejected() {
        let signing = SigningKey::random(&mut rand::thread_rng());
        let cose = cose_of(&signing);
        let rp = RelyingParty {
            id: "photos.example".into(),
            origins: vec!["https://photos.example".into()],
        };
        let auth = auth_data(&rp.id, 0, Some((b"id", &cose)));
        let client = client_data("webauthn.create", "c", "https://evil.example");
        let mut attestation = Vec::new();
        ciborium::into_writer(
            &ciborium::Value::Map(vec![
                (
                    ciborium::Value::Text("fmt".into()),
                    ciborium::Value::Text("none".into()),
                ),
                (
                    ciborium::Value::Text("attStmt".into()),
                    ciborium::Value::Map(vec![]),
                ),
                (
                    ciborium::Value::Text("authData".into()),
                    ciborium::Value::Bytes(auth),
                ),
            ]),
            &mut attestation,
        )
        .unwrap();
        let error = verify_registration(
            &rp,
            "c",
            &json!({
                "response": {
                    "clientDataJSON": b64(&client),
                    "attestationObject": b64(&attestation),
                }
            }),
        )
        .unwrap_err();
        assert!(error.contains("origin"));
    }

    #[test]
    fn packed_self_attestation_is_checked() {
        let signing = SigningKey::random(&mut rand::thread_rng());
        let cose = cose_of(&signing);
        let rp = RelyingParty {
            id: "photos.example".into(),
            origins: vec!["https://photos.example".into()],
        };
        let auth = auth_data(&rp.id, 1, Some((b"packed-cred", &cose)));
        let client = client_data("webauthn.create", "packed", "https://photos.example");
        let mut message = auth.clone();
        message.extend_from_slice(&Sha256::digest(&client));
        let signature: p256::ecdsa::Signature = signing.sign(&message);
        let mut attestation = Vec::new();
        ciborium::into_writer(
            &ciborium::Value::Map(vec![
                (
                    ciborium::Value::Text("fmt".into()),
                    ciborium::Value::Text("packed".into()),
                ),
                (
                    ciborium::Value::Text("attStmt".into()),
                    ciborium::Value::Map(vec![
                        (
                            ciborium::Value::Text("alg".into()),
                            ciborium::Value::Integer((-7i64).into()),
                        ),
                        (
                            ciborium::Value::Text("sig".into()),
                            ciborium::Value::Bytes(signature.to_der().as_bytes().to_vec()),
                        ),
                    ]),
                ),
                (
                    ciborium::Value::Text("authData".into()),
                    ciborium::Value::Bytes(auth),
                ),
            ]),
            &mut attestation,
        )
        .unwrap();
        verify_registration(
            &rp,
            "packed",
            &json!({
                "response": {
                    "clientDataJSON": b64(&client),
                    "attestationObject": b64(&attestation),
                }
            }),
        )
        .unwrap();
        let bad = verify_registration(
            &rp,
            "other",
            &json!({
                "response": {
                    "clientDataJSON": b64(&client),
                    "attestationObject": b64(&attestation),
                }
            }),
        );
        assert!(bad.is_err());
    }
}
