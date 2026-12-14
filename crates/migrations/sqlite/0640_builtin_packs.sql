-- Fin des paquets communautaires et des imports de modèles tiers.
--
-- Meraki, PAN-OS, SonicWall, UniFi Protect, node_exporter, la prise Shelly et
-- Speedtest Tracker sont de nouveau livrés avec DumbMonit (`crates/pack/builtin`),
-- sous leur type d'origine, tirets changés en `_` comme les types compilés.
-- Une cible restée au type d'un paquet (`pack.meraki`) le reprend, avec son
-- identifiant chiffré, ses réglages et son historique ; l'erreur qui demandait
-- d'installer le paquet est effacée. Si une cible du type livré existe déjà à
-- la même adresse (unicité type + adresse), l'ancienne reste telle quelle.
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
