-- Jumelle PostgreSQL de `sqlite/0600_correlation_hold.sql` : retenue d'un
-- symptôme de corrélation, en secondes (0 : aucune).
ALTER TABLE alert_correlations ADD COLUMN hold_secs BIGINT NOT NULL DEFAULT 0
    CHECK (hold_secs BETWEEN 0 AND 600);
