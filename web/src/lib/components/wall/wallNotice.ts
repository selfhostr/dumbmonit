/**
 * What the wall's banner announces: the incident published on the status
 * pages that is still open. Maintenance never shows on the wall. Pure (types
 * only as imports): also loaded by the tests.
 */
import type { Incident } from '#lib/api/types.js';

export interface WallNotice {
	key: string;
	kind: 'incident';
	title: string;
}

/** Open incidents, the worst on top. */
export function wallNotices(incidents: readonly Incident[]): WallNotice[] {
	return incidents
		.filter((i) => i.kind === 'incident' && i.status !== 'resolved' && i.status !== 'completed')
		.sort((a, b) => Number(b.severity === 'major') - Number(a.severity === 'major'))
		.map((i) => ({ key: `i${i.id}`, kind: 'incident' as const, title: i.title }));
}
