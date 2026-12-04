/**
 * Names and icons of the widget kinds, and of the time ranges, shared by the
 * dashboard page, the home page and the Dashboards list. The Overview's
 * panels are named as on the Overview.
 */
import {
	Activity,
	Building2,
	CalendarClock,
	CloudSun,
	Gauge,
	Globe,
	History,
	LayoutGrid,
	ListOrdered,
	Map as MapIcon,
	Server,
	TriangleAlert
} from 'lucide-svelte';
import { m } from '#lib/paraglide/messages.js';
import type { DashboardWidget, WidgetKind } from '#lib/api/dashboards.js';

export const KIND_LABEL: Record<WidgetKind, () => string> = {
	chart: () => m.dashboards_kind_chart(),
	stat: () => m.dashboards_kind_stat(),
	group: () => m.dashboards_kind_group(),
	top: () => m.dashboards_kind_top(),
	map: () => m.dashboards_kind_map(),
	status_line: () => m.dashboards_kind_status_line(),
	figures: () => m.dashboards_kind_figures(),
	problems: () => m.w9layout_hybrid_act_now(),
	upcoming: () => m.overview_upcoming_title(),
	sites: () => m.w9layout_sun_title(),
	services: () => m.w9layout_services_title(),
	events: () => m.w9dash_events_title()
};

export const KIND_ICON = {
	chart: Activity,
	stat: Gauge,
	group: Server,
	top: ListOrdered,
	map: MapIcon,
	status_line: CloudSun,
	figures: LayoutGrid,
	problems: TriangleAlert,
	upcoming: CalendarClock,
	sites: Building2,
	services: Globe,
	events: History
} as const satisfies Record<WidgetKind, unknown>;

export const RANGE_LABEL: Record<number, () => string> = {
	900: () => m.dash_range_15m(),
	3600: () => m.dash_range_1h(),
	21600: () => m.dash_range_6h(),
	86400: () => m.dash_range_24h(),
	604800: () => m.dash_range_7d(),
	2592000: () => m.dash_range_30d()
};

/** A widget's title as shown: its own, else its kind (a kind this version does not know: its raw name). */
export function widgetTitle(widget: DashboardWidget): string {
	return widget.title || KIND_LABEL[widget.type]?.() || widget.type;
}
