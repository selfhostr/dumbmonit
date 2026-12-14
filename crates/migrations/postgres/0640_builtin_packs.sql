-- Jumelle PostgreSQL de `sqlite/0640_builtin_packs.sql` : les cibles des
-- anciens paquets reprennent le type livré, les règles et la table des paquets
-- installés partent. Mêmes requêtes.
UPDATE targets SET kind = 'meraki', last_error = NULL WHERE kind = 'pack.meraki'
    AND NOT EXISTS (SELECT 1 FROM targets AS other
                    WHERE other.kind = 'meraki' AND other.address = targets.address);
UPDATE targets SET kind = 'node_exporter', last_error = NULL WHERE kind = 'pack.node-exporter'
    AND NOT EXISTS (SELECT 1 FROM targets AS other
                    WHERE other.kind = 'node_exporter' AND other.address = targets.address);
UPDATE targets SET kind = 'paloalto', last_error = NULL WHERE kind = 'pack.paloalto'
    AND NOT EXISTS (SELECT 1 FROM targets AS other
                    WHERE other.kind = 'paloalto' AND other.address = targets.address);
UPDATE targets SET kind = 'shelly_plug', last_error = NULL WHERE kind = 'pack.shelly-plug'
    AND NOT EXISTS (SELECT 1 FROM targets AS other
                    WHERE other.kind = 'shelly_plug' AND other.address = targets.address);
UPDATE targets SET kind = 'sonicwall', last_error = NULL WHERE kind = 'pack.sonicwall'
    AND NOT EXISTS (SELECT 1 FROM targets AS other
                    WHERE other.kind = 'sonicwall' AND other.address = targets.address);
UPDATE targets SET kind = 'speedtest_tracker', last_error = NULL WHERE kind = 'pack.speedtest-tracker'
    AND NOT EXISTS (SELECT 1 FROM targets AS other
                    WHERE other.kind = 'speedtest_tracker' AND other.address = targets.address);
UPDATE targets SET kind = 'unifiprotect', last_error = NULL WHERE kind = 'pack.unifiprotect'
    AND NOT EXISTS (SELECT 1 FROM targets AS other
                    WHERE other.kind = 'unifiprotect' AND other.address = targets.address);

-- Règles des paquets installés à la main (`pack:<id>:<nom>`) : celles des
-- intégrations livrées sont recréées au démarrage sous leur uid de règle livrée
-- (`meraki_device_offline`), comme les autres.
DELETE FROM alert_state WHERE rule_uid LIKE 'pack:%';
DELETE FROM rule_overrides WHERE rule_uid LIKE 'pack:%';
DELETE FROM alert_rules WHERE uid LIKE 'pack:%';

-- Plus de paquets installés par l'utilisateur, plus de registre communautaire.
DELETE FROM settings WHERE key = 'packs.registry';
DROP TABLE packs;
