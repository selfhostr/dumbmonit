/**
 * Settings → Database (administrators): status, connection test, switch of
 * engine at the next restart. Mirrors `crates/api/src/api/database.rs`.
 */
import { ApiError, request } from './client';
import type { DatabaseStatus, DatabaseSwitchRequest, DatabaseTestResult } from './types';

export function getDatabaseStatus(signal?: AbortSignal): Promise<DatabaseStatus> {
	return request<DatabaseStatus>('/settings/database', { signal });
}

export function testDatabase(url: string): Promise<DatabaseTestResult> {
	return request<DatabaseTestResult>('/settings/database/test', { method: 'POST', body: { url } });
}

/** Schedules the move (202): it runs at the next start. */
export function scheduleDatabaseSwitch(body: DatabaseSwitchRequest): Promise<DatabaseStatus> {
	return request<DatabaseStatus>('/settings/database/switch', { method: 'POST', body });
}

/** Cancels a scheduled move, or clears a failed one. */
export function cancelDatabaseSwitch(): Promise<void> {
	return request<void>('/settings/database/switch', { method: 'DELETE' });
}

/** Restarts the server (202); the connection then drops, see `waitForServer`. */
export function restartServer(password: string): Promise<void> {
	return request<void>('/settings/database/restart', { method: 'POST', body: { password } });
}

/** Polls `/api/health` until the server answers again after the restart (or `timeoutMs`). */
export async function waitForServer(timeoutMs = 120_000): Promise<boolean> {
	const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));
	const end = Date.now() + timeoutMs;
	await sleep(3000);
	while (Date.now() < end) {
		try {
			await request<unknown>('/health', { allowUnauthorized: true });
			return true;
		} catch (cause) {
			// A health answer that is not JSON still proves the server is back.
			if (cause instanceof ApiError && cause.status === 200) return true;
			await sleep(1500);
		}
	}
	return false;
}
