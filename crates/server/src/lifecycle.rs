//! Redémarrage demandé depuis l'interface (Réglages → Base de données).
//!
//! Le serveur ne se relance pas lui-même : il s'arrête proprement, comme sur
//! `SIGTERM` (vidage du tampon d'écriture, arrêt de VictoriaMetrics, bail de
//! haute disponibilité rendu), et la politique de redémarrage du conteneur
//! (`restart: unless-stopped` dans docker-compose.yml) le relance. Une
//! bascule de base programmée se fait à ce démarrage-là.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Notify;

static REQUESTED: AtomicBool = AtomicBool::new(false);
static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);

/// Demande l'arrêt propre du serveur, pour qu'il soit relancé.
pub fn request_restart() {
    REQUESTED.store(true, Ordering::SeqCst);
    WAKE.notify_waiters();
}

/// Vrai une fois le redémarrage demandé.
pub fn restart_requested() -> bool {
    REQUESTED.load(Ordering::SeqCst)
}

/// Rend la main quand un redémarrage est demandé (tout de suite s'il l'a
/// déjà été). Plusieurs écoutes peuvent attendre en même temps.
pub async fn wait_for_restart() {
    let notified = WAKE.notified();
    tokio::pin!(notified);
    // Inscrite avant de lire le drapeau : une demande faite entre les deux
    // n'est pas perdue.
    notified.as_mut().enable();
    if restart_requested() {
        return;
    }
    notified.await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn every_listener_wakes_up() {
        let first = tokio::spawn(wait_for_restart());
        let second = tokio::spawn(wait_for_restart());
        tokio::task::yield_now().await;
        assert!(!restart_requested());
        request_restart();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            first.await.unwrap();
            second.await.unwrap();
        })
        .await
        .expect("les deux écoutes rendent la main");
        // Une écoute arrivée après la demande rend la main tout de suite.
        wait_for_restart().await;
    }
}
