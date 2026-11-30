-- Jumelle PostgreSQL de `sqlite/0360_session_reauth.sql` : dernière preuve
-- d'identité d'une session (connexion, ou mot de passe ressaisi pour un geste
-- sensible). Même colonne, même type.
ALTER TABLE auth_sessions ADD COLUMN reauth_at TEXT;
