/**
 * Global variables (`{$SNMP_COMMUNITY}`) cited in monitor and pack settings,
 * and reusable value maps (`1` → "OK") that put words on metric codes.
 * The value of a secret variable never comes back from the server.
 */
import { request } from './client';

export interface GlobalVariable {
	id: number;
	/** `SNMP_COMMUNITY`, without `{$ }`. */
	name: string;
	/** `{$SNMP_COMMUNITY}`, ready to paste in a setting. */
	reference: string;
	description: string;
	secret: boolean;
	/** The value of a plain variable; always null for a secret one. */
	value: string | null;
	has_value: boolean;
	/** UTC, RFC 3339. */
	updated_at: string;
	/** Monitors whose address, options or credentials cite it (list only). */
	used_by?: { id: number; name: string }[];
}

export interface GlobalVariablePayload {
	name: string;
	description: string;
	secret: boolean;
	/** Omitted on update: the stored value is kept. */
	value?: string;
}

export function listVariables(signal?: AbortSignal): Promise<GlobalVariable[]> {
	return request<GlobalVariable[]>('/variables', { signal });
}

export function createVariable(payload: GlobalVariablePayload): Promise<GlobalVariable> {
	return request<GlobalVariable>('/variables', { method: 'POST', body: payload });
}

export function updateVariable(id: number, payload: GlobalVariablePayload): Promise<GlobalVariable> {
	return request<GlobalVariable>(`/variables/${id}`, { method: 'PUT', body: payload });
}

export function deleteVariable(id: number): Promise<void> {
	return request<void>(`/variables/${id}`, { method: 'DELETE' });
}

export type ValueMapTone = 'ok' | 'warning' | 'critical' | 'neutral';

export interface ValueMapping {
	value: number;
	label: string;
	tone: ValueMapTone | '';
}

export interface ValueMap {
	id: number;
	name: string;
	mappings: ValueMapping[];
	/** Metric families it applies to, without the `dumbmonit_` prefix. */
	metrics: string[];
	updated_at: string;
}

export type ValueMapPayload = Omit<ValueMap, 'id' | 'updated_at'>;

export interface ZabbixValueMapImport {
	created: string[];
	existing: string[];
	empty: string[];
	skipped_mappings: number;
}

export function listValueMaps(signal?: AbortSignal): Promise<ValueMap[]> {
	return request<ValueMap[]>('/value-maps', { signal });
}

export function createValueMap(payload: ValueMapPayload): Promise<ValueMap> {
	return request<ValueMap>('/value-maps', { method: 'POST', body: payload });
}

export function updateValueMap(id: number, payload: ValueMapPayload): Promise<ValueMap> {
	return request<ValueMap>(`/value-maps/${id}`, { method: 'PUT', body: payload });
}

export function deleteValueMap(id: number): Promise<void> {
	return request<void>(`/value-maps/${id}`, { method: 'DELETE' });
}

/** Creates one value map per value map of a Zabbix export (YAML or XML). */
export function importZabbixValueMaps(text: string): Promise<ZabbixValueMapImport> {
	return request<ZabbixValueMapImport>('/value-maps/import-zabbix', { method: 'POST', body: { text } });
}
