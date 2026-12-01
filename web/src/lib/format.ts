/** Shared presentation helpers: dates, durations, states. */
import type { Target } from '#lib/api/index.js';
import { m } from '#lib/paraglide/messages.js';
import { getLocale } from '#lib/paraglide/runtime.js';
import { ageParts } from '#lib/components/devices/age.js';
import { displayPrefs } from '#lib/stores/prefs.svelte.js';

/**
 * Converts a server timestamp into a `Date`.
 *
 * The server returns "2026-08-31 20:15:00", without a timezone. That value is
 * in UTC: we explicitly add the `Z` suffix, otherwise the browser would read it
 * as local time and shift every display.
 */
export function parseServerDate(value: string | null | undefined): Date | null {
	if (!value) return null;
	const normalised = /[zZ]|[+-]\d{2}:?\d{2}$/.test(value)
		? value.replace(' ', 'T')
		: `${value.replace(' ', 'T')}Z`;
	const date = new Date(normalised);
	return Number.isNaN(date.getTime()) ? null : date;
}

const dateTimeFormats = new Map<string, Intl.DateTimeFormat>();

/** Formatter of the active UI locale, built once per locale. */
function dateTimeFormat(): Intl.DateTimeFormat {
	const locale = getLocale();
	// The 12/24 h choice of Settings › Appearance; `undefined` follows the locale.
	const hour12 = displayPrefs.hour12;
	const key = `${locale}|${hour12}`;
	let format = dateTimeFormats.get(key);
	if (!format) {
		format = new Intl.DateTimeFormat(locale, { dateStyle: 'medium', timeStyle: 'short', hour12 });
		dateTimeFormats.set(key, format);
	}
	return format;
}

/** Absolute date, in the browser's timezone. */
export function formatDateTime(value: string | Date | null | undefined): string {
	const date = value instanceof Date ? value : parseServerDate(value);
	return date ? dateTimeFormat().format(date) : m.misc_never();
}

/** Relative duration: "3 min ago". */
export function formatRelative(value: string | Date | null | undefined): string {
	const date = value instanceof Date ? value : parseServerDate(value);
	if (!date) return m.misc_never();

	const seconds = Math.round((Date.now() - date.getTime()) / 1000);
	if (seconds < 10) return m.misc_just_now();
	if (seconds < 60) return m.misc_ago({ span: m.misc_dur_s({ n: seconds }) });

	const minutes = Math.round(seconds / 60);
	if (minutes < 60) return m.misc_ago({ span: m.misc_dur_min({ n: minutes }) });

	const hours = Math.round(minutes / 60);
	if (hours < 24) return m.misc_ago({ span: m.misc_dur_h({ n: hours }) });

	const days = Math.round(hours / 24);
	if (days < 31) return m.misc_ago({ span: m.misc_dur_d({ n: days }) });

	return formatDateTime(date);
}

/** Compact age for dense lists: "12s", "2min", "3h", "5d"; "–" when never seen. The full date is the title's job. */
export function formatAge(value: string | Date | null | undefined): string {
	const date = value instanceof Date ? value : parseServerDate(value);
	if (!date) return '–';
	const { n, unit } = ageParts((Date.now() - date.getTime()) / 1000);
	return { s: m.misc_dur_s, min: m.misc_dur_min, h: m.misc_dur_h, d: m.misc_dur_d }[unit]({ n });
}

/** Readable duration from a number of seconds: "1 min", "2 h", "45 d". */
export function formatDuration(seconds: number): string {
	if (seconds < 60) return m.misc_dur_s({ n: Math.round(seconds * 100) / 100 });
	if (seconds < 3600) {
		const minutes = Math.round(seconds / 60);
		return m.misc_dur_min({ n: minutes });
	}
	if (seconds < 2 * 86400) {
		const hours = Math.round((seconds / 3600) * 10) / 10;
		return m.misc_dur_h({ n: hours });
	}
	const days = Math.round((seconds / 86400) * 10) / 10;
	return m.misc_dur_d({ n: days });
}

/**
 * Synthetic state of a target, as displayed everywhere in the interface.
 *
 * `online`, `offline` and `pending` describe a *device* (can the collector
 * reach it?). `down` and `unknown` describe a *service* watched by an uptime
 * probe: the probe runs, but the service does not answer — or has not been
 * measured yet.
 */
