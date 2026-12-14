//! Le reste du produit, rempli pour la démonstration : ce qui ne vient pas
//! d'une mesure mais d'un réglage ou d'un travail d'équipe — clients (mode
//! MSP), équipes et dossiers, comptes, silences, consignes, rapports
//! planifiés, sites sur la carte, canaux de notification (jamais utilisés :
//! les envois sont coupés).
//!
//! Deux clients :
//!
//! - **Home lab** (le client 1, la maison) : le parc d'origine ;
//! - **Larkspur Freight**, une société de transport et logistique (sites HQ et Warehouse) : un
//!   contrôleur de domaine Windows, Veeam, un réseau Omada, Microsoft 365, et
//!   l'agent relais posé dans le bureau qui interroge ce qui ne se voit pas
//!   d'Internet.
//!
//! Tout est fixe et daté relativement au démarrage ; rien ne sort.

use std::collections::BTreeMap;
use std::time::Duration;

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use dumbmonit_proto::{Credential, TargetId};

use super::estate::{ENTRA_NAME, M365_NAME, OFFICE_DEVICES};
use super::synthetic::{AGENT_HOST, OFFICE_SITE, RELAY_HOST, WINDOWS_HOST};
use crate::auth::clients::MspSettings;
use crate::auth::users::{self, NewUser, Role};
use crate::crypto::Cipher;
use crate::db;
use crate::db::Db;
use crate::db::targets::TargetInput;

/// Le client PME, après le client 1 (la maison).
pub const OFFICE_CLIENT: &str = "Larkspur Freight";
const HOME_CLIENT: &str = "Home lab";

/// Sondes du bureau, confiées au relais : (nom, type, adresse).
pub const OFFICE_CHECKS: &[(&str, &str, &str)] = &[
    ("intranet-hq.home.arpa", "http", "https://intranet-hq.home.arpa/"),
    ("nas-wh.home.arpa", "ping", "nas-wh.home.arpa"),
    ("printer-wh.home.arpa", "ping", "printer-wh.home.arpa"),
    ("www.example.com (TLS)", "tls", "www.example.com:443"),
];

/// Dossiers de la liste des équipements : (dossier, noms).
const FOLDERS: &[(&str, &[&str])] = &[
    (
        "Infrastructure",
        &[
            "pve.home.arpa",
            "nas.home.arpa",
            "pbs.home.arpa",
            "truenas.home.arpa",
            "bmc-r740.home.arpa",
            "kopia.home.arpa",
            AGENT_HOST,
        ],
    ),
    (
        "Network",
        &[
            "fw.home.arpa",
            "unifi.home.arpa",
            "switch-core.home.arpa",
            "switch-attic.home.arpa",
            "ap-attic.home.arpa",
            "printer.home.arpa",
            "nextcloud.home.arpa (DNS)",
        ],
    ),
    (
        "Apps",
        &[
            "nextcloud.home.arpa",
            "home-assistant.home.arpa",
            "jellyfin.home.arpa",
            "vault.home.arpa",
            "nextcloud.home.arpa (TLS)",
        ],
    ),
    (
        "Internet",
        &[
            "crowdsec.home.arpa",
            "Cloudflare edge",
            "example.com",
            "example.net",
            "example.org",
            "example.com (DNS)",
        ],
    ),
    (
        "Warehouse",
        &[
            WINDOWS_HOST,
            RELAY_HOST,
            "vbr-wh.home.arpa",
            "omada-wh.home.arpa",
            "intranet-hq.home.arpa",
            "nas-wh.home.arpa",
            "printer-wh.home.arpa",
            "www.example.com (TLS)",
        ],
    ),
    ("Microsoft 365", &[M365_NAME, ENTRA_NAME]),
];

