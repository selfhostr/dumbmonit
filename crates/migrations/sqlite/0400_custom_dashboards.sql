-- Tableaux de bord personnalisés, deuxième version : une grille sobre de
-- widgets (graphe, valeur, état d'un dossier, top N, carte) par tableau.
--
-- L'ancienne table `dashboards` (migration 0120) n'est ni lue ni effacée : ses
-- widgets n'ont pas la même forme. Un tableau appartient au compte qui l'a
-- fait et part avec lui ; `shared` le rend lisible par les autres comptes
-- (lien dans l'application). La grille est un document JSON validé par le
-- serveur (`dashboards::validate`) : un nouveau type de widget ne demande pas
-- de migration. Horodatages écrits par le serveur (`db::now`), sans défaut SQL.
CREATE TABLE custom_dashboards (
    id          INTEGER PRIMARY KEY,
    owner_id    INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    name        TEXT    NOT NULL,
    shared      INTEGER NOT NULL DEFAULT 0,
    range_secs  INTEGER NOT NULL DEFAULT 3600,
    widgets     TEXT    NOT NULL DEFAULT '[]',
    created_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
);

-- Un nom par compte : c'est aussi la clé du tableau dans une sauvegarde.
CREATE UNIQUE INDEX custom_dashboards_owner_name ON custom_dashboards (owner_id, name);
