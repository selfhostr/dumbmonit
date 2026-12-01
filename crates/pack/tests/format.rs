//! Lecture, vérification et extraction d'un paquet, sans réseau.

use std::collections::BTreeMap;

use dumbmonit_pack::{Pack, PackError};
use dumbmonit_proto::{MetricKind, Sample};

/// Un paquet minimal valide ; les tests y ajoutent ou y cassent une section.
const BASE: &str = r#"
schema: 1
id: demo-app
version: 1.2.0
label: Demo app
sources:
  - id: status
    type: http
    path: /api/status
metrics:
  - name: up_value
    source: status
    json: $.up
"#;

fn errors(yaml: &str) -> Vec<String> {
    match Pack::parse(yaml) {
        Ok(_) => panic!("le paquet aurait dû être refusé"),
        Err(PackError { errors }) => errors,
    }
}

fn assert_refused(yaml: &str, needle: &str) {
    let errors = errors(yaml);
    assert!(
        errors.iter().any(|error| error.contains(needle)),
        "« {needle} » absent de {errors:#?}"
    );
}

fn extract(yaml: &str, bodies: &[(&str, &str)]) -> Vec<Sample> {
    let pack = Pack::parse(yaml).unwrap_or_else(|error| panic!("{error}"));
    let bodies: BTreeMap<String, Vec<u8>> =
        bodies.iter().map(|(id, body)| (id.to_string(), body.as_bytes().to_vec())).collect();
    let mut samples = pack.extract(&bodies, 0).expect("extraction");
    samples.sort_by_key(Sample::series_key);
    samples
}

fn keys(samples: &[Sample]) -> Vec<String> {
    samples.iter().map(|s| format!("{} {}", s.series_key(), s.value)).collect()
}

#[test]
fn un_paquet_minimal_est_accepte_et_prend_son_type_et_son_prefixe() {
    let pack = Pack::parse(BASE).unwrap();
    assert_eq!(pack.id(), "demo-app");
    assert_eq!(pack.kind(), "pack.demo-app");
    assert_eq!(pack.metric_prefix(), "demo_app_");
    assert_eq!(pack.metric_names().collect::<Vec<_>>(), ["dumbmonit_demo_app_up_value"]);
    assert_eq!(pack.sha256().len(), 64);
    assert!(pack.has_collector());
    let description = pack.description();
    assert_eq!(description.kind, "pack.demo-app");
    assert_eq!(description.credential_types, ["none"]);
    assert!(description.options.iter().any(|o| o.key == "allow_private_targets"));
}

#[test]
fn les_erreurs_de_forme_sont_toutes_rendues_dun_coup() {
    let yaml = BASE
        .replace("id: demo-app", "id: Demo_App")
        .replace("version: 1.2.0", "version: one")
        .replace("schema: 1", "schema: 2");
    let errors = errors(&yaml);
    assert!(errors.len() >= 3, "{errors:#?}");
    assert!(errors.iter().any(|e| e.starts_with("schema:")));
    assert!(errors.iter().any(|e| e.starts_with("id:")));
    assert!(errors.iter().any(|e| e.starts_with("version:")));
}

#[test]
fn une_cle_inconnue_est_une_erreur_et_pas_un_reglage_ignore() {
    assert_refused(&format!("{BASE}treshold: 3\n"), "unknown field");
}

#[test]
fn une_version_de_dumbmonit_trop_recente_est_refusee() {
    assert_refused(&BASE.replace("label:", "requires: \">=99\"\nlabel:"), "needs DumbMonit >=99");
    assert!(Pack::parse(&BASE.replace("label:", "requires: \">=0.1\"\nlabel:")).is_ok());
}

#[test]
fn un_chemin_ne_peut_pas_designer_un_autre_hote() {
    for path in ["http://evil.lan/x", "//evil.lan/x", "api/status", "/a\\b"] {
        let yaml = BASE.replace("path: /api/status", &format!("path: \"{path}\""));
        assert_refused(&yaml, "sources[status].path");
    }
}

#[test]
fn un_identifiant_ne_peut_aller_que_dans_un_entete() {
    let yaml = BASE.replace(
        "path: /api/status",
        "path: /api/status?key={{credential.token}}\n    headers: {}",
    );
    assert_refused(
        &format!("{yaml}credentials: [api_token]\n"),
        "credentials may only appear in headers",
    );

    let yaml = BASE.replace(
        "path: /api/status",
        "path: /api/status\n    auth: none\n    headers:\n      X-Api-Key: \"{{credential.token}}\"",
    );
    assert_refused(&yaml, "needs api_token in credentials");
    assert!(Pack::parse(&format!("{yaml}credentials: [api_token]\n")).is_ok());
}

