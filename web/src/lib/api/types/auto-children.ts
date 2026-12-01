/** Automatic child monitors of a hypervisor or cluster (`crates/api/src/api/auto_children/`). */
import type { TargetId } from './targets.js';

export interface AutoChildrenRules {
	nodes: boolean;
	vms: boolean;
	containers: boolean;
	include: string[];
	exclude: string[];
	tags: string[];
	running_only: boolean;
	grace_days: number;
	folder: string;
}

export interface AutoChildrenSettings {
	supported: boolean;
	enabled: boolean;
	rules: AutoChildrenRules;
	last_sync_at: string | null;
	last_error: string | null;
	/** Monitors this parent created or linked. */
	children: number;
}

export type AutoChildKind = 'node' | 'vm' | 'container';

export type AutoChildAction = 'create' | 'link' | 'keep' | 'update' | 'skip' | 'missing' | 'remove' | 'release';

export type AutoChildReason =
	| 'dismissed'
	| 'stopped'
	| 'no_address'
	| 'ambiguous'
	| 'linked_elsewhere'
	| 'represented_by_parent'
	| 'would_loop'
	| 'gone'
	| 'excluded';

export type AutoChildMatch = 'origin' | 'mac' | 'ip' | 'agent' | 'name';

export interface AutoChildStep {
	key: string;
	kind: AutoChildKind;
	name: string;
	node: string | null;
	action: AutoChildAction;
	reason: AutoChildReason | null;
	target_id: TargetId | null;
	target_name: string | null;
	matched_by: AutoChildMatch | null;
	address: string | null;
	parent_id: TargetId | null;
	parent_key: string | null;
	parent_name: string | null;
	remove_after: string | null;
	changes: string[];
	/** The monitor existed before being linked: never deleted, only unlinked. */
	adopted: boolean;
}

export interface AutoChildrenOutcome {
	created: number;
	linked: number;
	updated: number;
	marked: number;
	removed: number;
	released: number;
	raced: number;
	errors: string[];
}

export interface AutoChildrenReport {
	metrics_available: boolean;
	observed: boolean;
	steps: AutoChildStep[];
	outcome?: AutoChildrenOutcome;
}
