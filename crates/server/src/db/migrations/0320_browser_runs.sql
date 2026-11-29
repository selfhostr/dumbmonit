-- Scénarios de navigateur (`browser`) : le dernier passage de chaque moniteur,
-- et la capture du dernier échec (une par moniteur, JPEG de 512 Kio au plus).
-- Le passage réussi suivant garde la capture de l'échec précédent. Ni l'un ni
-- l'autre ne part dans les sauvegardes : ce sont des constats, pas des réglages.
-- Horodatages écrits par le serveur (`db::timestamp`), sans défaut SQL.
CREATE TABLE browser_runs (
    target_id   INTEGER PRIMARY KEY REFERENCES targets(id) ON DELETE CASCADE,
    ran_at      TEXT NOT NULL,
    ok          INTEGER NOT NULL,
    duration_ms INTEGER NOT NULL,
    failed_step INTEGER,
    error_kind  TEXT,
    error       TEXT,
    steps_json  TEXT NOT NULL,
    final_url   TEXT
);

CREATE TABLE browser_screenshots (
    target_id INTEGER PRIMARY KEY REFERENCES targets(id) ON DELETE CASCADE,
    taken_at  TEXT NOT NULL,
    step      INTEGER,
    mime      TEXT NOT NULL,
    image     BLOB NOT NULL
);
