/**
 * Types of the DumbMonit server API contract, split by area under `./types/`.
 * Every area is re-exported here so existing imports keep working.
 */
export * from './types/targets.js';
export * from './types/webchange-netconfig.js';
export * from './types/browser.js';
export * from './types/alerts.js';
export * from './types/collectors.js';
export * from './types/auth.js';
export * from './types/security-https.js';
export * from './types/notify.js';
export * from './types/agents.js';
export * from './types/status-pages.js';
export * from './types/pbs.js';
export * from './types/maps.js';
export * from './types/proxmox.js';
export * from './types/synology.js';
export * from './types/pdm-pmg.js';
export * from './types/settings.js';
export * from './types/database.js';
export * from './types/opnsense-truenas.js';
export * from './types/redfish-observability.js';
export * from './types/directory-security.js';
export * from './types/updates-websites.js';
export * from './types/discovery.js';
export * from './types/logs-cves.js';
export * from './types/teams-clients.js';
export * from './types/oncall.js';
export * from './types/storage-metrics.js';
export * from './types/remediation-deadlines.js';
export * from './types/overview.js';
export * from './types/flows.js';
export * from './types/telegraf.js';

/** Settings → Database (administrators). Mirrors `crates/api/src/api/database.rs`. */
export type DatabaseEngine = 'sqlite' | 'postgres';

export interface DatabaseStatus {
	engine: DatabaseEngine;
	/** The engine is fixed by `DUMBMONIT_DATABASE_URL`: no switch from the UI. */
	managed_by_env: boolean;
	sqlite_size_bytes: number | null;
	monitors: number;
	recommendation: {
		suggest_postgres: boolean;
		/** Codes: `sqlite_size`, `monitors`, `lock_contention`, `ha`; unknown ones may come. */
		reasons: string[];
	};
	pending: {
		to: DatabaseEngine;
		state: 'scheduled' | 'failed';
		error: string | null;
		requested_at: string;
	} | null;
	last_switch: { from: string; to: string; at: string; rows: number } | null;
}

export interface DatabaseTestResult {
	ok: boolean;
	server_version: string | null;
	error: string | null;
}

export type DatabaseSwitchRequest =
	| { to: 'postgres'; url: string; password: string }
	| { to: 'sqlite'; password: string };
