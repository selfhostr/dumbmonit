-- Moniteurs enfants créés automatiquement (à la façon des prototypes d'hôtes
-- de Zabbix) : un hyperviseur, un cluster ou un orchestrateur surveillé crée
-- ses nœuds et ses invités en moniteurs, rattachés au bon parent.
--
-- Réglage par moniteur parent, désactivé par défaut. `rules` est un objet JSON
-- (types retenus, motifs de nom, étiquettes, délai de nettoyage, dossier) ; la
-- ligne disparaît avec son moniteur. Sauvegardé (section `auto_children`).
CREATE TABLE auto_children_settings (
    target_id    INTEGER PRIMARY KEY REFERENCES targets(id) ON DELETE CASCADE,
    enabled      INTEGER NOT NULL DEFAULT 0 CHECK (enabled IN (0, 1)),
    rules        TEXT    NOT NULL DEFAULT '{}',
    -- Dernière synchronisation (UTC, sans suffixe) et son erreur éventuelle.
    last_sync_at TEXT,
    last_error   TEXT,
    updated_at   TEXT    NOT NULL
);

-- Un enfant connu : ce que l'hyperviseur voit (clé d'origine stable, globale)
-- et le moniteur qui le représente. La clé d'origine est unique : deux cycles
-- simultanés, un redémarrage ou deux parents qui voient le même invité (deux
-- nœuds d'un même cluster) retombent sur la même ligne, jamais sur un second
-- moniteur. Un moniteur ne représente qu'un enfant (`target_id` unique).
--
-- `target_id` à NULL : moniteur supprimé à la main, l'enfant est écarté et ne
-- sera pas recréé. `adopted` : moniteur qui existait déjà et a été lié (jamais
-- supprimé par le nettoyage, seulement délié). `parent_set` : dernier parent
-- posé, pour respecter un parent changé à la main depuis. `paused` : moniteur
-- créé ici et mis en pause parce que l'enfant a disparu.
CREATE TABLE auto_children (
    id            INTEGER PRIMARY KEY,
    origin_key    TEXT    NOT NULL UNIQUE,
    source_id     INTEGER REFERENCES targets(id) ON DELETE SET NULL,
    target_id     INTEGER UNIQUE REFERENCES targets(id) ON DELETE SET NULL,
    item_kind     TEXT    NOT NULL CHECK (item_kind IN ('node', 'vm', 'container')),
    external_name TEXT    NOT NULL DEFAULT '',
    address       TEXT    NOT NULL DEFAULT '',
    adopted       INTEGER NOT NULL DEFAULT 0 CHECK (adopted IN (0, 1)),
    parent_set    INTEGER,
    paused        INTEGER NOT NULL DEFAULT 0 CHECK (paused IN (0, 1)),
    missing_since TEXT,
    created_at    TEXT    NOT NULL,
    updated_at    TEXT    NOT NULL
);

CREATE INDEX auto_children_source ON auto_children (source_id);
