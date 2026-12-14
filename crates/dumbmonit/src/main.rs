//! Point d'entrée de DumbMonit : sous-commandes, démarrage, assemblage du
//! routeur de l'API (`dumbmonit-api`) et des services du serveur
//! (`dumbmonit-server`), arrêt propre.

use anyhow::{Context, Result};
use dumbmonit_api::api;
use dumbmonit_server::config::Config;
use dumbmonit_server::state::{AppState, Inner};
use dumbmonit_server::{alerting, auth, collectors, crypto, db, demo, notify, scheduler, tsdb};
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

fn main() -> Result<()> {
    // `dumbmonit pack lint|test …` : outils d'auteur de paquet, sans serveur, sans
    // base, sans configuration — ils ne font que lire des fichiers.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("pack") {
        std::process::exit(dumbmonit_pack::cli::run(&args[1..]));
    }

    // `dumbmonit healthcheck` : sonde du HEALTHCHECK Docker (image sans shell ni
    // curl). Ni base, ni VictoriaMetrics, ni logs : seulement un code de sortie.
    if args.first().map(String::as_str) == Some("healthcheck") {
        // Conteneur lancé en `user: "0:0"` : la sonde tourne en root elle aussi.
        // Elle abandonne root avant tout, sans rien toucher sur disque.
        #[cfg(unix)]
        if let Err(error) = dumbmonit_server::privileges::drop_if_root() {
            eprintln!("healthcheck: cannot drop root: {error}");
            std::process::exit(1);
        }
        std::process::exit(dumbmonit_server::healthcheck::run());
    }

    // `dumbmonit ha status|promote` : état et promotion du serveur de secours,
    // par des fichiers de `/data/ha` — ni base ni réseau.
    if args.first().map(String::as_str) == Some("ha") {
        #[cfg(unix)]
        if let Err(error) = dumbmonit_server::privileges::drop_if_root() {
            eprintln!("ha: cannot drop root: {error}");
            std::process::exit(1);
        }
        std::process::exit(dumbmonit_server::ha::cli::run(&args[1..]));
    }

    // `dumbmonit db copy --to postgres://…` : copie de la base SQLite vers
    // PostgreSQL, serveur arrêté. Le fichier SQLite n'est ouvert qu'en lecture.
    if args.first().map(String::as_str) == Some("db") {
        #[cfg(unix)]
        if let Err(error) = dumbmonit_server::privileges::drop_if_root() {
            eprintln!("db: cannot drop root: {error}");
            std::process::exit(1);
        }
        std::process::exit(db::copy::cli(&args[1..]));
    }

    // `dumbmonit --check-config` : lit l'environnement comme au démarrage, dit ce
    // qui ne va pas et les valeurs effectives (jamais un secret), puis sort. Ni
    // base, ni réseau, ni privilèges abandonnés.
    if args.iter().any(|arg| arg == "--check-config" || arg == "check-config") {
        std::process::exit(check_config());
    }

    init_tracing();

    let config = Config::from_env().context("invalid configuration")?;

    // Lancé en root (`user: "0:0"`, comme dans docker-compose.yml) : `/data` est
    // remis au nom de l'utilisateur du serveur, puis les privilèges sont
    // abandonnés pour de bon — avant la base, VictoriaMetrics et le réseau. Les
    // sous-commandes ci-dessus ne font jamais de chown (`healthcheck` abandonne
    // root sans rien toucher).
    #[cfg(unix)]
    let startup = dumbmonit_server::privileges::prepare(&config.data_dir)?;
    #[cfg(not(unix))]
    let startup = ();

    info!(version = env!("CARGO_PKG_VERSION"), workers = config.workers, "starting DumbMonit");

    // Le runtime est construit à la main plutôt que par `#[tokio::main]` : c'est
    // le seul moyen de fixer le nombre de threads d'après la configuration.
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(config.workers)
        // Le pool bloquant ne sert qu'aux lectures de fichiers (`tokio::fs`) et à
        // quelques résolutions DNS : 512 threads par défaut, seize suffisent.
        .max_blocking_threads(16)
        .thread_name("dumbmonit-worker")
        .enable_all()
        .build()
        .context("building the async runtime")?;
    runtime.block_on(run(config, startup))
}

