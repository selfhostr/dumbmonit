-- Groupes de relais : plusieurs agents relais d'un même site se partagent les
-- moniteurs qu'on confie au groupe plutôt qu'à l'un d'eux. Le serveur répartit
-- ces moniteurs sur les relais vivants du groupe (le moins chargé d'abord),
-- les reprend à un relais tombé passé le délai de bascule, et rééquilibre
-- modérément quand il revient.
--
-- Un relais appartient à un seul groupe (`agent_id` en clé). Un groupe est
-- rattaché à un client (mode MSP) : ses relais et ses moniteurs sont du même.
-- `relay_group_targets.agent_id` est le relais choisi en ce moment ; il est
-- recalculé par le serveur, jamais saisi. Supprimer un relais remet ses
-- moniteurs à répartir ; supprimer un moniteur efface sa ligne.
CREATE TABLE relay_groups (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    client_id INTEGER NOT NULL DEFAULT 1,
    -- Silence d'un relais au-delà duquel ses moniteurs passent à un autre, et
    -- durée qu'un relais revenu doit tenir avant d'en recevoir de nouveau.
    failover_delay_secs INTEGER NOT NULL DEFAULT 120 CHECK (failover_delay_secs >= 60),
    created_at TEXT NOT NULL
);

CREATE UNIQUE INDEX relay_groups_client_name ON relay_groups(client_id, name);

CREATE TABLE relay_group_members (
    agent_id INTEGER PRIMARY KEY REFERENCES targets(id) ON DELETE CASCADE,
    group_id INTEGER NOT NULL REFERENCES relay_groups(id) ON DELETE CASCADE
);

CREATE INDEX relay_group_members_group ON relay_group_members(group_id);

CREATE TABLE relay_group_targets (
    target_id INTEGER PRIMARY KEY REFERENCES targets(id) ON DELETE CASCADE,
    group_id INTEGER NOT NULL REFERENCES relay_groups(id) ON DELETE CASCADE,
    agent_id INTEGER REFERENCES targets(id) ON DELETE SET NULL,
    -- UTC sans suffixe : dernière affectation à `agent_id`.
    assigned_at TEXT
);

CREATE INDEX relay_group_targets_group ON relay_group_targets(group_id);
CREATE INDEX relay_group_targets_agent ON relay_group_targets(agent_id);
