//! SMTP send path used by the admin test-email route and by welcome and album mail.
//!
//! Transport is lettre with rustls. Certificate verification stays on. A host
//! that is not a DNS name falls back to an unauthenticated TCP connection with
//! STARTTLS when the relay builder rejects it.

use std::time::Duration;

use lettre::message::header::ContentType;
use lettre::message::{Attachment, Message, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParameters};
use lettre::{AsyncSmtpTransport, AsyncTransport, Tokio1Executor};
use serde_json::Value;

pub struct Smtp {
    pub host: String,
    pub port: u16,
    pub secure: bool,
    pub username: String,
    pub password: String,
    pub ignore_cert: bool,
}

#[allow(clippy::too_many_arguments)]
pub async fn send(
    smtp: &Smtp,
    from: &str,
    reply_to: &str,
    to: &str,
    subject: &str,
    text: &str,
    html: &str,
    image: Option<(&str, &[u8])>,
) -> Result<String, String> {
    if smtp.host.is_empty() {
        return Err("smtp host is not configured".into());
    }
    let alternative = MultiPart::alternative()
        .singlepart(
            SinglePart::builder()
                .header(ContentType::TEXT_PLAIN)
                .body(text.to_string()),
        )
        .singlepart(
            SinglePart::builder()
                .header(ContentType::TEXT_HTML)
                .body(html.to_string()),
        );
    let mixed = match image {
        Some((path, bytes)) => MultiPart::related().multipart(alternative).singlepart(
            Attachment::new_inline(String::from("album-thumbnail"))
                .body(bytes.to_vec(), image_type(path)),
        ),
        None => alternative,
    };
    let email = Message::builder()
        .from(
            from.parse()
                .map_err(|e: lettre::address::AddressError| e.to_string())?,
        )
        .reply_to(
            reply_to
                .parse()
                .map_err(|e: lettre::address::AddressError| e.to_string())?,
        )
        .to(to
            .parse()
            .map_err(|e: lettre::address::AddressError| e.to_string())?)
        .subject(subject)
        .multipart(mixed)
        .map_err(|e| e.to_string())?;
    let message_id = email
        .headers()
        .get_raw("Message-ID")
        .unwrap_or("lightbox")
        .trim()
        .to_string();

    let mailer = transport(smtp)?;
    mailer.send(email).await.map_err(|e| e.to_string())?;
    Ok(message_id)
}

/// Send when `notifications.smtp.enabled` is true and a host is configured.
/// A disabled transport returns without an error. Failures are logged.
pub fn spawn_configured(
    config: serde_json::Value,
    to: String,
    subject: String,
    text: String,
    html: String,
) {
    spawn_message(config, to, subject, text, html, None);
}

pub fn spawn_message(
    config: serde_json::Value,
    to: String,
    subject: String,
    text: String,
    html: String,
    image: Option<(String, Vec<u8>)>,
) {
    tokio::spawn(async move {
        if let Err(error) = deliver(&config, &to, &subject, &text, &html, image.as_ref()).await {
            tracing::warn!(%error, %to, "email was not sent");
        }
    });
}

fn image_type(path: &str) -> ContentType {
    let lower = path.to_ascii_lowercase();
    let mime = if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else {
        "image/jpeg"
    };
    ContentType::parse(mime).unwrap_or(ContentType::TEXT_PLAIN)
}

