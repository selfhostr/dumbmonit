-- Services métier : un service (« Mail ») regroupe des composants, moniteurs
-- ou autres services métier, dont l'état agrégé est calculé par le serveur.
-- Chaque service est aussi une cible (`targets`, type `business`) : c'est elle
-- que les SLO, les rapports SLA et les pages de statut mesurent, par la série
-- `probe_success` que le calcul écrit. Supprimer la cible supprime le service.
CREATE TABLE business_services (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    target_id   INTEGER NOT NULL UNIQUE REFERENCES targets(id) ON DELETE CASCADE,
    description TEXT    NOT NULL DEFAULT '',
    -- Règle d'agrégation : `all`, `at_least` (au moins `min_ok` composants
    -- sains) ou `worst` (le pire état des composants).
    aggregation TEXT    NOT NULL DEFAULT 'all' CHECK (aggregation IN ('all', 'at_least', 'worst')),
    min_ok      INTEGER NOT NULL DEFAULT 1 CHECK (min_ok >= 1),
    -- Alerte « Service down » sur le service lui-même ; coupée par une
    -- surcharge de règle propre à la cible (`rule_overrides`).
    alert       INTEGER NOT NULL DEFAULT 1 CHECK (alert IN (0, 1)),
    -- Dernier état calculé et sa cause, pour ne journaliser que les changements.
    state       TEXT    NOT NULL DEFAULT 'unknown',
    cause       TEXT    NOT NULL DEFAULT '',
    state_since TEXT,
    created_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now')),
    updated_at  TEXT    NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%SZ', 'now'))
);

-- Composants d'un service : une cible, qui peut être celle d'un autre service
-- métier (l'arbre est sans cycle, vérifié à l'écriture).
CREATE TABLE business_components (
    service_id          INTEGER NOT NULL REFERENCES business_services(id) ON DELETE CASCADE,
    component_target_id INTEGER NOT NULL REFERENCES targets(id) ON DELETE CASCADE,
    position            INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (service_id, component_target_id)
);

CREATE INDEX business_components_target ON business_components (component_target_id);

-- Historique des changements d'état, avec leur cause. Les plus anciens sont
-- élagués par le serveur (200 par service).
CREATE TABLE business_history (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    service_id INTEGER NOT NULL REFERENCES business_services(id) ON DELETE CASCADE,
    state      TEXT    NOT NULL,
    cause      TEXT    NOT NULL DEFAULT '',
    at         TEXT    NOT NULL
);

CREATE INDEX business_history_service ON business_history (service_id, id);
