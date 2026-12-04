/**
 * Inventory: the hardware and software sheet of each device and the history of
 * what changed. Mirrors `crates/api/src/api/inventory.rs`. Reads come from the
 * database; the only write is the administrators' "read now".
 */
import { request } from './client';
import type {
	InventoryChangeFilters,
	InventoryChangeList,
	InventoryFilters,
	InventoryList,
	TargetId
} from './types';

export function listInventory(filters: InventoryFilters = {}, signal?: AbortSignal): Promise<InventoryList> {
	return request<InventoryList>('/inventory', { query: { ...filters }, signal });
}

export function getTargetInventory(
	id: TargetId,
	filters: Omit<InventoryFilters, 'target'> = {},
	signal?: AbortSignal
): Promise<InventoryList> {
	return request<InventoryList>(`/targets/${id}/inventory`, { query: { ...filters }, signal });
}

export function listInventoryChanges(
	filters: InventoryChangeFilters = {},
	signal?: AbortSignal
): Promise<InventoryChangeList> {
	return request<InventoryChangeList>('/inventory/changes', { query: { ...filters }, signal });
}

export function getTargetInventoryChanges(
	id: TargetId,
	filters: Omit<InventoryChangeFilters, 'target'> = {},
	signal?: AbortSignal
): Promise<InventoryChangeList> {
	return request<InventoryChangeList>(`/targets/${id}/inventory/changes`, { query: { ...filters }, signal });
}

/** Download URL of the filtered inventory: a link, not a fetch (the session cookie goes along). */
export function inventoryExportUrl(filters: Pick<InventoryFilters, 'target' | 'category' | 'q'> = {}): string {
	const params = new URLSearchParams();
	if (filters.target !== undefined) params.set('target', String(filters.target));
	if (filters.category) params.set('category', filters.category);
	if (filters.q) params.set('q', filters.q);
	const query = params.toString();
	return `/api/inventory/export.csv${query ? `?${query}` : ''}`;
}

/** Ask the collectors for their sheet now, without waiting for the daily pass (administrators). */
export function refreshInventory(): Promise<{ started: boolean }> {
	return request<{ started: boolean }>('/inventory/refresh', { method: 'POST' });
}
