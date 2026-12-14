-- Retrait du provisionnement SCIM, de la connexion SAML et du mode
-- multi-clients (MSP). Le serveur de secours, lui, n'avait rien en base.
--
-- Restent en place, inertes : la table `clients` et les colonnes `client_id`
-- qui la référencent (pages de statut, jetons d'agent, canaux, règles,
-- silences, rapports, tableaux de bord, astreinte, procédures, actions).
-- SQLite ne retire pas une colonne porteuse d'une clé étrangère sans
-- reconstruire sa table, et la copie vers PostgreSQL exige les mêmes colonnes
-- des deux côtés : la jumelle PostgreSQL les garde aussi. Plus rien ne les lit
-- ni ne les écrit.

-- SAML : identité des comptes et réglage.
DROP INDEX IF EXISTS idx_users_saml_identity;
ALTER TABLE users DROP COLUMN saml_subject;
ALTER TABLE users DROP COLUMN saml_issuer;
DELETE FROM settings WHERE key = 'saml';
-- Une session ouverte par SAML n'a plus de fournisseur pour la renouveler.
DELETE FROM auth_sessions WHERE via = 'saml';

-- SCIM : rattachements des comptes et des équipes, jeton et réglage.
DROP INDEX IF EXISTS idx_users_scim_id;
ALTER TABLE users DROP COLUMN scim_id;
ALTER TABLE users DROP COLUMN scim_external_id;
ALTER TABLE users DROP COLUMN scim_email;
ALTER TABLE users DROP COLUMN scim_updated_at;
ALTER TABLE users DROP COLUMN disabled_by_scim;
DROP INDEX IF EXISTS idx_teams_scim_id;
ALTER TABLE teams DROP COLUMN scim_id;
ALTER TABLE teams DROP COLUMN scim_external_id;
ALTER TABLE teams DROP COLUMN scim_created;
ALTER TABLE teams DROP COLUMN scim_updated_at;
DELETE FROM team_members WHERE source = 'scim';
DELETE FROM settings WHERE key IN ('scim.config', 'scim.token');

-- Mode multi-clients : appartenance des comptes, client des équipements et
-- des groupes de relais, déclencheurs, réglage.
DROP TRIGGER IF EXISTS users_default_client;
DROP TRIGGER IF EXISTS users_default_client_demoted;
DROP TRIGGER IF EXISTS targets_client_exists_insert;
DROP TRIGGER IF EXISTS targets_client_exists_update;
DROP TRIGGER IF EXISTS clients_in_use;
DROP TABLE IF EXISTS client_members;
DROP INDEX IF EXISTS idx_targets_client;
ALTER TABLE targets DROP COLUMN client_id;
-- Un nom de groupe de relais était unique par client ; il l'est désormais
-- pour l'instance. Un doublon (deux clients, même nom) prend son numéro.
UPDATE relay_groups SET name = name || ' (' || id || ')'
 WHERE EXISTS (SELECT 1 FROM relay_groups o WHERE o.name = relay_groups.name AND o.id < relay_groups.id);
DROP INDEX IF EXISTS relay_groups_client_name;
ALTER TABLE relay_groups DROP COLUMN client_id;
CREATE UNIQUE INDEX relay_groups_name ON relay_groups(name);
DELETE FROM settings WHERE key = 'msp';
