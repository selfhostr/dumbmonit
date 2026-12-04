-- Variables globales réutilisables (`{$SNMP_COMMUNITY}`) et tables de valeurs
-- (`1` → « OK », `2` → « Degraded »). Voir `variables.rs` et `value_maps.rs`.
--
-- Une variable est écrite telle quelle dans les réglages d'un moniteur ou d'un
-- paquet ; le serveur la remplace par sa valeur au moment de sonder. Sa valeur
-- est toujours chiffrée par la clé d'instance ; une variable secrète n'est
-- jamais renvoyée par l'API, et ne se développe que dans les identifiants et
-- les réglages dont le nom dit un secret.
CREATE TABLE global_variables (
    id          INTEGER PRIMARY KEY,
    -- Majuscules, chiffres, `_` et `.` : `SNMP_COMMUNITY`, sans `{$ }`.
    name        TEXT    NOT NULL UNIQUE,
    description TEXT    NOT NULL DEFAULT '',
    secret      INTEGER NOT NULL DEFAULT 0 CHECK (secret IN (0, 1)),
    value_enc   BLOB    NOT NULL,
    -- RFC 3339, posé par le serveur.
    updated_at  TEXT    NOT NULL
);

-- Une table de valeurs donne un mot (et un ton) à chaque code d'une mesure ;
-- elle s'applique à l'affichage des familles listées, sans toucher aux séries.
CREATE TABLE value_maps (
    id         INTEGER PRIMARY KEY,
    name       TEXT    NOT NULL UNIQUE,
    -- JSON : [{"value": 1, "label": "OK", "tone": "ok"}, …]
    mappings   TEXT    NOT NULL DEFAULT '[]',
    -- JSON : noms de familles sans le préfixe `dumbmonit_` (`ups_status`).
    metrics    TEXT    NOT NULL DEFAULT '[]',
    updated_at TEXT    NOT NULL
);
