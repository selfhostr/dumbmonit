<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/**
	 * The screenshot of a failed run: a thumbnail that fits the width, loaded
	 * lazily, and a tap to see it at full size in a dialog. Passwords and
	 * secret fields are masked by the sidecar before the image is made.
	 */
	import { X } from 'lucide-svelte';

	interface Props {
		src: string;
		/** Step the image was taken at, from 1; says which step it shows. */
		step?: number | null;
	}

	let { src, step = null }: Props = $props();

	let dialog = $state<HTMLDialogElement | null>(null);
	let broken = $state(false);

	const alt = $derived(step ? m.browser_screenshot_alt_step({ step: String(step) }) : m.browser_screenshot_alt());
</script>

{#if broken}
	<p class="text-[0.8125rem] text-ink-2">{m.browser_screenshot_missing()}</p>
{:else}
	<button
		type="button"
		class="block w-full max-w-xl overflow-hidden rounded-lg border border-line bg-surface-2 text-start"
		aria-label={m.browser_screenshot_enlarge()}
		onclick={() => dialog?.showModal()}
	>
		<img {src} {alt} loading="lazy" decoding="async" class="block h-auto w-full" onerror={() => (broken = true)} />
	</button>
	<dialog
		bind:this={dialog}
		class="m-auto max-h-[92vh] w-[min(96vw,80rem)] overflow-auto rounded-lg border border-line bg-surface p-2 text-ink backdrop:bg-black/60"
		aria-label={alt}
		onclick={(event) => {
			if (event.target === dialog) dialog?.close();
		}}
	>
		<div class="flex justify-end pb-2">
			<button
				type="button"
				class="inline-flex size-10 items-center justify-center rounded-md text-ink-2 hover:bg-surface-2 hover:text-ink"
				aria-label={m.browser_screenshot_close()}
				onclick={() => dialog?.close()}
			>
				<X class="size-5" aria-hidden="true" />
			</button>
		</div>
		<img {src} {alt} class="block h-auto w-full" />
	</dialog>
{/if}
