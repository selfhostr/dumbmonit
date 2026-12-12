-- Sessions de l'application mobile (`via = 'mobile'`).
--
-- `device_name` : nom de l'appareil appairé (« Pixel 8 »), pour le reconnaître
-- dans « mes sessions ». Vide pour les autres sessions, qui gardent leur
-- `User-Agent`.
--
-- `credential` : ce que la session accepte comme preuve. `cookie` pour toutes
-- les sessions existantes et celles des navigateurs ; `device_key` pour une
-- application appairée en mode jeton, qui présente `Authorization: Bearer
-- dmd_…`. La clé d'appareil n'est jamais stockée : `token_hash` en garde
-- l'empreinte SHA-256, comme pour un cookie, et sa dernière utilisation est
-- `last_seen_at`. Une session `device_key` ne s'ouvre jamais par cookie, ni
-- l'inverse.
ALTER TABLE auth_sessions ADD COLUMN device_name TEXT;
ALTER TABLE auth_sessions ADD COLUMN credential TEXT NOT NULL DEFAULT 'cookie'
    CHECK (credential IN ('cookie', 'device_key'));

-- Notifications natives de l'application : l'abonnement Web Push que le
-- relais de l'application a enregistré (`platform` = `ios` ou `android`) est
-- lié à la session mobile qui l'a créé, et disparaît avec elle (révocation,
-- expiration, déconnexion). NULL pour un abonnement de navigateur.
ALTER TABLE webpush_subscriptions ADD COLUMN session_id TEXT
    REFERENCES auth_sessions(id) ON DELETE CASCADE;
ALTER TABLE webpush_subscriptions ADD COLUMN platform TEXT
    CHECK (platform IS NULL OR platform IN ('ios', 'android'));

CREATE INDEX idx_webpush_subscriptions_session ON webpush_subscriptions(session_id);