export type TargetState =
	| 'online'
	| 'offline'
	| 'misconfigured'
	| 'pending'
	| 'disabled'
	| 'down'
	| 'unknown';

// --- Services (uptime probes) -----------------------------------------------

/**
 * Target kinds that watch a *service* rather than a device.
 *
 * This is the only knowledge of `kind` values coded into the interface: it
 * decides which page is shown (availability, response time) and where the
 * state comes from (`dumbmonit_probe_success` rather than the last probe).
 */
export const UPTIME_KINDS = [
	'http',
	'http_steps',
	'browser',
	'tcp',
	'dns',
	'ping',
	'tls',
	'ntp',
	'smtp',
	'postgres',
	'mysql',
	'mqtt',
	'websocket',
	'udp',
	'ssh',
	'imap',
	'pop3',
	'snmp_oid',
	'radius',
	'grpc',
	'provider',
	'gameserver'
] as const;

/** Uptime kinds that can be probed from several locations (mirrors the server). */
export const MULTISITE_KINDS = ['http', 'tcp', 'dns', 'ping', 'tls', 'smtp', 'postgres', 'mysql', 'mqtt', 'websocket', 'ntp'] as const;

export function isMultisiteKind(kind: string): boolean {
	return (MULTISITE_KINDS as readonly string[]).includes(kind);
}

export function isUptimeKind(kind: string): boolean {
	return (UPTIME_KINDS as readonly string[]).includes(kind);
}

/**
 * The heartbeat kind: a job calls in, nothing is polled. It writes
 * `dumbmonit_probe_success` like a service probe, so its state is read from
 * there too — but it keeps the generic device page, not the availability one.
 */
export const PUSH_KIND = 'push';

/** Kinds whose state comes from `dumbmonit_probe_success` rather than the last probe. */
export function hasProbeState(kind: string): boolean {
	return isUptimeKind(kind) || kind === PUSH_KIND;
}

/** Last known result of an uptime probe, as read from VictoriaMetrics. */
export interface ProbeStatus {
	/** True if the service answered correctly at the last measurement. */
	up: boolean;
	/** Reason of the last failure (`timeout`, `status`...), `null` if the service is up. */
	reason: string | null;
}

/**
 * State to display for a target, probes included.
 *
 * For a service, `last_error` says nothing about its health — it is only set
 * for a configuration error — and `dumbmonit_up` only means the probe ran. The
 * truth lives in `dumbmonit_probe_success`, supplied here by the caller who
 * read it in one batched query. Devices keep the classic deduction.
 */
export function displayState(target: Target, probe: ProbeStatus | undefined): TargetState {
	if (!hasProbeState(target.kind)) return targetState(target);
	if (!target.enabled) return 'disabled';
	if (target.last_error) return errorState(target);
	// A heartbeat without a verdict has not been called yet: it waits, it is not unknown.
	if (!probe) return target.kind === PUSH_KIND ? 'pending' : 'unknown';
	return probe.up ? 'online' : 'down';
}

/** Labels of the failure reasons emitted by probes (`reason`). */
const FAILURE_REASON_LABEL: Record<string, () => string> = {
	dns: () => m.misc_reason_dns(),
	connect: () => m.misc_reason_connect(),
	timeout: () => m.misc_reason_timeout(),
	tls: () => m.misc_reason_tls(),
	cert_expired: () => m.misc_reason_cert_expired(),
	status: () => m.misc_reason_status(),
	keyword: () => m.misc_reason_keyword(),
	json: () => m.misc_reason_json(),
	body: () => m.misc_reason_body(),
	packet_loss: () => m.misc_reason_packet_loss(),
	record: () => m.misc_reason_record(),
	auth: () => m.misc_reason_auth(),
	protocol: () => m.misc_reason_protocol(),
	query: () => m.misc_reason_query(),
	payload: () => m.misc_reason_payload(),
	host_key: () => m.misc_reason_host_key(),
	threshold: () => m.misc_reason_threshold(),
	not_found: () => m.misc_reason_not_found(),
	bad_secret: () => m.misc_reason_bad_secret(),
	unhealthy: () => m.misc_reason_unhealthy(),
	extract: () => m.misc_reason_extract(),
	missed: () => m.misc_reason_missed(),
	reported_down: () => m.misc_reason_reported_down()
};