/// Remplit tout ce qui n'est pas une mesure. `targets` reçoit les sondes du
/// bureau, que l'historique rétroactif doit connaître.
pub async fn run(
    pool: &Db,
    cipher: &Cipher,
    targets: &mut Vec<(TargetId, String, String)>,
) -> Result<()> {
    let find = |targets: &[(TargetId, String, String)], name: &str| {
        targets.iter().find(|(_, n, _)| n == name).map(|(id, _, _)| *id)
    };
    let relay = find(targets.as_slice(), RELAY_HOST).context("demo relay agent")?;

    // Les sondes du bureau passent par le relais : le serveur ne voit pas ce
    // réseau-là.
    for (name, kind, address) in OFFICE_CHECKS {
        let input = TargetInput {
            name: name.to_string(),
            address: address.to_string(),
            kind: kind.to_string(),
            profile_id: None,
            parent_id: None,
            via_agent: Some(relay),
            interval: Duration::from_secs(60),
            enabled: true,
            tags: BTreeMap::new(),
            credential: Some(Credential::None),
            group_name: String::new(),
        };
        let id = db::targets::create(pool, cipher, &input).await?;
        targets.push((id, name.to_string(), kind.to_string()));
    }
    for name in OFFICE_DEVICES {
        db::query("UPDATE targets SET via_agent = ? WHERE name = ?")
            .bind(relay)
            .bind(*name)
            .execute(pool)
            .await?;
    }
    for (folder, names) in FOLDERS {
        for name in *names {
            db::query("UPDATE targets SET group_name = ? WHERE name = ?")
                .bind(*folder)
                .bind(*name)
                .execute(pool)
                .await?;
        }
    }

    let office = seed_clients(pool).await?;
    seed_people(pool, office).await?;
    let channels = seed_channels(pool).await?;
    seed_locations(pool).await?;
    seed_silences(pool, targets.as_slice()).await?;
    // La démonstration montre tous les modules facultatifs.
    let all = crate::features::Features {
        wall: true,
        sla_reports: true,
        status_pages: true,
        slo: true,
    };
    crate::features::save(pool, &all).await?;
    seed_runbooks(pool, office).await?;
    seed_reports(pool, &channels, office).await?;
    if let Some(docker) = find(targets.as_slice(), AGENT_HOST) {
        // Une machine qui chauffe un peu tous les soirs : son seuil est relevé.
        db::query(
            "INSERT INTO rule_overrides (rule_uid, target_id, threshold, clear_threshold, enabled)
             VALUES ('cpu_high', ?, 92, 85, NULL)",
        )
        .bind(docker)
        .execute(pool)
        .await
        .context("demo rule override")?;
    }
    Ok(())
}

