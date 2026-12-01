-- Cartes réseau dessinées : plusieurs cartes nommées, chacune avec ses nœuds
-- posés à la main (position figée par glisser) et, au choix, une image de
-- fond (plan de salle, schéma d'architecture). Les liens, leur débit et l'état
-- des nœuds ne sont pas stockés : ils viennent de la topologie et des
-- compteurs d'interface déjà collectés.
--
-- Un nœud se désigne comme l'API de topologie le nomme : `t<id>` pour un
-- équipement, `g<hôte>:<nom>` pour un invité, `n<hôte>:<nœud>` pour un nœud de
-- cluster Proxmox. `host_target` reprend l'équipement (ou l'hyperviseur) :
-- supprimer l'équipement retire ses nœuds de toutes les cartes.
CREATE TABLE network_maps (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    name       TEXT    NOT NULL UNIQUE,
    -- Dimensions du plan, en unités libres (les positions sont des fractions) :
    -- seul le rapport largeur / hauteur compte. Celles de l'image de fond,
    -- ou 1600 × 900 sans image.
    width      INTEGER NOT NULL DEFAULT 1600,
    height     INTEGER NOT NULL DEFAULT 900,
    -- Liens tracés entre les nœuds posés : `network` (câblage LLDP, niveau 2,
    -- liens posés à la main) ou `all` (tous ceux de la topologie).
    links      TEXT    NOT NULL DEFAULT 'network' CHECK (links IN ('network', 'all')),
    created_by TEXT    NOT NULL DEFAULT '',
    created_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%S', 'now')),
    updated_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%S', 'now'))
);

-- L'image de fond, à part pour que la liste des cartes ne la lise jamais.
-- PNG, JPEG ou WebP reconnu à sa signature, 2 Mio au plus (vérifié par l'API).
CREATE TABLE network_map_backgrounds (
    map_id     INTEGER PRIMARY KEY REFERENCES network_maps(id) ON DELETE CASCADE,
    image_type TEXT    NOT NULL,
    image      BLOB    NOT NULL,
    updated_at TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%d %H:%M:%S', 'now'))
);

-- Position d'un nœud sur la carte : fractions de la largeur et de la hauteur
-- (0 à 1), indépendantes de la taille d'affichage.
CREATE TABLE network_map_nodes (
    map_id      INTEGER NOT NULL REFERENCES network_maps(id) ON DELETE CASCADE,
    node        TEXT    NOT NULL,
    host_target INTEGER NOT NULL REFERENCES targets(id) ON DELETE CASCADE,
    x           REAL    NOT NULL,
    y           REAL    NOT NULL,
    PRIMARY KEY (map_id, node)
);

CREATE INDEX network_map_nodes_host ON network_map_nodes (host_target);
