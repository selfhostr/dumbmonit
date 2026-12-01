//! Métriques calculées et conditions guidées : cycle de vie, validation, droits,
//! règle produite par une condition, et reprise en mode expert.
//!
//! VictoriaMetrics est injoignable : les aperçus qui lisent des séries rendent
//! 502, mais ceux qui échouent à la validation répondent 400 avant d'y toucher.

use crate::common;

use axum::http::StatusCode;
use serde_json::{Value, json};

use common::TestApp;

fn ratio() -> Value {
    json!({
        "kind": "ratio",
        "numerator": "dumbmonit_mem_used_bytes",
        "denominator": "dumbmonit_mem_total_bytes",
        "percent": true
    })
}

#[tokio::test]
async fn une_metrique_calculee_se_cree_se_lit_se_modifie_et_se_supprime() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let created = app
        .post(
            "/api/calculated-metrics",
            json!({ "name": "memory_used_percent", "unit": "%", "calculation": ratio() }),
            Some(&admin),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    let id = created.body["id"].as_i64().expect("id");
    assert_eq!(created.body["metric"], "dumbmonit_calc_memory_used_percent");
    assert_eq!(
        created.body["expression"],
        "100 * dumbmonit_mem_used_bytes / dumbmonit_mem_total_bytes"
    );

    let list = app.get("/api/calculated-metrics", Some(&admin)).await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.body.as_array().unwrap().len(), 1);

    let changed = app
        .put(
            &format!("/api/calculated-metrics/{id}"),
            json!({
                "name": "memory_used_percent",
                "calculation": { "kind": "delta", "metric": "dumbmonit_mem_used_bytes",
                                 "window_secs": 3600, "counter": false }
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(changed.status, StatusCode::OK, "{}", changed.body);
    assert_eq!(changed.body["expression"], "delta(dumbmonit_mem_used_bytes[1h])");

    let gone = app.delete(&format!("/api/calculated-metrics/{id}"), Some(&admin)).await;
    assert_eq!(gone.status, StatusCode::NO_CONTENT);
    let missing = app.delete(&format!("/api/calculated-metrics/{id}"), Some(&admin)).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    let list = app.get("/api/calculated-metrics", Some(&admin)).await;
    assert!(list.body.as_array().unwrap().is_empty());
}

#[tokio::test]
async fn les_definitions_mal_formees_et_les_doublons_sont_refuses() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let post = |body: Value| app.post("/api/calculated-metrics", body, Some(&admin));

    let bad_name = post(json!({ "name": "Memory Used", "calculation": ratio() })).await;
    assert_eq!(bad_name.status, StatusCode::BAD_REQUEST);

    let expression = post(json!({
        "name": "x",
        "calculation": { "kind": "ratio", "numerator": "rate(a[5m])", "denominator": "b" }
    }))
    .await;
    assert_eq!(expression.status, StatusCode::BAD_REQUEST, "{}", expression.body);

    let nested = post(json!({
        "name": "y",
        "calculation": { "kind": "delta", "metric": "dumbmonit_calc_x", "window_secs": 600 }
    }))
    .await;
    assert_eq!(nested.status, StatusCode::BAD_REQUEST);

    let short = post(json!({
        "name": "z",
        "calculation": { "kind": "delta", "metric": "m", "window_secs": 5 }
    }))
    .await;
    assert_eq!(short.status, StatusCode::BAD_REQUEST);

    let first = post(json!({ "name": "twice", "calculation": ratio() })).await;
    assert_eq!(first.status, StatusCode::CREATED);
    let again = post(json!({ "name": "twice", "calculation": ratio() })).await;
    assert_eq!(again.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn un_lecteur_lit_mais_n_ecrit_pas() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let viewer = app.viewer_cookie(&admin).await;
    let created = app
        .post(
            "/api/calculated-metrics",
            json!({ "name": "ratio_a", "calculation": ratio() }),
            Some(&admin),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED);

    assert_eq!(app.get("/api/calculated-metrics", Some(&viewer)).await.status, StatusCode::OK);
    let write = app
        .post(
            "/api/calculated-metrics",
            json!({ "name": "ratio_b", "calculation": ratio() }),
            Some(&viewer),
        )
        .await;
    assert_eq!(write.status, StatusCode::FORBIDDEN);
    let preview = app
        .post(
            "/api/alerts/conditions/preview",
            json!({ "condition": { "type": "no_data", "metric": "m", "window_secs": 600 } }),
            Some(&viewer),
        )
        .await;
    assert_eq!(preview.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn l_apercu_refuse_une_condition_invalide_avant_de_lire_les_series() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let empty = app
        .post(
            "/api/alerts/conditions/preview",
            json!({ "condition": { "type": "all", "conditions": [] } }),
            Some(&admin),
        )
        .await;
    assert_eq!(empty.status, StatusCode::BAD_REQUEST, "{}", empty.body);

    let calc = app
        .post(
            "/api/calculated-metrics/preview",
            json!({ "calculation": { "kind": "sum", "inputs": ["a"] } }),
            Some(&admin),
        )
        .await;
    assert_eq!(calc.status, StatusCode::BAD_REQUEST, "{}", calc.body);

    // Valide, mais VictoriaMetrics est injoignable : 502, pas 400.
    let valid = app
        .post(
            "/api/alerts/conditions/preview",
            json!({ "condition": { "type": "no_data", "metric": "dumbmonit_up", "window_secs": 600 } }),
            Some(&admin),
        )
        .await;
    assert_eq!(valid.status, StatusCode::BAD_GATEWAY, "{}", valid.body);
}

#[tokio::test]
async fn une_condition_guidee_produit_la_regle_et_se_rouvre_en_mode_guide() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;

    let created = app
        .post(
            "/api/alerts/rules",
            json!({
                "name": "Backup silent",
                "severity": "critical",
                "condition": { "type": "no_data", "metric": "dumbmonit_backup_ok", "window_secs": 90000 }
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(created.status, StatusCode::CREATED, "{}", created.body);
    assert_eq!(created.body["query"], "time() - tlast_over_time(dumbmonit_backup_ok[7d])");
    assert_eq!(created.body["operator"], ">");
    assert_eq!(created.body["threshold"], 90000.0);
    assert_eq!(created.body["condition"]["type"], "no_data");
    let id = created.body["id"].as_i64().expect("id");
    // Créer une règle d'alerte laisse une trace d'audit.
    let audit = app.get("/api/auth/audit", Some(&admin)).await;
    assert!(audit.body.to_string().contains("alert_rule.created"), "{}", audit.body);

    // La liste rend la condition avec la règle.
    let list = app.get("/api/alerts/rules", Some(&admin)).await;
    let rule = list
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|rule| rule["id"].as_i64() == Some(id))
        .expect("règle listée");
    assert_eq!(rule["condition"]["window_secs"], 90000);

    // Un seuil tenu : la durée de la condition devient le `for` de la règle.
    let held = app
        .put(
            &format!("/api/alerts/rules/{id}"),
            json!({
                "name": "Backup silent",
                "condition": { "type": "threshold", "metric": "dumbmonit_cpu_usage_percent",
                               "operator": ">", "value": 90, "for_secs": 300 }
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(held.status, StatusCode::OK, "{}", held.body);
    assert_eq!(held.body["query"], "dumbmonit_cpu_usage_percent");
    assert_eq!(held.body["for_secs"], 300);

    // Une combinaison : la règle devient « la série existe quand tout est vrai ».
    let combined = app
        .put(
            &format!("/api/alerts/rules/{id}"),
            json!({
                "name": "Backup silent",
                "condition": { "type": "all", "conditions": [
                    { "type": "threshold", "metric": "a", "operator": ">", "value": 1 },
                    { "type": "changed", "metric": "b", "window_secs": 600 }
                ] }
            }),
            Some(&admin),
        )
        .await;
    assert_eq!(combined.status, StatusCode::OK, "{}", combined.body);
    assert_eq!(
        combined.body["query"],
        "clamp(((a > 1) and on (target) (changes(b[10m]) >= 1)), 1, 1)"
    );
    assert_eq!(combined.body["operator"], ">=");
    assert_eq!(combined.body["threshold"], 1.0);

    // Sans condition, la règle repasse en mode expert : elle garde sa requête, plus de condition.
    let expert = app
        .put(
            &format!("/api/alerts/rules/{id}"),
            json!({ "name": "Backup silent", "query": "dumbmonit_up", "threshold": 0, "operator": "<" }),
            Some(&admin),
        )
        .await;
    assert_eq!(expert.status, StatusCode::OK, "{}", expert.body);
    assert_eq!(expert.body["query"], "dumbmonit_up");
    assert!(expert.body.get("condition").is_none(), "{}", expert.body);
}

#[tokio::test]
async fn une_condition_invalide_ou_hors_seuil_est_refusee() {
    let app = TestApp::configured().await;
    let admin = app.admin_cookie().await;
    let post = |body: Value| app.post("/api/alerts/rules", body, Some(&admin));

    let unknown = post(json!({ "name": "r1", "condition": { "type": "sometimes" } })).await;
    assert_eq!(unknown.status, StatusCode::BAD_REQUEST, "{}", unknown.body);

    let bad_metric = post(json!({
        "name": "r2",
        "condition": { "type": "changed", "metric": "rate(a[5m])", "window_secs": 600 }
    }))
    .await;
    assert_eq!(bad_metric.status, StatusCode::BAD_REQUEST, "{}", bad_metric.body);

    let wrong_kind = post(json!({
        "name": "r3",
        "kind": "anomaly",
        "condition": { "type": "no_data", "metric": "m", "window_secs": 600 }
    }))
    .await;
    assert_eq!(wrong_kind.status, StatusCode::BAD_REQUEST, "{}", wrong_kind.body);

    // Une requête et une condition qui disent autre chose : refusé, explicitement.
    let both = post(json!({
        "name": "r5",
        "query": "dumbmonit_up",
        "condition": { "type": "no_data", "metric": "m", "window_secs": 600 }
    }))
    .await;
    assert_eq!(both.status, StatusCode::BAD_REQUEST, "{}", both.body);
    assert!(both.body.to_string().contains("not both"), "{}", both.body);

    // Ni requête ni condition : rien à surveiller.
    let nothing = post(json!({ "name": "r4" })).await;
    assert_eq!(nothing.status, StatusCode::BAD_REQUEST);
}