/// Mode MSP : la maison et le bureau, chacun ses équipements.
async fn seed_clients(pool: &Db) -> Result<i64> {
    crate::auth::clients::save_settings(pool, &MspSettings { enabled: true }).await?;
    db::query(
        "UPDATE clients SET name = ?, description = ?, contacts = ?, report_timezone = ?
         WHERE id = 1",
    )
    .bind(HOME_CLIENT)
    .bind("The family homelab: hypervisor, storage, media and home automation.")
    .bind(r#"["admin@example.com"]"#)
    .bind("Europe/Berlin")
    .execute(pool)
    .await
    .context("demo home client")?;
    let office: i64 = db::query_scalar(
        "INSERT INTO clients (name, description, contacts, monitor_quota, sla_report,
                              sla_objective, report_timezone)
         VALUES (?, ?, ?, 40, 1, 99.5, 'Europe/Berlin') RETURNING id",
    )
    .bind(OFFICE_CLIENT)
    .bind("Freight and logistics company, 40 people. Managed since 2024.")
    .bind(r#"["it@example.com","ops@example.com"]"#)
    .fetch_one(pool)
    .await
    .context("demo office client")?;
    for (_, names) in
        FOLDERS.iter().filter(|(folder, _)| *folder == "Warehouse" || *folder == "Microsoft 365")
    {
        for name in *names {
            db::query("UPDATE targets SET client_id = ? WHERE name = ?")
                .bind(office)
                .bind(*name)
                .execute(pool)
                .await?;
        }
    }
    Ok(office)
}

/// Les comptes de la démonstration, en plus du visiteur. Aucun n'a de mot de
/// passe : on ne peut pas s'y connecter.
async fn seed_people(pool: &Db, office: i64) -> Result<()> {
    let mut ids = Vec::new();
    for (username, display_name, role) in [
        ("noe", "Demo Admin", Role::Admin),
        ("sam", "Demo Operator", Role::Operator),
        ("wh.viewer", "Warehouse Viewer", Role::Viewer),
    ] {
        let id = users::insert(
            pool,
            NewUser { username, display_name, role, password_hash: None, oidc: None },
        )
        .await?
        .with_context(|| format!("demo account {username}"))?;
        ids.push(id);
    }
    let (sam, viewer) = (ids[1], ids[2]);
    // Le lecteur ne voit que l entrepôt.
    db::query(
        "INSERT INTO client_members (client_id, user_id) VALUES (?, ?) ON CONFLICT DO NOTHING",
    )
    .bind(office)
    .bind(viewer)
    .execute(pool)
    .await?;
    // Une équipe réseau, qui opère les dossiers réseau des deux clients.
    let team: i64 = db::query_scalar(
        "INSERT INTO teams (name, description) VALUES ('Network', ?) RETURNING id",
    )
    .bind("Firewalls, switches and Wi-Fi, at home and at the office.")
    .fetch_one(pool)
    .await?;
    db::query("INSERT INTO team_members (team_id, user_id) VALUES (?, ?)")
        .bind(team)
        .bind(sam)
        .execute(pool)
        .await?;
    for (folder, level) in [("Network", "operate"), ("Warehouse", "read")] {
        db::query("INSERT INTO team_folder_grants (team_id, folder, level) VALUES (?, ?, ?)")
            .bind(team)
            .bind(folder)
            .bind(level)
            .execute(pool)
            .await?;
    }
    Ok(())
}

/// Identifiants des canaux semés ici.
struct Channels {
    email: i64,
}

/// Canaux en plus des deux du semis : courriel, Teams, Telegram, Gotify,
/// PagerDuty. Aucun secret n'est rangé, et rien ne partira jamais.
async fn seed_channels(pool: &Db) -> Result<Channels> {
    let mut ids = Vec::new();
    for (name, kind, settings) in [
        (
            "Email (Home lab)",
            "smtp",
            r#"{"host":"mail.home.arpa","security":"starttls","port":587,"from":"monitoring@example.com","to":["admin@example.com"]}"#,
        ),
        ("Larkspur IT (Teams)", "teams", "{}"),
        ("Night shift (Telegram)", "telegram", r#"{"chat_id":"-1002345678901"}"#),
        ("Gotify (home)", "gotify", r#"{"server_url":"https://gotify.home.arpa"}"#),
        ("PagerDuty (MSP)", "pagerduty", r#"{"region":"eu","source":"dumbmonit-demo"}"#),
    ] {
        let id: i64 = db::query_scalar(
            "INSERT INTO notification_channels (name, kind, enabled, settings)
             VALUES (?, ?, 1, ?) RETURNING id",
        )
        .bind(name)
        .bind(kind)
        .bind(settings)
        .fetch_one(pool)
        .await
        .with_context(|| format!("demo channel {name}"))?;
        ids.push(id);
    }
    Ok(Channels { email: ids[0] })
}

/// Le entrepôt sur la carte du monde : le site déclaré par le relais
/// et le contrôleur de domaine. Le reste est affecté à la maison (Utrecht).
async fn seed_locations(pool: &Db) -> Result<()> {
    db::query(
        "INSERT INTO locations (name, address, latitude, longitude, site)
         VALUES ('Warehouse', '12 Dock Street, Rotterdam, Netherlands', 51.9225, 4.4792, ?)",
    )
    .bind(OFFICE_SITE)
    .execute(pool)
    .await
    .context("demo office location")?;
    db::query(
        "INSERT INTO locations (name, address, latitude, longitude, site)
         VALUES ('Offsite backups', 'Colo facility, Frankfurt, Germany', 50.1109, 8.6821, '')",
    )
    .execute(pool)
    .await?;
    db::query(
        "UPDATE targets SET location_id = (SELECT id FROM locations WHERE name = 'Warehouse')
         WHERE client_id = (SELECT id FROM clients WHERE name = ?)",
    )
    .bind(OFFICE_CLIENT)
    .execute(pool)
    .await?;
    db::query(
        "UPDATE targets SET location_id = (SELECT id FROM locations WHERE name = 'Offsite backups')
         WHERE name = 'pbs.home.arpa'",
    )
    .execute(pool)
    .await?;
    // Aucun site par défaut : le reste est affecté à la maison, explicitement.
    db::query(
        "UPDATE targets SET location_id = (SELECT id FROM locations WHERE name = 'Home')
         WHERE location_id IS NULL AND (SELECT COUNT(*) FROM locations WHERE name = 'Home') > 0",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Un silence hebdomadaire (le nettoyage du NAS le dimanche) et un silence
/// ponctuel en cours (l'imprimante du bureau en réparation).
async fn seed_silences(pool: &Db, targets: &[(TargetId, String, String)]) -> Result<()> {
    let find = |name: &str| targets.iter().find(|(_, n, _)| n == name).map(|(id, _, _)| *id);
    let now = Utc::now();
    let ends = now + chrono::Duration::hours(3);
    let rfc = |at: DateTime<Utc>| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let silences = [
        (
            "Sunday scrub",
            "The weekly data scrub slows the NAS down: no latency alerts meanwhile.",
            find("nas.home.arpa"),
            r#"{"kind":"weekly","days":[6],"start_minute":120,"end_minute":300,"utc_offset_minutes":0,"timezone":"Europe/Berlin"}"#
                .to_string(),
        ),
        (
            "Printer repair",
            "Technician on site until noon, the printer is unplugged.",
            find("printer-wh.home.arpa"),
            format!(
                r#"{{"kind":"once","starts_at":"{}","ends_at":"{}"}}"#,
                rfc(now - chrono::Duration::hours(1)),
                rfc(ends)
            ),
        ),
    ];
    for (name, comment, target, schedule) in silences {
        db::query(
            "INSERT INTO silences (name, comment, target_id, matchers, schedule, enabled)
             VALUES (?, ?, ?, '{}', ?, 1)",
        )
        .bind(name)
        .bind(comment)
        .bind(target)
        .bind(schedule)
        .execute(pool)
        .await
        .context("demo silence")?;
    }
    Ok(())
}

/// Une consigne : (titre, texte, liens, client).
type Runbook = (&'static str, &'static str, &'static [(&'static str, &'static str)], Option<i64>);

/// Consignes : ce qu'on fait quand telle alerte sonne.
async fn seed_runbooks(pool: &Db, office: i64) -> Result<()> {
    let runbooks: [Runbook; 4] = [
        (
            "A web service is down",
            "1. Open the monitor: is it the service or the host?\n\
             2. On docker01: `docker compose ps` in /srv/stacks/<app>.\n\
             3. Restart the container, then watch the probe turn green.\n\
             4. Still down after 10 minutes: post an incident on the Home services page.",
            &[("rule", "service_down"), ("kind", "http")],
            None,
        ),
        (
            "NAS: volume or disk warning",
            "1. DSM → Storage Manager: which drive, which volume?\n\
             2. A drive flagged *crashed*: replace it from the spare shelf (WD Red Plus 8 TB).\n\
             3. Let the repair finish before any reboot.\n\
             4. Check that the nightly Hyper Backup ran afterwards.",
            &[("kind", "synology"), ("kind", "truenas")],
            None,
        ),
        (
            "Network: switch or access point unreachable",
            "1. Several devices behind the same switch down at once: start with the switch.\n\
             2. Check the PoE budget on switch-core (Gi9 to Gi12).\n\
             3. Power-cycle the device from the switch port, not at the wall.",
            &[("group", "Network")],
            None,
        ),
        (
            "Larkspur: backup job failed",
            "1. Veeam console on VBR01 → History: read the error of the last session.\n\
             2. Retry the job once. A second failure: call the warehouse manager before 18:00.\n\
             3. Note the incident in the monthly SLA report.",
            &[("kind", "veeam")],
            Some(office),
        ),
    ];
    for (title, body, links, client) in runbooks {
        let id: i64 = db::query_scalar(
            "INSERT INTO runbooks (title, body, updated_by, client_id) VALUES (?, ?, 'noe', ?)
             RETURNING id",
        )
        .bind(title)
        .bind(body)
        .bind(client)
        .fetch_one(pool)
        .await
        .context("demo runbook")?;
        for (scope, value) in links {
            db::query("INSERT INTO runbook_links (runbook_id, scope, value) VALUES (?, ?, ?)")
                .bind(id)
                .bind(*scope)
                .bind(*value)
                .execute(pool)
                .await?;
        }
    }
    Ok(())
}

/// Un résumé hebdomadaire pour la maison, le rapport SLA mensuel du bureau.
async fn seed_reports(pool: &Db, channels: &Channels, office: i64) -> Result<()> {
    let armed = (Utc::now() - chrono::Duration::days(20))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    let last = (Utc::now() - chrono::Duration::days(3))
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    db::query(
        "INSERT INTO report_schedules (name, enabled, frequency, weekday, hour, timezone,
             recipients, channel_id, armed_at, last_sent_at, kind)
         VALUES ('Weekly homelab digest', 1, 'weekly', 0, 8, 'Europe/Berlin', ?, ?, ?, ?, 'digest')",
    )
    .bind(r#"["admin@example.com"]"#)
    .bind(channels.email)
    .bind(&armed)
    .bind(&last)
    .execute(pool)
    .await
    .context("demo digest schedule")?;
    db::query(
        "INSERT INTO report_schedules (name, enabled, frequency, day_of_month, hour, timezone,
             recipients, channel_id, armed_at, kind, attach_pdf, attach_csv, objective, client_id)
         VALUES ('Larkspur monthly SLA', 1, 'monthly', 1, 7, 'Europe/Berlin', ?, ?, ?, 'sla', 1, 1,
                 99.5, ?)",
    )
    .bind(r#"["it@example.com","ops@example.com"]"#)
    .bind(channels.email)
    .bind(&armed)
    .bind(office)
    .execute(pool)
    .await
    .context("demo SLA schedule")?;
    Ok(())
}
