/**
 * Telegraf ingestion: tokens and host mappings. Mirrors
 * `crates/server/src/telegraf/` (`IngestToken`, `HostMapping`, `Unmatched`)
 * and `crates/server/src/api/telegraf.rs` (`CreatedToken`, `HostsView`).
 */

/** An ingestion token as listed: never its secret nor its hash. */
export interface TelegrafToken {
	id: number;
	name: string;
	/** First characters, `dmi_1a2b3c4d`. */
	prefix: string;
	created_by: string;
	created_at: string;
	last_used_at: string | null;
	last_used_ip: string | null;
}

/** Answer to a creation: the only time the secret is visible. */
export interface TelegrafCreatedToken extends TelegrafToken {
	secret: string;
}

/** A Telegraf `host` tag and the device that receives its series. */
export interface TelegrafHostMapping {
	host: string;
	target_id: number;
}

/** A host whose lines were refused for want of a device, since the server started. */
export interface TelegrafUnmatched {
	host: string;
	last_seen_ms: number;
	lines: number;
}

export interface TelegrafHosts {
	hosts: TelegrafHostMapping[];
	unmatched: TelegrafUnmatched[];
}
