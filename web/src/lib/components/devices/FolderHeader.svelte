<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/**
	 * Header of one folder section on /targets, drawn as the group headers of
	 * the Alerts list: a plain line, no panel — the chevron, a folder icon,
	 * the name and the count, in the same type and spacing. No state plate:
	 * the rows already mark their own trouble. Only while the folder is
	 * folded away does a quiet warning sign and the number of monitors
	 * needing attention stay after the count, so trouble never hides behind
	 * a closed folder. While a device is being dragged it becomes a drop
	 * target that moves it here.
	 *
	 * Folder actions are entirely in-app: double-click (or the "⋯" menu)
	 * renames in place, and delete asks with the same two-step inline
	 * `Confirm` used elsewhere — no browser prompt or confirm dialog.
	 */
	import type { TargetState } from '#lib/format.js';
	import { STATE_TONE } from '#lib/format.js';
	import { Confirm, Menu } from '#lib/ui/index.js';
	import { AlertTriangle, ChevronRight, EllipsisVertical, Folder } from 'lucide-svelte';

	interface Props {
		label: string;
		/** Empty: the "no folder" section — it has no rename/delete, only a drop zone. */
		folderKey: string;
		count: number;
		/** Monitors of the folder needing attention (down, unreachable, misconfigured). */
		trouble?: number;
		worst: TargetState;
		collapsed: boolean;
		ontoggle: () => void;
		/** Admin, unfiltered, and this is a named folder: rename/delete are offered. */
		canManage?: boolean;
		busy?: boolean;
		onrename?: (next: string) => void | Promise<void>;
		ondelete?: () => void | Promise<void>;
		/** A device is being dragged and the pointer is currently over this header. */
		dropHover?: boolean;
		/** A drag is active somewhere on the page: this header is a valid drop target. */
		dropActive?: boolean;
		/** Reports the header's own element, so the page can hit-test it while dragging. */
		onheaderref?: (el: HTMLElement | null) => void;
	}

	let {
		label,
		folderKey,
		count,
		trouble = 0,
		worst,
		collapsed,
		ontoggle,
		canManage = false,
		busy = false,
		onrename,
		ondelete,
		dropHover = false,
		dropActive = false,
		onheaderref
	}: Props = $props();

	let renaming = $state(false);
	let draft = $state('');
	let input = $state<HTMLInputElement | null>(null);

	function startRename() {
		if (!canManage) return;
		draft = folderKey;
		renaming = true;
		queueMicrotask(() => {
			input?.focus();
			input?.select();
		});
	}

	function cancelRename() {
		renaming = false;
	}

	function confirmRename() {
		const next = draft.trim();
		renaming = false;
		if (next && next !== folderKey) void onrename?.(next);
	}

	let el = $state<HTMLDivElement | null>(null);
	$effect(() => {
		onheaderref?.(el);
		return () => onheaderref?.(null);
	});

	// The actions menu overflows below the header, into the folder's own row
	// list — which otherwise paints (and catches pointer events) above it,
	// being later in the document. Lift the header while it is open.
	let actionsOpen = $state(false);

	const TROUBLE_INK: Record<string, string> = {
		warning: 'text-warning-ink',
		advisory: 'text-advisory-ink'
	};
	/** Folded away with trouble inside: the only time the header says more than the count. */
	const hiddenTrouble = $derived(collapsed && trouble > 0);
	const troubleLabel = $derived(m.devices_folder_trouble({ count: trouble }));
</script>

<!-- The drop cue is an outline, so the header never shifts by a border when a drag starts. -->
<div
	bind:this={el}
	class={`relative flex items-center gap-2 rounded-lg transition-colors ${dropHover ? 'bg-signal-soft outline-1 outline-signal' : dropActive ? 'outline-1 outline-dashed outline-line-strong' : ''}`}
	style={actionsOpen ? 'z-index: 40;' : undefined}
>
	<button
		type="button"
		class="-ms-2 flex min-h-10 min-w-0 flex-1 items-center gap-2 rounded-md px-2 text-start hover:bg-surface-2/60"
		onclick={ontoggle}
		ondblclick={() => {
			if (canManage) startRename();
		}}
		aria-expanded={!collapsed}
	>
		<ChevronRight class={`size-4 shrink-0 text-ink-3 transition-transform duration-200 motion-reduce:transition-none ${collapsed ? '' : 'rotate-90'}`} aria-hidden="true" />
		<Folder class="size-4 shrink-0 text-ink-3" aria-hidden="true" />
		{#if renaming}
			<span class="sr-only">{m.devices_folder_renaming()}</span>
		{:else}
			<span class="min-w-0 truncate text-[0.9375rem] font-semibold text-ink" title={label}>{label}</span>
		{/if}
		<span class="tnum shrink-0 text-[0.8125rem] text-ink-3">{count}</span>
		{#if hiddenTrouble}
			<span class={`tnum inline-flex shrink-0 items-center gap-1 text-[0.8125rem] font-medium ${TROUBLE_INK[STATE_TONE[worst]] ?? 'text-warning-ink'}`} title={troubleLabel}>
				<AlertTriangle class="size-3.5 shrink-0" aria-hidden="true" />
				<span aria-hidden="true">{trouble}</span>
				<span class="sr-only">{troubleLabel}</span>
			</span>
		{/if}
		{#if count === 0}
			<span class="shrink-0 text-[0.8125rem] text-ink-3">{m.devices_folder_empty()}</span>
		{/if}
	</button>

	{#if renaming}
		<input
			bind:this={input}
			bind:value={draft}
			class="input !h-10 w-32 text-[0.8125rem] sm:w-40"
			aria-label={m.devices_folder_rename_aria({ name: folderKey })}
			disabled={busy}
			onclick={(e) => e.stopPropagation()}
			onkeydown={(e) => {
				if (e.key === 'Enter') {
					e.preventDefault();
					confirmRename();
				} else if (e.key === 'Escape') {
					e.preventDefault();
					cancelRename();
				}
			}}
			onblur={confirmRename}
		/>
	{/if}

	{#if canManage && !renaming}
		<Menu label={m.devices_folder_actions({ name: label })} align="right" bind:open={actionsOpen}>
			{#snippet trigger({ toggle, open })}
				<button
					type="button"
					class="inline-flex size-10 shrink-0 items-center justify-center rounded-lg text-ink-3 transition-colors hover:bg-surface-2 hover:text-ink sm:size-8"
					onclick={toggle}
					aria-haspopup="menu"
					aria-expanded={open}
					aria-label={m.devices_folder_actions({ name: label })}
				>
					<EllipsisVertical class="size-4" aria-hidden="true" />
				</button>
			{/snippet}
			{#snippet children({ close })}
				<button
					type="button"
					role="menuitem"
					class="block min-h-10 w-full rounded-lg px-2 py-2 text-start text-[0.8125rem] font-medium text-ink hover:bg-surface"
					onclick={() => {
						close();
						startRename();
					}}
				>
					{m.devices_folder_rename()}
				</button>
				<Confirm
					size="sm"
					variant="danger"
					class="mt-1 w-full justify-start !px-2"
					confirmLabel={m.devices_folder_delete_confirm()}
					loading={busy}
					onconfirm={() => {
						close();
						void ondelete?.();
					}}
				>
					{m.devices_folder_delete()}
				</Confirm>
			{/snippet}
		</Menu>
	{/if}
</div>
