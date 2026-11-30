-- Dernière preuve d'identité d'une session : sa connexion, puis chaque
-- mot de passe ressaisi pour un geste sensible (export de sauvegarde, jeton
-- d'écriture, administrateur, SSO…). Un geste sensible passe sans redemander
-- le mot de passe pendant quelques minutes après cette date. Vide pour les
-- sessions ouvertes avant cette migration : la date d'ouverture en tient lieu.
ALTER TABLE auth_sessions ADD COLUMN reauth_at TEXT;
