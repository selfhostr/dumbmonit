-- Gestes manuels sur un problème en cours (voir `alerting/machine.rs`).
--
-- Sévérité choisie à la main : elle remplace celle de la règle pour cette
-- occurrence seulement (affichage et notifications), et s'efface quand la
-- condition retombe.
--
-- Fermeture forcée : l'occurrence passe à `resolved` sans annonce. Tant que la
-- condition reste vraie, le moteur la laisse fermée au lieu de la redéclencher ;
-- la condition retombée, la marque s'efface, et un retour ultérieur est une
-- alerte neuve.
ALTER TABLE alert_state ADD COLUMN severity_override TEXT;  -- info | warning | critical
ALTER TABLE alert_state ADD COLUMN severity_set_by TEXT;    -- compte (ou `token:…`) qui l'a choisie
ALTER TABLE alert_state ADD COLUMN closed_at TEXT;          -- instant de la fermeture, RFC 3339 UTC
ALTER TABLE alert_state ADD COLUMN closed_by TEXT;          -- compte (ou `token:…`) qui l'a fermée
