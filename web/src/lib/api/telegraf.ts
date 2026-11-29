/**
 * Telegraf ingestion management. Mirrors `crates/server/src/api/telegraf.rs`.
 * Administrators only; the ingestion itself (`/api/telegraf/write`) is called
 * by Telegraf, never by the interface.
 */
import { request } from './client';
import type { TelegrafCreatedToken, TelegrafHostMapping, TelegrafHosts, TelegrafToken } from './types';

export function listTelegrafTokens(signal?: AbortSignal): Promise<TelegrafToken[]> {
	return request<TelegrafToken[]>('/telegraf/tokens', { signal });
}

/** The secret comes back this once only. */
export function createTelegrafToken(name: string): Promise<TelegrafCreatedToken> {
	return request<TelegrafCreatedToken>('/telegraf/tokens', { method: 'POST', body: { name } });
}

export function revokeTelegrafToken(id: number): Promise<void> {
	return request<void>(`/telegraf/tokens/${id}`, { method: 'DELETE' });
}

export function getTelegrafHosts(signal?: AbortSignal): Promise<TelegrafHosts> {
	return request<TelegrafHosts>('/telegraf/hosts', { signal });
}

/** Replaces the whole table. */
export function saveTelegrafHosts(hosts: TelegrafHostMapping[]): Promise<TelegrafHosts> {
	return request<TelegrafHosts>('/telegraf/hosts', { method: 'PUT', body: { hosts } });
}
