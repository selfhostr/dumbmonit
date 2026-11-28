<script lang="ts">
	/**
	 * A small transient notice, bottom-right: one line, an optional action,
	 * auto-closed after `durationMs`. The parent owns whether it is shown at
	 * all (it mounts/unmounts this); this component only owns its own clock
	 * and calls `onclose` once, either on its own or when the action fires.
	 */
	import { onMount } from 'svelte';

	interface Props {
		message: string;
		actionLabel?: string;
		onaction?: () => void;
		onclose?: () => void;
		durationMs?: number;
	}

	let { message, actionLabel, onaction, onclose, durationMs = 6000 }: Props = $props();

	onMount(() => {
		const timer = setTimeout(() => onclose?.(), durationMs);
		return () => clearTimeout(timer);
	});

	function act() {
		onaction?.();
		onclose?.();
	}
</script>

<div
	role="status"
	aria-live="polite"
	class="motion-pop motion-pop-up fixed inset-x-4 bottom-[calc(var(--tabbar-h)+0.75rem+var(--safe-bottom))] z-40 sm:bottom-4 flex items-center justify-between gap-3 rounded-[var(--radius-card)] border border-line bg-surface-2 px-4 py-2.5 shadow-float sm:inset-x-auto sm:inset-e-4 sm:inset-s-auto sm:max-w-sm"
>
	<span class="text-[0.8125rem] font-medium text-ink">{message}</span>
	{#if actionLabel}
		<button
			type="button"
			class="shrink-0 text-[0.8125rem] font-semibold text-ink underline-offset-2 hover:underline"
			onclick={act}
		>
			{actionLabel}
		</button>
	{/if}
</div>
