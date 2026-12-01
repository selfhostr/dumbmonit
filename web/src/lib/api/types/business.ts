// --- Business services (`/api/business-services`, mirrors `crates/server/src/business`) ---

/** How the components' states become the service's. Mirrors `business::Aggregation`. */
export type BusinessAggregation = 'all' | 'at_least' | 'worst';

export const BUSINESS_AGGREGATIONS: readonly BusinessAggregation[] = ['all', 'at_least', 'worst'];

/** Mirrors `business::State`. */
export type BusinessState = 'ok' | 'warning' | 'down' | 'unknown' | 'paused';

/** One node of the state tree: a monitor (leaf) or a business service. Mirrors `business::Node`. */
export interface BusinessNode {
	target_id: number;
	name: string;
	kind: string;
	state: BusinessState;
	/** Why the node is not healthy; `null` when it is. */
	reason: string | null;
	/** Set for a business service, `null` for a monitor. */
	aggregation: BusinessAggregation | null;
	min_ok: number | null;
	children: BusinessNode[];
}

/** A state change of a service. Mirrors `business::store::Change`. */
export interface BusinessChange {
	state: BusinessState;
	cause: string;
	/** UTC, parse with `parseServerDate`. */
	at: string;
}

/** Mirrors `api::business_services::ServiceView`. */
export interface BusinessService {
	id: number;
	/** The monitor (type `business`) that carries the service, usable in SLOs, SLA reports and status pages. */
	target_id: number;
	name: string;
	description: string;
	group: string;
	aggregation: BusinessAggregation;
	min_ok: number;
	/** Raises a "Service down" alert when the service goes down. */
	alert: boolean;
	enabled: boolean;
	/** Monitor ids, in display order; may be the `target_id` of another service. */
	components: number[];
	state: BusinessState;
	cause: string | null;
	state_since: string | null;
	/** Components evaluated, and how many of them are healthy. */
	total: number;
	healthy: number;
	created_at: string;
	updated_at: string;
}

/** Mirrors `api::business_services::ServiceDetail`. */
export interface BusinessServiceDetail extends BusinessService {
	tree: BusinessNode;
	/** Newest first, 50 at most. */
	history: BusinessChange[];
}

/** Body of `POST` and `PUT /api/business-services`. */
export interface BusinessServicePayload {
	name: string;
	description: string;
	group: string;
	aggregation: BusinessAggregation;
	min_ok: number;
	alert: boolean;
	components: number[];
}
