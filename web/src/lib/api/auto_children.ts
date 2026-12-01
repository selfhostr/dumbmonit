/**
 * Automatic child monitors: a hypervisor or cluster creates monitors for its
 * nodes and guests, under the right parent. Mirrors
 * `crates/api/src/api/auto_children/`.
 */
import { request } from './client';
import type { AutoChildrenReport, AutoChildrenRules, AutoChildrenSettings, TargetId } from './types';

export function getAutoChildren(id: TargetId, signal?: AbortSignal): Promise<AutoChildrenSettings> {
	return request<AutoChildrenSettings>(`/targets/${id}/auto-children`, { signal });
}

/** Turns the sync on or off and saves the rules; creates nothing by itself. */
export function saveAutoChildren(id: TargetId, enabled: boolean, rules: AutoChildrenRules): Promise<AutoChildrenSettings> {
	return request<AutoChildrenSettings>(`/targets/${id}/auto-children`, { method: 'PUT', body: { enabled, rules } });
}

/** What a sync would do with these rules (the saved ones when omitted). Writes nothing. */
export function previewAutoChildren(id: TargetId, rules?: AutoChildrenRules, signal?: AbortSignal): Promise<AutoChildrenReport> {
	return request<AutoChildrenReport>(`/targets/${id}/auto-children/preview`, {
		method: 'POST',
		body: rules ? { rules } : {},
		signal
	});
}

export function syncAutoChildren(id: TargetId): Promise<AutoChildrenReport> {
	return request<AutoChildrenReport>(`/targets/${id}/auto-children/sync`, { method: 'POST', body: {} });
}
