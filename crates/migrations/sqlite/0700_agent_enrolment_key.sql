-- Empreinte de la clé publique présentée avec la demande d'enrôlement : la
-- validation d'un administrateur vaut pour cette clé-là, pas pour qui
-- reprendrait la même clé d'identité (nom d'hôte, identifiant de machine).
-- NULL : demande d'avant, ou venue d'un canal sans clé ; elle reste valable.
ALTER TABLE agent_enrolment_requests ADD COLUMN key_fingerprint TEXT;
