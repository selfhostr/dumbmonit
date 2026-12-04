//! Invités du NAS : machines de Virtual Machine Manager et conteneurs de
//! Container Manager (Docker avant DSM 7.2).
//!
//! La carte de topologie les range sous le NAS, et les moniteurs enfants
//! automatiques peuvent leur donner un moniteur chacun. Les deux paquets sont
//! facultatifs : un NAS qui ne les a pas ne les annonce pas au catalogue, et
//! rien n'est demandé.
//!
//! * `SYNO.Virtualization.API.Guest` (`list`, version 1) est décrite par le
//!   guide « Virtual Machine Manager API » de Synology : `guests[]` avec
//!   `guest_name`, `status` (`running`, `shutdown`, `booting`…) et `vnics[]`,
//!   dont l'adresse matérielle `mac` de chaque carte ;
//! * `SYNO.Docker.Container` (`list`, version 1, `limit=-1`, `offset=0`,
//!   `type="all"`) n'est pas documentée : l'appel et ses paramètres sont ceux de
//!   l'interface de Container Manager, repris par la bibliothèque communautaire
//!   `N4S4/synology-api` (`docker_api.py`) ; le catalogue réel de DSM 7.4
//!   (`testdata/dsm74/api-info.json`) l'annonce en version 1, au format de
//!   requête JSON. Seuls `containers[].name` et l'état (`status`, à défaut
//!   `State.Running`) sont lus. **À vérifier sur un vrai NAS** : aucune
//!   réponse capturée n'existe encore.
//!
//! Ces lectures ne comptent jamais comme une erreur de collecte : un compte
//! sans droit sur un paquet garde un NAS surveillé, simplement sans ses
//! invités.
//!
//! Séries, une par invité (au plus [`MAX_NAMED`] de chaque sorte) :
//! `synology_vm_running{vm}`, `synology_vm_mac_info{vm, mac}` (au plus quatre
//! cartes : l'inventaire du réseau en déduit l'adresse IP) et
//! `synology_container_running{container}`.

use dumbmonit_proto::{MetricKind, ProbeError, Sample};
use serde_json::Value;

use super::client::DsmClient;
use crate::rest::MAX_NAMED;

/// Machines virtuelles de Virtual Machine Manager.
pub const API_VMM: &str = "SYNO.Virtualization.API.Guest";
/// Conteneurs de Container Manager.
pub const API_DOCKER: &str = "SYNO.Docker.Container";

const VERSION: u32 = 1;

/// Cartes réseau publiées par machine.
const MAX_MACS: usize = 4;

fn gauge(metric: &str, value: f64, ts_ms: i64) -> Sample {
    Sample::new(format!("synology_{metric}"), value, MetricKind::Gauge, ts_ms)
}

fn flag(value: bool) -> f64 {
    if value { 1.0 } else { 0.0 }
}

fn text<'a>(item: &'a Value, key: &str) -> Option<&'a str> {
    item.get(key).and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty())
}

/// Interroge et traduit la liste des machines virtuelles.
pub async fn vms(dsm: &DsmClient, ts_ms: i64) -> Result<Vec<Sample>, ProbeError> {
    let data: Value = dsm.call(API_VMM, VERSION, "list", &[]).await?;
    Ok(vm_samples(&data, ts_ms))
}

/// Interroge et traduit la liste des conteneurs.
pub async fn containers(dsm: &DsmClient, ts_ms: i64) -> Result<Vec<Sample>, ProbeError> {
    let params = [
        ("limit", "-1".to_string()),
        ("offset", "0".to_string()),
        // API au format de requête JSON : une chaîne s'écrit entre guillemets.
        ("type", "\"all\"".to_string()),
    ];
    let data: Value = dsm.call(API_DOCKER, VERSION, "list", &params).await?;
    Ok(container_samples(&data, ts_ms))
}

/// Une adresse matérielle en minuscules, octets séparés par `:`.
fn mac(text: &str) -> Option<String> {
    let parts: Vec<&str> = text.trim().split([':', '-']).collect();
    let hex = |part: &&str| part.len() == 2 && part.chars().all(|c| c.is_ascii_hexdigit());
    (parts.len() == 6 && parts.iter().all(hex)).then(|| parts.join(":").to_ascii_lowercase())
}

