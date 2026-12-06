use tracing::{error, info, level_filters::LevelFilter};
use tracing_subscriber::EnvFilter;

use luna_rs::{configuration, models::LunaError, server};

#[tokio::main]
async fn main() -> Result<(), LunaError> {
    use tokio::signal::unix as signal;
    init_tracing();

    #[cfg(feature = "o11y")]
    {
        use metrics_exporter_prometheus::PrometheusBuilder;
        use std::net::SocketAddr;

        const METRICS_ADDR: &str = "0.0.0.0:9000";
        info!("Starting metrics server");
        PrometheusBuilder::new()
            .with_http_listener(METRICS_ADDR.parse::<SocketAddr>().unwrap())
            .install()
            .expect("Failed to install prometheus recorder");
        info!("Metrics server started at {METRICS_ADDR}");
    }

    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("No other rustls crypto provider is installed before this point.");

    let vars = configuration::ConfigurationVariables::new().inspect_err(|e| {
        error!(err = %e, "Failed to load configuration.");
    })?;

    info!("Starting luna-rs v{}", env!("CARGO_PKG_VERSION"));
    let mut server = server::Server::new(vars).await;

    let mut sigterm = signal::signal(tokio::signal::unix::SignalKind::terminate())?;
    let mut sigint = signal::signal(tokio::signal::unix::SignalKind::interrupt())?;

    tokio::select! {
        res = server.start() => {
            if let Err(e) = res {
                error!(error = %e, "Fatal runtime error.");
                return Err(LunaError::Runtime(Box::new(e)));
            }
        }
        _ = sigint.recv() => info!("SIGINT received. Shutting down..."),
        _ = sigterm.recv() => info!("SIGTERM received. Shutting down..."),
    };

    server.stop().await;
    info!("Graceful shutdown complete.");
    Ok(())
}

fn init_tracing() {
    // Only fall back to the per-profile luna_rs level when RUST_LOG is unset,
    // so an explicit RUST_LOG is always honoured.
    let filter = match std::env::var(EnvFilter::DEFAULT_ENV) {
        Ok(_) => EnvFilter::builder()
            .with_default_directive(LevelFilter::INFO.into())
            .from_env_lossy(),
        Err(_) => EnvFilter::builder()
            .with_default_directive(LevelFilter::INFO.into())
            .parse_lossy(format!(
                "luna_rs={}",
                if cfg!(debug_assertions) {
                    "trace"
                } else {
                    "warn"
                }
            )),
    };

    let subscriber = tracing_subscriber::fmt().with_env_filter(filter);

    #[cfg(debug_assertions)]
    subscriber.pretty().init();

    #[cfg(not(debug_assertions))]
    subscriber.json().init();
}
