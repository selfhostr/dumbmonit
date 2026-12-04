//! Règles de corrélation d'événements : « une cause, ses symptômes, un seul
//! incident » ([`crate::alerting::correlate`]).
//!
//! Des réglages d'alerte comme les règles : lisibles par tout compte de
//! l'instance, modifiables par un administrateur ou la permission
//! `monitors.manage`. Le moteur les relit à chaque cycle : une modification
//! prend effet à l'évaluation suivante, sans redémarrage.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::Value;

use crate::alerting::correlate::{
    CorrelationRule, CorrelationScope, MAX_HOLD_SECS, MAX_WINDOW_SECS, MIN_WINDOW_SECS,
};
use crate::alerting::matcher::ChannelMatcher;
use crate::api::channels;
use crate::api::{ApiError, ApiResult};
use crate::auth::audit;
use crate::auth::client_ip::ClientIp;
use crate::auth::middleware::Identity;
use crate::db;
use crate::state::AppState;

/// Longueur maximale du nom d'une règle.
const MAX_NAME_LEN: usize = 100;

/// Règle de corrélation soumise par l'interface ou l'API.
#[derive(Debug, Deserialize)]
pub struct CorrelationPayload {
    pub name: String,
    #[serde(default = "enabled_by_default")]
    pub enabled: bool,
    /// Filtre au format de celui d'un canal (`include` / `exclude`).
    pub cause: Value,
    pub symptom: Value,
    /// `{"kind": "device"}`, `{"kind": "site"}` ou `{"kind": "tag", "key": "rack"}`.
    pub scope: Value,
    pub window_secs: u32,
    /// Retenue d'un symptôme sans cause, en secondes (0 : aucune).
    #[serde(default)]
    pub hold_secs: u32,
}

fn enabled_by_default() -> bool {
    true
}

impl CorrelationPayload {
    fn validate(self, id: i64) -> ApiResult<CorrelationRule> {
        let name = self.name.trim().to_string();
        if name.is_empty() {
            return Err(ApiError::BadRequest("A correlation rule needs a name.".into()));
        }
        if name.chars().count() > MAX_NAME_LEN {
            return Err(ApiError::BadRequest(format!(
                "A correlation rule name is limited to {MAX_NAME_LEN} characters."
            )));
        }
        let cause = side(self.cause, "cause")?;
        let symptom = side(self.symptom, "symptoms")?;
        let scope: CorrelationScope = crate::untrusted::from_value(self.scope).map_err(|_| {
            ApiError::BadRequest(
                "Invalid scope. Expected {\"kind\": \"device\"}, {\"kind\": \"site\"} or \
                 {\"kind\": \"tag\", \"key\": \"rack\"}."
                    .into(),
            )
        })?;
        let scope = match scope {
            CorrelationScope::Tag { key } => {
                let key = key.trim().to_string();
                if key.is_empty() {
                    return Err(ApiError::BadRequest(
                        "A tag scope needs the tag name, for example \"rack\".".into(),
                    ));
                }
                CorrelationScope::Tag { key }
            }
            other => other,
        };
        if !(MIN_WINDOW_SECS..=MAX_WINDOW_SECS).contains(&self.window_secs) {
            return Err(ApiError::BadRequest(format!(
                "The window must be between {} minute and {} hours.",
                MIN_WINDOW_SECS / 60,
                MAX_WINDOW_SECS / 3600
            )));
        }
        if self.hold_secs > MAX_HOLD_SECS {
            return Err(ApiError::BadRequest(format!(
                "A symptom can be held {} minutes at most.",
                MAX_HOLD_SECS / 60
            )));
        }
        Ok(CorrelationRule {
            id,
            name,
            enabled: self.enabled,
            cause,
            symptom,
            scope,
            window_secs: self.window_secs,
            hold_secs: self.hold_secs,
        })
    }
}

/// Un des deux filtres : celui d'un canal, avec au moins une condition
/// exigée. Un filtre fait seulement d'exclusions désignerait toutes les
/// alertes de l'instance, ce qui n'est jamais ce qu'on veut dire.
fn side(raw: Value, label: &str) -> ApiResult<ChannelMatcher> {
    let matcher = channels::parse_matcher(raw)?;
    if matcher.include.is_empty() {
        return Err(ApiError::BadRequest(format!(
            "The {label} filter needs at least one required condition (a rule, a device kind \
             or a tag)."
        )));
    }
    Ok(matcher)
}

