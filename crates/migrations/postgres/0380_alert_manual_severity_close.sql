-- Jumelle PostgreSQL de `sqlite/0380_alert_manual_severity_close.sql` : sévérité
-- choisie à la main et fermeture forcée d'une alerte en cours. Mêmes colonnes.
ALTER TABLE alert_state ADD COLUMN severity_override TEXT;
ALTER TABLE alert_state ADD COLUMN severity_set_by TEXT;
ALTER TABLE alert_state ADD COLUMN closed_at TEXT;
ALTER TABLE alert_state ADD COLUMN closed_by TEXT;
