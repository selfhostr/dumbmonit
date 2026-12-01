-- Utilisateurs SNMPv3 (USM) acceptés par le récepteur de traps (`logs/usm.rs`,
-- `logs/trap_users.rs`). Les mots de passe sont chiffrés par la clé
-- d'instance et jamais renvoyés par l'API ; le serveur n'en garde en mémoire
-- que les clés tirées (RFC 3414). Sans mot de passe de chiffrement, seul
-- authNoPriv est accepté pour cet utilisateur ; avec, authNoPriv et authPriv
-- (AES-128).
CREATE TABLE snmp_trap_users (
    id            INTEGER PRIMARY KEY,
    name          TEXT    NOT NULL UNIQUE,
    auth_protocol TEXT    NOT NULL
        CHECK (auth_protocol IN ('sha', 'sha224', 'sha256', 'sha384', 'sha512')),
    auth_enc      BLOB    NOT NULL,
    priv_protocol TEXT    NOT NULL DEFAULT '' CHECK (priv_protocol IN ('', 'aes')),
    priv_enc      BLOB,
    -- RFC 3339, posé par le serveur.
    created_at    TEXT    NOT NULL
);
