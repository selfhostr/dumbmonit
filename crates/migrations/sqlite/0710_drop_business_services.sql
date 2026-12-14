-- Retrait des services métier : le regroupement d'alertes passe par les
-- dépendances parent/enfant et les règles de corrélation. Les tables partent
-- avec les moniteurs de type `business` qui les portaient.
DROP TABLE IF EXISTS business_history;
DROP TABLE IF EXISTS business_components;
DROP TABLE IF EXISTS business_services;
DELETE FROM targets WHERE kind = 'business';
