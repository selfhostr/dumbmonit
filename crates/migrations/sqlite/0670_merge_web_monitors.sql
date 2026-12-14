-- Les types `website` (santé et référencement d'un site) et `webchange`
-- (changements du contenu d'un site) sont fondus dans la sonde `http`.
--
-- Chaque cible garde son nom, son intervalle, son dossier, son parent et ses
-- étiquettes ; seules les options propres à l'ancien type sont retirées ou
-- traduites :
--   website   : `expect_text` devient `keyword` (texte attendu dans la page) ;
--               `max_redirects`, `user_agent`, `allow_private_targets` restent.
--   webchange : `alert_on_change` est posé, `content_selector` reste, `ignore`
--               devient `content_ignore` ; `user_agent`, `insecure_tls`,
--               `allow_private_targets` restent. Le parcours d'un site entier
--               (`scope = site`) n'existe plus : seule l'adresse est suivie.
--
-- Une adresse déjà surveillée par une sonde `http` prend un fragment
-- (`#website`, `#webchange`) : la paire (type, adresse) reste unique, et le
-- fragment n'est jamais envoyé au serveur.

UPDATE targets SET tags = '{}'
 WHERE kind IN ('website', 'webchange') AND NOT json_valid(tags);

UPDATE targets
   SET tags = json_remove(
           CASE
               WHEN json_extract(tags, '$.expect_text') IS NOT NULL
                    AND json_extract(tags, '$.keyword') IS NULL
               THEN json_set(tags, '$.keyword', json_extract(tags, '$.expect_text'))
               ELSE tags
           END,
           '$.expect_text', '$.min_text_chars', '$.category', '$.ignore_query',
           '$.change_check_minutes', '$.host_spacing_seconds', '$.confirm_checks',
           '$.text_drop_percent', '$.watch_final_url', '$.watch_title',
           '$.watch_description', '$.watch_canonical', '$.watch_robots',
           '$.watch_open_graph', '$.watch_lang', '$.watch_h1', '$.watch_hreflang',
           '$.watch_google_verification'),
       address = CASE
           WHEN EXISTS (SELECT 1 FROM targets AS other
                         WHERE other.kind = 'http' AND other.address = targets.address)
           THEN address || '#website'
           ELSE address
       END,
       kind = 'http'
 WHERE kind = 'website';

UPDATE targets
   SET tags = json_remove(
           json_set(
               CASE
                   WHEN json_extract(tags, '$.ignore') IS NOT NULL
                   THEN json_set(tags, '$.content_ignore', json_extract(tags, '$.ignore'))
                   ELSE tags
               END,
               '$.alert_on_change', 'true'),
           '$.ignore', '$.scope', '$.max_pages', '$.path_prefix', '$.exclude_selector',
           '$.keep_page_chrome', '$.ignore_query', '$.check_interval_minutes'),
       address = CASE
           WHEN EXISTS (SELECT 1 FROM targets AS other
                         WHERE other.kind = 'http' AND other.address = targets.address)
           THEN address || '#webchange'
           ELSE address
       END,
       kind = 'http'
 WHERE kind = 'webchange';

-- Règles livrées des deux anciens types. Leurs états d'alerte orphelins sont
-- purgés au cycle suivant ; les surcharges par équipement n'ont pas de clé
-- étrangère vers la règle.
DELETE FROM rule_overrides
 WHERE rule_uid IN (
     'webchange_detected', 'website_down', 'website_blank',
     'website_expected_text_missing', 'website_noindex', 'website_robots_blocks_all',
     'website_canonical_changed', 'website_final_url_changed', 'website_metadata_changed',
     'website_text_dropped', 'website_google_verification_changed',
     'website_seo_markup_changed', 'website_slow');
DELETE FROM alert_rules
 WHERE builtin = 1 AND uid IN (
     'webchange_detected', 'website_down', 'website_blank',
     'website_expected_text_missing', 'website_noindex', 'website_robots_blocks_all',
     'website_canonical_changed', 'website_final_url_changed', 'website_metadata_changed',
     'website_text_dropped', 'website_google_verification_changed',
     'website_seo_markup_changed', 'website_slow');

DROP TABLE webchange_changes;
DROP TABLE webchange_snapshots;
DROP TABLE webchange_pages;
DROP TABLE webchange_state;
DROP TABLE website_changes;
DROP TABLE website_state;
