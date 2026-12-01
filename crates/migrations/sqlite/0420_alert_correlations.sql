-- Corrélation d'événements : « si une alerte correspondant à la cause et des
-- alertes correspondant aux symptômes commencent à moins de `window_secs`
-- d'écart sur le même équipement, le même site ou la même valeur d'étiquette,
-- c'est un seul incident ». La cause notifie, les symptômes sont supprimés.
--
-- `cause` et `symptom` sont du JSON au format du filtre d'un canal
-- (`alerting::matcher::ChannelMatcher`). `scope` : `device`, `site` ou `tag`
-- (alors nommée par `scope_tag`). Les règles s'appliquent par `id` croissant.
CREATE TABLE alert_correlations (
    id          INTEGER PRIMARY KEY,
    name        TEXT    NOT NULL UNIQUE,
    enabled     INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0, 1)),
    cause       TEXT    NOT NULL,
    symptom     TEXT    NOT NULL,
    scope       TEXT    NOT NULL CHECK (scope IN ('device', 'site', 'tag')),
    scope_tag   TEXT    NOT NULL DEFAULT '',
    window_secs INTEGER NOT NULL CHECK (window_secs BETWEEN 60 AND 86400),
    created_at  TEXT    NOT NULL,
    updated_at  TEXT    NOT NULL
);

-- Symptôme d'un incident corrélé : l'empreinte de sa cause et la règle qui a
-- fait le lien. Recalculés à chaque cycle, comme `suppressed_by`.
ALTER TABLE alert_state ADD COLUMN correlated_to TEXT;
ALTER TABLE alert_state ADD COLUMN correlation_id INTEGER;
