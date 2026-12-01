/**
 * Relay agents: agents installed on another network that run probes for the
 * server. Mirrors `crates/api/src/api/relay.rs` (UI side only; the agent
 * side of the channel is not called from the browser).
 */
import { ApiError, request } from './client';
import type { RelayAgent, RelayGroup, RelayGroupPayload } from './types';

/** Every agent device, relays first, with what each one relays. */
export function listRelays(signal?: AbortSignal): Promise<RelayAgent[]> {
	return request<RelayAgent[]>('/relays', { signal });
}

/**
 * Device kinds a relay agent can probe. `null` on an older server without the
 * route: the caller then offers the relay everywhere, as before.
 */
export async function listRelayKinds(signal?: AbortSignal): Promise<string[] | null> {
	try {
		return await request<string[]>('/relays/kinds', { signal, anticipated: true });
	} catch (cause) {
		if (cause instanceof ApiError && cause.missing) return null;
		throw cause;
	}
}

/**
 * Relay groups (`GET /api/relay-groups`). `[]` on an older server without the
 * route: the form then offers single relays only.
 */
export async function listRelayGroups(signal?: AbortSignal): Promise<RelayGroup[]> {
	try {
		return await request<RelayGroup[]>('/relay-groups', { signal, anticipated: true });
	} catch (cause) {
		if (cause instanceof ApiError && cause.missing) return [];
		throw cause;
	}
}

export function createRelayGroup(payload: RelayGroupPayload): Promise<RelayGroup> {
	return request<RelayGroup>('/relay-groups', { method: 'POST', body: payload });
}

export function updateRelayGroup(id: number, payload: RelayGroupPayload): Promise<RelayGroup> {
	return request<RelayGroup>(`/relay-groups/${id}`, { method: 'PUT', body: payload });
}

export function deleteRelayGroup(id: number): Promise<void> {
	return request<void>(`/relay-groups/${id}`, { method: 'DELETE' });
}

/** Kinds that never go through a relay, whatever the server says: pushed, or checked on the server. */
const NEVER_RELAYED = new Set(['agent', 'agent_service', 'agent_script', 'push', 'website', 'webchange']);

/**
 * True when a monitor of this kind can be probed through a relay agent. Integration packs
 * (`pack.*`) too: the server sends the pack with each probe.
 */
export function relayable(kind: string, kinds: string[] | null): boolean {
	if (NEVER_RELAYED.has(kind)) return false;
	if (kind.startsWith('pack.')) return true;
	return kinds === null || kinds.includes(kind);
}