fn vm_samples(data: &Value, ts_ms: i64) -> Vec<Sample> {
    let mut out = Vec::new();
    let guests = data.get("guests").and_then(Value::as_array).into_iter().flatten();
    for guest in guests.take(MAX_NAMED) {
        let Some(name) = text(guest, "guest_name") else { continue };
        let running = text(guest, "status") == Some("running");
        out.push(gauge("vm_running", flag(running), ts_ms).with_label("vm", name));
        let mut macs: Vec<String> = Vec::new();
        let vnics = guest.get("vnics").and_then(Value::as_array).into_iter().flatten();
        for found in vnics.filter_map(|vnic| text(vnic, "mac")).filter_map(mac) {
            if !macs.contains(&found) && macs.len() < MAX_MACS {
                macs.push(found);
            }
        }
        for found in macs {
            let info = gauge("vm_mac_info", 1.0, ts_ms).with_label("vm", name);
            out.push(info.with_label("mac", found));
        }
    }
    out
}

fn container_samples(data: &Value, ts_ms: i64) -> Vec<Sample> {
    let mut out = Vec::new();
    let list = data.get("containers").and_then(Value::as_array).into_iter().flatten();
    for container in list.take(MAX_NAMED) {
        let Some(name) = text(container, "name").map(|n| n.trim_start_matches('/')) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let running = match text(container, "status") {
            Some(status) => status.eq_ignore_ascii_case("running"),
            None => container.pointer("/State/Running").and_then(Value::as_bool) == Some(true),
        };
        out.push(gauge("container_running", flag(running), ts_ms).with_label("container", name));
    }
    out
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn find<'a>(samples: &'a [Sample], metric: &str, label: (&str, &str)) -> Option<&'a Sample> {
        samples.iter().find(|s| {
            s.metric == metric && s.labels.get(label.0).map(String::as_str) == Some(label.1)
        })
    }

    #[test]
    fn les_machines_disent_leur_etat_et_leurs_cartes() {
        let data = json!({"guests": [
            {"guest_id": "a1", "guest_name": "home-assistant", "status": "running",
             "vnics": [{"vnic_id": "n1", "mac": "02:11:32:2C:A7:34", "network_name": "Default"},
                       {"vnic_id": "n2", "mac": "02:11:32:2c:a7:34"}]},
            {"guest_id": "a2", "guest_name": "win11", "status": "shutdown", "vnics": []},
            {"guest_id": "a3", "status": "running"}
        ]});
        let samples = vm_samples(&data, 0);
        let running = |vm| find(&samples, "synology_vm_running", ("vm", vm)).map(|s| s.value);
        assert_eq!(running("home-assistant"), Some(1.0));
        assert_eq!(running("win11"), Some(0.0));
        let macs: Vec<&str> = samples
            .iter()
            .filter(|s| s.metric == "synology_vm_mac_info")
            .map(|s| s.labels["mac"].as_str())
            .collect();
        assert_eq!(macs, ["02:11:32:2c:a7:34"], "une carte, sans doublon, en minuscules");
        assert_eq!(samples.len(), 3, "une machine sans nom est ignorée");
    }

    #[test]
    fn les_conteneurs_disent_sils_tournent() {
        let data = json!({"containers": [
            {"name": "plex", "status": "running"},
            {"name": "/paperless", "status": "stopped"},
            {"name": "immich", "State": {"Running": true}},
            {"name": "", "status": "running"}
        ], "total": 4});
        let samples = container_samples(&data, 0);
        let running =
            |c| find(&samples, "synology_container_running", ("container", c)).map(|s| s.value);
        assert_eq!(running("plex"), Some(1.0));
        assert_eq!(running("paperless"), Some(0.0));
        assert_eq!(running("immich"), Some(1.0));
        assert_eq!(samples.len(), 3);
    }

    #[test]
    fn une_reponse_inattendue_ne_donne_rien() {
        assert!(vm_samples(&json!({"unexpected": true}), 0).is_empty());
        assert!(container_samples(&json!([]), 0).is_empty());
    }
}
