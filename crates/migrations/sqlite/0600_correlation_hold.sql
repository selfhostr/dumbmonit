-- Retenue d'un symptôme (`alerting::correlate::holds`) : déclenché sans
-- cause, il attend `hold_secs` secondes avant de notifier, et se tait si la
-- cause arrive entre-temps. 0 : il notifie aussitôt, comme avant.
ALTER TABLE alert_correlations ADD COLUMN hold_secs INTEGER NOT NULL DEFAULT 0
    CHECK (hold_secs BETWEEN 0 AND 600);
