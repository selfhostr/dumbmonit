-- Jumelle PostgreSQL de `sqlite/0650_remove_scim_saml_clients.sql` : retrait
-- du provisionnement SCIM, de la connexion SAML et du mode multi-clients.
-- Comme côté SQLite, la table `clients` et les colonnes `client_id` qui la
-- référencent restent, inertes : la copie exige les mêmes colonnes des deux
-- côtés.

-- SAML.
DROP INDEX IF EXISTS idx_users_saml_identity;
ALTER TABLE users DROP COLUMN saml_subject;
ALTER TABLE users DROP COLUMN saml_issuer;
DELETE FROM settings WHERE key = 'saml';
DELETE FROM auth_sessions WHERE via = 'saml';

-- SCIM.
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

-- Mode multi-clients.
DROP TRIGGER IF EXISTS users_default_client ON users;
DROP TRIGGER IF EXISTS users_default_client_demoted ON users;
DROP FUNCTION IF EXISTS users_default_client();
DROP FUNCTION IF EXISTS users_default_client_demoted();
DROP FUNCTION IF EXISTS msp_enabled();
DROP TRIGGER IF EXISTS targets_client_exists_insert ON targets;
DROP TRIGGER IF EXISTS targets_client_exists_update ON targets;
DROP FUNCTION IF EXISTS targets_client_exists();
DROP TRIGGER IF EXISTS clients_in_use ON clients;
DROP FUNCTION IF EXISTS clients_in_use();
DROP TABLE IF EXISTS client_members;
DROP INDEX IF EXISTS idx_targets_client;
ALTER TABLE targets DROP COLUMN client_id;
UPDATE relay_groups SET name = name || ' (' || id || ')'
 WHERE EXISTS (SELECT 1 FROM relay_groups o WHERE o.name = relay_groups.name AND o.id < relay_groups.id);
DROP INDEX IF EXISTS relay_groups_client_name;
ALTER TABLE relay_groups DROP COLUMN client_id;
CREATE UNIQUE INDEX relay_groups_name ON relay_groups(name);
DELETE FROM settings WHERE key = 'msp';
