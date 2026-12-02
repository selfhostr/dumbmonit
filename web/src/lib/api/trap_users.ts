/**
 * SNMPv3 users of the trap receiver (Settings → System). Passwords go to the
 * server and never come back.
 */
import { request } from './client';

export type TrapAuthProtocol = 'sha' | 'sha224' | 'sha256' | 'sha384' | 'sha512';

/**
 * `aes` is AES-128; `aes192`/`aes256` extend the key the Blumenthal way,
 * `aes192c`/`aes256c` the Reeder (Cisco) way; `des` is legacy DES-CBC.
 */
export type TrapPrivProtocol = 'aes' | 'aes192' | 'aes192c' | 'aes256' | 'aes256c' | 'des';

export interface TrapUser {
	id: number;
	name: string;
	auth_protocol: TrapAuthProtocol;
	/** The privacy protocol (authPriv), or empty: authentication only (authNoPriv). */
	priv_protocol: TrapPrivProtocol | '';
	created_at: string;
}

export interface TrapUserPayload {
	name: string;
	auth_protocol: TrapAuthProtocol;
	/** Required to create; omitted on update, the stored one is kept. */
	auth_password?: string;
	/** true: authPriv. */
	privacy: boolean;
	/** With privacy; `aes` when left out. Changing it alone keeps the stored password. */
	priv_protocol?: TrapPrivProtocol;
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

/** The receiver's SNMP engine, the one SNMPv3 informs are keyed on. */
export interface TrapEngine {
	/** Hexadecimal, lower case. */
	engine_id: string;
	engine_boots: number;
	engine_time: number;
}

export function getTrapEngine(signal?: AbortSignal): Promise<TrapEngine> {
	return request<TrapEngine>('/traps/engine', { signal });
}
