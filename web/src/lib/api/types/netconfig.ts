// --- Network configuration backups (netconfig) ------------------------------

export type ConfigDiffOp = 'equal' | 'insert' | 'delete' | 'skip';

/** One line of a configuration diff; `skip` collapses a run of `count` unchanged lines. */
export interface ConfigDiffLine {
	op: ConfigDiffOp;
	text: string;
	count: number | null;
}

/** One stored configuration version (`GET /targets/{id}/netconfig`), without its text. */
export interface NetconfigVersion {
	id: number;
	fetched_at: string;
	/** Last backup that found this same configuration. */
	last_seen_at: string;
	profile: string;
	size_bytes: number;
	lines: number;
	added: number;
	removed: number;
}

export interface NetconfigHostKey {
	/** Remembered SHA-256 fingerprint (`SHA256:…`); null before the first SSH backup. */
	pinned: string | null;
	pinned_at: string | null;
	/** A different key the device presented and that was refused, waiting for an administrator. */
	changed_to: string | null;
	changed_at: string | null;
}

export type NetconfigErrorKind = 'down' | 'auth' | 'config' | 'host_key';

/** `GET /targets/{id}/netconfig`. */
export interface NetconfigOverview {
	profile: string | null;
	profile_label: string | null;
	transport: 'ssh_shell' | 'ssh_exec' | 'http' | null;
	running: boolean;
	last_attempt_at: string | null;
	last_success_at: string | null;
	last_error: string | null;
	last_error_kind: NetconfigErrorKind | null;
	host_key: NetconfigHostKey;
	/** The viewer may read version contents, secrets masked (operator or admin). */
	can_read: boolean;
	/** The viewer may reveal secrets and download (admin signed in). */
	can_reveal: boolean;
	versions: NetconfigVersion[];
}

/** `GET /targets/{id}/netconfig/versions/{version_id}`. */
export interface NetconfigVersionContent {
	version: NetconfigVersion;
	masked: boolean;
	masked_values: number;
	content: string;
}

/** `GET /targets/{id}/netconfig/diff`. */
export interface NetconfigCompare {
	from: NetconfigVersion | null;
	to: NetconfigVersion;
	masked: boolean;
	added: number;
	removed: number;
	diff: ConfigDiffLine[];
}

// --- Metrics ----------------------------------------------------------------

/** A series in Prometheus format: `[timestamp_seconds, "value"]`. */
export interface MetricSeries {
	metric: Record<string, string>;
	values: [number, string][];
}
