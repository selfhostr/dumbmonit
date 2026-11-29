<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/**
	 * How one step of a browser run ended: a mark, a word and the time it took.
	 * Never colour alone (the mark has a glyph, the word says it).
	 */
	import { formatLatency } from '#lib/format.js';
	import { StatusMark } from '#lib/ui/index.js';

	interface Props {
		/** `true` passed, `false` failed, `null` not played. */
		ok: boolean | null;
		durationMs?: number;
		/** HTTP status of a page load, when the step had one. */
		status?: number;
	}

	let { ok, durationMs, status }: Props = $props();

	const label = $derived(ok === true ? m.browser_result_passed() : ok === false ? m.browser_result_failed() : m.browser_result_skipped());
</script>

<span class="inline-flex flex-wrap items-center gap-x-2 text-[0.8125rem] text-ink-2">
	<StatusMark glyph={ok === true ? 'none' : ok === false ? 'cross' : 'ring'} tone={ok === true ? 'signal' : ok === false ? 'warning' : 'ghost'} {label} />
	<span class={ok === false ? 'font-semibold text-warning-ink' : ''}>{label}</span>
	{#if ok !== null && durationMs !== undefined}<span class="tnum">{formatLatency(durationMs / 1000)}</span>{/if}
	{#if status}<span class="tnum font-semibold text-ink">{status}</span>{/if}
</span>