async fn deliver(
    config: &serde_json::Value,
    to: &str,
    subject: &str,
    text: &str,
    html: &str,
    image: Option<&(String, Vec<u8>)>,
) -> Result<(), String> {
    let smtp_config = &config["notifications"]["smtp"];
    if !smtp_config["enabled"].as_bool().unwrap_or(false) {
        return Ok(());
    }
    let transport = &smtp_config["transport"];
    let host = transport["host"].as_str().unwrap_or("").trim();
    if host.is_empty() {
        return Ok(());
    }
    let from = smtp_config["from"].as_str().unwrap_or("").trim();
    if from.is_empty() {
        return Err("smtp from address is not configured".into());
    }
    let reply = smtp_config["replyTo"].as_str().unwrap_or("").trim();
    let reply = if reply.is_empty() { from } else { reply };
    send(
        &Smtp {
            host: host.to_string(),
            port: transport["port"].as_u64().unwrap_or(587) as u16,
            secure: transport["secure"].as_bool().unwrap_or(false),
            username: transport["username"].as_str().unwrap_or("").to_string(),
            password: transport["password"].as_str().unwrap_or("").to_string(),
            ignore_cert: transport["ignoreCert"].as_bool().unwrap_or(false),
        },
        from,
        reply,
        to,
        subject,
        text,
        html,
        image.map(|(path, bytes)| (path.as_str(), bytes.as_slice())),
    )
    .await
    .map(|_| ())
}

fn transport(smtp: &Smtp) -> Result<AsyncSmtpTransport<Tokio1Executor>, String> {
    let timed = if smtp.secure {
        AsyncSmtpTransport::<Tokio1Executor>::relay(&smtp.host)
            .map(|builder| {
                builder
                    .port(smtp.port)
                    .timeout(Some(Duration::from_secs(10)))
            })
            .map_err(|e| e.to_string())
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&smtp.host)
            .map(|builder| {
                builder
                    .port(smtp.port)
                    .timeout(Some(Duration::from_secs(10)))
            })
            .map_err(|e| e.to_string())
    };
    let mut builder = match timed {
        Ok(builder) => builder,
        Err(_) => AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&smtp.host)
            .port(smtp.port)
            .timeout(Some(Duration::from_secs(10))),
    };
    if smtp.ignore_cert {
        let tls = TlsParameters::builder(smtp.host.clone())
            .dangerous_accept_invalid_certs(true)
            .build()
            .map_err(|error| error.to_string())?;
        builder = builder.tls(if smtp.secure {
            Tls::Wrapper(tls)
        } else {
            Tls::Required(tls)
        });
    }
    Ok(if smtp.username.is_empty() && smtp.password.is_empty() {
        builder.build()
    } else {
        builder
            .credentials(Credentials::new(
                smtp.username.clone(),
                smtp.password.clone(),
            ))
            .build()
    })
}

pub fn external_base(config: &Value) -> String {
    let domain = config["server"]["externalDomain"]
        .as_str()
        .unwrap_or("")
        .trim();
    if domain.is_empty() {
        "https://my.immich.app".to_string()
    } else {
        domain.to_string()
    }
}

pub fn email_allowed(preferences: &Value, flag: &str) -> bool {
    let email = &preferences["emailNotifications"];
    email["enabled"].as_bool().unwrap_or(true) && email[flag].as_bool().unwrap_or(true)
}

pub fn welcome(
    config: &Value,
    display_name: &str,
    username: &str,
    password: Option<&str>,
) -> (String, String) {
    let base = external_base(config);
    let template = config["templates"]["email"]["welcomeTemplate"]
        .as_str()
        .unwrap_or("");
    let vars = [
        ("displayName", display_name),
        ("username", username),
        ("password", password.unwrap_or("")),
        ("baseUrl", base.as_str()),
    ];
    message(
        if template.is_empty() {
            "You have been invited to a new Immich instance.".into()
        } else {
            strip_tags(&fill(template, &vars, false))
        },
        if template.is_empty() {
            format!(
                "<p style=\"margin:0\">Hey <strong>{}</strong>!</p><p>A new account has been created for you.</p><p><strong>Username</strong>: {}{}</p>",
                escape(display_name),
                escape(username),
                password
                    .map(|password| format!("<br /><strong>Password</strong>: {}", escape(password)))
                    .unwrap_or_default()
            )
        } else {
            format!("<div>{}</div>", fill(template, &vars, true))
        },
        &format!("{base}/auth/login"),
        "Login",
        "If you cannot click the button use the link below to proceed with first login.",
        &base,
    )
}