#[test]
fn une_option_citee_doit_etre_declaree() {
    let yaml = BASE.replace("path: /api/status", "path: /api/{{option.site}}");
    assert_refused(&yaml, "{{option.site}} is not a declared option");
    let declared = format!("{yaml}options:\n  - key: site\n    label: Site\n    default: main\n");
    assert!(Pack::parse(&declared).is_ok());
    let reserved = format!("{BASE}options:\n  - key: port\n    label: Port\n");
    assert_refused(&reserved, "reserved");
}

#[test]
fn les_regles_ne_citent_que_des_metriques_produites() {
    let rule = |expr: &str| {
        format!(
            "{BASE}rules:\n  - name: down\n    expr: {expr}\n    threshold: 1\n    op: \"<\"\n    for: 5m\n"
        )
    };
    assert!(Pack::parse(&rule("dumbmonit_demo_app_up_value")).is_ok());
    assert_refused(&rule("dumbmonit_demo_app_other"), "dumbmonit_demo_app_other is not produced");
    assert_refused(&rule("dumbmonit_cpu_usage_percent"), "is not produced by this pack");
    assert_refused(&rule("up_value"), "at least one metric of this pack");

    let pack = Pack::parse(&rule("min_over_time(dumbmonit_demo_app_up_value[5m])")).unwrap();
    let installed = &pack.rules()[0];
    assert_eq!(installed.uid, "pack:demo-app:down");
    assert_eq!(installed.for_secs, 300);
    assert_eq!(installed.op, "<");
}

#[test]
fn un_seuil_peut_venir_de_la_valeur_par_defaut_dune_option() {
    let yaml = format!(
        "{BASE}options:\n  - key: limit\n    label: Limit\n    input: number\n    default: 42\n\
         rules:\n  - name: high\n    expr: dumbmonit_demo_app_up_value\n    threshold: \"{{{{option.limit}}}}\"\n"
    );
    let pack = Pack::parse(&yaml).unwrap();
    assert_eq!(pack.rules()[0].threshold, 42.0);
    assert_eq!(pack.rules()[0].threshold_option.as_deref(), Some("limit"));
    assert_refused(&yaml.replace("default: 42", "default: lots"), "is not a number");
}

#[test]
fn un_nom_de_metrique_ne_peut_etre_produit_quune_fois() {
    let yaml = format!("{BASE}  - name: up_value\n    source: status\n    json: $.other\n");
    assert_refused(&yaml, "is produced twice");
}

#[test]
fn le_jsonpath_lit_les_valeurs_et_les_etiquettes_voisines() {
    let yaml = r#"
schema: 1
id: sensors
version: 1.0.0
label: Sensors
sources:
  - id: all
    type: http
    path: /sensors
metrics:
  - name: temperature_celsius
    source: all
    json: $.sensors[*].value
    labels:
      sensor: $.name
  - name: relay_on
    source: all
    json: $.relay
  - name: mode
    source: all
    json: $.mode
    map: { eco: 1, boost: 2 }
  - name: written_bytes
    source: all
    kind: counter
    json: $.written_kib
    scale: 1024
"#;
    let body = r#"{"relay": true, "mode": "boost", "written_kib": 2,
                   "sensors": [{"name": "attic", "value": 21.5}, {"name": "cellar", "value": "12"},
                               {"name": "broken", "value": null}]}"#;
    let samples = extract(yaml, &[("all", body)]);
    assert_eq!(
        keys(&samples),
        [
            "sensors_mode 2",
            "sensors_relay_on 1",
            "sensors_temperature_celsius{sensor=\"attic\"} 21.5",
            "sensors_temperature_celsius{sensor=\"cellar\"} 12",
            "sensors_written_bytes 2048",
        ]
    );
    assert_eq!(samples[4].kind, MetricKind::Counter);
}

