-- Jumelle PostgreSQL de `sqlite/0700_agent_enrolment_key.sql` : empreinte de la
-- clé publique liée à la demande d'enrôlement.
ALTER TABLE agent_enrolment_requests ADD COLUMN key_fingerprint TEXT;