pub fn album_invite(
    config: &Value,
    album_name: &str,
    album_id: &str,
    sender_name: &str,
    recipient_name: &str,
) -> (String, String) {
    let base = external_base(config);
    let template = config["templates"]["email"]["albumInviteTemplate"]
        .as_str()
        .unwrap_or("");
    let album_url = format!("{base}/albums/{album_id}");
    let vars = [
        ("albumName", album_name),
        ("recipientName", recipient_name),
        ("senderName", sender_name),
        ("albumId", album_id),
        ("baseUrl", base.as_str()),
    ];
    message(
        if template.is_empty() {
            "You have been added to a shared album.".into()
        } else {
            strip_tags(&fill(template, &vars, false))
        },
        if template.is_empty() {
            format!(
                "<p style=\"margin:0\">Hey <strong>{}</strong>!</p><p>{} has added you to the album <strong>{}</strong>.</p>",
                escape(recipient_name),
                escape(sender_name),
                escape(album_name)
            )
        } else {
            format!("<div>{}</div>", fill(template, &vars, true))
        },
        &album_url,
        "View Album",
        "If you cannot click the button use the link below to view the album.",
        &album_url,
    )
}

pub fn album_update(
    config: &Value,
    album_name: &str,
    album_id: &str,
    recipient_name: &str,
    has_image: bool,
) -> (String, String) {
    let base = external_base(config);
    let template = config["templates"]["email"]["albumUpdateTemplate"]
        .as_str()
        .unwrap_or("");
    let album_url = format!("{base}/albums/{album_id}");
    let vars = [
        ("albumName", album_name),
        ("recipientName", recipient_name),
        ("albumId", album_id),
        ("baseUrl", base.as_str()),
    ];
    let image = if has_image {
        "<p style=\"text-align:center\"><img src=\"cid:album-thumbnail\" alt=\"\" style=\"max-width:300px;width:100%;border-radius:8px\"></p>"
    } else {
        ""
    };
    message(
        if template.is_empty() {
            "New media has been added to a shared album.".into()
        } else {
            strip_tags(&fill(template, &vars, false))
        },
        if template.is_empty() {
            format!(
                "<p style=\"margin:0\">Hey <strong>{}</strong>!</p><p>New media has been added to <strong>{}</strong>.<br>Check it out!</p>{image}",
                escape(recipient_name),
                escape(album_name)
            )
        } else {
            format!("<div>{}</div>{image}", fill(template, &vars, true))
        },
        &album_url,
        "View Album",
        "If you cannot click the button use the link below to view the album.",
        &album_url,
    )
}

pub fn test_message(config: &Value, display_name: &str) -> (String, String) {
    let base = external_base(config);
    message(
        "This is a test email from Immich.".into(),
        format!(
            "<p style=\"margin:0\">Hey <strong>{}</strong>!</p><p>This is a test email from your Immich Instance!</p><p><a href=\"{}\">{}</a></p>",
            escape(display_name),
            escape(&base),
            escape(&base)
        ),
        &base,
        "",
        "",
        "",
    )
}

