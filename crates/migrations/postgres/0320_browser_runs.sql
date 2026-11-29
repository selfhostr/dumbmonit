-- Jumelle PostgreSQL de `migrations/0320_browser_runs.sql` : le dernier passage
-- de chaque scénario de navigateur et la capture du dernier échec. Mêmes
-- colonnes, types selon la correspondance du schéma de référence (INTEGER en
-- BIGINT, BLOB en BYTEA). Horodatages écrits par le serveur, sans défaut SQL.
CREATE TABLE browser_runs (
    target_id   BIGINT PRIMARY KEY REFERENCES targets(id) ON DELETE CASCADE,
    ran_at      TEXT NOT NULL,
    ok          BIGINT NOT NULL,
    duration_ms BIGINT NOT NULL,
    failed_step BIGINT,
    error_kind  TEXT,
    error       TEXT,
    steps_json  TEXT NOT NULL,
    final_url   TEXT
);

CREATE TABLE browser_screenshots (
    target_id BIGINT PRIMARY KEY REFERENCES targets(id) ON DELETE CASCADE,
    taken_at  TEXT NOT NULL,
    step      BIGINT,
    mime      TEXT NOT NULL,
    image     BYTEA NOT NULL
);
