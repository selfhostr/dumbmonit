-- Jumelle PostgreSQL de `sqlite/0561_mobile_sessions.sql` : nom de l'appareil
-- et type de preuve (`cookie` ou `device_key`, clé d'appareil `dmd_…` dont
-- seule l'empreinte est gardée dans `token_hash`) des sessions, et lien des
-- abonnements Web Push natifs de l'application vers leur session mobile.
ALTER TABLE auth_sessions ADD COLUMN device_name TEXT;
ALTER TABLE auth_sessions ADD COLUMN credential TEXT NOT NULL DEFAULT 'cookie'
    CHECK (credential IN ('cookie', 'device_key'));

ALTER TABLE webpush_subscriptions ADD COLUMN session_id TEXT
    REFERENCES auth_sessions(id) ON DELETE CASCADE;
ALTER TABLE webpush_subscriptions ADD COLUMN platform TEXT
    CHECK (platform IS NULL OR platform IN ('ios', 'android'));

CREATE INDEX idx_webpush_subscriptions_session ON webpush_subscriptions(session_id);
