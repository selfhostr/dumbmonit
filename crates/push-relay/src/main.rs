//! Point d'entrée du relais : configuration, client FCM, écoute HTTP.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use dumbmonit_push_relay::apns::ApnsHttp;
use dumbmonit_push_relay::config::Config;
use dumbmonit_push_relay::fcm::{FcmHttp, PushSender};
use dumbmonit_push_relay::routes::{Relay, router};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    let filter = std::env::var("RUST_LOG")
        .ok()
        .and_then(|directives| EnvFilter::try_new(directives).ok())
        .unwrap_or_else(|| EnvFilter::new("info,hyper=warn"));
    tracing_subscriber::fmt().with_env_filter(filter).with_target(false).init();

    let config = Config::from_env()?;
    let sender: Option<Arc<dyn PushSender>> = match &config.fcm_service_account_file {
        Some(path) => {
            let http = reqwest::Client::builder()
                .user_agent(concat!("dumbmonit-push-relay/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(10))
                .build()
                .context("building the HTTP client")?;
            let fcm = FcmHttp::from_file(http, path)?;
            info!(?fcm, "FCM configured");
            Some(Arc::new(fcm))
        }
        None => {
            warn!("FCM_SERVICE_ACCOUNT_FILE is not set: registrations work, pushes answer 503");
            None
        }
    };

    let apns: Option<Arc<dyn PushSender>> = match &config.apns {
        Some(settings) => {
            let http = reqwest::Client::builder()
                .user_agent(concat!("dumbmonit-push-relay/", env!("CARGO_PKG_VERSION")))
                .connect_timeout(Duration::from_secs(10))
                .build()
                .context("building the HTTP client")?;
            let apns = ApnsHttp::from_settings(http, settings)?;
            info!(?apns, sandbox = settings.sandbox, "APNs configured");
            Some(Arc::new(apns))
        }
        None => {
            warn!("APNS_KEY_PATH is not set: iPhone pushes answer 503");
            None
        }
    };

    let Config { listen, public_url, sealer, limits, client_ip_header, .. } = config;
    let relay = Relay::new(sealer, &public_url, sender, limits, client_ip_header).with_apns(apns);
    info!(audience = relay.audience(), %listen, "push relay starting");
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .with_context(|| format!("listening on {listen}"))?;
    axum::serve(
        listener,
        router(Arc::new(relay)).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .context("serving HTTP")
}

/// Attend `SIGTERM` (arrêt de conteneur) ou `Ctrl+C`.
async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(error) => warn!(%error, "cannot listen for SIGTERM"),
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => info!("interrupt received"),
        _ = terminate => info!("SIGTERM received"),
    }
}
