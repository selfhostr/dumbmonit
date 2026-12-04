// --- Database (Settings → Database) ------------------------------------------
// Mirrors `GET /api/settings/database` and the test, switch and restart operations.

export type DatabaseEngine = 'sqlite' | 'postgres';

/** Stable codes of `recommendation.reasons`; an unknown code must still render. */
export type DatabaseAdviceReason =
	| 'database_size'
	| 'monitor_count'
	| 'lock_contention'
	| 'high_availability'
	| (string & {});

export interface DatabaseSettings {
	engine: DatabaseEngine;
	/** True when `DUMBMONIT_DATABASE_URL` chooses the database: no switch from the UI. */
	managed_by_env: boolean;
	/** SQLite file plus its write-ahead log; null on PostgreSQL. */
	sqlite_size_bytes: number | null;
	monitors: number;
	recommendation: {
		suggest_postgres: boolean;
		reasons: DatabaseAdviceReason[];
	};
	pending: {
		to: DatabaseEngine;
		/** `scheduled`: made at the next start. `failed`: the previous database stays in use. */
		state: 'scheduled' | 'failed';
		error: string | null;
		/** UTC without suffix. */
		requested_at: string;
	} | null;
	last_switch: {
		from: DatabaseEngine;
		to: DatabaseEngine;
		/** UTC without suffix. */
		at: string;
		rows: number;
	} | null;
}

/** `POST /api/settings/database/test`. The error never repeats the URL or the password. */
export interface DatabaseProbe {
	ok: boolean;
	server_version: string | null;
	error: string | null;
}

/** `POST /api/settings/database/switch` (answers 202 with `DatabaseSettings`). */
export type DatabaseSwitchRequest =
	| { to: 'postgres'; url: string; password: string }
	| { to: 'sqlite'; password: string };

/** `POST /api/settings/database/restart` answers 202, then the server stops cleanly. */
export interface DatabaseRestartReply {
	restarting: boolean;
}
