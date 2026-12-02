/**
 * Event correlation rules (`/api/alerts/correlations`): when an alert
 * matching the cause and alerts matching the symptoms start less than a few
 * minutes apart on the same device, site or tag value, the cause notifies
 * and the symptoms are suppressed — one incident instead of a burst.
 */
import { request, ApiError } from './client';
import type { ChannelMatcher } from './types';

/** What the cause and its symptoms share. */
export type CorrelationScope = { kind: 'device' } | { kind: 'site' } | { kind: 'tag'; key: string };

export interface CorrelationRule {
	id: number;
	name: string;
	enabled: boolean;
	/** The alerts that explain the incident (rule, device kind, tags). */
	cause: ChannelMatcher;
	/** The alerts it explains. */
	symptom: ChannelMatcher;
	scope: CorrelationScope;
	/** Largest gap between the start of the cause and of a symptom, either way round. */
	window_secs: number;
	/**
	 * How long a symptom that fires before its cause waits before notifying; it stays
	 * silent for good if the cause arrives meanwhile. 0: it notifies at once.
	 */
	hold_secs: number;
}

export type CorrelationPayload = Omit<CorrelationRule, 'id'>;

/** Bounds the server accepts for `window_secs`. */
export const CORRELATION_WINDOW_MIN_SECS = 60;
export const CORRELATION_WINDOW_MAX_SECS = 86_400;
/** Longest hold the server accepts for `hold_secs` (ten minutes). */
export const CORRELATION_HOLD_MAX_SECS = 600;

/** The correlation rules, oldest first (the order the engine applies them). */
export async function listCorrelations(signal?: AbortSignal): Promise<CorrelationRule[]> {
	try {
		const rules = await request<CorrelationRule[]>('/alerts/correlations', { signal, anticipated: true });
		return Array.isArray(rules) ? rules : [];
	} catch (cause) {
		if (cause instanceof ApiError && cause.missing) return [];
		throw cause;
	}
}

export function createCorrelation(payload: CorrelationPayload): Promise<CorrelationRule> {
	return request<CorrelationRule>('/alerts/correlations', { method: 'POST', body: payload });
}

export function updateCorrelation(id: number, payload: CorrelationPayload): Promise<CorrelationRule> {
	return request<CorrelationRule>(`/alerts/correlations/${id}`, { method: 'PUT', body: payload });
}

export function deleteCorrelation(id: number): Promise<void> {
	return request<void>(`/alerts/correlations/${id}`, { method: 'DELETE' });
}
