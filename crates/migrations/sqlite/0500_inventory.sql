-- Fiche d'inventaire par équipement (`inventory/`) : matériel, micrologiciels,
-- système et paquets, agrégés depuis l'agent, les séries de mesures et les
-- collecteurs (Redfish, SNMP). Un numéro de série est une valeur de cette
-- table, jamais une étiquette de série de mesures.
--
-- `source` (`agent`, `metrics`, `probe`) : chaque source possède ses lignes d'un
-- équipement. `changed_at` : depuis quand la valeur actuelle est en place.
-- Horodatages écrits par le serveur (`db::timestamp`), sans défaut SQL. Ce sont
-- des constats, pas des réglages : rien de tout cela ne part dans les sauvegardes.
CREATE TABLE inventory_items (
    target_id  INTEGER NOT NULL REFERENCES targets(id) ON DELETE CASCADE,
    source     TEXT    NOT NULL,
    category   TEXT    NOT NULL,
    item_key   TEXT    NOT NULL,
    label      TEXT    NOT NULL,
    value      TEXT    NOT NULL,
    changed_at TEXT    NOT NULL,
    PRIMARY KEY (target_id, source, category, item_key)
);

CREATE INDEX inventory_items_category ON inventory_items (category);

-- Dernier relevé de chaque source : sa présence distingue le premier relevé
-- (la référence, sans changement noté) des suivants.
CREATE TABLE inventory_sources (
    target_id INTEGER NOT NULL REFERENCES targets(id) ON DELETE CASCADE,
    source    TEXT    NOT NULL,
    synced_at TEXT    NOT NULL,
    PRIMARY KEY (target_id, source)
);

-- Historique : micrologiciel mis à jour, disque remplacé, paquet ajouté ou
-- retiré. `kind` : added, removed ou changed. Purgé au-delà d'un an.
CREATE TABLE inventory_changes (
    id         INTEGER PRIMARY KEY,
    target_id  INTEGER NOT NULL REFERENCES targets(id) ON DELETE CASCADE,
    at         TEXT    NOT NULL,
    source     TEXT    NOT NULL,
    category   TEXT    NOT NULL,
    item_key   TEXT    NOT NULL,
    label      TEXT    NOT NULL,
    kind       TEXT    NOT NULL,
    old_value  TEXT,
    new_value  TEXT
);

CREATE INDEX inventory_changes_target ON inventory_changes (target_id, at);
CREATE INDEX inventory_changes_at ON inventory_changes (at);