fn message(
    preview: String,
    body: String,
    button_href: &str,
    button_label: &str,
    fallback: &str,
    fallback_href: &str,
) -> (String, String) {
    let button = if button_label.is_empty() {
        String::new()
    } else {
        format!(
            "<p style=\"text-align:center;margin:24px 0\"><a href=\"{href}\" style=\"background:#4250AF;color:#ffffff;border-radius:999px;padding:12px 32px;text-decoration:none;font-weight:700;text-transform:uppercase\">{label}</a></p><p style=\"font-size:12px\">{fallback}<br /><a href=\"{link}\">{link}</a></p>",
            href = escape(button_href),
            label = escape(button_label),
            fallback = escape(fallback),
            link = escape(fallback_href),
        )
    };
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><link href=\"https://fonts.gstatic.com/s/overpass/v13/qFdH35WCmI96Ajtm81GrU9vyww.woff2\" rel=\"stylesheet\"></head><body style=\"background:#F4F4F4;margin:0;padding:8px;font-family:Overpass,sans-serif;font-size:16px;color:#1f2937\"><div style=\"display:none\">{preview}</div><div style=\"max-width:465px;margin:40px auto\"><div style=\"padding:48px;border:1px solid #f87171;border-radius:50px;background:#f9fafb\"><p style=\"text-align:center\"><img src=\"https://immich.app/img/immich-logo-inline-light.png\" alt=\"Immich\" height=\"48\"></p>{body}{button}</div><hr style=\"border:none;border-top:1px solid #F6F6F4\"><p style=\"text-align:center\"><a href=\"https://play.google.com/store/apps/details?id=app.alextran.immich\"><img alt=\"Get it on Google Play\" src=\"https://immich.app/img/google-play-badge.png\"></a> <a href=\"https://apps.apple.com/sg/app/immich/id1613945652\"><img alt=\"Download on the App Store\" src=\"https://immich.app/img/ios-app-store-badge.png\"></a></p><p style=\"text-align:center;color:#6A737D;font-size:14px\"><a href=\"https://immich.app\">Immich</a> project is available under GNU AGPL v3 license.</p></div></body></html>",
        preview = escape(&preview),
    );
    let text = format!(
        "{preview}\n\n{body_text}\n{fallback_href}",
        body_text = strip_tags(&body)
    );
    (text, html)
}

fn fill(template: &str, vars: &[(&str, &str)], html: bool) -> String {
    let mut out = String::new();
    let bytes = template.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'{' {
            if let Some(end) = template[index + 1..].find('}') {
                let key = &template[index + 1..index + 1 + end];
                let value = vars
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| *value);
                match value {
                    Some(value) if !value.is_empty() => {
                        let escaped = escape(value);
                        out.push_str(if html { &escaped } else { value });
                    }
                    _ => out.push_str(&template[index..index + end + 2]),
                }
                index += end + 2;
                continue;
            }
        }
        out.push(bytes[index] as char);
        index += 1;
    }
    out
}

fn escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn strip_tags(value: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for ch in value.chars() {
        match ch {
            '<' => inside = true,
            '>' => inside = false,
            _ if !inside => out.push(ch),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn welcome_mail_names_the_account_and_the_login_link() {
        let config = json!({"server": {"externalDomain": "https://photos.example"}});
        let (text, html) = welcome(&config, "Ada", "ada@example.com", Some("secret"));
        assert!(text.contains("Ada"));
        assert!(html.contains("https://photos.example/auth/login"));
        assert!(html.contains("Username"));
        assert!(html.contains("secret"));
        assert!(html.contains("https://immich.app/img/immich-logo-inline-light.png"));
    }

    #[test]
    fn a_custom_welcome_template_replaces_tags() {
        let config = json!({
            "server": {"externalDomain": ""},
            "templates": {"email": {"welcomeTemplate": "Hello {displayName}"}}
        });
        let (_, html) = welcome(&config, "Ada", "ada@example.com", None);
        assert!(html.contains("Hello Ada"));
        assert!(html.contains("https://my.immich.app"));
    }

    #[test]
    fn album_update_mail_names_the_album_and_embeds_the_thumbnail() {
        let config = json!({"server": {"externalDomain": "https://photos.example"}});
        let (text, html) = album_update(&config, "Holiday", "album-1", "Ada", true);
        assert!(text.contains("Holiday"));
        assert!(html.contains("https://photos.example/albums/album-1"));
        assert!(html.contains("cid:album-thumbnail"));
        assert!(html.contains("View Album"));
    }
}
