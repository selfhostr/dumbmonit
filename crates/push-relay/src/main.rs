//! Point d'entrée du relais : configuration, clients APNs/FCM par
//! application, routes DumbMonit et Plimail, écoute HTTP.

use std::io::IsTerminal;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use dumbmonit_push_relay::apps::Apps;
use dumbmonit_push_relay::config::Config;
use dumbmonit_push_relay::plimail::store::Store;
use dumbmonit_push_relay::plimail::{self, PlimailRelay};
use dumbmonit_push_relay::routes::{Relay, router};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    let filter = std::env::var("RUST_LOG")
        .ok()
        .and_then(|directives| EnvFilter::try_new(directives).ok())
        .unwrap_or_else(|| EnvFilter::new("info,hyper=warn,sqlx=warn"));
    // Couleurs seulement sur un terminal : `docker logs` et les tests lisent du texte brut.
    let ansi = std::io::stdout().is_terminal();
    tracing_subscriber::fmt().with_env_filter(filter).with_target(false).with_ansi(ansi).init();

    let config = Config::from_env()?;
    let http = reqwest::Client::builder()
        .user_agent(concat!("dumbmonit-push-relay/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .context("building the HTTP client")?;
    let apps = Arc::new(Apps::build(&config.apps, &http)?);
    for app in &config.apps {
        if !app.has_provider() {
            warn!(app = %app.id, "neither APNs nor FCM configured: its pushes answer 503");
        }
    }

    let Config { listen, public_url, sealer, limits, client_ip_header, plimail, .. } = config;
    let audience = public_url.origin().ascii_serialization();
    let dumbmonit_routes = sealer.is_some();
    let relay = Relay::new(sealer, &public_url, apps.clone(), limits, client_ip_header.clone());
    let mut app = router(Arc::new(relay));

    let mut plimail_relay = None;
    if let Some(settings) = plimail {
        let store = Store::open(&settings.db_path).await?;
        let served = apps.get(&settings.app).context("the Plimail app is not configured")?;
        let relay = PlimailRelay::new(
            store,
            served.clone(),
            settings.instances,
            audience.clone(),
            settings.limits,
            client_ip_header,
        );
        info!(app = relay.app_id(), instances = relay.instance_count(), "Plimail routes enabled");
        let relay = Arc::new(relay);
        plimail_relay = Some(relay.clone());
        app = app.merge(plimail::router(relay));
    }

    let ids: Vec<&str> = apps.ids().collect();
    info!(%audience, %listen, apps = ?ids, dumbmonit_routes, "push relay starting");
    let listener = tokio::net::TcpListener::bind(listen)
        .await
        .with_context(|| format!("listening on {listen}"))?;
    let served = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
        .await
        .context("serving HTTP");
    // La base SQLite est fermée proprement (WAL reporté dans le fichier).
    if let Some(relay) = plimail_relay {
        relay.store().close().await;
    }
    served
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
