/**
 * SNMPv3 users of the trap receiver (Settings → System). Passwords go to the
 * server and never come back.
 */
import { request } from './client';

export type TrapAuthProtocol = 'sha' | 'sha224' | 'sha256' | 'sha384' | 'sha512';

export interface TrapUser {
	id: number;
	name: string;
	auth_protocol: TrapAuthProtocol;
	/** `aes` (authPriv), or empty: authentication only (authNoPriv). */
	priv_protocol: 'aes' | '';
	created_at: string;
}

export interface TrapUserPayload {
	name: string;
	auth_protocol: TrapAuthProtocol;
	/** Required to create; omitted on update, the stored one is kept. */
	auth_password?: string;
	/** true: authPriv (AES-128). */
	privacy: boolean;
	/** Required to turn encryption on; omitted on update, the stored one is kept. */
	priv_password?: string;
}

export function listTrapUsers(signal?: AbortSignal): Promise<TrapUser[]> {
	return request<TrapUser[]>('/traps/users', { signal });
}

export function createTrapUser(payload: TrapUserPayload): Promise<TrapUser[]> {
	return request<TrapUser[]>('/traps/users', { method: 'POST', body: payload });
}

export function updateTrapUser(id: number, payload: TrapUserPayload): Promise<TrapUser[]> {
	return request<TrapUser[]>(`/traps/users/${id}`, { method: 'PUT', body: payload });
}

export function deleteTrapUser(id: number): Promise<void> {
	return request<void>(`/traps/users/${id}`, { method: 'DELETE' });
}
