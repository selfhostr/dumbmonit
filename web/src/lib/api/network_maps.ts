/**
 * Drawn network maps: several named maps with devices placed by hand and an
 * optional background image. Mirrors `crates/api/src/api/network_maps.rs`.
 * Everyone reads (the wall too); administrators write.
 */
import { request } from './client';
import type {
	NetworkMap,
	NetworkMapDetail,
	NetworkMapDocument,
	NetworkMapImported,
	NetworkMapInput,
	NetworkMapUpdate,
	NetworkMapView
} from './types';

export function listNetworkMaps(signal?: AbortSignal): Promise<NetworkMap[]> {
	return request<NetworkMap[]>('/network-maps', { signal });
}

export function getNetworkMap(id: number, signal?: AbortSignal): Promise<NetworkMapDetail> {
	return request<NetworkMapDetail>(`/network-maps/${id}`, { signal });
}

export function getNetworkMapView(id: number, signal?: AbortSignal): Promise<NetworkMapView> {
	return request<NetworkMapView>(`/network-maps/${id}/view`, { signal });
}

export function createNetworkMap(input: NetworkMapInput): Promise<NetworkMapDetail> {
	return request<NetworkMapDetail>('/network-maps', { method: 'POST', body: input });
}

/** Renames, changes the links drawn, or replaces the placed devices (what a drag saves). */
export function updateNetworkMap(id: number, patch: NetworkMapUpdate): Promise<NetworkMapDetail> {
	return request<NetworkMapDetail>(`/network-maps/${id}`, { method: 'PUT', body: patch });
}

export function deleteNetworkMap(id: number): Promise<void> {
	return request<void>(`/network-maps/${id}`, { method: 'DELETE' });
}

/** Sets the background: a base64 or `data:` URL, and the image's pixel size. PNG, JPEG or WebP, 2 MiB at most. */
export function uploadNetworkMapBackground(id: number, data: string, width: number, height: number): Promise<NetworkMapDetail> {
	return request<NetworkMapDetail>(`/network-maps/${id}/background`, { method: 'PUT', body: { data, width, height } });
}

export function deleteNetworkMapBackground(id: number): Promise<void> {
	return request<void>(`/network-maps/${id}/background`, { method: 'DELETE' });
}

export function exportNetworkMap(id: number): Promise<NetworkMapDocument> {
	return request<NetworkMapDocument>(`/network-maps/${id}/export`);
}

export function importNetworkMap(document: NetworkMapDocument): Promise<NetworkMapImported> {
	return request<NetworkMapImported>('/network-maps/import', { method: 'POST', body: document });
}

/** Image URL of the background; `version` (the map's `background_version`) busts the browser cache after a change. */
export function networkMapBackgroundUrl(id: number, version: string | null = null): string {
	return `/api/network-maps/${id}/background${version ? `?v=${encodeURIComponent(version)}` : ''}`;
}
