-- Page d'accueil au choix : la vue d'ensemble, ou un tableau de bord
-- personnalisé (migration 0400).
--
-- Choix d'un compte : pas de ligne = l'accueil de l'instance ; une ligne sans
-- tableau = la vue d'ensemble, même quand l'instance en propose un autre ; une
-- ligne avec un tableau = ce tableau (le sien ou un tableau partagé). Le
-- tableau supprimé emporte la ligne : le compte retrouve l'accueil de
-- l'instance.
CREATE TABLE dashboard_home_accounts (
    user_id      INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    dashboard_id INTEGER REFERENCES custom_dashboards(id) ON DELETE CASCADE
);

-- Accueil de l'instance, fixé par un administrateur : un tableau partagé. Une
-- seule ligne au plus ; sans ligne, la vue d'ensemble.
CREATE TABLE dashboard_home_instance (
    id           INTEGER PRIMARY KEY CHECK (id = 1),
    dashboard_id INTEGER NOT NULL REFERENCES custom_dashboards(id) ON DELETE CASCADE
);
