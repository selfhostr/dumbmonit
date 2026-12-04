/**
 * Business services: the tone of a state and the pieces of a form that do
 * not need the network. Pure: no messages, so tests load it directly.
 * The rules mirror `crates/server/src/business/mod.rs`.
 */
import type { BusinessAggregation, BusinessState } from './api/types';

export type BusinessTone = 'signal' | 'advisory' | 'warning' | 'ghost';

/** The meteorological ladder of the rest of the app: down is the "warning" plate. */
export function stateTone(state: BusinessState): BusinessTone {
	switch (state) {
		case 'ok':
			return 'signal';
		case 'warning':
			return 'advisory';
		case 'down':
			return 'warning';
		default:
			return 'ghost';
	}
}

/** Largest `min_ok` a rule can ask for: `at_least` cannot ask for more healthy components than there are. */
export function clampMinOk(aggregation: BusinessAggregation, minOk: number, components: number): number {
	if (aggregation !== 'at_least') return 1;
	return Math.min(Math.max(1, Math.trunc(minOk) || 1), Math.max(1, components));
}

/** The form can be saved: a name, at least one component and a threshold that fits. */
export function formValid(name: string, aggregation: BusinessAggregation, minOk: number, components: number): boolean {
	if (!name.trim() || components < 1) return false;
	return aggregation !== 'at_least' || (minOk >= 1 && minOk <= components);
}

/** Ids that would loop back: the service's own monitor and every service that (directly or not) contains it. */
export function loopingIds(selfTarget: number | null, parents: Map<number, number[]>): Set<number> {
	const out = new Set<number>();
	if (selfTarget === null) return out;
	const stack = [selfTarget];
	while (stack.length) {
		const id = stack.pop() as number;
		if (out.has(id)) continue;
		out.add(id);
		stack.push(...(parents.get(id) ?? []));
	}
	return out;
}
