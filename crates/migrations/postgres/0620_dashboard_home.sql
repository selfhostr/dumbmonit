-- Jumelle PostgreSQL de `sqlite/0620_dashboard_home.sql` : page d'accueil de
-- chaque compte et de l'instance. Mêmes colonnes, INTEGER en BIGINT.
CREATE TABLE dashboard_home_accounts (
    user_id      BIGINT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    dashboard_id BIGINT REFERENCES custom_dashboards(id) ON DELETE CASCADE
);

CREATE TABLE dashboard_home_instance (
    id           BIGINT PRIMARY KEY CHECK (id = 1),
    dashboard_id BIGINT NOT NULL REFERENCES custom_dashboards(id) ON DELETE CASCADE
);
