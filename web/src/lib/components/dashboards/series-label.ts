/**
 * The legend of a returned series: the widget's own label when it gave one,
 * otherwise its labels, a monitor named rather than numbered.
 */
export function seriesLabel(
	metric: Record<string, string>,
	names: ReadonlyMap<string, string>,
	fallback: string
): string {
	const parts = Object.entries(metric)
		.filter(([key]) => key !== '__name__')
		.map(([key, value]) => (key === 'target' ? (names.get(value) ?? value) : value));
	return parts.length > 0 ? parts.join(' · ') : (metric.__name__ ?? fallback);
}
