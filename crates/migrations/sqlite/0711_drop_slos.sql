-- Retrait des SLO : le rapport SLA donne la disponibilité d'une période. Les
-- objectifs, les règles de consommation du budget d'erreur (`slo_burn`) et
-- leurs réglages par équipement partent.
DROP TABLE IF EXISTS slos;
DELETE FROM alert_state WHERE rule_uid IN (SELECT uid FROM alert_rules WHERE kind = 'slo_burn');
DELETE FROM rule_overrides WHERE rule_uid IN (SELECT uid FROM alert_rules WHERE kind = 'slo_burn');
DELETE FROM alert_rules WHERE kind = 'slo_burn';
