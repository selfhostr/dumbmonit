//! Marques `{{secret.…}}` des étapes d'un scénario de navigateur.
//!
//! Quatre marques, toutes entre doubles accolades : `{{secret.username}}`,
//! `{{secret.password}}`, `{{secret.token}}` et `{{secret.totp}}` (le code
//! TOTP du moment, calculé par le serveur). Elles ne sont admises que dans la
//! valeur d'une étape `fill` ou `select` : l'étape part alors marquée secrète,
//! et le conteneur masque sa valeur partout (messages, URL, capture). Ailleurs
//! — une URL, un texte attendu — un secret finirait en clair dans un résultat.

use dumbmonit_proto::Credential;

use super::totp;

/// Part de l'identifiant qu'une marque désigne.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretField {
    Username,
    Password,
    Token,
    Totp,
}

impl SecretField {
    fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "username" => Self::Username,
            "password" => Self::Password,
            "token" => Self::Token,
            "totp" => Self::Totp,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Username => "username",
            Self::Password => "password",
            Self::Token => "token",
            Self::Totp => "totp",
        }
    }
}

/// Un morceau de texte : fixe, ou une marque.
enum Part<'a> {
    Text(&'a str),
    Secret(SecretField),
}

/// Découpe `raw`. `Err` décrit la marque fautive, sans reprendre de valeur.
fn parts(raw: &str) -> Result<Vec<Part<'_>>, String> {
    let mut parts = Vec::new();
    let mut rest = raw;
    while let Some(open) = rest.find("{{") {
        if open > 0 {
            parts.push(Part::Text(&rest[..open]));
        }
        let after = &rest[open + 2..];
        let close =
            after.find("}}").ok_or_else(|| "a \"{{\" is never closed by \"}}\"".to_string())?;
        let mark = after[..close].trim();
        let field = mark.strip_prefix("secret.").and_then(SecretField::parse).ok_or_else(|| {
            "unknown placeholder: use {{secret.username}}, {{secret.password}}, \
             {{secret.token}} or {{secret.totp}}"
                .to_string()
        })?;
        parts.push(Part::Secret(field));
        rest = &after[close + 2..];
    }
    if !rest.is_empty() {
        parts.push(Part::Text(rest));
    }
    Ok(parts)
}

/// Les marques citées par `raw`, vérifiées.
pub fn fields(raw: &str) -> Result<Vec<SecretField>, String> {
    Ok(parts(raw)?
        .into_iter()
        .filter_map(|part| match part {
            Part::Secret(field) => Some(field),
            Part::Text(_) => None,
        })
        .collect())
}

/// Vrai si `raw` contient au moins une marque (bien formée ou non).
pub fn has_marks(raw: &str) -> bool {
    raw.contains("{{")
}

/// Les valeurs secrètes disponibles pour un passage. `Debug` n'affiche rien.
#[derive(Default, Clone)]
pub struct Secrets {
    username: Option<String>,
    password: Option<String>,
    token: Option<String>,
    /// Graine base32 : le code n'est calculé qu'au rendu.
    totp_seed: Option<String>,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secrets(<redacted>)")
    }
}

fn filled(value: &str) -> Option<String> {
    Some(value.to_string()).filter(|v| !v.is_empty())
}

impl Secrets {
    /// Ce que l'identifiant de la cible fournit. `web_login` et
    /// `username_password` donnent nom et mot de passe, `api_token` le jeton.
    pub fn of(credential: &Credential) -> Self {
        match credential {
            Credential::WebLogin { username, password, totp_secret } => Self {
                username: filled(username),
                password: filled(password),
                token: None,
                totp_seed: filled(totp_secret),
            },
            Credential::UsernamePassword { username, password } => {
                Self { username: filled(username), password: filled(password), ..Self::default() }
            }
            Credential::ApiToken { token } => Self { token: filled(token), ..Self::default() },
            _ => Self::default(),
        }
    }

    /// La valeur d'une marque, `Err` si l'identifiant ne la fournit pas.
    fn get(&self, field: SecretField) -> Result<String, String> {
        let missing = |what: &str| {
            format!(
                "a step uses {{{{secret.{}}}}} but the credential of this monitor has no {what}",
                field.as_str()
            )
        };
        match field {
            SecretField::Username => self.username.clone().ok_or_else(|| missing("user name")),
            SecretField::Password => self.password.clone().ok_or_else(|| missing("password")),
            SecretField::Token => self.token.clone().ok_or_else(|| missing("token")),
            SecretField::Totp => {
                let seed = self.totp_seed.as_deref().ok_or_else(|| missing("TOTP seed"))?;
                totp::code_now(seed)
            }
        }
    }

    /// Les valeurs fixes de l'identifiant, à effacer de tout texte rendu par le
    /// conteneur (défense en profondeur : il masque déjà les étapes secrètes).
    /// Les valeurs trop courtes pour être reconnues sans faux positif sont
    /// laissées : le masquage du conteneur les couvre.
    pub fn scrub_list(&self) -> Vec<String> {
        [&self.username, &self.password, &self.token]
            .into_iter()
            .flatten()
            .filter(|value| value.chars().count() >= 4)
            .cloned()
            .collect()
    }
}

/// Remplace chaque marque par sa valeur.
pub fn render(raw: &str, secrets: &Secrets) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    for part in parts(raw)? {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Secret(field) => out.push_str(&secrets.get(field)?),
        }
    }
    Ok(out)
}

/// Efface de `text` chacune des valeurs de `secrets`.
pub fn scrub(text: &str, secrets: &[String]) -> String {
    secrets.iter().fold(text.to_string(), |text, secret| text.replace(secret.as_str(), "***"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn login() -> Secrets {
        Secrets::of(&Credential::WebLogin {
            username: "alice".into(),
            password: "s3cr3t-pw".into(),
            totp_secret: "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into(),
        })
    }

    #[test]
    fn les_marques_sont_remplacees() {
        let secrets = login();
        assert_eq!(render("{{secret.username}}", &secrets).unwrap(), "alice");
        assert_eq!(render("x{{ secret.password }}y", &secrets).unwrap(), "xs3cr3t-pwy");
        let code = render("{{secret.totp}}", &secrets).unwrap();
        assert_eq!(code.len(), 6);
        assert!(code.chars().all(|c| c.is_ascii_digit()));
        assert_eq!(render("sans marque", &secrets).unwrap(), "sans marque");
    }

    #[test]
    fn une_marque_inconnue_ou_absente_est_refusee_sans_valeur() {
        let secrets = login();
        assert!(fields("{{secret.nope}}").is_err());
        assert!(fields("{{name}}").is_err());
        assert!(fields("{{secret.password").is_err());
        let err = render("{{secret.token}}", &secrets).unwrap_err();
        assert!(err.contains("no token"), "{err}");
        assert!(!err.contains("s3cr3t"));
        assert_eq!(
            fields("{{secret.username}}:{{secret.totp}}").unwrap(),
            [SecretField::Username, SecretField::Totp]
        );
    }

    #[test]
    fn le_nettoyage_efface_les_secrets_et_le_debug_ne_montre_rien() {
        let secrets = login();
        let list = secrets.scrub_list();
        assert_eq!(scrub("user alice pw s3cr3t-pw", &list), "user *** pw ***");
        assert_eq!(format!("{secrets:?}"), "Secrets(<redacted>)");
    }
}
