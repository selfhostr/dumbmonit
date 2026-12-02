/**
 * Dashboards: each account's small grids of widgets. Mirrors
 * `crates/api/src/api/dashboards.rs` and `crates/server/src/dashboards/`.
 * Every account writes its own; a shared one is read by the other accounts
 * (the `/dashboards/{id}` link) and changed by its owner or an administrator.
 */
import { request } from './client';

/** The panels of the Overview, placed as they are, without settings. */
export type OverviewKind = 'status_line' | 'figures' | 'problems' | 'upcoming' | 'sites' | 'services' | 'events';

export type WidgetKind = 'chart' | 'stat' | 'group' | 'top' | 'map' | OverviewKind;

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
	status_line: Record<string, never>;
	figures: Record<string, never>;
	problems: Record<string, never>;
	upcoming: Record<string, never>;
	sites: Record<string, never>;
	services: Record<string, never>;
	events: Record<string, never>;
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

/** The account's choice of home page: the instance's, the Overview, or one dashboard. */
export type HomeChoice = 'inherit' | 'overview' | 'dashboard';

/** `GET /dashboards/home`: what `/` shows for this account, and why. */
export interface DashboardHome {
	/** The dashboard shown instead of the Overview; `null` is the Overview. */
	dashboard: Dashboard | null;
	source: 'account' | 'instance' | 'default';
	choice: HomeChoice;
	choice_dashboard_id: number | null;
	/** The instance's home page, when this account can see it. */
	instance_dashboard_id: number | null;
	instance_dashboard_name: string | null;
}

export function getDashboardHome(signal?: AbortSignal): Promise<DashboardHome> {
	return request<DashboardHome>('/dashboards/home', { signal });
}

/** The signed-in account's home page. */
export function setDashboardHome(choice: HomeChoice, dashboardId: number | null = null): Promise<DashboardHome> {
	return request<DashboardHome>('/dashboards/home', { method: 'PUT', body: { choice, dashboard_id: dashboardId } });
}

/** Administrators: the home page of every account that has not chosen one (a shared dashboard, or `null`). */
export function setInstanceHome(dashboardId: number | null): Promise<DashboardHome> {
	return request<DashboardHome>('/dashboards/home/instance', { method: 'PUT', body: { dashboard_id: dashboardId } });
}
