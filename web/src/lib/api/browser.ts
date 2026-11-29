/**
 * Browser scenarios: play a scenario now, try one from the form, read the
 * latest run and its screenshot. Mirrors `crates/server/src/api/browser.rs`.
 */
import { request } from './client';
import { withBase } from '#lib/paths.js';
import type { BrowserLastRun, BrowserRun, BrowserTestRequest } from './types/browser.js';
import type { TargetId } from './types/targets.js';

/** Plays the saved scenario of a monitor and stores the run as the latest one. */
export function runBrowser(id: TargetId, signal?: AbortSignal): Promise<BrowserRun> {
	return request<BrowserRun>(`/targets/${id}/browser/run`, { method: 'POST', signal });
}

/** Plays an unsaved scenario; nothing is stored. */
export function testBrowser(payload: BrowserTestRequest, signal?: AbortSignal): Promise<BrowserRun> {
	return request<BrowserRun>('/browser/test', { method: 'POST', body: payload, signal });
}

/** The latest stored run, `null` before the first one. */
export function browserLast(id: TargetId, signal?: AbortSignal): Promise<BrowserLastRun | null> {
	return request<BrowserLastRun | null>(`/targets/${id}/browser/last`, { signal });
}

/** Address of the screenshot of the latest failure; `stamp` busts the cache after a new one. */
export function browserScreenshotUrl(id: TargetId, stamp?: string | null): string {
	return withBase(`/api/targets/${id}/browser/screenshot${stamp ? `?t=${encodeURIComponent(stamp)}` : ''}`);
}