#[test]
fn une_valeur_hors_de_lenumeration_ne_produit_rien() {
    let yaml = BASE.replace("json: $.up", "json: $.up\n    map: { yes: 1, no: 0 }");
    assert!(extract(&yaml, &[("status", r#"{"up": "maybe"}"#)]).is_empty());
    assert_eq!(keys(&extract(&yaml, &[("status", r#"{"up": "yes"}"#)])), ["demo_app_up_value 1"]);
}

#[test]
fn la_decouverte_fait_une_serie_par_ligne_dans_la_limite_de_max_rows() {
    let yaml = r#"
schema: 1
id: disks
version: 1.0.0
label: Disks
sources:
  - id: list
    type: http
    path: /disks
discover:
  - name: disks
    source: list
    rows: $.disks[*]
    max_rows: 2
    labels:
      disk: $.name
      model: $.info.model
    metrics:
      - name: used_bytes
        json: $.used
      - name: healthy
        json: $.state
        map: { ok: 1, degraded: 0 }
"#;
    let body = r#"{"disks": [
        {"name": "sda", "used": 10, "state": "ok", "info": {"model": "X1"}},
        {"name": "sdb", "used": 20, "state": "degraded", "info": {"model": "X2"}},
        {"name": "sdc", "used": 30, "state": "ok", "info": {"model": "X3"}}]}"#;
    assert_eq!(
        keys(&extract(yaml, &[("list", body)])),
        [
            "disks_healthy{disk=\"sda\",model=\"X1\"} 1",
            "disks_healthy{disk=\"sdb\",model=\"X2\"} 0",
            "disks_used_bytes{disk=\"sda\",model=\"X1\"} 10",
            "disks_used_bytes{disk=\"sdb\",model=\"X2\"} 20",
        ]
    );
}

#[test]
fn une_expression_reguliere_lit_une_page_texte() {
    let yaml = r#"
schema: 1
id: status-page
version: 1.0.0
label: Status page
sources:
  - id: page
    type: http
    path: /server-status?auto
    format: text
metrics:
  - name: busy_workers
    source: page
    regex: 'BusyWorkers: (\d+)'
  - name: queue_length
    source: page
    regex: 'queue (?P<queue>\w+) = (?P<value>[\d.]+)'
    labels:
      queue: queue
"#;
    let page = "Total Accesses: 12\nBusyWorkers: 3\nqueue mail = 4\nqueue web = 0.5\n";
    assert_eq!(
        keys(&extract(yaml, &[("page", page)])),
        [
            "status_page_busy_workers 3",
            "status_page_queue_length{queue=\"mail\"} 4",
            "status_page_queue_length{queue=\"web\"} 0.5",
        ]
    );
    assert_refused(
        &yaml.replace("labels:\n      queue: queue", "labels:\n      queue: nope"),
        "no named group",
    );
}

#[test]
fn une_source_prometheus_retient_renomme_et_ecarte() {
    let yaml = r#"
schema: 1
id: exporter
version: 1.0.0
label: Exporter
sources:
  - id: metrics
    type: prometheus
    path: /metrics
    keep: [app_requests_total, app_latency_seconds, app_Queue]
    rename:
      app_requests_total: requests_total
      app_Queue: queue
    drop:
      path: ^/health
metrics:
  - name: build_info
    source: metrics
    prom: app_build_info
    labels:
      version: version
"#;
    let text = r#"# TYPE app_requests_total counter
app_requests_total{path="/api",instance="10.0.0.1:80",target="x"} 12
app_requests_total{path="/health"} 99
# TYPE app_latency_seconds histogram
app_latency_seconds_bucket{le="0.1"} 3
app_latency_seconds_sum 0.2
app_latency_seconds_count 3
# TYPE app_Queue gauge
app_Queue 4
app_ignored 1
app_build_info{version="1.2.3",commit="abc"} 1
"#;
    let samples = extract(yaml, &[("metrics", text)]);
    assert_eq!(
        keys(&samples),
        [
            "exporter_app_latency_seconds_bucket{le=\"0.1\"} 3",
            "exporter_app_latency_seconds_count 3",
            "exporter_app_latency_seconds_sum 0.2",
            "exporter_build_info{version=\"1.2.3\"} 1",
            "exporter_queue 4",
            "exporter_requests_total{exported_instance=\"10.0.0.1:80\",exported_target=\"x\",path=\"/api\"} 12",
        ]
    );
    let requests = samples.iter().find(|s| s.metric == "exporter_requests_total").unwrap();
    assert_eq!(requests.kind, MetricKind::Counter);
    let queue = samples.iter().find(|s| s.metric == "exporter_queue").unwrap();
    assert_eq!(queue.kind, MetricKind::Gauge);

    // Les séries d'un histogramme se citent dans une règle, sans compter comme
    // des métriques déclarées.
    assert_eq!(Pack::parse(yaml).unwrap().metric_names().count(), 4);
    let rule = format!(
        "{yaml}rules:\n  - name: slow\n    expr: rate(dumbmonit_exporter_app_latency_seconds_sum[5m])\n    threshold: 1\n"
    );
    assert!(Pack::parse(&rule).is_ok());

    // Sans renommage, un nom en majuscules n'est pas un nom de métrique DumbMonit.
    assert_refused(&yaml.replace("      app_Queue: queue\n", ""), "rename it");
}

#[test]
fn un_extracteur_doit_correspondre_au_format_de_sa_source() {
    assert_refused(
        &BASE.replace("json: $.up", "regex: 'up (\\d+)'"),
        "regex needs an http source in text format",
    );
    assert_refused(&BASE.replace("json: $.up", "json: $.up\n    prom: up"), "exactly one of");
    assert_refused(&BASE.replace("json: $.up", "json: \"$[\""), "invalid JSONPath");
    assert_refused(&BASE.replace("source: status", "source: nope"), "unknown source");
}

#[test]
fn une_etiquette_ne_peut_pas_usurper_lidentite_de_la_cible() {
    let yaml = BASE.replace("json: $.up", "json: $.up\n    labels:\n      host: $.name");
    assert_refused(&yaml, "\"host\" is reserved");
    let yaml = BASE.replace("json: $.up", "json: $.up\n    labels:\n      tag_site: $.name");
    assert_refused(&yaml, "\"tag_site\" is reserved");
}

#[test]
fn un_paquet_snmp_reprend_le_format_des_profils() {
    let yaml = r#"
schema: 1
id: acme-ups
version: 1.0.0
label: ACME UPS
snmp_profiles:
  - id: acme-ups
    name: ACME UPS
    match:
      sysobjectid: [1.3.6.1.4.1.99999]
    metrics:
      - name: acme_ups_battery_percent
        oid: 1.3.6.1.4.1.99999.1.1.0
        kind: gauge
rules:
  - name: battery_low
    expr: dumbmonit_acme_ups_battery_percent
    op: "<"
    threshold: 30
"#;
    let pack = Pack::parse(yaml).unwrap_or_else(|error| panic!("{error}"));
    assert!(!pack.has_collector(), "un paquet SNMP seul n'a pas de type à lui");
    assert_eq!(pack.snmp_profiles()[0].id, "acme-ups");
    assert_refused(
        &yaml.replace("name: acme_ups_battery", "name: battery"),
        "must start with \"acme_ups_\"",
    );
    assert_refused(
        &yaml.replace("  - id: acme-ups\n", "  - id: if-mib\n"),
        "must be \"acme-ups\" or start with",
    );
}

#[test]
fn une_source_xml_se_lit_par_jsonpath_et_une_date_en_secondes_unix() {
    let yaml = r#"
schema: 1
id: fw
version: 1.0.0
label: Firewall
sources:
  - id: licenses
    type: http
    method: POST
    path: /api/
    body: type=op
    format: xml
    lists: [entry]
metrics:
  - name: answer_ok
    source: licenses
    json: "$.response['@status']"
    map: { success: 1, error: 0 }
discover:
  - name: licenses
    source: licenses
    rows: $.response.result.licenses.entry[*]
    labels:
      license: $.feature
    metrics:
      - name: license_expired
        json: $.expired
        map: { "yes": 1, "no": 0 }
      - name: license_expires_timestamp_seconds
        json: $.expires
        date: "%B %d, %Y"
"#;
    // Une seule entrée : `lists` la garde en liste, et « Never » n'est pas une date.
    let one = r#"<response status="success"><result><licenses>
        <entry><feature>Threat Prevention</feature><expires>November 18, 2026</expires>
               <expired>no</expired></entry>
        </licenses></result></response>"#;
    assert_eq!(
        keys(&extract(yaml, &[("licenses", one)])),
        [
            "fw_answer_ok 1",
            "fw_license_expired{license=\"Threat Prevention\"} 0",
            "fw_license_expires_timestamp_seconds{license=\"Threat Prevention\"} 1794960000",
        ]
    );
    let never = one.replace("November 18, 2026", "Never");
    assert_eq!(extract(yaml, &[("licenses", never.as_str())]).len(), 2);

    let pack = Pack::parse(yaml).unwrap();
    let mut bodies = BTreeMap::new();
    bodies.insert("licenses".to_string(), b"<response><unclosed></response>".to_vec());
    assert!(pack.extract(&bodies, 0).unwrap_err().contains("invalid XML"));
}

#[test]
fn letoile_dune_enumeration_vaut_pour_toute_autre_valeur_textuelle() {
    let yaml = BASE.replace("json: $.up", "json: $.up\n    map: { OK: 1, \"*\": 0 }");
    assert_eq!(keys(&extract(&yaml, &[("status", r#"{"up": "OK"}"#)])), ["demo_app_up_value 1"]);
    assert_eq!(
        keys(&extract(&yaml, &[("status", r#"{"up": "Out of compliance"}"#)])),
        ["demo_app_up_value 0"]
    );
}

#[test]
fn les_reglages_xml_et_date_sont_verifies() {
    let xml = BASE.replace("path: /api/status", "path: /api/status\n    lists: [entry]");
    assert_refused(&xml, "lists only applies to sources in xml format");
    let date = BASE.replace("json: $.up", "json: $.up\n    date: tomorrow");
    assert_refused(&date, "neither rfc3339 nor a strftime pattern");
    let both = BASE.replace("json: $.up", "json: $.up\n    date: rfc3339\n    map: { a: 1 }");
    assert_refused(&both, "date and map exclude each other");
    let rfc = BASE.replace("json: $.up", "json: $.up\n    date: rfc3339");
    assert_eq!(
        keys(&extract(&rfc, &[("status", r#"{"up": "2026-01-01T01:00:00+01:00"}"#)])),
        ["demo_app_up_value 1767225600"]
    );
}

#[test]
fn each_lit_une_liste_imbriquee_avec_les_etiquettes_de_sa_ligne() {
    let yaml = r#"
schema: 1
id: wan
version: 1.0.0
label: WAN
sources:
  - id: uplinks
    type: http
    path: /uplinks
discover:
  - name: uplinks
    source: uplinks
    rows: $[*]
    max_rows: 3
    labels:
      serial: $.serial
    each: $.uplinks[*]
    each_labels:
      interface: $.interface
    metrics:
      - name: uplink_up
        json: $.status
        map: { active: 1, failed: 0 }
      - name: last_seen_timestamp_seconds
        json: $.seen
        date: rfc3339
"#;
    let body = r#"[
        {"serial": "A", "uplinks": [
            {"interface": "wan1", "status": "failed", "seen": "2026-01-01T00:00:10Z"},
            {"interface": "wan2", "status": "active"}]},
        {"serial": "B", "uplinks": [
            {"interface": "wan1", "status": "active"},
            {"interface": "wan2", "status": "active"}]}]"#;
    // `max_rows` borne le total des éléments : B/wan2 est laissé.
    assert_eq!(
        keys(&extract(yaml, &[("uplinks", body)])),
        [
            "wan_last_seen_timestamp_seconds{interface=\"wan1\",serial=\"A\"} 1767225610",
            "wan_uplink_up{interface=\"wan1\",serial=\"A\"} 0",
            "wan_uplink_up{interface=\"wan1\",serial=\"B\"} 1",
            "wan_uplink_up{interface=\"wan2\",serial=\"A\"} 1",
        ]
    );
    assert_refused(&yaml.replace("    each: $.uplinks[*]\n", ""), "each_labels needs each");
    assert_refused(
        &yaml.replace("interface: $.interface", "serial: $.interface"),
        "already a label of the row",
    );
}

#[test]
fn une_session_se_verifie_comme_une_source() {
    let session = r#"
credentials: [username_password]
session:
  login:
    path: /api/auth
    method: POST
    auth: basic
  logout:
    path: /api/auth
    method: DELETE
"#;
    let yaml = format!("{BASE}{session}");
    let pack = Pack::parse(&yaml).unwrap_or_else(|error| panic!("{error}"));
    assert!(pack.warnings().is_empty(), "{:?}", pack.warnings());
    assert_eq!(pack.source_ids().collect::<Vec<_>>(), ["status"]);

    assert_refused(
        &yaml.replace("path: /api/auth\n    method: POST", "path: //evil/auth\n    method: POST"),
        "session.login",
    );
    assert_refused(
        &yaml.replace("method: POST\n    auth: basic", "method: DELETE\n    auth: basic"),
        "a login is a GET or a POST",
    );
    assert_refused(&yaml.replace("auth: basic", "auth: bearer"), "auth: bearer needs api_token");
    assert_refused(
        &BASE.replace("path: /api/status", "path: /api/status\n    method: DELETE"),
        "DELETE is only for session.logout",
    );
}

#[test]
fn un_identifiant_de_sous_route_est_reserve() {
    let yaml = BASE.replace("id: demo-app", "id: registry");
    assert_refused(&yaml, "reserved and cannot be used as a pack id");
}

/// Un paquet avec deux métriques lues, de quoi en calculer d'autres.
const MEMORY: &str = r#"
schema: 1
id: demo-app
version: 1.0.0
label: Demo app
sources:
  - id: status
    type: http
    path: /api/status
metrics:
  - name: used_bytes
    source: status
    json: $.used
  - name: total_bytes
    source: status
    json: $.total
"#;

#[test]
fn une_etape_derive_calcule_un_rapport_une_somme_et_une_difference() {
    let yaml = format!(
        "{MEMORY}derive:\n  \
           - name: used_percent\n    ratio: {{ of: used_bytes, over: total_bytes, percent: true }}\n  \
           - name: both_bytes\n    sum: [used_bytes, total_bytes]\n  \
           - name: free_bytes\n    difference: {{ of: total_bytes, minus: used_bytes }}\n  \
           - name: free_percent\n    ratio: {{ of: free_bytes, over: total_bytes, percent: true }}\n"
    );
    let samples = extract(&yaml, &[("status", r#"{"used": 25, "total": 100}"#)]);
    let found = |name: &str| {
        samples
            .iter()
            .find(|s| s.metric == name)
            .unwrap_or_else(|| panic!("{name} absent de {:?}", keys(&samples)))
            .value
    };
    assert_eq!(found("demo_app_used_percent"), 25.0);
    assert_eq!(found("demo_app_both_bytes"), 125.0);
    assert_eq!(found("demo_app_free_bytes"), 75.0);
    // Une étape lit ce que les précédentes ont écrit.
    assert_eq!(found("demo_app_free_percent"), 75.0);
    let pack = Pack::parse(&yaml).unwrap();
    assert!(pack.metric_names().any(|name| name == "dumbmonit_demo_app_used_percent"));
}

#[test]
fn une_division_par_zero_ne_produit_rien() {
    let yaml = format!(
        "{MEMORY}derive:\n  - name: used_ratio\n    ratio: {{ of: used_bytes, over: total_bytes }}\n"
    );
    let samples = extract(&yaml, &[("status", r#"{"used": 5, "total": 0}"#)]);
    assert!(samples.iter().all(|s| s.metric != "demo_app_used_ratio"), "{:?}", keys(&samples));
}

#[test]
fn une_etape_derive_mal_formee_est_refusee() {
    assert_refused(
        &format!("{MEMORY}derive:\n  - name: x\n    ratio: {{ of: used_bytes, over: ghost }}\n"),
        "\"ghost\" is not a metric of this pack",
    );
    assert_refused(&format!("{MEMORY}derive:\n  - name: x\n"), "exactly one of ratio, sum");
    assert_refused(
        &format!("{MEMORY}derive:\n  - name: used_bytes\n    sum: [used_bytes, total_bytes]\n"),
        "produced twice",
    );
    assert_refused(
        &format!("{MEMORY}derive:\n  - name: x\n    sum: [used_bytes, used_bytes]\n"),
        "reads the same metric twice",
    );
}

#[test]
fn une_regle_nodata_ecrit_son_expression_et_son_seuil() {
    let yaml = format!(
        "{MEMORY}rules:\n  - name: stale\n    nodata: {{ metric: used_bytes, after: 15m }}\n    \
         severity: critical\n"
    );
    let pack = Pack::parse(&yaml).unwrap();
    let rule = &pack.rules()[0];
    assert_eq!(rule.expr, "time() - tlast_over_time(dumbmonit_demo_app_used_bytes[7d])");
    assert_eq!((rule.op.as_str(), rule.threshold), (">", 900.0));
    assert_eq!(rule.severity, "critical");
    assert_eq!(rule.threshold_option, None);
}

#[test]
fn une_regle_nodata_refuse_ce_qu_elle_remplace() {
    assert_refused(
        &format!(
            "{MEMORY}rules:\n  - name: stale\n    expr: dumbmonit_demo_app_used_bytes\n    \
             threshold: 1\n    nodata: {{ metric: used_bytes, after: 15m }}\n"
        ),
        "nodata replaces expr and threshold",
    );
    assert_refused(
        &format!("{MEMORY}rules:\n  - name: stale\n    nodata: {{ metric: ghost, after: 15m }}\n"),
        "\"ghost\" is not a metric of this pack",
    );
    assert_refused(
        &format!(
            "{MEMORY}rules:\n  - name: stale\n    nodata: {{ metric: used_bytes, after: 10s }}\n"
        ),
        "1 minute to 3 days",
    );
}
