//! Page d'accueil au choix (migration 0620) : la vue d'ensemble, ou un tableau
//! de bord personnalisé à sa place.
//!
//! Deux niveaux : l'accueil de l'instance, qu'un administrateur fixe à un
//! tableau partagé, et le choix de chaque compte, qui le surcharge (la vue
//! d'ensemble ou un tableau). Le mur n'est pas concerné. Un tableau supprimé
//! emporte les choix qui le désignaient (`ON DELETE CASCADE`) ; un tableau dont
//! le partage est retiré les perd aussi chez les autres comptes ([`unshared`]).
//! Ce qui est montré se décide à la lecture, avec les droits de celui qui
//! regarde : un tableau qu'il ne voit plus vaut la vue d'ensemble.

use anyhow::{Context, Result};

use crate::db::{self, Db};

/// Le choix d'un compte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// L'accueil de l'instance (aucune ligne).
    Inherit,
    /// La vue d'ensemble, quoi que propose l'instance.
    Overview,
    /// Ce tableau.
    Dashboard(i64),
}

impl Choice {
    /// Le mot de l'API : `inherit`, `overview` ou `dashboard`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Overview => "overview",
            Self::Dashboard(_) => "dashboard",
        }
    }

    /// Lit le choix envoyé par l'interface.
    pub fn parse(word: &str, dashboard_id: Option<i64>) -> Result<Self, String> {
        match (word, dashboard_id) {
            ("inherit", _) => Ok(Self::Inherit),
            ("overview", _) => Ok(Self::Overview),
            ("dashboard", Some(id)) => Ok(Self::Dashboard(id)),
            ("dashboard", None) => Err("Choose the dashboard to open first.".into()),
            _ => Err("The home page is \"inherit\", \"overview\" or \"dashboard\".".into()),
        }
    }

    pub fn dashboard_id(self) -> Option<i64> {
        match self {
            Self::Dashboard(id) => Some(id),
            _ => None,
        }
    }
}

/// Le choix d'un compte.
pub async fn account(pool: &Db, user_id: i64) -> Result<Choice> {
    let row: Option<Option<i64>> =
        db::query_scalar("SELECT dashboard_id FROM dashboard_home_accounts WHERE user_id = ?")
            .bind(user_id)
            .fetch_optional(pool)
            .await
            .context("lecture de la page d'accueil d'un compte")?;
    Ok(match row {
        None => Choice::Inherit,
        Some(None) => Choice::Overview,
        Some(Some(id)) => Choice::Dashboard(id),
    })
}

/// Enregistre le choix d'un compte ; l'appelant a vérifié que le tableau lui
/// est visible.
pub async fn set_account(pool: &Db, user_id: i64, choice: Choice) -> Result<()> {
    match choice {
        Choice::Inherit => {
            db::query("DELETE FROM dashboard_home_accounts WHERE user_id = ?")
                .bind(user_id)
                .execute(pool)
                .await
                .context("retrait de la page d'accueil d'un compte")?;
        }
        Choice::Overview | Choice::Dashboard(_) => {
            db::query(
                "INSERT INTO dashboard_home_accounts (user_id, dashboard_id) VALUES (?, ?)
                 ON CONFLICT (user_id) DO UPDATE SET dashboard_id = excluded.dashboard_id",
            )
            .bind(user_id)
            .bind(choice.dashboard_id())
            .execute(pool)
            .await
            .context("enregistrement de la page d'accueil d'un compte")?;
        }
    }
    Ok(())
}

/// Le tableau d'accueil de l'instance, s'il y en a un.
pub async fn instance(pool: &Db) -> Result<Option<i64>> {
    db::query_scalar("SELECT dashboard_id FROM dashboard_home_instance WHERE id = 1")
        .fetch_optional(pool)
        .await
        .context("lecture de la page d'accueil de l'instance")
}

/// Fixe (ou retire, avec `None`) l'accueil de l'instance ; l'appelant a
/// vérifié que le tableau est partagé.
pub async fn set_instance(pool: &Db, dashboard_id: Option<i64>) -> Result<()> {
    match dashboard_id {
        None => {
            db::query("DELETE FROM dashboard_home_instance")
                .execute(pool)
                .await
                .context("retrait de la page d'accueil de l'instance")?;
        }
        Some(id) => {
            db::query(
                "INSERT INTO dashboard_home_instance (id, dashboard_id) VALUES (1, ?)
                 ON CONFLICT (id) DO UPDATE SET dashboard_id = excluded.dashboard_id",
            )
            .bind(id)
            .execute(pool)
            .await
            .context("enregistrement de la page d'accueil de l'instance")?;
        }
    }
    Ok(())
}

/// Un tableau n'est plus partagé : il cesse d'être l'accueil de l'instance et
/// celui des autres comptes, qui retrouvent l'accueil de l'instance. Son
/// propriétaire le garde.
pub async fn unshared(pool: &Db, dashboard_id: i64, owner_id: i64) -> Result<()> {
    db::query("DELETE FROM dashboard_home_instance WHERE dashboard_id = ?")
        .bind(dashboard_id)
        .execute(pool)
        .await
        .context("retrait d'un accueil d'instance devenu privé")?;
    db::query("DELETE FROM dashboard_home_accounts WHERE dashboard_id = ? AND user_id <> ?")
        .bind(dashboard_id)
        .bind(owner_id)
        .execute(pool)
        .await
        .context("retrait d'un accueil devenu privé")?;
    Ok(())
}

/// Tous les choix des comptes, pour la sauvegarde : (identifiant du compte,
/// tableau éventuel).
pub async fn all_accounts(pool: &Db) -> Result<Vec<(String, Option<i64>)>> {
    db::query_as(
        "SELECT u.username, h.dashboard_id
         FROM dashboard_home_accounts h JOIN users u ON u.id = h.user_id
         ORDER BY u.username",
    )
    .fetch_all(pool)
    .await
    .context("lecture des pages d'accueil")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_choix_se_lit_et_se_nomme() {
        assert_eq!(Choice::parse("inherit", Some(3)), Ok(Choice::Inherit));
        assert_eq!(Choice::parse("overview", None), Ok(Choice::Overview));
        assert_eq!(Choice::parse("dashboard", Some(3)), Ok(Choice::Dashboard(3)));
        assert!(Choice::parse("dashboard", None).is_err());
        assert!(Choice::parse("wall", None).is_err());
        assert_eq!(Choice::Dashboard(3).word(), "dashboard");
        assert_eq!(Choice::Dashboard(3).dashboard_id(), Some(3));
        assert_eq!(Choice::Overview.dashboard_id(), None);
    }
}