/** Readable failure reason. An unknown reason is shown as is rather than hidden. */
export function formatFailureReason(reason: string | null | undefined): string {
	if (!reason) return m.misc_reason_unknown();
	return FAILURE_REASON_LABEL[reason]?.() ?? reason;
}

/** Two digits, zero-padded: 5 becomes "05". */
export const pad2 = (n: number): string => String(n).padStart(2, '0');

/** "1.2 GiB": binary units, one decimal under 100, an em dash when unknown. */
export function formatBinaryBytes(bytes: number | null | undefined): string {
	if (bytes === null || bytes === undefined || !Number.isFinite(bytes)) return '—';
	const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'];
	let value = bytes;
	let index = 0;
	while (value >= 1024 && index < units.length - 1) {
		value /= 1024;
		index += 1;
	}
	const digits = index === 0 || value >= 100 ? 0 : 1;
	return `${value.toFixed(digits)} ${units[index]}`;
}

/** A plain count, grouped: "1 204"; an em dash when unknown. */
export function formatGroupedCount(value: number | null | undefined): string {
	if (value === null || value === undefined || !Number.isFinite(value)) return '—';
	return Math.round(value).toLocaleString('en-US').replace(/,/g, ' ');
}

/** Availability percentage: two decimals below 100, integer otherwise. */
export function formatPercent(value: number | null | undefined): string {
	if (value === null || value === undefined || !Number.isFinite(value)) return '—';
	const clamped = Math.min(100, Math.max(0, value));
	return clamped >= 100 ? '100%' : `${clamped.toFixed(2)}%`;
}

/** Short duration, in milliseconds below one second: "120 ms", "1.4 s". */
export function formatLatency(seconds: number | null | undefined): string {
	if (seconds === null || seconds === undefined || !Number.isFinite(seconds)) return '—';
	if (seconds < 1) return `${Math.round(seconds * 1000)} ms`;
	return `${(Math.round(seconds * 10) / 10).toString()} s`;
}

/**
 * Deduces a device's state from its last probe.
 *
 * A target is considered offline if its last probe failed, or if it is older
 * than three periods: the collector has then missed several cycles, which does
 * not happen when everything is fine.
 */
export function targetState(target: Target): TargetState {
	if (!target.enabled) return 'disabled';
	if (target.last_error) return errorState(target);
	const last = parseServerDate(target.last_probe_at);
	if (!last) return 'pending';

	const toleranceMs = Math.max(target.interval_secs * 3, 90) * 1000;
	return Date.now() - last.getTime() > toleranceMs ? 'offline' : 'online';
}

/**
 * A failed probe is either the device's fault or ours. A configuration error
 * (bad credentials, bad address, bad option) is shown as such: nobody should
 * go check the cables for a typo.
 */
function errorState(target: Target): TargetState {
	return target.error_kind === 'config' ? 'misconfigured' : 'offline';
}

// Getters: the words follow the active language at read time.
export const STATE_LABEL: Record<TargetState, string> = {
	get online() {
		return m.misc_state_online();
	},
	get offline() {
		return m.misc_state_offline();
	},
	get misconfigured() {
		return m.misc_state_misconfigured();
	},
	get pending() {
		return m.misc_state_pending();
	},
	get disabled() {
		return m.misc_state_disabled();
	},
	get down() {
		return m.misc_state_down();
	},
	get unknown() {
		return m.misc_state_unknown();
	}
};

/** Design-system tone of each state, used by dots and badges alike. */
export const STATE_TONE: Record<TargetState, 'signal' | 'warning' | 'advisory' | 'ghost'> = {
	online: 'signal',
	offline: 'warning',
	down: 'warning',
	misconfigured: 'advisory',
	pending: 'advisory',
	disabled: 'ghost',
	unknown: 'ghost'
};

/** Isolates the raw metric name, without its labels. */
export function metricName(series: string): string {
	return series.split('{')[0];
}
