-- Jetons de réception Telegraf (`dmi_…`) : ils n'ouvrent que l'écriture de
-- séries par `/api/telegraf/write`. Comme les jetons d'API, seul le SHA-256
-- du jeton est gardé ; le préfixe public sert à le retrouver. Révoquer un
-- jeton efface sa ligne. Sauvegardés (empreintes seulement) avec la
-- correspondance des hôtes, réglage `telegraf` de `settings`.
CREATE TABLE telegraf_tokens (
    id           INTEGER PRIMARY KEY,
    name         TEXT    NOT NULL,
    prefix       TEXT    NOT NULL,
    token_hash   BLOB    NOT NULL UNIQUE,
    -- Compte qui l'a créé (nom affiché, pas une clé).
    created_by   TEXT    NOT NULL DEFAULT '',
    -- RFC 3339, posé par le serveur.
    created_at   TEXT    NOT NULL,
    last_used_at TEXT,
    last_used_ip TEXT
);

CREATE INDEX telegraf_tokens_prefix ON telegraf_tokens (prefix);
