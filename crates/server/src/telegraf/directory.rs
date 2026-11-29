//! Annuaire des hôtes Telegraf : qui reçoit les séries de quel `host`.
//!
//! Plutôt qu'une requête `LOWER(address) = ? OR LOWER(name) = ?` (sans index)
//! par hôte distinct et par requête, l'annuaire lit une fois la table de
//! correspondance et les équipements, puis répond en mémoire. Il est relu
//! quand il a plus de [`TTL`], quand la table de correspondance change
//! ([`invalidate`]) ou quand un équipement a été créé, modifié ou supprimé
//! (les écritures sur `targets` appellent [`invalidate`]) ; le plus grand
//! identifiant sert de filet pour les écritures qui l'auraient oubliée.
//!
//! # Rattachement automatique
//!
//! Seuls les équipements « hôte Telegraf » se rattachent par leur adresse ou
//! leur nom : un jeton de réception ne peut pas écrire sous l'identité d'un
//! équipement d'un autre type (un agent, un site web, un routeur…) sans qu'un
//! administrateur l'ait choisi dans la table de correspondance.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use dumbmonit_proto::TargetId;

use super::{MAX_HOST_LEN, Settings, load};
use crate::db::{self, Db};

/// Durée de vie d'un annuaire lu.
pub const TTL: Duration = Duration::from_secs(30);
/// Types d'équipement rattachés automatiquement, du préféré au moins préféré.
pub const AUTO_KINDS: &[&str] = &[crate::collectors::telegraf::KIND];

/// Génération de la table de correspondance, avancée à chaque enregistrement.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Oblige tout annuaire à être relu (la table de correspondance a changé).
pub fn invalidate() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// Clé de recherche d'un hôte : sans espaces autour, en minuscules.
pub fn key(host: &str) -> String {
    host.trim().to_lowercase()
}

/// Un annuaire lu.
#[derive(Debug, Default)]
pub struct Directory {
    /// Table de correspondance, réduite aux équipements qui existent.
    mapped: HashMap<String, TargetId>,
    /// Adresse ou nom des équipements rattachables, vers le préféré.
    auto: HashMap<String, TargetId>,
}

impl Directory {
    /// Lit la table de correspondance et les équipements.
    pub async fn read(pool: &Db) -> Result<Self> {
        Self::read_with(pool, &load(pool).await?).await
    }

    /// Lit les équipements, la table de correspondance déjà en main.
    pub async fn read_with(pool: &Db, settings: &Settings) -> Result<Self> {
        let rows = db::query("SELECT id, kind, name, address FROM targets")
            .fetch_all(pool)
            .await
            .context("reading the devices for Telegraf")?;
        let mut ids = HashSet::new();
        let mut devices = Vec::new();
        for row in &rows {
            let id: TargetId = row.try_get("id")?;
            ids.insert(id);
            let kind: String = row.try_get("kind")?;
            if let Some(rank) = AUTO_KINDS.iter().position(|k| *k == kind) {
                let name: String = row.try_get("name")?;
                let address: String = row.try_get("address")?;
                devices.push((rank, id, name, address));
            }
        }
        Ok(Self::assemble(settings, &ids, devices))
    }

    /// Construit l'annuaire à partir de ce qui a été lu.
    fn assemble(
        settings: &Settings,
        ids: &HashSet<TargetId>,
        mut devices: Vec<(usize, TargetId, String, String)>,
    ) -> Self {
        let mapped = settings
            .hosts
            .iter()
            .filter(|m| ids.contains(&m.target_id))
            .map(|m| (key(&m.host), m.target_id))
            .collect();
        // Préféré d'abord : le premier inscrit garde la clé.
        devices.sort_by_key(|(rank, id, _, _)| (*rank, *id));
        let mut auto = HashMap::new();
        for (_, id, name, address) in devices {
            for value in [address, name] {
                let value = key(&value);
                if !value.is_empty() && value.len() <= MAX_HOST_LEN {
                    auto.entry(value).or_insert(id);
                }
            }
        }
        Self { mapped, auto }
    }

    /// L'équipement qui reçoit les séries de `host`, s'il y en a un.
    pub fn resolve(&self, host: &str) -> Option<TargetId> {
        let host = key(host);
        self.mapped.get(&host).or_else(|| self.auto.get(&host)).copied()
    }
}

struct Cached {
    directory: Arc<Directory>,
    read_at: Instant,
    generation: u64,
    max_id: Option<TargetId>,
}

/// Annuaire gardé en mémoire entre deux requêtes, propre à un routeur.
#[derive(Default)]
pub struct HostCache {
    cached: Mutex<Option<Cached>>,
}

impl HostCache {
    /// L'annuaire à jour : celui en mémoire s'il est encore valable.
    pub async fn directory(&self, pool: &Db) -> Result<Arc<Directory>> {
        let max_id: Option<TargetId> = db::query_scalar("SELECT MAX(id) FROM targets")
            .fetch_one(pool)
            .await
            .context("checking the devices for Telegraf")?;
        let generation = GENERATION.load(Ordering::Relaxed);
        {
            let cached = self.cached.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(cached) = cached.as_ref()
                && cached.generation == generation
                && cached.max_id == max_id
                && cached.read_at.elapsed() < TTL
            {
                return Ok(cached.directory.clone());
            }
        }
        let directory = Arc::new(Directory::read(pool).await?);
        *self.cached.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(Cached {
            directory: directory.clone(),
            read_at: Instant::now(),
            generation,
            max_id,
        });
        Ok(directory)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telegraf::HostMapping;

    #[test]
    fn rattachement_limite_et_prefere() {
        let settings =
            Settings { hosts: vec![HostMapping { host: "routeur".into(), target_id: 9 }] };
        let ids: HashSet<TargetId> = [1, 2, 3, 9].into();
        let devices = vec![
            (1, 1, "Web".into(), "web01".into()),
            (0, 2, "Web Telegraf".into(), "WEB01".into()),
            (1, 3, "nas".into(), "10.0.0.3".into()),
        ];
        assert_eq!(AUTO_KINDS, &["telegraf"], "jamais d'agent en rattachement automatique");
        let directory = Directory::assemble(&settings, &ids, devices);
        assert_eq!(directory.resolve(" Web01 "), Some(2), "hôte Telegraf préféré à l'agent");
        assert_eq!(directory.resolve("nas"), Some(3), "par le nom aussi");
        assert_eq!(directory.resolve("routeur"), Some(9), "correspondance explicite");
        assert_eq!(directory.resolve("inconnu"), None);
    }

    #[test]
    fn correspondance_vers_un_equipement_disparu_ignoree() {
        let settings = Settings { hosts: vec![HostMapping { host: "web01".into(), target_id: 7 }] };
        let devices = vec![(0, 2, "w".into(), "web01".into())];
        let directory = Directory::assemble(&settings, &[2].into(), devices);
        assert_eq!(directory.resolve("web01"), Some(2));
    }
}
