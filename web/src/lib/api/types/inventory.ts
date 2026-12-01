import type { TargetId } from './targets.js';

// --- Inventory (hardware and software sheet of each device) -------------------

/** Mirrors `crates/api/src/api/inventory.rs`. Unknown categories must still render. */
export type InventoryCategory = 'system' | 'firmware' | 'os' | 'cpu' | 'memory' | 'disk' | 'package';

export type InventorySource = 'agent' | 'metrics' | 'probe';

export type InventoryChangeKind = 'added' | 'removed' | 'changed';

export interface InventoryItem {
	target_id: TargetId;
	target_name: string;
	target_kind: string;
	category: InventoryCategory | string;
	key: string;
	label: string;
	value: string;
	source: InventorySource | string;
	/** UTC without suffix: since when the value has been in place. */
	changed_at: string;
}

export interface InventoryCategoryCount {
	category: InventoryCategory | string;
	count: number;
}

export interface InventoryList {
	items: InventoryItem[];
	/** Rows matching the filter before paging. */
	total: number;
	/** Rows per category, the category filter aside. */
	categories: InventoryCategoryCount[];
	/** Latest successful reading, UTC without suffix. */
	synced_at: string | null;
}

export interface InventoryChange {
	id: number;
	target_id: TargetId;
	target_name: string;
	/** UTC without suffix. */
	at: string;
	category: InventoryCategory | string;
	key: string;
	label: string;
	kind: InventoryChangeKind;
	old_value: string | null;
	new_value: string | null;
	source: InventorySource | string;
}

export interface InventoryChangeList {
	changes: InventoryChange[];
}

export interface InventoryFilters {
	target?: TargetId;
	category?: string;
	q?: string;
	limit?: number;
	offset?: number;
}

export interface InventoryChangeFilters {
	target?: TargetId;
	category?: string;
	kind?: InventoryChangeKind;
	q?: string;
	days?: number;
	limit?: number;
}