#[cfg(unix)]
type Startup = dumbmonit_server::privileges::Startup;
#[cfg(not(unix))]
type Startup = ();

/// Attente maximale du vidage final du tampon d'écriture : assez pour un lot
/// complet, bien en deçà du délai de grâce laissé au conteneur pour s'arrêter.
const FINAL_FLUSH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

async fn run(mut config: Config, startup: Startup) -> Result<()> {
    tokio::fs::create_dir_all(&config.data_dir)
        .await
        .with_context(|| format!("creating directory {}", config.data_dir.display()))?;
    ensure_data_dir_writable(&config.data_dir, startup).await?;

    let secret = resolve_secret(&config).await?;
    // Base choisie dans l'interface (`/data/database.json`, sauf si
    // `DUMBMONIT_DATABASE_URL` est posée) : une bascule programmée y est faite
    // maintenant, avant toute ouverture de la base.
    let switched = db::switch::prepare(&mut config, &secret).await?;
    // Serveur de secours (`DUMBMONIT_HA_DIR`) : en attente, on reste ici — ni
    // base ouverte, ni VictoriaMetrics, ni port, ni sonde — jusqu'à la
    // promotion ; actif, le bail est tenu et la base locale est la bonne.
    // `docker stop` l'arrête aussi en attente : le processus est souvent le
    // PID 1 du conteneur, qui ignore SIGTERM sans gestionnaire.
    let ha = tokio::select! {
        started = dumbmonit_server::ha::start(&config, &secret) => started?,
        () = shutdown_signal() => {
            info!("stopped while waiting as the standby server");
            return Ok(());
        }
    };
    if config.demo {
        // Démonstration publique : la base repart de zéro à chaque démarrage, et
        // rien ne doit jamais partir vers l'extérieur (voir `demo`).
        warn!(
            "DUMBMONIT_DEMO is set: read-only public demo, database recreated with fictional data"
        );
        if !config.uses_postgres() {
            demo::reset_database(&config.database_path()).await?;
        }
        notify::disable_sending();
    }
    let pool = db::open_configured(&config).await?;
    if config.demo && config.uses_postgres() {
        demo::truncate_tables(&pool).await?;
    }
    let cipher = db::init_cipher(&pool, &secret).await?;
    if let Some(outcome) = &switched {
        db::switch::record_outcome(&pool, outcome).await;
    }
    // Réplique de la base vers le répertoire partagé, pour le serveur en attente
    // (SQLite seulement : avec PostgreSQL, les deux serveurs visent la même base).
    if let Some(ha) = &ha {
        ha.spawn_replication(pool.clone());
    }
    if config.reset_password {
        auth::reset_password(&pool).await?;
        warn!(
            "DUMBMONIT_RESET_PASSWORD is set: all accounts and sessions removed — \
             remove the variable once the first admin has been created again"
        );
    }
    // Les en-têtes de webhook rangés en clair par une version antérieure passent
    // dans les secrets chiffrés. Un échec n'empêche pas de démarrer : l'API ne
    // les renvoie de toute façon plus.
    if let Err(error) = db::alerts::lift_legacy_webhook_headers(&pool, &cipher).await {
        warn!(?error, "webhook headers could not be moved to secrets");
    }
    if !config.uses_postgres() {
        info!(database = %config.database_path().display(), "database ready");
    }
    // Les captures d'écran des sites surveillés ont été retirées : leurs
    // fichiers ne servent plus.
    dumbmonit_server::webchange::store::remove_legacy_screenshots(&config.data_dir).await;
    // Journaux du serveur : fichiers quotidiens dans `/data/logs` et
    // destinations configurées. Ce qui a été émis depuis le démarrage attendait
    // en file et y est écrit en premier.
    dumbmonit_server::logs::start(&pool, &cipher, &config.data_dir).await;
    // Le fond de carte en ligne, s'il y en a un, entre dans la politique de
    // sécurité de l'interface.
    api::locations::load_basemap(&pool).await;
    // Paire VAPID des notifications Web Push : générée au premier démarrage,
    // chiffrée en base. Un échec ici n'empêche pas de surveiller : il sera
    // retenté à la première demande de l'interface.
    if let Err(error) =
        dumbmonit_server::notify::webpush::vapid::load_or_create(&pool, &cipher).await
    {
        warn!(?error, "Web Push keys unavailable");
    }

    // Pas encore d'administrateur : la création du premier compte exige le code
    // affiché ici, que seul qui lit le journal du serveur connaît.
    let setup_code = config.setup_code.get_or_insert_with(auth::setup_code::generate).clone();
    if !config.demo && auth::users::count(&pool).await? == 0 {
        auth::setup_code::announce(&setup_code);
        // Départ du chronomètre du premier lancement (Réglages → À propos).
        let boot = dumbmonit_server::first_run::Milestone::FirstBoot;
        dumbmonit_server::first_run::record(&pool, boot).await;
    }

    let victoria_url = config.effective_victoria_url();
    // Clé des routes d'administration du VictoriaMetrics embarqué, propre à ce
    // démarrage : elle n'est écrite nulle part et n'existe que dans ce processus.
    let vm_admin_key = dumbmonit_server::crypto::generate_secret();
    let mut victoria = tsdb::Victoria::new(&victoria_url)?;
    if config.vm_embedded() {
        victoria = victoria.with_admin_key(vm_admin_key.clone());
    }
    if config.vm_embedded() {
        // Budget mémoire des VictoriaMetrics déduit du parc, une fois par démarrage
        // (les relances du superviseur gardent ces valeurs).
        let fleet = match db::targets::count_enabled(&pool).await {
            Ok(count) => count,
            Err(error) => {
                warn!(error = %format!("{error:#}"), "fleet size unreadable, large-fleet memory used");
                i64::MAX
            }
        };
        let plan = tsdb::sizing::plan(fleet, &config.vm_memory, &config.vm_long_memory);
        info!(
            fleet,
            main = %plan.main,
            long = %plan.long,
            go_tuned = plan.main_go_limit.is_some(),
            "embedded VictoriaMetrics memory sized"
        );
        config.vm_memory = plan.main;
        config.vm_long_memory = plan.long;
        config.vm_go_limit = plan.main_go_limit;
        config.vm_long_go_limit = plan.long_go_limit;
    }
    let embedded_vm = if config.vm_embedded() {
        // Sans URL externe, l'image se suffit : VictoriaMetrics est lancé ici même
        // et le démarrage attend qu'il réponde — une erreur à ce stade (binaire
        // absent, port pris) doit arrêter le serveur, pas le laisser tourner à vide.
        // La rétention réglée dans l'interface l'emporte sur l'environnement.
        let retention = match dumbmonit_server::storage::settings::load(&pool, &config).await {
            Ok(settings) => settings.metrics.flag,
            Err(error) => {
                warn!(error = %format!("{error:#}"), "storage settings unreadable, environment used");
                config.vm_retention.clone()
            }
        };
        let vm = tsdb::EmbeddedVm::start(tsdb::EmbeddedConfig {
            flavor: tsdb::Flavor::Metrics,
            binary: config.vm_binary.clone(),
            data_path: config.vm_data_path(),
            listen: config.vm_listen.clone(),
            retention,
            memory: config.vm_memory.clone(),
            go_memory_limit: config.vm_go_limit,
            admin_key: vm_admin_key,
            health_url: format!("{victoria_url}/health"),
        })
        .await
        .context("starting the embedded VictoriaMetrics")?;
        Some(vm)
    } else {
        match victoria.health().await {
            Ok(()) => info!(url = %victoria_url, "VictoriaMetrics reachable"),
            // On ne bloque pas le démarrage : l'ordre de lancement des conteneurs
            // n'est pas garanti, et le tampon d'écriture retentera de lui-même.
            Err(error) => {
                warn!(url = %victoria_url, %error, "VictoriaMetrics unreachable at startup")
            }
        }
        None
    };

    let sink = tsdb::spawn_writer_with(
        victoria.clone(),
        config.write_flush_interval,
        config.write_flush_size,
    );

    // Équipements simulés de la démonstration : lancés avant le premier client
    // HTTP partagé, qui doit connaître leurs adresses dès sa construction.
    let estate = if config.demo {
        let estate = demo::estate::start().await.context("starting the demo devices")?;
        dumbmonit_collectors::http::set_resolve_overrides(estate.resolve.clone());
        Some(estate)
    } else {
        None
    };

    // Paquets d'intégration activés : relus ici pour les profils SNMP qu'ils
    // apportent, que le collecteur SNMP doit connaître dès sa construction. Leurs
    // collecteurs HTTP sont enregistrés plus bas, dans l'étage d'exécution.
    let packs = dumbmonit_server::packs::load_enabled(&pool).await?;
    // Meraki, PAN-OS, SonicWall et UniFi Protect sont devenus des paquets : leurs
    // cibles prennent le type du paquet avant que le planificateur ne les lise.
    dumbmonit_server::packs::convert_moved_kinds(&pool).await?;

    // Une vérification de site interrompue par un arrêt du serveur a laissé son
    // verrou : il est levé avant que le collecteur ne reprenne.
    dumbmonit_server::webchange::store::release_all(&pool).await?;
    dumbmonit_server::netconfig::store::release_all(&pool).await?;

    // Le registre écarte des étiquettes les options des types compilés, que
    // décrivent les tables de l'API : elles sont posées dans le serveur d'abord.
    api::install();
    // Liste unique, partagée avec l'agent relais (`collectors::builtin`).
    let mut registry = collectors::builtin(&pool, &config, &packs);
    if config.demo {
        demo::register_synthetic(&mut registry);
    }
    // Types définis par les paquets : dans l'étage du registre que l'API
    // d'installation modifie ensuite sans redémarrage.
    for pack in &packs {
        if let Err(error) = dumbmonit_server::packs::activate(&registry, pack) {
            warn!(pack = pack.id(), %error, "integration pack not registered");
        }
    }
    info!(collectors = ?registry.kinds(), "collectors registered");

    let seeded = match &estate {
        Some(estate) => Some(
            demo::seed::run(&pool, &cipher, &sink, &estate.devices)
                .await
                .context("seeding the demo estate")?,
        ),
        None => None,
    };

    // Les canaux de notification ne doivent jamais viser ce serveur ni sa base
    // de métriques, dont certaines routes ne demandent aucune authentification.
    dumbmonit_server::notify::guard::protect_config(&config).await;

    let bind = config.bind;
    // Gardé pour le vidage final : les clones de l'état partagé restent tenus par
    // les tâches de fond jusqu'à la fin du runtime.
    let final_sink = sink.clone();
    let state = AppState::new(Inner { config, pool, cipher, victoria, sink, collectors: registry });
    // Historique long terme, VictoriaLogs embarqué et agrégateur : rien ici
    // n'empêche de surveiller si l'un d'eux ne démarre pas.
    state.storage().set_metrics(embedded_vm).await;
    dumbmonit_server::storage::start(&state).await;

    // Version exécutée et version dont l'instance vient : de quoi dire à
    // l'administrateur quels changements de configuration la mise à jour demande.
    if !state.config.demo {
        let version = env!("CARGO_PKG_VERSION");
        let recorded = dumbmonit_server::upgrade_notes::record_version(&state.pool, version);
        if let Err(error) = recorded.await {
            tracing::warn!(%error, "cannot record the running version");
        }
    }

    // Journaux centralisés : écrivain vers VictoriaLogs, table des émetteurs,
    // serveur syslog et récepteur de traps (chacun désactivé par défaut).
    if !state.config.demo {
        dumbmonit_server::logs::central::spawn(state.clone());
        dumbmonit_server::logs::attach::spawn(state.pool.clone());
        dumbmonit_server::logs::syslog::spawn();
        dumbmonit_server::logs::traps::spawn();
        dumbmonit_server::logs::trap_users::spawn_load(state.clone());
        // Flux réseau (bêta) : récepteurs NetFlow/IPFIX et sFlow, coupés par défaut.
        dumbmonit_server::flows::spawn(state.clone());
    }

    scheduler::spawn(state.clone());
    // Configuration en fichiers : appliquée au démarrage puis à chaque changement.
    dumbmonit_server::gitops::watch::spawn(state.clone());
    dumbmonit_server::reports::spawn(state.clone());
    api::spawn_status_deliveries(state.clone());
    // Moniteurs enfants des hyperviseurs et clusters qui l'ont demandé.
    api::spawn_auto_children(state.clone());
    alerting::spawn(state.clone());
    dumbmonit_server::remediation::spawn(state.clone());
    dumbmonit_server::security::spawn(state.clone());
    dumbmonit_server::vulns::spawn(state.clone());
    // Fiche d'inventaire par équipement et historique de ses changements.
    dumbmonit_server::inventory::spawn(state.clone());
    // Mesures de l'instance elle-même et battement de cœur sortant (`selfmon`).
    dumbmonit_server::selfmon::spawn(state.clone());
    // Scans de découverte planifiés et inventaire du réseau.
    dumbmonit_server::netinventory::spawn(state.clone());
    dumbmonit_server::netconfig::spawn(state.clone());
    collectors::agent::spawn_policy_scheduler(state.clone());
    // Garde de l'enrôlement : message groupé chaque minute, jetons en veille.
    collectors::agent::enrolment::spawn(state.clone());
    match seeded {
        Some(seeded) => demo::spawn(state.clone(), seeded),
        // Sauvegardes locales planifiées de la base, et la mesure qui dit qu'elles
        // ont bien lieu (`backup::local`). Inutiles pour une base jetable.
        None => dumbmonit_server::backup::local::spawn(state.clone()),
    }

    // Canal chiffré des agents : autorité interne (créée au premier démarrage),
    // certificat du serveur, puis son propre port. Pas dans la démonstration
    // publique, qui n'a pas d'agents.
    if let Some(agent_bind) = state.config.agent_listen.filter(|_| !state.config.demo) {
        dumbmonit_server::agent_tls::init(&state)
            .await
            .context("preparing the encrypted agent channel")?;
        dumbmonit_server::agent_tls::spawn_refresh(state.clone());
        let tcp = tokio::net::TcpListener::bind(agent_bind)
            .await
            .with_context(|| format!("cannot listen on {agent_bind} (DUMBMONIT_AGENT_LISTEN)"))?;
        let agents = dumbmonit_server::agent_tls::listen(state.clone(), tcp)
            .context("agent channel listener")?;
        let router = dumbmonit_server::agent_tls::router(state.clone(), api::agent_routes(&state));
        info!(
            bind = %agent_bind,
            pin = %state.agent_tls().pins().first().map_or("", String::as_str),
            "encrypted agent channel available (TLS 1.3, mTLS, X25519MLKEM768)"
        );
        tokio::spawn(async move {
            let served = axum::serve(
                agents,
                router
                    .into_make_service_with_connect_info::<dumbmonit_server::agent_tls::AgentPeer>(
                    ),
            )
            .with_graceful_shutdown(shutdown_signal())
            .await;
            if let Err(error) = served {
                tracing::error!(%error, "encrypted agent channel stopped");
            }
        });
    }

    // HTTPS sur le port de l'interface, et lui seul : certificat fourni ou
    // autosigné ; sans certificat, pas de démarrage (voir `web_tls`).
    dumbmonit_server::web_tls::init(&state).await.context("preparing HTTPS on the web port")?;
    dumbmonit_server::web_tls::spawn_refresh(state.clone());

    let tcp = tokio::net::TcpListener::bind(bind)
        .await
        .with_context(|| format!("cannot listen on {bind}"))?;
    let listener = dumbmonit_server::web_tls::listen(state.web_tls().clone(), tcp)
        .context("web port listener")?;
    info!(%bind, "interface available over HTTPS (plain HTTP is redirected, never served)");

    // Écoute publique (8444 par défaut, `DUMBMONIT_PUBLIC_LISTEN=off` la ferme) :
    // même certificat, mais seulement les pages de statut, l'application mobile
    // (clé d'appareil) et la fin de l'appairage ; rien d'administratif.
    // Un seul état d'authentification pour les deux écoutes (codes d'appairage).
    let (main_router, public_router) = api::routers(state.clone());
    if let Some(public_bind) = state.config.public_listen.filter(|_| !state.config.demo) {
        let tcp = tokio::net::TcpListener::bind(public_bind)
            .await
            .with_context(|| format!("cannot listen on {public_bind} (DUMBMONIT_PUBLIC_LISTEN)"))?;
        let public = dumbmonit_server::web_tls::listen(state.web_tls().clone(), tcp)
            .context("public port listener")?;
        let router = public_router;
        info!(bind = %public_bind, "public port: status pages and mobile app only");
        tokio::spawn(async move {
            let served = axum::serve(
                public,
                router.into_make_service_with_connect_info::<dumbmonit_server::web_tls::WebPeer>(),
            )
            .with_graceful_shutdown(shutdown_signal())
            .await;
            if let Err(error) = served {
                tracing::error!(%error, "public port stopped");
            }
        });
    }

    // `ConnectInfo` : l'adresse du client, pour les compteurs de tentatives et
    // le journal d'audit (voir `auth::client_ip`).
    let state_for_shutdown = state.clone();
    axum::serve(
        listener,
        main_router.into_make_service_with_connect_info::<dumbmonit_server::web_tls::WebPeer>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await
    .context("HTTP server error")?;

    // Vidage explicite du tampon d'écriture, avant l'arrêt de VictoriaMetrics :
    // la tâche d'écriture serait sinon annulée avec le runtime, et les derniers
    // échantillons perdus à chaque arrêt du conteneur.
    if !final_sink.flush(FINAL_FLUSH_TIMEOUT).await {
        warn!(timeout = ?FINAL_FLUSH_TIMEOUT, "final write flush failed or timed out, samples lost");
    }
    // VictoriaLogs et l'historique long terme d'abord, les mesures brutes en
    // dernier.
    state_for_shutdown.storage().stop_all().await;
    // Dernière réplique, puis bail rendu : l'autre serveur peut prendre la main.
    if let Some(ha) = &ha {
        ha.shutdown(&state_for_shutdown.pool).await;
    }

    info!("clean shutdown");
    Ok(())
}

/// Corps de `--check-config`. Rend le code de sortie : 0 si la configuration se
/// lit, 1 sinon. Les avertissements n'en changent pas.
fn check_config() -> i32 {
    match Config::from_env() {
        Err(error) => {
            eprintln!("Configuration problem:");
            for cause in error.chain() {
                eprintln!("  - {cause}");
            }
            1
        }
        Ok(config) => {
            println!("Configuration is valid. Effective settings (no secret shown):");
            for setting in config.effective() {
                let env = setting.env.map(|name| format!("  [{name}]")).unwrap_or_default();
                println!("  {:<22} {}{env}", setting.key, setting.value);
            }
            for warning in config.warnings() {
                println!("warning: {warning}");
            }
            0
        }
    }
}

fn init_tracing() {
    // Lecture brute des deux noms : `env_var` avertirait avant que l'abonné
    // n'existe, et l'avertissement serait perdu. Il est rejoué juste après.
    let raw = std::env::var("DUMBMONIT_LOG").ok();
    let filter = raw
        .as_deref()
        .and_then(|directives| EnvFilter::try_new(directives).ok())
        .unwrap_or_else(|| EnvFilter::new("info,sqlx=warn,hyper=warn"));
    // La console comme avant, et à côté la couche qui garde les journaux sur
    // disque et les expédie (`logs`) ; le filtre vaut pour les deux.
    use tracing_subscriber::layer::SubscriberExt;
    use tracing_subscriber::util::SubscriberInitExt;
    tracing_subscriber::registry()
        .with(filter)
        .with(tracing_subscriber::fmt::layer().with_target(false))
        .with(dumbmonit_server::logs::layer())
        .init();
    let _ = dumbmonit_server::config::env_var("DUMBMONIT_LOG");
}

/// Vérifie tout de suite que le répertoire de données est accessible, avec un
/// message qui dit quoi faire selon la cause probable (volume nommé, bind mount,
/// SELinux…). Sans ce contrôle, l'erreur arrive plus loin, sur `secret.key` ou
/// sur la base, sous une forme qui n'explique rien.
async fn ensure_data_dir_writable(data_dir: &std::path::Path, startup: Startup) -> Result<()> {
    let probe = data_dir.join(".write-test");
    let outcome = match tokio::fs::write(&probe, b"").await {
        Ok(()) => tokio::fs::remove_file(&probe).await,
        Err(error) => Err(error),
    };
    match outcome {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            #[cfg(unix)]
            {
                use dumbmonit_server::privileges;
                let diagnosis = privileges::diagnose(data_dir, startup);
                anyhow::bail!("{}", privileges::explain_not_writable(data_dir, &diagnosis));
            }
            #[cfg(not(unix))]
            {
                let () = startup;
                anyhow::bail!("{} is not writable by the server", data_dir.display());
            }
        }
        Err(error) => {
            Err(anyhow::Error::from(error).context(format!("writing to {}", data_dir.display())))
        }
    }
}

