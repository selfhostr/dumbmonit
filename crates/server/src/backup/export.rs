//! Lecture de la base vers un lot exportable.
//!
//! Tout ce qui est chiffré avec la clé d'instance est **déchiffré ici** :
//! identifiants d'équipement, secrets de canaux, jetons des moniteurs en
//! poussée. Ils repartent chiffrés par la phrase de passe, dans
//! [`crate::backup::bundle::seal`]. C'est ce qui permet de restaurer sur une
//! instance neuve, dont la clé n'a rien à voir avec celle d'ici — et c'est
//! exactement pourquoi `secret.key` n'a pas sa place dans un lot.
//!
//! Ce qui n'y est pas, volontairement : les séries de VictoriaMetrics, l'état
//! et l'historique des alertes, les baselines, le journal d'audit, les sessions
//! ouvertes, l'enregistrement des agents et les caches de sonde. Ce sont des
//! constats, pas de la configuration : ils se reconstituent tout seuls.

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::Value;

use crate::backup::bundle::*;
use crate::backup::monitor_templates;
use crate::crypto::Cipher;
use crate::db::{self, Db};
use crate::web::topology_edits;

/// Ce que l'opérateur choisit d'emporter.
#[derive(Debug, Clone, Copy, Default)]
pub struct ExportOptions {
    /// Empreintes de mots de passe, secrets TOTP et codes de secours des
    /// comptes.
    ///
    /// Faux par défaut : les comptes partent avec leur nom, leur rôle et leur
    /// rattachement SSO, mais sans de quoi se connecter. Un lot est fait pour
    /// voyager, et une empreinte Argon2 volée s'attaque hors ligne aussi
    /// longtemps qu'on veut. L'opérateur peut demander l'inverse quand il
    /// déménage une instance entière.
    pub include_account_secrets: bool,
    /// Versions des configurations réseau sauvegardées (`netconfig`).
    ///
    /// Faux par défaut : chacune contient tous les secrets de son équipement
    /// (mots de passe, communautés, clés partagées), et un lot est fait pour
    /// voyager. Les équipements, leurs options et les clés d'hôte mémorisées
    /// partent toujours.
    pub include_netconfig_versions: bool,
}

/// Construit le lot complet à partir de la base.
pub async fn collect(pool: &Db, cipher: &Cipher, options: ExportOptions) -> Result<Bundle> {
    let refs = target_refs(pool).await?;
    let channel_names = channel_names(pool).await?;

    Ok(Bundle {
        version: VERSION,
        created_at: crate::db::now(),
        source_version: env!("CARGO_PKG_VERSION").to_string(),
        targets: targets(pool, cipher, &refs).await?,
        rules: rules(pool, &refs, &channel_names).await?,
        rule_overrides: overrides(pool, &refs).await?,
        channels: channels(pool, cipher).await?,
        notify_policy: crate::auth::settings::get::<Value>(
            pool,
            crate::notify::policy_store::POLICY_KEY,
        )
        .await?,
        silences: silences(pool, &refs).await?,
        status_pages: status_pages(pool, &refs, &channel_names).await?,
        report_schedules: report_schedules(pool, &channel_names, &refs).await?,
        incidents: incidents(pool).await?,
        users: users(pool, cipher, options).await?,
        agent_tokens: agent_tokens(pool).await?,
        api_tokens: api_tokens(pool).await?,
        push_monitors: push_monitors(pool, cipher, &refs).await?,
        agent_sentinels: agent_sentinels(pool, cipher, &refs).await?,
        packs: packs(pool).await?,
        locations: locations(pool).await?,
        teams: teams(pool).await?,
        teams_settings: crate::auth::settings::get::<Value>(pool, crate::auth::teams::SETTINGS_KEY)
            .await?,
        oncall: crate::backup::oncall::collect(pool, cipher).await?,
        topology_corrections: topology_corrections(pool, &refs).await?,
        topology_rules: topology_rules(pool, &refs).await?,
        network_maps: crate::backup::network_maps::collect(pool, &refs).await?,
        runbooks: runbooks(pool).await?,
        remediation_actions: remediation_actions(pool, cipher, &refs).await?,
        remediation_policies: remediation_policies(pool, &refs).await?,
        netconfig_host_keys: netconfig_host_keys(pool, &refs).await?,
        netconfig_versions: if options.include_netconfig_versions {
            netconfig_versions(pool, cipher, &refs).await?
        } else {
            Vec::new()
        },
        instance: crate::instance::stored(pool).await?,
        features: crate::features::stored(pool).await?,
        clients: clients(pool).await?,
        msp_settings: crate::auth::settings::get::<Value>(pool, crate::auth::clients::SETTINGS_KEY)
            .await?,
        pack_registry: crate::auth::settings::get::<Value>(
            pool,
            crate::packs::registry::SETTINGS_KEY,
        )
        .await?,
        client_assignments: client_assignments(pool, &refs).await?,
        netscan_schedules: netscan_schedules(pool, &refs).await?,
        lun_links: lun_links(pool, &refs).await?,
        upgrade_notes_closed: upgrade_notes_closed(pool).await?,
        // Toujours écrite, valeurs par défaut comprises : un lot sans elle vient
        // d'une version antérieure à la garde (voir `restore_agent_enrolment`).
        agent_enrolment: Some(serde_json::to_value(
            crate::collectors::agent::enrolment::load_settings(pool).await?,
        )?),
        backup_schedule: crate::backup::local::stored_override(pool)
            .await?
            .map(serde_json::to_value)
            .transpose()?,
        // Seulement quand un lieu est choisi : sans lieu, rien à restaurer.
        wall_weather: match crate::weather::load_settings(pool).await? {
            settings if settings.place.is_some() => Some(serde_json::to_value(settings)?),
            _ => None,
        },
        agent_update_rollout: Some(serde_json::to_value(
            crate::collectors::agent::rollout::load(pool).await?,
        )?),
        mail_server: mail_server(pool, cipher).await?,
        report_logo: crate::reports::logo::stored(pool)
            .await?
            .map(|(logo_type, bytes)| BundleReportLogo { logo_type, data: BASE64.encode(bytes) }),
        slos: slos(pool, &refs).await?,
        annotations: crate::backup::annotations::collect(pool, &refs).await?,
        calculated_metrics: crate::backup::calculated::collect(pool).await?,
        telegraf: crate::backup::telegraf::collect(pool, &refs).await?,
        business_services: crate::backup::business::collect(pool, &refs).await?,
        auth_policy: crate::auth::settings::get::<Value>(pool, crate::auth::policy::SETTINGS_KEY)
            .await?,
        monitor_templates: monitor_templates::collect_templates(pool, &channel_names).await?,
        target_channels: monitor_templates::collect_target_channels(pool, &refs, &channel_names)
            .await?,
        backup_destinations: crate::backup::offsite::bundle::collect(pool, cipher).await?,
        accounts: crate::backup::accounts::collect(pool).await?,
        flows: crate::auth::settings::get::<Value>(pool, crate::flows::SETTINGS_KEY).await?,
        alert_correlations: crate::backup::correlations::collect(pool).await?,
        dashboards: crate::backup::dashboards::collect(pool).await?,
        dashboard_homes: crate::backup::dashboards::collect_homes(pool).await?,
        relay_groups: crate::backup::relay_groups::collect(pool, &refs).await?,
        auto_children: crate::backup::auto_children::collect(pool, &refs).await?,
        variables: crate::backup::variables::collect(pool, cipher).await?,
        snmp_trap_users: crate::backup::trap_users::collect(pool, cipher).await?,
        server_id: crate::server_id::stored(pool).await?,
    })
}

