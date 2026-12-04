import { m } from '#lib/paraglide/messages.js';
import type { BandFigure } from '#lib/components/wall/WallBand.svelte';

export interface BandInput {
	up: number;
	total: number;
	/** Mean availability over 30 days (percent), null when unknown. */
	availability: number | null;
	/** Daily availability (percent, null = gap), oldest first. */
	availabilitySeries: (number | null)[];
}

/** The two figures of the wall's foot, under the problems: monitors up and availability. */
export function buildBandFigures(input: BandInput): BandFigure[] {
	const { up, total, availability } = input;
	// A line needs two real days; fewer would draw an empty box, so no graph at all.
	const days = input.availabilitySeries.filter((v): v is number => v !== null && Number.isFinite(v));
	const graph = days.length >= 2;
	return [
		{
			id: 'up',
			label: m.console_kpi_up(),
			value: String(up),
			unit: m.console_kpi_up_unit({ total })
		},
		{
			id: 'availability',
			label: m.console_kpi_availability(),
			value: availability === null ? '—' : availability >= 99.9995 ? '100' : availability.toFixed(3),
			unit: availability === null ? '' : '%',
			series: graph ? input.availabilitySeries : undefined,
			// The scale follows the worst day, so a dip below 99 % is drawn, not clamped flat.
			seriesMin: Math.min(99, Math.floor(Math.min(...days))),
			seriesMax: 100
		}
	];
}