/// Détermine le secret d'instance : variable d'environnement si fournie, sinon
/// fichier persistant, sinon génération au premier démarrage.
///
/// Le fichier permet à `docker compose up` de fonctionner sans configuration, tout
/// en gardant les identifiants déchiffrables après un redémarrage.
async fn resolve_secret(config: &Config) -> Result<String> {
    if let Some(secret) = &config.secret {
        info!("instance secret provided by the environment");
        return Ok(secret.clone());
    }

    let path = config.secret_path();
    match tokio::fs::read_to_string(&path).await {
        Ok(secret) => {
            let secret = secret.trim().to_string();
            if secret.is_empty() {
                anyhow::bail!(
                    "the file {} is empty: restore it, or delete it to generate a new one",
                    path.display()
                );
            }
            Ok(secret)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let secret = crypto::generate_secret();
            write_secret_file(&path, &secret).await?;
            warn!(
                path = %path.display(),
                "instance secret generated — back up this file with the database, \
                 without it the device credentials cannot be recovered"
            );
            Ok(secret)
        }
        Err(error) => {
            Err(anyhow::Error::from(error).context(format!("reading {}", path.display())))
        }
    }
}

async fn write_secret_file(path: &std::path::Path, secret: &str) -> Result<()> {
    tokio::fs::write(path, secret).await.with_context(|| format!("writing {}", path.display()))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .await
            .with_context(|| format!("restricting permissions on {}", path.display()))?;
    }
    Ok(())
}

/// Attend `SIGTERM` (arrêt de conteneur), `Ctrl+C`, ou un redémarrage demandé
/// depuis l'interface : la politique de redémarrage du conteneur relance
/// alors le serveur.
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
        () = dumbmonit_server::lifecycle::wait_for_restart() => {
            info!("restart requested from the web interface, stopping")
        }
    }
}