/// Les SLO ; un moniteur supprimé depuis n'a pas de référence et sort du
/// périmètre.
async fn slos(pool: &Db, refs: &HashMap<i64, String>) -> Result<Vec<BundleSlo>> {
    Ok(crate::slo::store::list(pool)
        .await?
        .into_iter()
        .map(|slo| BundleSlo {
            name: slo.name,
            description: slo.description,
            objective: slo.objective,
            window_days: slo.window_days,
            enabled: slo.enabled,
            scope_targets: slo
                .scope
                .targets
                .iter()
                .filter_map(|id| refs.get(id).cloned())
                .collect(),
            scope_groups: slo.scope.groups,
        })
        .collect())
}

/// Serveur de courriel enregistré, mot de passe déchiffré : il repart chiffré
/// par la phrase de passe. Un mot de passe illisible part vide, signalé.
async fn mail_server(pool: &Db, cipher: &Cipher) -> Result<Option<BundleMailServer>> {
    use crate::notify::mail_server;
    let Some(server) = mail_server::load_stored(pool).await? else { return Ok(None) };
    let password = match mail_server::load_password(pool, cipher).await {
        Ok(password) => password,
        Err(error) => {
            tracing::warn!(%error, "mot de passe du serveur de courriel illisible, exporté vide");
            None
        }
    };
    Ok(Some(BundleMailServer { server, password }))
}

/// Changements de configuration fermés.
async fn upgrade_notes_closed(pool: &Db) -> Result<Vec<BundleUpgradeNote>> {
    Ok(crate::upgrade_notes::closed_rows(pool)
        .await?
        .into_iter()
        .map(|row| BundleUpgradeNote {
            version: row.version,
            note_id: row.note_id,
            closed_at: row.closed_at,
            closed_by: row.closed_by,
        })
        .collect())
}

