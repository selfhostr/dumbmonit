//! Erreur remontée par un gestionnaire HTTP. Partagée par l'API et par les
//! quelques morceaux du serveur qui répondent en HTTP (modules facultatifs).

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde_json::json;

/// Erreur remontée par un gestionnaire HTTP.
///
/// Les erreurs internes sont journalisées intégralement mais présentées au client
/// sous une forme générique : le détail d'une panne de base ne regarde pas
/// l'appelant, et pourrait révéler des chemins ou des identifiants.
pub enum ApiError {
    NotFound(String),
    BadRequest(String),
    /// Le geste est compris, mais ce porteur-là n'a pas le droit de le faire.
    /// Le message doit dire quoi faire à la place, pas seulement « interdit ».
    Forbidden(String),
    Conflict(String),
    /// Geste répété trop vite ; le message dit combien de temps attendre.
    TooManyRequests(String),
    /// Un service dont dépend le geste (VictoriaMetrics…) ne répond pas ou
    /// répond de façon inexploitable : ce n'est pas la faute de l'appelant.
    BadGateway(String),
    /// Une page privée demande un mot de passe (`"password"`) ou un compte
    /// connecté (`"users"`) : 401, avec le mode demandé dans `access`.
    AccessRequired(&'static str, String),
    /// Geste sensible : 403 avec le code `reauth_required`, l'interface
    /// redemande le mot de passe et rejoue la requête.
    ReauthRequired(String),
    Internal(anyhow::Error),
}

impl ApiError {
    /// 404 d'un moniteur absent.
    pub fn monitor_not_found(id: &impl std::fmt::Display) -> Self {
        Self::NotFound(format!("Monitor {id} not found."))
    }

    /// Statut et message tels qu'ils partent au client.
    ///
    /// Exposé pour les appelants qui ne répondent pas en HTTP directement — le
    /// serveur MCP rend ces erreurs sous forme de résultat d'outil.
    pub fn into_parts(self) -> (StatusCode, String) {
        match self {
            Self::NotFound(what) => (StatusCode::NOT_FOUND, what),
            Self::BadRequest(why) => (StatusCode::BAD_REQUEST, why),
            Self::Forbidden(why) => (StatusCode::FORBIDDEN, why),
            Self::Conflict(why) => (StatusCode::CONFLICT, why),
            Self::TooManyRequests(why) => (StatusCode::TOO_MANY_REQUESTS, why),
            Self::BadGateway(why) => (StatusCode::BAD_GATEWAY, why),
            Self::AccessRequired(_, why) => (StatusCode::UNAUTHORIZED, why),
            Self::ReauthRequired(why) => (StatusCode::FORBIDDEN, why),
            Self::Internal(error) => {
                tracing::error!(?error, "internal error");
                (StatusCode::INTERNAL_SERVER_ERROR, "Internal server error.".to_string())
            }
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Self::AccessRequired(access, message) = self {
            let body = json!({ "error": message, "access": access });
            return (StatusCode::UNAUTHORIZED, Json(body)).into_response();
        }
        if let Self::ReauthRequired(message) = self {
            return crate::auth::reauth_response(message);
        }
        let (status, message) = self.into_parts();
        (status, Json(json!({ "error": message }))).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(error: E) -> Self {
        Self::Internal(error.into())
    }
}

pub type ApiResult<T> = Result<T, ApiError>;
