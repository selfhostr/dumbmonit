-- Jumelle PostgreSQL de `sqlite/0670_merge_web_monitors.sql` : les types
-- `website` et `webchange` deviennent des sondes `http`, leurs options
-- traduites ou retirées, leurs règles livrées et leurs tables supprimées.
-- `targets.tags` est du texte JSON : lu en `jsonb`, réécrit en texte.

UPDATE targets
   SET tags = ((CASE
               WHEN (tags::jsonb -> 'expect_text') IS NOT NULL
                    AND (tags::jsonb -> 'keyword') IS NULL
               THEN tags::jsonb || jsonb_build_object('keyword', tags::jsonb -> 'expect_text')
               ELSE tags::jsonb
           END)
           - ARRAY['expect_text', 'min_text_chars', 'category', 'ignore_query',
                   'change_check_minutes', 'host_spacing_seconds', 'confirm_checks',
                   'text_drop_percent', 'watch_final_url', 'watch_title',
                   'watch_description', 'watch_canonical', 'watch_robots',
                   'watch_open_graph', 'watch_lang', 'watch_h1', 'watch_hreflang',
                   'watch_google_verification'])::text,
       address = CASE
           WHEN EXISTS (SELECT 1 FROM targets AS other
                         WHERE other.kind = 'http' AND other.address = targets.address)
           THEN targets.address || '#website'
           ELSE targets.address
       END,
       kind = 'http'
 WHERE kind = 'website';

UPDATE targets
   SET tags = (((CASE
               WHEN (tags::jsonb -> 'ignore') IS NOT NULL
               THEN tags::jsonb || jsonb_build_object('content_ignore', tags::jsonb -> 'ignore')
               ELSE tags::jsonb
           END)
           || jsonb_build_object('alert_on_change', 'true'))
           - ARRAY['ignore', 'scope', 'max_pages', 'path_prefix', 'exclude_selector',
                   'keep_page_chrome', 'ignore_query', 'check_interval_minutes'])::text,
       address = CASE
           WHEN EXISTS (SELECT 1 FROM targets AS other
                         WHERE other.kind = 'http' AND other.address = targets.address)
           THEN targets.address || '#webchange'
           ELSE targets.address
       END,
       kind = 'http'
 WHERE kind = 'webchange';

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
