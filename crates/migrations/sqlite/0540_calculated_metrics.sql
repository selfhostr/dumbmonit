-- Métriques calculées : une métrique définie dans l'interface à partir de
-- métriques existantes (rapport, somme, variation, moyenne sur une fenêtre).
-- `calculation` est du JSON (`alerting::calculated::Calculation`), traduit en
-- MetricsQL à chaque requête qui cite `dumbmonit_calc_<name>`. Le nom sert de
-- clé naturelle à la sauvegarde.
CREATE TABLE calculated_metrics (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL UNIQUE CHECK (name <> ''),
    description TEXT NOT NULL DEFAULT '',
    unit        TEXT NOT NULL DEFAULT '',
    calculation TEXT NOT NULL,
    created_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%S', 'now')),
    updated_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%S', 'now'))
);
