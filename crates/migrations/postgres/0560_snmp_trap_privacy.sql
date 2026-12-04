-- Jumelle PostgreSQL de `sqlite/0560_snmp_trap_privacy.sql` : protocoles de
-- chiffrement des utilisateurs SNMPv3 du récepteur de traps — `aes` (AES-128),
-- `aes192`, `aes192c`, `aes256`, `aes256c` (`c` : extension de clé de Reeder,
-- dite Cisco) et `des`. La contrainte de colonne de 0384 porte le nom par
-- défaut de PostgreSQL.
ALTER TABLE snmp_trap_users DROP CONSTRAINT IF EXISTS snmp_trap_users_priv_protocol_check;

ALTER TABLE snmp_trap_users ADD CONSTRAINT snmp_trap_users_priv_protocol_check
    CHECK (priv_protocol IN ('', 'aes', 'aes192', 'aes192c', 'aes256', 'aes256c', 'des'));
