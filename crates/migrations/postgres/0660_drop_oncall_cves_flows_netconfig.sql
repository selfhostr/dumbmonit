-- Jumelle PostgreSQL de `sqlite/0660_drop_oncall_cves_flows_netconfig.sql`.
-- Retrait de l'astreinte intégrée (plannings, remplacements, politiques
-- d'escalade, contacts), des failles connues (CVE) et de la note de sécurité,
-- des flux réseau (NetFlow, sFlow, IPFIX) et de la sauvegarde des
-- configurations réseau. Leurs tables, réglages, canaux, équipements et règles
-- livrées partent avec eux. Les rappels et le canal d'escalade de la politique
-- de notification restent : ils font partie de l'alerting.

-- Astreinte : les tables filles d'abord.
DROP TABLE IF EXISTS oncall_escalation_events;
DROP TABLE IF EXISTS oncall_escalations;
DROP TABLE IF EXISTS oncall_overrides;
DROP TABLE IF EXISTS oncall_shift_state;
DROP TABLE IF EXISTS oncall_schedules;
DROP TABLE IF EXISTS oncall_policies;
DROP TABLE IF EXISTS oncall_contacts;
DROP TABLE IF EXISTS oncall_user_prefs;
DELETE FROM notification_channels WHERE kind = 'oncall';

-- Failles connues. L'inventaire logiciel de l'agent est désormais rangé dans
-- la fiche d'inventaire seulement.
DROP TABLE IF EXISTS cve_ignores;
DROP TABLE IF EXISTS cve_findings;
DROP TABLE IF EXISTS cve_components;
DROP TABLE IF EXISTS cve_sources;
DROP TABLE IF EXISTS cve_kev;
DROP TABLE IF EXISTS cve_osv_vuln;
DROP TABLE IF EXISTS cve_osv_query;
DROP TABLE IF EXISTS cve_debian;
DROP TABLE IF EXISTS cve_nvd_product;
DROP TABLE IF EXISTS cve_info;
DROP TABLE IF EXISTS agent_inventory;
ALTER TABLE targets DROP COLUMN IF EXISTS cve_scan;

-- Sauvegarde des configurations réseau : versions, état, et les équipements
-- de ce type.
DROP TABLE IF EXISTS netconfig_versions;
DROP TABLE IF EXISTS netconfig_state;
DELETE FROM targets WHERE kind = 'netconfig';

-- Réglages : note de sécurité, failles connues, récepteur de flux.
DELETE FROM app_settings WHERE key IN ('security_score', 'cve_scan', 'cve_nvd_api_key');
DELETE FROM settings WHERE key = 'flows.settings';

-- Règles livrées retirées, et leurs réglages par équipement.
DELETE FROM rule_overrides
WHERE rule_uid IN ('security_score_drop', 'security_score_low', 'cve_exploited_vulnerable',
                   'cve_critical_vulnerable', 'netconfig_changed', 'netconfig_host_key_changed');
DELETE FROM alert_rules
WHERE builtin = 1
  AND uid IN ('security_score_drop', 'security_score_low', 'cve_exploited_vulnerable',
              'cve_critical_vulnerable', 'netconfig_changed', 'netconfig_host_key_changed');
