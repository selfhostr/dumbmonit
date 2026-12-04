<script lang="ts">
	/**
	 * The state of a business service as a tree: the service, then each
	 * component with its own state and, for a nested service, its own
	 * components. A node that is not healthy says why on the line under its
	 * name, so the cause reads from the top down to the monitor that fails.
	 * Every state is a plate (icon and word), never colour alone.
	 */
	import { m } from '#lib/paraglide/messages.js';
	import type { BusinessNode, BusinessState } from '#lib/api/index.js';
	import { stateTone } from '#lib/business.js';
	import { Plate } from '#lib/ui/index.js';

	interface Props {
		root: BusinessNode;
	}

	let { root }: Props = $props();

	const STATE_WORDS: Record<BusinessState, () => string> = {
		ok: () => m.business_state_ok(),
		warning: () => m.business_state_warning(),
		down: () => m.business_state_down(),
		unknown: () => m.business_state_unknown(),
		paused: () => m.business_state_paused()
	};

	function rule(node: BusinessNode): string | null {
		if (node.aggregation === 'all') return m.business_rule_all();
		if (node.aggregation === 'worst') return m.business_rule_worst();
		if (node.aggregation === 'at_least') return m.business_rule_at_least({ min: node.min_ok ?? 1, total: node.children.length });
		return null;
	}
</script>

{#snippet branch(node: BusinessNode, top: boolean)}
	<li class="grid gap-1">
		<div class="flex flex-wrap items-center gap-x-2.5 gap-y-1">
			<Plate tone={stateTone(node.state)} label={STATE_WORDS[node.state]()} />
			<span class={`min-w-0 break-words text-sm ${top || node.aggregation ? 'font-semibold' : ''} text-ink`}>{node.name}</span>
			{#if rule(node) && !top}<span class="text-[0.8125rem] text-ink-2">{rule(node)}</span>{/if}
		</div>
		{#if node.reason && node.state !== 'ok'}
			<p class="ps-1 text-[0.8125rem] text-ink-2 break-words">{node.reason}</p>
		{/if}
		{#if node.children.length > 0}
			<ul class="ms-2 grid gap-3 border-s border-line-strong ps-4 pt-1" role="list">
				{#each node.children as child (child.target_id)}
					{@render branch(child, false)}
				{/each}
			</ul>
		{/if}
	</li>
{/snippet}

<ul class="grid gap-3" role="list" aria-label={m.business_tree_aria({ name: root.name })}>
	{@render branch(root, true)}
</ul>
