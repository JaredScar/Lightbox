use lightbox_api::Settings;

#[tokio::main]
async fn main() {
    let settings = match Settings::from_env() {
        Ok(settings) => settings,
        Err(error) => {
            eprintln!("Lightbox configuration error: {error}");
            std::process::exit(1);
        }
    };
    let level = match settings.log_level.as_str() {
        "verbose" => "debug",
        "log" => "info",
        "" => "info",
        other => other,
    };
    let directive = std::env::var("RUST_LOG").unwrap_or_else(|_| level.to_string());
    let filter = tracing_subscriber::EnvFilter::try_new(directive)
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    if settings.log_format == "json" {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .init();
    } else {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
    if let Err(error) = lightbox_api::serve(settings).await {
        tracing::error!(%error, "Lightbox stopped");
        std::process::exit(1);
    }
}
