-- Traps SNMPv3 : plus de protocoles de chiffrement par utilisateur
-- (`logs/usm.rs`). Outre `aes` (AES-128, RFC 3826) : AES-192 et AES-256 avec
-- l'extension de clé de Blumenthal (`aes192`, `aes256`) ou celle de Reeder,
-- dite Cisco (`aes192c`, `aes256c`), et l'ancien DES-CBC (`des`). Les noms
-- sont ceux de net-snmp, en minuscules.
--
-- SQLite ne sait pas changer une contrainte : la table est reconstruite.
-- Aucune autre table ne la référence ; la transaction ordinaire suffit.
CREATE TABLE snmp_trap_users_new (
    id            INTEGER PRIMARY KEY,
    name          TEXT    NOT NULL UNIQUE,
    auth_protocol TEXT    NOT NULL
        CHECK (auth_protocol IN ('sha', 'sha224', 'sha256', 'sha384', 'sha512')),
    auth_enc      BLOB    NOT NULL,
    priv_protocol TEXT    NOT NULL DEFAULT ''
        CHECK (priv_protocol IN ('', 'aes', 'aes192', 'aes192c', 'aes256', 'aes256c', 'des')),
    priv_enc      BLOB,
    -- RFC 3339, posé par le serveur.
    created_at    TEXT    NOT NULL
);

INSERT INTO snmp_trap_users_new
    (id, name, auth_protocol, auth_enc, priv_protocol, priv_enc, created_at)
SELECT id, name, auth_protocol, auth_enc, priv_protocol, priv_enc, created_at
FROM snmp_trap_users;

DROP TABLE snmp_trap_users;

ALTER TABLE snmp_trap_users_new RENAME TO snmp_trap_users;
