//! Réglages et identifiants du scénario de navigateur (`browser`).

use super::*;

/// L'éditeur d'étapes du navigateur : un tableau JSON au schéma du conteneur
/// (`browser/model.rs`), distinct de celui d'un scénario HTTP.
pub(super) const BROWSER_STEPS_LIST: OptionView = OptionView {
    key: "steps",
    label: "Steps",
    help: "The browser actions played in order, from 1 to 30, starting with a goto: goto, click, fill, press, select, wait_for, assert_text, assert_url and sleep. Selectors are Playwright locators (CSS, text=…, role=…). The first failing step stops the run and the following ones are not played.",
    placeholder: "",
    default: "",
    required: true,
    input: "browser_steps",
    choices: &[],
    group: "",
    items: no_items,
    columns: no_columns,
};

/// Options lues par `browser/mod.rs` (`Options::from_target`).
pub(super) const BROWSER_OPTIONS: &[OptionView] = &[
    BROWSER_STEPS_LIST,
    number(
        "timeout_seconds",
        "Timeout (seconds)",
        "Time allowed for the whole scenario. Between 1 and 120.",
        "60",
        "60",
    ),
    number(
        "step_timeout_seconds",
        "Step timeout (seconds)",
        "Time allowed for one step, such as waiting for a text or an element. Between 1 and 30.",
        "15",
        "15",
    ),
    text(
        "viewport",
        "Window size",
        "Width and height of the browser window, in pixels: WIDTHxHEIGHT, from 200x200 to 3840x2160.",
        "1280x800",
        "1280x800",
    ),
    text(
        "user_agent",
        "User-Agent",
        "Sent instead of the browser's own. Empty: the Chromium User-Agent.",
        "",
        "",
    ),
    insecure_tls(
        "The pages no longer fail on a self-signed certificate or one issued by a private authority.",
    ),
    boolean(
        "allow_private_targets",
        "Allow loopback and link-local targets",
        "By default the browser refuses pages and requests to addresses only the DumbMonit host itself can reach (127.0.0.1, ::1, 169.254.x.x, the DumbMonit server). Enable this only for a scenario you wrote yourself that tests a service on the DumbMonit host.",
        false,
    ),
];

/// Identifiants d'un scénario de navigateur : rien n'est envoyé d'office,
/// chaque étape `fill` ou `select` les place avec `{{secret.…}}`.
pub(super) const WEB_LOGIN: CredentialView = CredentialView {
    kind: "web_login",
    label: "Web login",
    help: "Typed where a fill step says {{secret.username}}, {{secret.password}} or {{secret.totp}}. The TOTP code is computed by the server from the seed, which never leaves it.",
    fields: &[
        cred_text("username", "User name", "", ""),
        cred_secret("password", "Password", "Stored encrypted, never shown again.", "", true),
        cred_secret(
            "totp_secret",
            "TOTP seed",
            "Only for an account with two-factor authentication: the base32 seed shown when the authenticator app was set up. Empty: none, or the saved one.",
            "JBSWY3DPEHPK3PXP",
            false,
        ),
    ],
};

/// Jeton d'un scénario de navigateur, placé par `{{secret.token}}`.
pub(super) const BROWSER_TOKEN: CredentialView = CredentialView {
    kind: "api_token",
    label: "Token",
    help: "Typed where a fill step says {{secret.token}}, for example in an API key field.",
    fields: &[cred_secret("token", "Token", "Stored encrypted, never shown again.", "", true)],
};
