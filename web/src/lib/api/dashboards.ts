/**
 * Dashboards: each account's small grids of widgets. Mirrors
 * `crates/api/src/api/dashboards.rs` and `crates/server/src/dashboards/`.
 * Every account writes its own; a shared one is read by the other accounts
 * (the `/dashboards/{id}` link) and changed by its owner or an administrator.
 */
import { request } from './client';

export type WidgetKind = 'chart' | 'stat' | 'group' | 'top' | 'map';

export interface ChartSeries {
	query: string;
	/** Legend of the series; the labels of each returned series when empty. */
	label: string;
}

/** `config` by kind, as the server keeps it. */
export interface WidgetConfigs {
	chart: { series: ChartSeries[]; unit: string };
	stat: { query: string; unit: string; direction: 'above' | 'below'; warn?: number; crit?: number };
	/** Empty folder: every monitor. */
	group: { folder: string };
	top: { query: string; unit: string; limit: number; order: 'desc' | 'asc' };
	map: Record<string, never>;
}

export interface DashboardWidget {
	/** `[A-Za-z0-9_-]{1,40}`, unique in its dashboard. */
	id: string;
	type: WidgetKind;
	title: string;
	/** Column (0 to 11), row, width (1 to 12) and height (1 to 24), in grid cells. */
	x: number;
	y: number;
	w: number;
	h: number;
	config: Record<string, unknown>;
}

export interface Dashboard {
	id: number;
	name: string;
	shared: boolean;
	/** Username of the account it belongs to. */
	owner: string;
	mine: boolean;
	can_edit: boolean;
	range_secs: number;
	widgets: DashboardWidget[];
	created_at: string;
	updated_at: string;
}

export interface DashboardPayload {
	name: string;
	shared: boolean;
	range_secs: number;
	widgets: DashboardWidget[];
}

export function listDashboards(signal?: AbortSignal): Promise<Dashboard[]> {
	return request<Dashboard[]>('/dashboards', { signal });
}

export function getDashboard(id: number, signal?: AbortSignal): Promise<Dashboard> {
	return request<Dashboard>(`/dashboards/${id}`, { signal });
}

/** Creates a dashboard for the signed-in account; an imported file goes through here too. */
export function createDashboard(payload: DashboardPayload): Promise<Dashboard> {
	return request<Dashboard>('/dashboards', { method: 'POST', body: payload });
}

export function updateDashboard(id: number, payload: DashboardPayload): Promise<Dashboard> {
	return request<Dashboard>(`/dashboards/${id}`, { method: 'PUT', body: payload });
}

export function deleteDashboard(id: number): Promise<void> {
	return request<void>(`/dashboards/${id}`, { method: 'DELETE' });
}
