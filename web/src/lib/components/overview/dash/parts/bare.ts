/**
 * An Overview panel placed on a custom dashboard: the dashboard's grid draws
 * its frame and its title, so the panel brings only its body
 * (`WidgetCard`, `KpiTiles`). Set by `dashboards/OverviewWidget.svelte` for
 * the panel below it; read during component setup.
 */
import { getContext, setContext } from 'svelte';

const KEY = Symbol('overview-panel-bare');

export function setBare(): void {
	setContext(KEY, true);
}

export function isBare(): boolean {
	return getContext<boolean | undefined>(KEY) === true;
}
