use async_trait::async_trait;

use crate::{Fingerprint, InventoryFact, KindDescription, Measures, Sample, Target};

/// Ce qui peut mal se passer pendant une interrogation.
///
/// La distinction compte : un `Timeout` ou un `Unreachable` signifie « équipement
/// probablement hors ligne » et alimente l'alerte `host_down`, tandis qu'un
/// `Auth` ou un `Config` est une erreur de l'utilisateur, à afficher dans
/// l'interface sans réveiller personne la nuit.
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    #[error("Timed out after {0:?}")]
    Timeout(std::time::Duration),

    #[error("Monitor unreachable: {0}")]
    Unreachable(String),

    #[error("Authentication refused: {0}")]
    Auth(String),

    #[error("Invalid response: {0}")]
    Protocol(String),

    #[error("Invalid configuration: {0}")]
    Config(String),

    #[error(transparent)]
    Other(#[from] anyhow::Error),
}

impl ProbeError {
    /// Vrai si l'erreur traduit une indisponibilité de l'équipement, et non une
    /// erreur de configuration de notre côté.
    pub fn means_down(&self) -> bool {
        matches!(self, Self::Timeout(_) | Self::Unreachable(_))
    }
}

/// Source de métriques. Toute intégration future — agent, Proxmox, Synology —
/// se branche en implémentant ce trait, sans toucher au planificateur.
#[async_trait]
pub trait Collector: Send + Sync {
    /// Type de cible pris en charge, tel que stocké dans `Target::kind`.
    ///
    /// Emprunté à `self` plutôt que `'static` : un collecteur défini à l'exécution
    /// (paquet d'intégration) porte un type qu'aucune constante ne connaît. Un
    /// collecteur compilé continue de renvoyer un littéral.
    fn kind(&self) -> &str;

    /// Description du type pour l'interface (`GET /api/collectors`).
    ///
    /// Les types compilés sont décrits par les tables du serveur et gardent
    /// `None` ; un collecteur que ces tables ignorent se décrit ici. Le serveur
    /// y remplace `kind` par [`Collector::kind`].
    fn description(&self) -> Option<KindDescription> {
        None
    }

    /// Familles de mesures et vues recommandées pour `kind`, quand elles ne
    /// s'écrivent pas une fois pour toutes dans `crates/collectors/catalog/` : les
    /// profils SNMP actifs, par exemple. `None` par défaut : le registre retombe
    /// sur le catalogue embarqué.
    fn measures(&self, _kind: &str) -> Option<Measures> {
        None
    }

    /// Empreintes qui permettent à la découverte réseau de reconnaître ce
    /// produit sans s'authentifier (voir `discovery.rs`). Vide par défaut : un
    /// type qu'on ne sait pas reconnaître de l'extérieur n'apparaît simplement
    /// pas dans les résultats.
    fn fingerprints(&self) -> Vec<Fingerprint> {
        Vec::new()
    }

    /// Interroge la cible et renvoie ses mesures.
    ///
    /// L'implémentation ne pose pas ses propres étiquettes d'identité : le pipeline
    /// applique `Target::base_labels()` à tous les échantillons renvoyés.
    async fn probe(&self, target: &Target) -> Result<Vec<Sample>, ProbeError>;

    /// Fiche d'inventaire de l'équipement (modèle, numéro de série, micrologiciels,
    /// disques…), relue environ une fois par jour, hors du cycle de mesure.
    ///
    /// Vide par défaut : un type qui n'a rien de matériel à dire n'apparaît pas
    /// dans l'inventaire. Les numéros de série restent des faits, jamais des
    /// étiquettes de série.
    async fn inventory(&self, _target: &Target) -> Result<Vec<InventoryFact>, ProbeError> {
        Ok(Vec::new())
    }

    /// Vrai pour un type dont [`Collector::inventory`] lit vraiment une fiche :
    /// le serveur ne la demande qu'à ceux-là pour un équipement derrière un
    /// relais, sans quoi chaque moniteur relayé coûterait un aller-retour par jour.
    fn has_inventory(&self) -> bool {
        false
    }

    /// Identifie l'équipement et propose le profil de collecte le plus adapté.
    ///
    /// Appelée à l'ajout d'une cible et lorsque l'utilisateur relance la détection.
    /// L'implémentation par défaut ne détecte rien, ce qui convient aux collecteurs
    /// dont le profil est implicite (l'agent, par exemple).
    async fn discover(&self, _target: &Target) -> Result<Option<String>, ProbeError> {
        Ok(None)
    }
}
