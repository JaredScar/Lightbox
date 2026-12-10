use std::collections::HashMap;
use std::env;
use std::path::PathBuf;

#[derive(Debug, Clone)]
pub struct Settings {
    pub host: String,
    pub port: u16,
    pub database_url: String,
    pub media_location: PathBuf,
    pub web_root: PathBuf,
    pub ml_url: String,
    pub log_level: String,
    pub log_format: String,
    pub environment: String,
    pub allow_setup: bool,
    pub job_sweep: bool,
    pub redis_url: Option<String>,
}

impl Settings {
    pub fn from_env() -> Result<Self, String> {
        let file = load_dotenv_file();
        let env = |key: &str| env::var(key).ok().or_else(|| file.get(key).cloned());
        let host = env("IMMICH_HOST").unwrap_or_else(|| "0.0.0.0".into());
        let port = env("IMMICH_PORT")
            .unwrap_or_else(|| "2283".into())
            .parse::<u16>()
            .map_err(|_| "IMMICH_PORT is not a number".to_string())?;
        let media = env("IMMICH_MEDIA_LOCATION").unwrap_or_else(|| "/data".into());
        let media_location = PathBuf::from(&media);
        if !media_location.is_absolute() {
            return Err(format!(
                "IMMICH_MEDIA_LOCATION must be an absolute path, got {media}"
            ));
        }
        let web_root = env("LIGHTBOX_WEB_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                let docker = PathBuf::from("/build/www");
                if docker.is_dir() {
                    docker
                } else {
                    PathBuf::from("web-dist")
                }
            });
        Ok(Self {
            host,
            port,
            database_url: database_url(&env)?,
            media_location,
            web_root,
            ml_url: env("IMMICH_MACHINE_LEARNING_URL")
                .unwrap_or_else(|| "http://immich-machine-learning:3003".into()),
            log_level: env("IMMICH_LOG_LEVEL").unwrap_or_else(|| "info".into()),
            log_format: env("IMMICH_LOG_FORMAT").unwrap_or_else(|| "console".into()),
            environment: env("IMMICH_ENV").unwrap_or_else(|| "production".into()),
            allow_setup: flag(env("IMMICH_ALLOW_SETUP").as_deref(), true),
            job_sweep: flag(env("LIGHTBOX_JOB_SWEEP").as_deref(), true),
            redis_url: redis_url(&env),
        })
    }
}

fn redis_url(env: &impl Fn(&str) -> Option<String>) -> Option<String> {
    if let Some(url) = env("REDIS_URL") {
        let scheme = url.to_ascii_lowercase();
        if scheme.starts_with("redis://") || scheme.starts_with("rediss://") {
            return Some(url);
        }
        return None;
    }
    let host = env("REDIS_HOSTNAME").unwrap_or_default();
    if host.is_empty() {
        return None;
    }
    let port = env("REDIS_PORT").unwrap_or_else(|| "6379".into());
    let db = env("REDIS_DBINDEX").unwrap_or_else(|| "0".into());
    let username = env("REDIS_USERNAME").unwrap_or_default();
    let password = env("REDIS_PASSWORD").unwrap_or_default();
    let mut url = url::Url::parse("redis://localhost").ok()?;
    if !username.is_empty() || !password.is_empty() {
        url.set_username(&username).ok()?;
        url.set_password(Some(&password)).ok()?;
    }
    url.set_host(Some(&host)).ok()?;
    let port: u16 = port.parse().ok()?;
    url.set_port(Some(port)).ok()?;
    url.set_path(&format!("/{db}"));
    Some(url.to_string())
}

fn database_url(env: &impl Fn(&str) -> Option<String>) -> Result<String, String> {
    if let Some(url) = env("DB_URL") {
        return Ok(url);
    }
    let host = env("DB_HOSTNAME").unwrap_or_else(|| "database".into());
    let port = env("DB_PORT").unwrap_or_else(|| "5432".into());
    let user = env("DB_USERNAME").unwrap_or_else(|| "postgres".into());
    let password = env("DB_PASSWORD").unwrap_or_else(|| "postgres".into());
    let name = env("DB_DATABASE_NAME").unwrap_or_else(|| "immich".into());
    let mut url = url::Url::parse("postgres://localhost").map_err(|error| error.to_string())?;
    url.set_username(&user)
        .map_err(|_| "DB_USERNAME is not a valid URL user".to_string())?;
    url.set_password(Some(&password))
        .map_err(|_| "DB_PASSWORD is not a valid URL password".to_string())?;
    url.set_host(Some(&host))
        .map_err(|_| "DB_HOSTNAME is not a valid host".to_string())?;
    url.set_port(Some(
        port.parse()
            .map_err(|_| "DB_PORT is not a number".to_string())?,
    ))
    .map_err(|_| "DB_PORT is not valid".to_string())?;
    url.set_path(&format!("/{name}"));
    if let Some(mode) = env("DB_SSL_MODE") {
        url.query_pairs_mut().append_pair("sslmode", &mode);
    }
    Ok(url.to_string())
}

fn flag(value: Option<&str>, default: bool) -> bool {
    match value.map(|v| v.to_ascii_lowercase()) {
        Some(value) if value == "false" || value == "0" || value == "no" => false,
        Some(value) if value == "true" || value == "1" || value == "yes" => true,
        _ => default,
    }
}

fn load_dotenv_file() -> HashMap<String, String> {
    let mut map = HashMap::new();
    // The installer writes `.env` beside the binary. The working directory
    // overrides that file, and process environment overrides both.
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            merge_dotenv(&mut map, &dir.join(".env"));
        }
    }
    merge_dotenv(&mut map, std::path::Path::new(".env"));
    map
}

fn merge_dotenv(map: &mut HashMap<String, String>, path: &std::path::Path) {
    let Ok(text) = std::fs::read_to_string(path) else {
        return;
    };
    map.extend(parse_dotenv(&text));
}

fn parse_dotenv(text: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((key, value)) = line.split_once('=') {
            map.insert(
                key.trim().to_string(),
                value.trim().trim_matches('"').to_string(),
            );
        }
    }
    map
}

pub fn ensure_writable(path: &std::path::Path) -> Result<(), String> {
    std::fs::create_dir_all(path)
        .map_err(|error| format!("upload folder {}: {error}", path.display()))?;
    let probe = path.join(".lightbox-write-probe");
    std::fs::write(&probe, b"ok")
        .map_err(|error| format!("upload folder is not writable: {error}"))?;
    let _ = std::fs::remove_file(probe);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse_dotenv;

    #[test]
    fn dotenv_keeps_the_last_value_and_skips_comments() {
        let map = parse_dotenv("# comment\nIMMICH_PORT=2283\nIMMICH_PORT=\"3000\"\n");
        assert_eq!(map.get("IMMICH_PORT").map(String::as_str), Some("3000"));
    }
}
