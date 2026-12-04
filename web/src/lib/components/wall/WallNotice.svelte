<script lang="ts">
	/**
	 * One compact line under the verdict: the incident published on the status
	 * pages that is open. Maintenance is never shown on the wall. Nothing shows
	 * when there is none, or when the list cannot be read.
	 */
	import { Megaphone } from 'lucide-svelte';
	import { listIncidents } from '#lib/api/index.js';
	import type { Incident } from '#lib/api/types.js';
	import { m } from '#lib/paraglide/messages.js';
	import { startPolling } from '#lib/poll.js';
	import { wallNotices } from './wallNotice.js';

	let incidents = $state<Incident[]>([]);

	$effect(() =>
		startPolling(async (signal) => {
			const [read] = await Promise.allSettled([listIncidents(signal)]);
			if (read.status === 'fulfilled') incidents = read.value;
			return read.status === 'fulfilled';
		}, 60_000)
	);

	const notices = $derived(wallNotices(incidents));
	const first = $derived(notices[0] ?? null);
	const text = $derived(first ? m.w1wall_notice_incident({ title: first.title }) : '');
</script>

{#if first}
	<p
		class="notice mt-3 inline-flex max-w-full items-center gap-2 rounded-lg border border-line-strong bg-surface/90 px-3 py-1.5 text-[0.9375rem] font-medium text-ink shadow-lift"
		role="status"
		data-wall-info
	>
		<Megaphone class="size-4 shrink-0 text-advisory-ink" aria-hidden="true" />
		<span class="min-w-0 truncate" dir="auto">{text}</span>
		{#if notices.length > 1}
			<span class="shrink-0 text-ink-3">{m.w1wall_notice_more({ count: notices.length - 1 })}</span>
		{/if}
	</p>
{/if}