/// Scans planifiés et leurs appareils connus ou ignorés.
async fn netscan_schedules(
    pool: &Db,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleNetscanSchedule>> {
    use crate::netinventory::store;
    let schedules = store::list_schedules(pool).await?;
    let devices = store::inventory(pool, None).await?;
    let mut out = Vec::new();
    for schedule in schedules {
        // Un agent absent du lot : le scan ne peut pas lui être rattaché, et le
        // restaurer au serveur changerait son périmètre. Il n'est pas exporté.
        let agent = match schedule.agent_id {
            Some(id) => match refs.get(&id) {
                Some(reference) => Some(reference.clone()),
                None => continue,
            },
            None => None,
        };
        out.push(BundleNetscanSchedule {
            name: schedule.name,
            cidr: schedule.cidr,
            agent,
            interval_secs: schedule.interval_secs,
            depth: store::depth_name(schedule.depth).to_string(),
            enabled: schedule.enabled,
            devices: devices
                .iter()
                .filter(|d| d.schedule_id == schedule.id && d.known)
                .map(|d| BundleNetscanDevice {
                    ident: d.ident.clone(),
                    mac: d.mac.clone(),
                    ip: d.ip.clone(),
                    hostname: d.hostname.clone(),
                    vendor: d.vendor.clone(),
                    ignored: d.ignored,
                    first_seen: d.first_seen.clone(),
                    last_seen: d.last_seen.clone(),
                })
                .collect(),
        });
    }
    Ok(out)
}

/// Liens de LUN dont les deux équipements existent encore.
async fn lun_links(pool: &Db, refs: &HashMap<i64, String>) -> Result<Vec<BundleLunLink>> {
    let links = crate::db::lun_links::list_all(pool).await?;
    Ok(links
        .into_iter()
        .filter_map(|link| {
            Some(BundleLunLink {
                target: refs.get(&link.target_id)?.clone(),
                lun: link.lun,
                consumer: refs.get(&link.consumer_target_id)?.clone(),
                family: link.family,
                entity: link.entity,
                author: link.author,
            })
        })
        .collect())
}

async fn clients(pool: &Db) -> Result<Vec<BundleClient>> {
    let mut out = Vec::new();
    for client in crate::auth::clients::list(pool).await? {
        let logo = crate::auth::clients::logo(pool, client.id).await?;
        out.push(BundleClient {
            name: client.name,
            description: client.description,
            contacts: client.contacts,
            monitor_quota: client.monitor_quota,
            idp_groups: client.idp_groups,
            members: client
                .members
                .into_iter()
                .map(|m| BundleTeamMember { username: m.username, source: m.source })
                .collect(),
            logo_type: logo.as_ref().map(|(kind, _)| kind.clone()),
            logo: logo.map(|(_, bytes)| BASE64.encode(bytes)),
            sla_report: client.sla_report,
            sla_objective: client.sla_objective,
            report_timezone: client.report_timezone,
        });
    }
    Ok(out)
}

/// Le client de chaque objet qui en a un (et pas le client par défaut pour
/// les objets qui y tombent d'office), par clé naturelle.
async fn client_assignments(
    pool: &Db,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleAssignment>> {
    use crate::auth::clients::Kind;
    let names: Vec<(i64, String)> = db::query_as("SELECT id, name FROM clients")
        .fetch_all(pool)
        .await
        .context("lecture des clients")?;
    let names: HashMap<i64, String> = names.into_iter().collect();
    let mut out = Vec::new();
    let mut push = |kind: Kind, key: String, client: i64| {
        if let Some(name) = names.get(&client) {
            out.push(BundleAssignment { kind, key, client: name.clone() });
        }
    };
    for (id, client) in crate::auth::clients::target_clients(pool).await? {
        if let Some(key) = refs.get(&id) {
            push(Kind::Target, key.clone(), client);
        }
    }
    let pages: Vec<(String, i64)> =
        db::query_as("SELECT slug, client_id FROM status_pages WHERE client_id IS NOT NULL")
            .fetch_all(pool)
            .await?;
    for (slug, client) in pages {
        push(Kind::StatusPage, slug, client);
    }
    let tokens: Vec<(String, i64)> =
        db::query_as("SELECT token_hash, client_id FROM agent_tokens WHERE client_id IS NOT NULL")
            .fetch_all(pool)
            .await?;
    for (hash, client) in tokens {
        push(Kind::AgentToken, hash, client);
    }
    let channels: Vec<(String, i64)> = db::query_as(
        "SELECT name, client_id FROM notification_channels WHERE client_id IS NOT NULL",
    )
    .fetch_all(pool)
    .await?;
    for (name, client) in channels {
        push(Kind::Channel, name, client);
    }
    let rules: Vec<(String, i64)> =
        db::query_as("SELECT uid, client_id FROM alert_rules WHERE client_id IS NOT NULL")
            .fetch_all(pool)
            .await?;
    for (uid, client) in rules {
        push(Kind::Rule, uid, client);
    }
    let reports: Vec<(String, i64)> =
        db::query_as("SELECT name, client_id FROM report_schedules WHERE client_id IS NOT NULL")
            .fetch_all(pool)
            .await?;
    for (name, client) in reports {
        push(Kind::Report, name, client);
    }
    let silences: Vec<(String, Option<i64>, i64)> =
        db::query_as("SELECT name, target_id, client_id FROM silences WHERE client_id IS NOT NULL")
            .fetch_all(pool)
            .await?;
    for (name, target, client) in silences {
        let target = target.and_then(|id| refs.get(&id)).cloned().unwrap_or_default();
        push(Kind::Silence, format!("{name}\n{target}"), client);
    }
    // Objets du lot 4, par nom (titre pour une procédure).
    for (kind, sql) in [
        (
            Kind::Schedule,
            "SELECT name, client_id FROM oncall_schedules WHERE client_id IS NOT NULL",
        ),
        (
            Kind::EscalationPolicy,
            "SELECT name, client_id FROM oncall_policies WHERE client_id IS NOT NULL",
        ),
        (Kind::Runbook, "SELECT title, client_id FROM runbooks WHERE client_id IS NOT NULL"),
        (
            Kind::RemediationAction,
            "SELECT name, client_id FROM remediation_actions WHERE client_id IS NOT NULL",
        ),
    ] {
        let rows: Vec<(String, i64)> = db::query_as(sql).fetch_all(pool).await?;
        for (name, client) in rows {
            push(kind, name, client);
        }
    }
    Ok(out)
}

async fn teams(pool: &Db) -> Result<Vec<BundleTeam>> {
    let teams = crate::auth::teams::list(pool).await?;
    let mut out = Vec::with_capacity(teams.len());
    for team in teams {
        let scim: Option<(Option<String>, Option<String>, i64)> =
            db::query_as("SELECT scim_id, scim_external_id, scim_created FROM teams WHERE id = ?")
                .bind(team.id)
                .fetch_optional(pool)
                .await
                .context("rattachement SCIM d'une équipe")?;
        let (scim_id, scim_external_id, scim_created) = scim.unwrap_or_default();
        out.push(BundleTeam {
            name: team.name,
            description: team.description,
            idp_groups: team.idp_groups,
            members: team
                .members
                .into_iter()
                .map(|m| BundleTeamMember { username: m.username, source: m.source })
                .collect(),
            grants: team.grants,
            scim_id,
            scim_external_id,
            scim_created: scim_created != 0,
        });
    }
    Ok(out)
}

async fn netconfig_host_keys(
    pool: &Db,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleNetconfigHostKey>> {
    Ok(crate::netconfig::store::pinned_keys(pool)
        .await?
        .into_iter()
        .filter_map(|(id, host_key)| {
            Some(BundleNetconfigHostKey { target: refs.get(&id)?.clone(), host_key })
        })
        .collect())
}

async fn netconfig_versions(
    pool: &Db,
    cipher: &Cipher,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleNetconfigVersion>> {
    let rows = db::query(
        "SELECT target_id, fetched_at, last_seen_at, profile, added, removed, content_enc
         FROM netconfig_versions ORDER BY target_id, id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des versions de configuration")?;
    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let target_id: i64 = row.try_get("target_id")?;
        let Some(target) = refs.get(&target_id).cloned() else { continue };
        let sealed: Vec<u8> = row.try_get("content_enc")?;
        let content = match crate::netconfig::open(cipher, &sealed) {
            Ok(content) => content,
            Err(error) => {
                tracing::warn!(target = target_id, %error, "version de configuration illisible");
                continue;
            }
        };
        out.push(BundleNetconfigVersion {
            target,
            fetched_at: row.try_get("fetched_at")?,
            last_seen_at: row.try_get("last_seen_at")?,
            profile: row.try_get("profile")?,
            added: row.try_get("added")?,
            removed: row.try_get("removed")?,
            content,
        });
    }
    Ok(out)
}

/// Un nœud de la carte, désigné hors de cette instance. `None` : son
/// équipement n'existe plus, la ligne ne part pas.
fn bundle_node(id: &str, refs: &HashMap<i64, String>) -> Option<BundleNode> {
    let (host, child) = topology_edits::node_parts(id)?;
    Some(BundleNode { target: refs.get(&host)?.clone(), child })
}

async fn topology_corrections(
    pool: &Db,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleTopologyCorrection>> {
    let corrections =
        topology_edits::load_corrections(pool).await.context("lecture des corrections")?;
    Ok(corrections
        .into_iter()
        .filter_map(|c| {
            let from = match c.from.as_deref() {
                Some(id) => Some(bundle_node(id, refs)?),
                None => None,
            };
            Some(BundleTopologyCorrection {
                kind: c.kind.as_str().to_string(),
                from,
                to: bundle_node(&c.to, refs)?,
                source: c.source,
                value: c.value,
                use_for_alerts: c.use_for_alerts,
                previous_parent: c.previous_parent.and_then(|id| refs.get(&id).cloned()),
                author: c.author,
                created_at: c.created_at,
            })
        })
        .collect())
}

async fn topology_rules(pool: &Db, refs: &HashMap<i64, String>) -> Result<Vec<BundleTopologyRule>> {
    let rules = topology_edits::load_rules(pool).await.context("lecture des règles de carte")?;
    Ok(rules
        .into_iter()
        .filter_map(|r| {
            let parent = match r.spec.parent.as_deref() {
                Some(id) => Some(bundle_node(id, refs)?),
                None => None,
            };
            Some(BundleTopologyRule {
                kind: r.spec.kind.as_str().to_string(),
                status: r.status.as_str().to_string(),
                subnet: r.spec.subnet,
                address: r.spec.address,
                target_kind: r.spec.target_kind,
                source: r.spec.source,
                parent,
                evidence: r.evidence,
                author: r.author,
                created_at: r.created_at,
            })
        })
        .collect())
}

async fn locations(pool: &Db) -> Result<Vec<BundleLocation>> {
    let rows = db::query(
        "SELECT name, address, latitude, longitude, site, code FROM locations ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des emplacements")?;
    rows.iter()
        .map(|row| {
            Ok(BundleLocation {
                name: row.try_get("name")?,
                address: row.try_get("address")?,
                latitude: row.try_get("latitude")?,
                longitude: row.try_get("longitude")?,
                site: row.try_get("site")?,
                code: row.try_get("code")?,
            })
        })
        .collect()
}

async fn packs(pool: &Db) -> Result<Vec<BundlePack>> {
    Ok(crate::packs::list(pool)
        .await?
        .into_iter()
        .map(|row| BundlePack {
            id: row.id,
            version: row.version,
            yaml: row.yaml,
            enabled: row.enabled,
        })
        .collect())
}

/// Identifiant d'équipement → référence portable (`kind|address`).
async fn target_refs(pool: &Db) -> Result<HashMap<i64, String>> {
    let rows = db::query("SELECT id, kind, address FROM targets")
        .fetch_all(pool)
        .await
        .context("lecture des équipements")?;
    rows.iter()
        .map(|row| {
            let kind: String = row.try_get("kind")?;
            let address: String = row.try_get("address")?;
            Ok((row.try_get("id")?, target_ref(&kind, &address)))
        })
        .collect()
}

async fn channel_names(pool: &Db) -> Result<HashMap<i64, String>> {
    let rows = db::query("SELECT id, name FROM notification_channels")
        .fetch_all(pool)
        .await
        .context("lecture des canaux")?;
    rows.iter().map(|row| Ok((row.try_get("id")?, row.try_get("name")?))).collect()
}

async fn targets(
    pool: &Db,
    cipher: &Cipher,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleTarget>> {
    let rows = db::query(
        "SELECT id, name, address, kind, profile_id, parent_id, via_agent, interval_secs,
                enabled, cve_scan, tags, credential_enc, group_name, note, position,
                (SELECT l.name FROM locations l WHERE l.id = targets.location_id) AS location
         FROM targets ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des équipements")?;
    let mut multisite = crate::db::multisite::all(pool).await?;
    let mut relay_groups = crate::db::relay_groups::group_names(pool).await?;
    let mut policies: HashMap<i64, Vec<BundleContainerPolicy>> = HashMap::new();
    for row in db::query(
        "SELECT target_id, container, auto_restart, auto_update, prune_old_image,
                only_in_maintenance
         FROM container_policies ORDER BY target_id, container",
    )
    .fetch_all(pool)
    .await
    .context("lecture des politiques de conteneurs")?
    {
        policies.entry(row.try_get("target_id")?).or_default().push(BundleContainerPolicy {
            container: row.try_get("container")?,
            auto_restart: row.try_get::<i64, _>("auto_restart")? != 0,
            auto_update: row.try_get::<i64, _>("auto_update")? != 0,
            prune_old_image: row.try_get::<i64, _>("prune_old_image")? != 0,
            only_in_maintenance: row.try_get::<i64, _>("only_in_maintenance")? != 0,
        });
    }

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: i64 = row.try_get("id")?;
        let tags: String = row.try_get("tags")?;
        let encrypted: Option<Vec<u8>> = row.try_get("credential_enc")?;
        let credential = match encrypted {
            None => None,
            Some(bytes) => match cipher.decrypt(&bytes) {
                Ok(plain) => serde_json::from_slice::<Value>(&plain).ok(),
                // Un identifiant illisible ne doit pas faire échouer tout
                // l'export : l'équipement part sans, et le compte rendu de
                // restauration le dira.
                Err(error) => {
                    tracing::warn!(target = id, %error, "identifiants illisibles, exportés vides");
                    None
                }
            },
        };
        out.push(BundleTarget {
            kind: row.try_get("kind")?,
            address: row.try_get("address")?,
            name: row.try_get("name")?,
            profile_id: row.try_get("profile_id")?,
            parent: row.try_get::<Option<i64>, _>("parent_id")?.and_then(|p| refs.get(&p).cloned()),
            via_agent: row
                .try_get::<Option<i64>, _>("via_agent")?
                .and_then(|p| refs.get(&p).cloned()),
            relay_group: relay_groups.remove(&id),
            interval_secs: row.try_get("interval_secs")?,
            enabled: row.try_get::<i64, _>("enabled")? != 0,
            cve_scan: row.try_get::<i64, _>("cve_scan")? != 0,
            tags: serde_json::from_str(&tags).unwrap_or_default(),
            credential,
            group_name: row.try_get("group_name")?,
            note: row.try_get("note")?,
            position: row.try_get("position")?,
            location: row.try_get("location")?,
            multisite: multisite.remove(&id).map(|config| BundleMultisite {
                server: config.server,
                agents: config.agents.iter().filter_map(|a| refs.get(a).cloned()).collect(),
                quorum: config.quorum,
            }),
            container_policies: policies.remove(&id).unwrap_or_default(),
        });
    }
    Ok(out)
}

/// Remplace les identifiants d'équipement d'un sélecteur par des références.
fn selector_to_bundle(raw: &str, refs: &HashMap<i64, String>) -> Value {
    let mut value: Value = serde_json::from_str(raw).unwrap_or(serde_json::json!({"kind": "all"}));
    if value.get("kind").and_then(Value::as_str) == Some("ids")
        && let Some(ids) = value.get("ids").and_then(Value::as_array)
    {
        let named: Vec<Value> = ids
            .iter()
            .filter_map(Value::as_i64)
            .filter_map(|id| refs.get(&id))
            .map(|r| Value::String(r.clone()))
            .collect();
        value = serde_json::json!({ "kind": "refs", "refs": named });
    }
    value
}

async fn rules(
    pool: &Db,
    refs: &HashMap<i64, String>,
    channels: &HashMap<i64, String>,
) -> Result<Vec<BundleRule>> {
    let rows = db::query(
        "SELECT uid, name, description, kind, query, operator, threshold, clear_threshold,
                for_secs, severity, selector, channels, params, unit, repeat_secs,
                escalate_after_secs, enabled, builtin
         FROM alert_rules ORDER BY uid",
    )
    .fetch_all(pool)
    .await
    .context("lecture des règles")?;

    rows.iter()
        .map(|row| {
            let selector: String = row.try_get("selector")?;
            let channel_ids: String = row.try_get("channels")?;
            let params: String = row.try_get("params")?;
            let ids: Vec<i64> = serde_json::from_str(&channel_ids).unwrap_or_default();
            Ok(BundleRule {
                uid: row.try_get("uid")?,
                name: row.try_get("name")?,
                description: row.try_get("description")?,
                kind: row.try_get("kind")?,
                query: row.try_get("query")?,
                operator: row.try_get("operator")?,
                threshold: row.try_get("threshold")?,
                clear_threshold: row.try_get("clear_threshold")?,
                for_secs: row.try_get("for_secs")?,
                severity: row.try_get("severity")?,
                selector: selector_to_bundle(&selector, refs),
                channels: ids.iter().filter_map(|id| channels.get(id).cloned()).collect(),
                params: serde_json::from_str(&params).unwrap_or(Value::Null),
                unit: row.try_get("unit")?,
                repeat_secs: row.try_get("repeat_secs")?,
                escalate_after_secs: row.try_get("escalate_after_secs")?,
                enabled: row.try_get::<i64, _>("enabled")? != 0,
                builtin: row.try_get::<i64, _>("builtin")? != 0,
            })
        })
        .collect()
}

async fn overrides(pool: &Db, refs: &HashMap<i64, String>) -> Result<Vec<BundleOverride>> {
    let rows = db::query(
        "SELECT rule_uid, target_id, threshold, clear_threshold, enabled
         FROM rule_overrides ORDER BY rule_uid, target_id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des surcharges")?;

    let mut out = Vec::new();
    for row in &rows {
        let target_id: i64 = row.try_get("target_id")?;
        let Some(target) = refs.get(&target_id).cloned() else { continue };
        let enabled: Option<i64> = row.try_get("enabled")?;
        out.push(BundleOverride {
            rule_uid: row.try_get("rule_uid")?,
            target,
            threshold: row.try_get("threshold")?,
            clear_threshold: row.try_get("clear_threshold")?,
            enabled: enabled.map(|v| v != 0),
        });
    }
    Ok(out)
}

async fn channels(pool: &Db, cipher: &Cipher) -> Result<Vec<BundleChannel>> {
    let rows = db::query(
        "SELECT name, kind, enabled, settings, secret_enc, policy
         FROM notification_channels ORDER BY name",
    )
    .fetch_all(pool)
    .await
    .context("lecture des canaux")?;

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let name: String = row.try_get("name")?;
        let settings: String = row.try_get("settings")?;
        let policy: String = row.try_get("policy")?;
        let encrypted: Option<Vec<u8>> = row.try_get("secret_enc")?;
        let secrets = match encrypted {
            None => None,
            Some(bytes) => match cipher.decrypt(&bytes) {
                Ok(plain) => serde_json::from_slice::<Value>(&plain).ok(),
                Err(error) => {
                    tracing::warn!(channel = %name, %error, "secrets illisibles, exportés vides");
                    None
                }
            },
        };
        out.push(BundleChannel {
            name,
            kind: row.try_get("kind")?,
            enabled: row.try_get::<i64, _>("enabled")? != 0,
            settings: serde_json::from_str(&settings).unwrap_or(Value::Null),
            secrets,
            policy: serde_json::from_str(&policy).unwrap_or(Value::Null),
        });
    }
    Ok(out)
}

async fn silences(pool: &Db, refs: &HashMap<i64, String>) -> Result<Vec<BundleSilence>> {
    let rows = db::query(
        "SELECT name, comment, target_id, matchers, schedule, enabled FROM silences ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des silences")?;

    rows.iter()
        .map(|row| {
            let matchers: String = row.try_get("matchers")?;
            let schedule: String = row.try_get("schedule")?;
            Ok(BundleSilence {
                name: row.try_get("name")?,
                comment: row.try_get("comment")?,
                target: row
                    .try_get::<Option<i64>, _>("target_id")?
                    .and_then(|id| refs.get(&id).cloned()),
                matchers: serde_json::from_str(&matchers).unwrap_or(Value::Null),
                schedule: serde_json::from_str(&schedule).unwrap_or(Value::Null),
                enabled: row.try_get::<i64, _>("enabled")? != 0,
            })
        })
        .collect()
}

async fn report_schedules(
    pool: &Db,
    channel_names: &HashMap<i64, String>,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleReportSchedule>> {
    let slugs: HashMap<i64, String> =
        db::query_as::<(i64, String)>("SELECT id, slug FROM status_pages")
            .fetch_all(pool)
            .await
            .context("lecture des pages de statut")?
            .into_iter()
            .collect();
    Ok(crate::reports::store::list(pool)
        .await?
        .into_iter()
        .map(|row| BundleReportSchedule {
            name: row.name,
            enabled: row.enabled,
            frequency: row.frequency,
            weekday: row.weekday,
            day_of_month: row.day_of_month,
            hour: row.hour,
            timezone: row.timezone,
            recipients: row.recipients,
            channel: row.channel_id.and_then(|id| channel_names.get(&id).cloned()),
            kind: row.kind,
            attach_pdf: row.attach_pdf,
            attach_csv: row.attach_csv,
            page: row.page_id.and_then(|id| slugs.get(&id).cloned()),
            objective: row.objective,
            layout: row.layout,
            // Un moniteur supprimé depuis n'a pas de référence : il est oublié.
            scope_targets: row
                .scope
                .targets
                .iter()
                .filter_map(|id| refs.get(id).cloned())
                .collect(),
            scope_groups: row.scope.groups,
        })
        .collect())
}

async fn status_pages(
    pool: &Db,
    refs: &HashMap<i64, String>,
    channel_names: &HashMap<i64, String>,
) -> Result<Vec<BundleStatusPage>> {
    let rows = db::query(
        "SELECT id, slug, title, description, published, theme, show_uptime_days,
             accent, scenes, scene_rotation, simple, footer_text, homepage_url, domain, seo,
             access_mode, access_password_hash, subscribe_channel_id,
             subscribe_sms_channel_id, subscribe_webhook, subscribe_slack, hide_branding,
             subscribe_email, listed
         FROM status_pages ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des pages de statut")?;

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: i64 = row.try_get("id")?;
        let items = db::query(
            "SELECT target_id, label, group_name, position FROM status_page_items
             WHERE page_id = ? ORDER BY position, id",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .context("lecture des services d'une page de statut")?;

        let mut listed = Vec::with_capacity(items.len());
        for item in &items {
            let target_id: i64 = item.try_get("target_id")?;
            let Some(target) = refs.get(&target_id).cloned() else { continue };
            listed.push(BundleStatusItem {
                target,
                label: item.try_get("label")?,
                group_name: item.try_get("group_name")?,
                position: item.try_get("position")?,
            });
        }

        let groups: Vec<(String,)> = db::query_as(
            "SELECT group_name FROM status_page_groups WHERE page_id = ?
             ORDER BY position, group_name",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .context("lecture des groupes d'une page de statut")?;
        let labels = db::query(
            "SELECT target_id, label FROM status_page_group_labels
             WHERE page_id = ? ORDER BY target_id",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .context("lecture des noms publics d'une page de statut")?;
        let mut group_labels = Vec::with_capacity(labels.len());
        for row in &labels {
            let target_id: i64 = row.try_get("target_id")?;
            let Some(target) = refs.get(&target_id).cloned() else { continue };
            group_labels.push(BundleGroupLabel { target, label: row.try_get("label")? });
        }

        out.push(BundleStatusPage {
            slug: row.try_get("slug")?,
            title: row.try_get("title")?,
            description: row.try_get("description")?,
            published: row.try_get::<i64, _>("published")? != 0,
            theme: row.try_get("theme")?,
            show_uptime_days: row.try_get("show_uptime_days")?,
            items: listed,
            accent: row.try_get("accent")?,
            scenes: crate::db::status_pages::split_scenes(&row.try_get::<String, _>("scenes")?),
            scene_rotation: row.try_get("scene_rotation")?,
            simple: row.try_get::<i64, _>("simple")? != 0,
            footer_text: row.try_get("footer_text")?,
            homepage_url: row.try_get("homepage_url")?,
            domain: row.try_get("domain")?,
            seo: Some(crate::status_seo::Seo::parse(&row.try_get::<String, _>("seo")?)),
            access_mode: Some(row.try_get::<String, _>("access_mode")?)
                .filter(|mode| mode != "public"),
            access_password_hash: row.try_get("access_password_hash")?,
            groups: groups.into_iter().map(|(name,)| name).collect(),
            group_labels,
            subscriptions: Some(BundleSubscriptions {
                email: Some(row.try_get::<i64, _>("subscribe_email")? != 0),
                email_channel: row
                    .try_get::<Option<i64>, _>("subscribe_channel_id")?
                    .and_then(|id| channel_names.get(&id).cloned()),
                sms_channel: row
                    .try_get::<Option<i64>, _>("subscribe_sms_channel_id")?
                    .and_then(|id| channel_names.get(&id).cloned()),
                webhook: row.try_get::<i64, _>("subscribe_webhook")? != 0,
                slack: row.try_get::<i64, _>("subscribe_slack")? != 0,
            }),
            hide_branding: Some(row.try_get::<i64, _>("hide_branding")? != 0),
            default_lang: Some(crate::db::status_lang::default_lang(pool, id).await?)
                .filter(|lang| !lang.is_empty()),
            translations: crate::db::status_lang::list(pool, id).await?,
            listed: Some(row.try_get::<i64, _>("listed")? != 0),
        });
    }
    Ok(out)
}

async fn incidents(pool: &Db) -> Result<Vec<BundleIncident>> {
    let slugs: HashMap<i64, String> = db::query("SELECT id, slug FROM status_pages")
        .fetch_all(pool)
        .await
        .context("lecture des pages de statut")?
        .iter()
        .map(|row| Ok((row.try_get("id")?, row.try_get("slug")?)))
        .collect::<Result<_>>()?;

    let rows = db::query(
        "SELECT id, page_id, title, kind, status, severity, starts_at, ends_at
         FROM incidents ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des incidents")?;

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: i64 = row.try_get("id")?;
        let updates = db::query(
            "SELECT status, body, created_at FROM incident_updates
             WHERE incident_id = ? ORDER BY id",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .context("lecture du fil d'un incident")?;
        let postmortem = crate::db::status_pages::get_postmortem(pool, id).await?;

        out.push(BundleIncident {
            page: row.try_get::<Option<i64>, _>("page_id")?.and_then(|p| slugs.get(&p).cloned()),
            title: row.try_get("title")?,
            kind: row.try_get("kind")?,
            status: row.try_get("status")?,
            severity: row.try_get("severity")?,
            starts_at: row.try_get("starts_at")?,
            ends_at: row.try_get("ends_at")?,
            updates: updates
                .iter()
                .map(|u| {
                    Ok(BundleIncidentUpdate {
                        status: u.try_get("status")?,
                        body: u.try_get("body")?,
                        created_at: u.try_get("created_at")?,
                    })
                })
                .collect::<Result<_>>()?,
            postmortem: postmortem.map(bundle_postmortem),
        });
    }
    Ok(out)
}

fn bundle_postmortem(p: crate::db::status_pages::Postmortem) -> BundlePostmortem {
    BundlePostmortem {
        summary: p.summary,
        impact: p.impact,
        root_cause: p.root_cause,
        timeline: p.timeline,
        actions: p.actions,
        published: p.published,
        published_at: p.published_at,
    }
}

async fn users(pool: &Db, cipher: &Cipher, options: ExportOptions) -> Result<Vec<BundleUser>> {
    let rows = db::query(
        "SELECT id, username, display_name, role, password_hash, oidc_subject, oidc_issuer,
                saml_subject, saml_issuer, created_at, disabled, totp_secret, totp_enabled,
                scim_id, scim_external_id, scim_email, disabled_by_scim, email
         FROM users ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des comptes")?;

    let mut out = Vec::with_capacity(rows.len());
    for row in &rows {
        let id: i64 = row.try_get("id")?;
        let mut user = BundleUser {
            username: row.try_get("username")?,
            display_name: row.try_get("display_name")?,
            role: row.try_get("role")?,
            disabled: row.try_get::<i64, _>("disabled")? != 0,
            oidc_subject: row.try_get("oidc_subject")?,
            oidc_issuer: row.try_get("oidc_issuer")?,
            saml_subject: row.try_get("saml_subject")?,
            saml_issuer: row.try_get("saml_issuer")?,
            created_at: row.try_get("created_at")?,
            password_hash: None,
            totp_secret: None,
            totp_enabled: false,
            recovery_codes: Vec::new(),
            scim_id: row.try_get("scim_id")?,
            scim_external_id: row.try_get("scim_external_id")?,
            scim_email: row.try_get("scim_email")?,
            disabled_by_scim: row.try_get::<i64, _>("disabled_by_scim")? != 0,
            email: row.try_get("email")?,
        };

        if options.include_account_secrets {
            user.password_hash = row.try_get("password_hash")?;
            user.totp_enabled = row.try_get::<i64, _>("totp_enabled")? != 0;
            if let Some(secret) = row.try_get::<Option<Vec<u8>>, _>("totp_secret")?
                && let Ok(plain) = cipher.decrypt(&secret)
            {
                user.totp_secret = Some(BASE64.encode(plain));
            }
            let codes = db::query(
                "SELECT code_hash FROM totp_recovery_codes WHERE user_id = ? AND used_at IS NULL",
            )
            .bind(id)
            .fetch_all(pool)
            .await
            .context("lecture des codes de secours")?;
            user.recovery_codes = codes
                .iter()
                .map(|c| Ok(BASE64.encode(c.try_get::<Vec<u8>, _>("code_hash")?)))
                .collect::<Result<_>>()?;
        }
        out.push(user);
    }
    Ok(out)
}

async fn agent_tokens(pool: &Db) -> Result<Vec<BundleAgentToken>> {
    let rows = db::query(
        "SELECT name, token_hash, prefix, created_at, revoked_at FROM agent_tokens ORDER BY id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des jetons d'agent")?;

    rows.iter()
        .map(|row| {
            Ok(BundleAgentToken {
                name: row.try_get("name")?,
                token_hash: row.try_get("token_hash")?,
                prefix: row.try_get("prefix")?,
                created_at: row.try_get("created_at")?,
                revoked_at: row.try_get("revoked_at")?,
            })
        })
        .collect()
}

async fn api_tokens(pool: &Db) -> Result<Vec<BundleApiToken>> {
    let rows = db::query(
        "SELECT t.name, t.prefix, t.token_hash, t.scope, t.created_at, t.revoked_at,
                u.username AS owner
         FROM api_tokens t LEFT JOIN users u ON u.id = t.user_id ORDER BY t.id",
    )
    .fetch_all(pool)
    .await
    .context("lecture des jetons d'API")?;

    rows.iter()
        .map(|row| {
            Ok(BundleApiToken {
                name: row.try_get("name")?,
                prefix: row.try_get("prefix")?,
                token_hash: BASE64.encode(row.try_get::<Vec<u8>, _>("token_hash")?),
                scope: row.try_get("scope")?,
                created_at: row.try_get("created_at")?,
                revoked_at: row.try_get("revoked_at")?,
                user: row.try_get("owner")?,
            })
        })
        .collect()
}

/// Réglages sentinelle, désignés par l'agent (type + adresse).
async fn agent_sentinels(
    pool: &Db,
    cipher: &Cipher,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleSentinel>> {
    let ids: Vec<i64> = db::query_scalar("SELECT target_id FROM agent_sentinel ORDER BY target_id")
        .fetch_all(pool)
        .await
        .context("lecture des sentinelles")?;
    let mut out = Vec::new();
    for id in ids {
        let Some(agent) = refs.get(&id).cloned() else { continue };
        let Some(stored) = crate::collectors::agent::sentinel::load(pool, cipher, id).await? else {
            continue;
        };
        out.push(BundleSentinel {
            agent,
            enabled: stored.enabled,
            urls: stored.urls,
            pins: stored.pins,
            interval_secs: stored.interval_secs,
            threshold: stored.threshold,
            channel: stored.channel,
        });
    }
    Ok(out)
}

async fn push_monitors(
    pool: &Db,
    cipher: &Cipher,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundlePushMonitor>> {
    let rows = db::query("SELECT target_id, token_enc FROM push_monitors ORDER BY target_id")
        .fetch_all(pool)
        .await
        .context("lecture des moniteurs en poussée")?;

    let mut out = Vec::new();
    for row in &rows {
        let target_id: i64 = row.try_get("target_id")?;
        let Some(target) = refs.get(&target_id).cloned() else { continue };
        let encrypted: Vec<u8> = row.try_get("token_enc")?;
        let Ok(plain) = cipher.decrypt(&encrypted) else {
            tracing::warn!(target = target_id, "jeton de poussée illisible, non exporté");
            continue;
        };
        let Ok(token) = String::from_utf8(plain) else { continue };
        out.push(BundlePushMonitor { target, token });
    }
    Ok(out)
}

/// Sections du lot et ce qu'elles contiennent, telles que l'interface et la
/// documentation les présentent. Figé ici pour que les trois ne divergent pas.
pub fn sections() -> BTreeMap<&'static str, &'static str> {
    BTreeMap::from([
        ("targets", "Devices, their options and their credentials."),
        ("rules", "Alert rules, built-in ones included when you changed them."),
        ("rule_overrides", "Per-device thresholds and exclusions."),
        (
            "alert_correlations",
            "Event correlation rules: a cause, its symptoms, the scope and the window.",
        ),
        ("channels", "Notification channels and their secrets."),
        ("silences", "Maintenance windows."),
        ("status_pages", "Public status pages and the services they list."),
        ("incidents", "Incidents and maintenance announcements, with their post-mortems."),
        (
            "business_services",
            "Business services: aggregation rule, minimum of healthy components and components.",
        ),
        ("slos", "Service level objectives: target, window and the monitors they cover."),
        (
            "network_maps",
            "Drawn network maps: placed devices, background image and the links they show.",
        ),
        ("annotations", "Change markers drawn on the charts, with the monitors they apply to."),
        (
            "calculated_metrics",
            "Metrics you defined from other metrics (ratio, sum, change, average).",
        ),
        (
            "dashboards",
            "Each account's dashboards: their widgets, time range and sharing, and the home \
             page of each account and of the instance.",
        ),
        (
            "auto_children",
            "Automatic child monitors: each parent's settings, and the children it already \
             knows, so none is created twice.",
        ),
        ("telegraf", "Telegraf ingestion tokens, as hashes, and the host to device mappings."),
        (
            "relay_groups",
            "Relay groups of the remote sites: their relays, failover delay and monitors.",
        ),
        ("users", "Accounts, their role, email address and SSO link."),
        ("auth_policy", "Authentication policy: two-factor required for admins and operators."),
        (
            "accounts",
            "Reset link and invitation settings, pending invitations, each account's \
             personal notification choices, and custom roles with who has them.",
        ),
        ("agent_tokens", "Agent enrolment tokens, as hashes: installed agents keep working."),
        ("api_tokens", "API tokens, as hashes: existing tokens keep working."),
        ("push_monitors", "Heartbeat tokens, so the URLs your cron jobs call stay the same."),
        (
            "agent_sentinels",
            "Sentinel mode of agents: addresses watched, threshold, and the notification channel \
             (with its secret).",
        ),
        ("packs", "Integration packs, so devices of a pack type are probed again."),
        ("teams", "Teams, their members and their folder rights."),
        (
            "oncall",
            "On-call schedules, replacements, escalation policies, and each account's contacts \
             (with their secrets) and quiet hours.",
        ),
        (
            "netconfig_host_keys",
            "Remembered SSH host keys of configuration backups, so no device is trusted anew.",
        ),
        (
            "netconfig_versions",
            "Network configuration versions, only when you include them: they hold device secrets.",
        ),
        ("instance", "Instance name, language, time zone and setup state."),
        ("features", "Which optional modules are turned on."),
        ("flows", "Network flow receiver (beta): on or off, and its ports."),
        ("backup_schedule", "The schedule of the local backups, when you changed it."),
        ("backup_destinations", "Off-site backup destinations and their credentials."),
        ("clients", "MSP clients, their members, branding, and what belongs to each."),
        (
            "netscan_schedules",
            "Scheduled network scans, with the devices you marked as known or ignored.",
        ),
        ("variables", "Global variables, secret ones included, with their value."),
        ("value_maps", "Value maps: the word and tone given to each code a metric reports."),
        ("snmp_trap_users", "SNMPv3 users of the trap receiver, with their passwords."),
        (
            "server_id",
            "The identifier of this server, which the mobile app uses to tell servers apart.",
        ),
    ])
}

async fn runbooks(pool: &Db) -> Result<Vec<BundleRunbook>> {
    let list = crate::remediation::runbooks::list(pool).await.context("lecture des procédures")?;
    Ok(list
        .into_iter()
        .map(|runbook| BundleRunbook {
            title: runbook.title,
            body: runbook.body,
            links: runbook.links,
        })
        .collect())
}

async fn remediation_actions(
    pool: &Db,
    cipher: &Cipher,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleRemediationAction>> {
    use crate::remediation::store;
    let mut out = Vec::new();
    for action in store::list_actions(pool).await.context("lecture des actions")? {
        let secrets = store::action_secrets(pool, cipher, action.id).await?;
        out.push(BundleRemediationAction {
            name: action.name,
            kind: action.kind,
            params: action.params,
            secrets,
            target: action.target_id.and_then(|id| refs.get(&id).cloned()),
        });
    }
    Ok(out)
}

async fn remediation_policies(
    pool: &Db,
    refs: &HashMap<i64, String>,
) -> Result<Vec<BundleRemediationPolicy>> {
    let list =
        crate::remediation::store::list_policies(pool).await.context("lecture des politiques")?;
    Ok(list
        .into_iter()
        .map(|policy| BundleRemediationPolicy {
            action: policy.action_name,
            rule_uid: policy.rule_uid,
            target: policy.target_id.and_then(|id| refs.get(&id).cloned()),
            after_minutes: policy.after_minutes,
            max_attempts: policy.max_attempts,
            window_minutes: policy.window_minutes,
        })
        .collect())
}
