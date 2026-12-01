/**
 * Ready-made dashboards to start from: the Overview, laid out as on its page
 * so it can be reshaped and set as the home page, and three others (homelab,
 * network, servers) that mix its panels with charts and top lists on the
 * metrics every integration writes. Pure (type imports only), so the tests run
 * it with plain Node; titles come in already translated.
 */
import type { DashboardWidget, WidgetKind } from '../api/dashboards';

export type TemplateId = 'overview' | 'homelab' | 'network' | 'servers';

export const TEMPLATE_IDS: readonly TemplateId[] = ['overview', 'homelab', 'network', 'servers'];

/** Widget titles a template writes, in the reader's language. */
export interface TemplateWords {
	cpu: string;
	memory: string;
	disk: string;
	traffic: string;
	interfaces: string;
	errors: string;
	latency: string;
}

/** CPU and memory in percent, whatever the integration (as the Overview's top lists). */
const CPU = '{__name__=~"dumbmonit_(cpu_usage_percent|proxmox_node_cpu_percent|synology_cpu_usage_percent)"}';
const MEMORY =
	'{__name__=~"dumbmonit_(memory_used_percent|proxmox_node_memory_percent|synology_memory_usage_percent|unraid_memory_used_percent)"}';
const DISK = '{__name__=~"dumbmonit_(filesystem_used_percent|proxmox_storage_used_percent)"}';
/** Throughput in Mbit/s, loopback and container pairs left out. */
const TRAFFIC = 'rate({__name__=~"dumbmonit_if_octets_(in|out)", ifname!~"lo|veth.*"}[5m]) * 8 / 1000000';
const ERRORS = 'rate({__name__=~"dumbmonit_if_errors_(in|out)"}[5m])';

export const QUERIES = {
	cpu: `max by (target) (${CPU})`,
	memory: `max by (target) (${MEMORY})`,
	disk: `max by (target) (${DISK})`,
	traffic: `sum by (target) (${TRAFFIC})`,
	interfaces: `sum by (target, ifname) (${TRAFFIC})`,
	errors: `sum by (target, ifname) (${ERRORS})`,
	latency: 'max by (target) (dumbmonit_probe_duration_seconds) * 1000'
} as const;

/** Time range a template saves. */
export const TEMPLATE_RANGE: Record<TemplateId, number> = {
	overview: 86400,
	homelab: 86400,
	network: 21600,
	servers: 21600
};

type Spot = [x: number, y: number, w: number, h: number];

function place(id: string, type: WidgetKind, [x, y, w, h]: Spot, title = '', config: Record<string, unknown> = {}): DashboardWidget {
	return { id, type, title, x, y, w, h, config };
}

function chart(id: string, spot: Spot, title: string, query: string, unit: string): DashboardWidget {
	return place(id, 'chart', spot, title, { series: [{ query, label: '' }], unit });
}

function top(id: string, spot: Spot, title: string, query: string, unit: string): DashboardWidget {
	return place(id, 'top', spot, title, { query, unit, limit: 5, order: 'desc' });
}

/**
 * The widgets of a template. The Overview's panels keep an empty title: they
 * show their name as on the Overview, in each viewer's language.
 */
export function templateWidgets(id: TemplateId, words: TemplateWords): DashboardWidget[] {
	switch (id) {
		case 'overview':
			// The Overview's page: figures, then "Act now" beside "Coming up",
			// then services, the fleet by site and the recent events.
			return [
				place('figures', 'figures', [0, 0, 12, 2]),
				place('problems', 'problems', [0, 2, 8, 7]),
				place('upcoming', 'upcoming', [8, 2, 4, 7]),
				place('services', 'services', [0, 9, 4, 6]),
				place('sites', 'sites', [4, 9, 4, 6]),
				place('events', 'events', [8, 9, 4, 6])
			];
		case 'homelab':
			return [
				place('status', 'status_line', [0, 0, 4, 2]),
				place('figures', 'figures', [4, 0, 8, 2]),
				place('problems', 'problems', [0, 2, 8, 6]),
				place('services', 'services', [8, 2, 4, 6]),
				top('cpu', [0, 8, 4, 5], words.cpu, QUERIES.cpu, '%'),
				top('memory', [4, 8, 4, 5], words.memory, QUERIES.memory, '%'),
				top('disk', [8, 8, 4, 5], words.disk, QUERIES.disk, '%'),
				place('upcoming', 'upcoming', [0, 13, 6, 5]),
				place('events', 'events', [6, 13, 6, 5])
			];
		case 'network':
			return [
				place('figures', 'figures', [0, 0, 12, 2]),
				chart('traffic', [0, 2, 8, 5], words.traffic, QUERIES.traffic, 'Mbit/s'),
				top('interfaces', [8, 2, 4, 5], words.interfaces, QUERIES.interfaces, 'Mbit/s'),
				top('errors', [0, 7, 4, 5], words.errors, QUERIES.errors, '/s'),
				chart('latency', [4, 7, 8, 5], words.latency, QUERIES.latency, 'ms'),
				place('sites', 'sites', [0, 12, 6, 6]),
				place('map', 'map', [6, 12, 6, 6])
			];
		case 'servers':
			return [
				chart('cpu', [0, 0, 6, 5], words.cpu, QUERIES.cpu, '%'),
				chart('memory', [6, 0, 6, 5], words.memory, QUERIES.memory, '%'),
				top('disk', [0, 5, 4, 5], words.disk, QUERIES.disk, '%'),
				place('problems', 'problems', [4, 5, 8, 5]),
				place('events', 'events', [0, 10, 12, 4])
			];
	}
}