fn not_found(id: i64) -> ApiError {
    ApiError::NotFound(format!("Correlation rule {id} not found."))
}

/// `name` est unique en base : le doublon vient de l'utilisateur.
fn duplicate_name_to_conflict(error: anyhow::Error) -> ApiError {
    if db::is_unique_violation(&error) {
        ApiError::Conflict("A correlation rule with this name already exists.".into())
    } else {
        ApiError::Internal(error)
    }
}

pub async fn list(State(state): State<AppState>) -> ApiResult<Json<Vec<CorrelationRule>>> {
    Ok(Json(db::correlations::list(&state.pool).await?))
}

pub async fn create(
    State(state): State<AppState>,
    Identity(principal): Identity,
    ClientIp(ip): ClientIp,
    Json(payload): Json<CorrelationPayload>,
) -> ApiResult<(StatusCode, Json<CorrelationRule>)> {
    let mut rule = payload.validate(0)?;
    rule.id =
        db::correlations::insert(&state.pool, &rule).await.map_err(duplicate_name_to_conflict)?;
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "alert_correlation.created", Some(&rule.name), ip)
        .await;
    Ok((StatusCode::CREATED, Json(rule)))
}

pub async fn update(
    State(state): State<AppState>,
    Identity(principal): Identity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
    Json(payload): Json<CorrelationPayload>,
) -> ApiResult<Json<CorrelationRule>> {
    let rule = payload.validate(id)?;
    let found =
        db::correlations::update(&state.pool, &rule).await.map_err(duplicate_name_to_conflict)?;
    if !found {
        return Err(not_found(id));
    }
    let actor = principal.label();
    audit::record(&state.pool, Some(&actor), "alert_correlation.updated", Some(&rule.name), ip)
        .await;
    Ok(Json(rule))
}

pub async fn delete(
    State(state): State<AppState>,
    Identity(principal): Identity,
    ClientIp(ip): ClientIp,
    Path(id): Path<i64>,
) -> ApiResult<StatusCode> {
    let name = db::correlations::get(&state.pool, id).await?.map(|rule| rule.name);
    if !db::correlations::delete(&state.pool, id).await? {
        return Err(not_found(id));
    }
    let actor = principal.label();
    let subject = name.unwrap_or_else(|| id.to_string());
    audit::record(&state.pool, Some(&actor), "alert_correlation.deleted", Some(&subject), ip).await;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn payload(body: Value) -> CorrelationPayload {
        serde_json::from_value(body).expect("payload")
    }

    fn valid() -> Value {
        json!({
            "name": "  Power cut  ",
            "cause": {"include": [{"field": "rule", "value": "ups_on_battery"}]},
            "symptom": {"include": [{"field": "rule", "value": "http_down"}]},
            "scope": {"kind": "tag", "key": " rack "},
            "window_secs": 300
        })
    }

    #[test]
    fn a_valid_rule_is_trimmed_and_enabled_by_default() {
        let Ok(rule) = payload(valid()).validate(3) else { panic!("valid") };
        assert_eq!(rule.id, 3);
        assert_eq!(rule.name, "Power cut");
        assert!(rule.enabled);
        assert_eq!(rule.scope, CorrelationScope::Tag { key: "rack".into() });
        assert_eq!(rule.window_secs, 300);
        assert_eq!(rule.hold_secs, 0, "no hold unless asked");
        let mut held = valid();
        held["hold_secs"] = json!(120);
        let Ok(rule) = payload(held).validate(3) else { panic!("valid hold") };
        assert_eq!(rule.hold_secs, 120);
    }

    #[test]
    fn what_cannot_be_read_back_is_refused() {
        let cases = [
            ("name", json!("   ")),
            ("window_secs", json!(30)),
            ("window_secs", json!(90_000)),
            ("hold_secs", json!(601)),
            ("scope", json!({"kind": "tag", "key": ""})),
            ("scope", json!({"kind": "planet"})),
            ("cause", json!({"exclude": [{"field": "rule", "value": "x"}]})),
            ("symptom", json!({"include": [{"field": "rule", "value": " "}]})),
        ];
        for (field, value) in cases {
            let mut body = valid();
            body[field] = value.clone();
            let refused = payload(body).validate(0);
            assert!(
                matches!(refused, Err(ApiError::BadRequest(_))),
                "{field} = {value} should be refused"
            );
        }
    }
}
