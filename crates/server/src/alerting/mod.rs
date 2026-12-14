//! Moteur d'alerting : seuils et anti-bruit (jalon 4), anomalie et prédictif
//! (jalon 5).
//!
//! L'organisation suit une seule ligne directrice : séparer le raisonnement des
//! entrées/sorties. [`cycle::plan_cycle`] décide de tout — transitions, suppression,
//! silences, regroupement — à partir de données qu'on lui remet, et ne connaît ni
//! SQLite ni VictoriaMetrics. [`engine`] va chercher ces données et applique les
//! décisions. Le comportement du produit est donc entièrement testable hors ligne.
//!
//! Enchaînement d'un cycle :
//!
//! 1. chaque règle active est une requête MetricsQL instantanée ([`source`]) ;
//! 2. chaque série obtenue devient une empreinte, dont l'état avance selon `for`
//!    ([`machine`]), par le pas d'évaluation ([`evaluation`]) que partage le
//!    rejeu d'une règle sur l'historique ([`replay`]) ;
//! 3. les alertes des équipements situés derrière un équipement injoignable sont
//!    supprimées ([`suppress`]) ; les règles de corrélation rattachent ensuite
//!    les symptômes d'un incident à sa cause, et les suppriment de même
//!    ([`correlate`]) ;
//! 4. les fenêtres de maintenance font taire ce qu'elles couvrent ([`silence`]) ;
//! 5. ce qui reste est regroupé par hôte, dédupliqué, éventuellement rappelé ou
//!    escaladé ([`group`]) ;
//! 6. la politique de notification ([`notify_policy`]) décide, canal par canal,
//!    de ce qui part tout de suite, attend (regroupement, heures calmes, plafond
//!    horaire) ou se tait (battement, filtre de sévérité, filtre par étiquettes
//!    ([`matcher`]), délai minimal), puis
//!    le tout est mis en forme et envoyé ([`crate::notify`]).
//!
//! L'hystérésis et les surcharges par équipement ([`overrides`]) interviennent à
//! l'étape 2, au moment de juger la condition.
//!
//! Les règles d'anomalie ([`baseline`]) suivent le même chemin ; seule l'étape 1
//! change, la comparaison à un seuil étant remplacée par un écart à la baseline
//! saisonnière de la série.
//!
//! Les règles dérivées ([`derived`]) aussi : la prévision de remplissage
//! ([`forecast`], sur les familles de [`capacity`]) rend un nombre de jours, la
//! dérive de baseline ([`drift`]) un rapport à la normale, et ces séries passent
//! ensuite par les étapes 2 à 6 comme les autres.
//!
//! Le rapport de bruit ([`noise`]) relit l'historique des transitions : règles
//! qui parlent trop, alertes qui battent, délais d'acquittement et de
//! résolution.

pub mod baseline;
pub mod calc_store;
pub mod correlate;
pub mod cycle;
pub mod derived;
pub mod drift;
pub mod engine;
pub mod evaluation;
pub mod forecast;
pub mod group;
pub mod log_source;
pub mod machine;
pub mod matcher;
pub mod noise;
pub mod notify_policy;
pub mod overrides;
pub mod replay;
pub mod silence;
pub mod source;
pub mod suppress;

// Modèle et règles livrées, extraits dans leurs propres crates (compilées à part
// et en parallèle), gardés à leurs anciens chemins.
pub use dumbmonit_alerting_model::{calculated, capacity, guided, model, units};

/// Règles livrées : celles de `dumbmonit-alert-rules`, plus celles des
/// intégrations déclarées en YAML (`crate::packs`).
pub mod rules {
    pub use dumbmonit_alert_rules::*;

    /// Les règles livrées avec le produit, intégrations déclarées en YAML comprises.
    pub fn builtin_rules() -> Vec<super::Rule> {
        let mut rules = dumbmonit_alert_rules::builtin_rules();
        rules.extend(crate::packs::builtin_rules());
        rules
    }
}

pub use engine::{AlertingConfig, EvalReport, evaluate_once, spawn};
pub use group::{AlertGroup, AlertOutcome, NotifyReason};
pub use machine::{AlertState, EffectivePhase, Phase};
pub use matcher::{ChannelMatcher, Condition, MatchContext};
pub use model::{Operator, Rule, RuleKind, Severity, TargetSelector};
pub use silence::{Schedule, Silence};
