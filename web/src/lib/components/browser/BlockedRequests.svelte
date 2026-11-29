<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/** Requests the browser sidecar refused during a run (private addresses, forbidden schemes). */
	import type { BrowserBlockedRequest } from '#lib/api/index.js';

	interface Props {
		requests: BrowserBlockedRequest[];
	}

	let { requests }: Props = $props();

	function reason(code: string): string {
		if (code === 'deny_cidr') return m.browser_blocked_deny_cidr();
		if (code === 'scheme' || code === 'navigation_scheme') return m.browser_blocked_scheme();
		if (code === 'unresolved') return m.browser_blocked_unresolved();
		return code;
	}
</script>

{#if requests.length > 0}
	<div class="grid gap-1">
		<p class="text-sm font-semibold text-ink">{m.browser_blocked_title({ count: String(requests.length) })}</p>
		<p class="text-[0.8125rem] text-ink-2">{m.browser_blocked_help()}</p>
		<ul class="grid gap-1">
			{#each requests as request, i (i)}
				<li class="min-w-0 text-[0.8125rem] text-ink-2">
					<span class="break-all font-mono">{request.url}</span>
					<span class="text-ink-3">({reason(request.reason)})</span>
				</li>
			{/each}
		</ul>
	</div>
{/if}
