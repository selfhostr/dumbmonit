<script lang="ts">
	/**
	 * Command palette (Ctrl/⌘ K): jump to a page, run an action, open a device.
	 *
	 * One input, results in groups (recent, pages, actions, devices). With an
	 * empty query the last eight opened pages and devices come first. Devices are
	 * fetched when the palette opens and cached for 30 s so a second opening is
	 * instant. Matching and ranking live in `#lib/palette/logic.ts`. Actions the
	 * current role may not do are left out. ARIA: combobox input + listbox.
	 */
	import { goto } from '#lib/navigation.js';
	import { tick } from 'svelte';
	import type { Icon as LucideIcon } from 'lucide-svelte';
	import {
		Activity,
		Bell,
		Building2,
		Compass,
		LayoutDashboard,
		LayoutTemplate,
		House,
		Search,
		Server,
		BellRing,
		FileText,
		Globe,
		Tv,
		BookOpen,
		ShieldCheck,
		ShieldAlert,
		Plus,
		Radar,
		CalendarClock,
		BellPlus,
		Megaphone,
		CornerDownLeft,
		Cpu,
		RadioTower,
		Bot,
		KeyRound,
		Network,
		BellOff,
		Keyboard,
		LogOut,
		Settings,
		ScrollText,
		Wrench,
		Boxes
	} from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { listTargets, type Target, type TargetId } from '#lib/api/index.js';
	import { displayState, STATE_LABEL, STATE_TONE, type ProbeStatus } from '#lib/format.js';
	import { loadProbeStatuses } from '#lib/metrics.js';
	import { palette } from '#lib/stores/palette.svelte.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { featuresStore } from '#lib/stores/features.svelte.js';
	import type { Features } from '#lib/api/types.js';
	import { queryWords, rank, pushRecent, loadRecents, saveRecents, shortcutKeys, type RecentItem } from '#lib/palette/logic.js';
	import { ENTRY_SHORTCUT } from '#lib/palette/shortcuts.js';
	import { searchIndex } from '#lib/components/settings/tabs.js';
	import { Led } from '#lib/ui/index.js';
	import { kindIcon } from '#lib/components/device-form/kinds.js';
	import { CLIENTS_ENTRY, visible } from '#lib/components/shell/nav.js';

	type Group = 'recent' | 'pages' | 'actions' | 'devices';
	const GROUP_LABEL: Record<Group, () => string> = {
		recent: () => m.misc_palette_group_recent(),
		pages: () => m.misc_palette_group_pages(),
		actions: () => m.misc_palette_group_actions(),
		devices: () => m.misc_palette_group_devices()
	};

	interface Entry {
		id: string;
		group: Group;
		label: string;
		/** Secondary line: a device's address, an action's destination. */
		detail?: string;
		/** Extra words that match but are not shown. */
		keywords?: string;
		icon?: typeof LucideIcon;
		/** Where the entry leads, when it is a page or a device (what recents remember). */
		href?: string;
		/** Admin-only action: left out for other roles. */
		admin?: boolean;
		/** Left out for accounts limited by their teams or clients (the server refuses the page's API). */
		unscoped?: boolean;
		/** Left out while that optional module is off (Settings → System → Modules). */
		module?: keyof Features;
		/** Device entries carry a state LED instead of an icon. */
		led?: { tone: 'signal' | 'advisory' | 'warning' | 'ghost'; label: string };
		run: () => void;
	}

	const MAX_PER_GROUP = 8;
	const CACHE_MS = 30_000;

	const go = (href: string) => () => void goto(href);
	const storage = (): Storage | null => {
		try {
			return localStorage;
		} catch {
			return null;
		}
	};

	// A function: labels follow the active language when the palette opens.
	// Search keywords stay in English on purpose (they are matched, not shown).
	const staticEntries = (): Entry[] => ([
		{ id: 'page:/', group: 'pages', unscoped: true, label: m.misc_nav_overview(), keywords: 'home bulletin sky', icon: House, href: '/overview', run: go('/overview') },
		{ id: 'page:/targets', group: 'pages', label: m.misc_nav_devices(), keywords: 'rack targets hosts', icon: Activity, href: '/targets', run: go('/targets') },
		{ id: 'page:/targets?tab=map', group: 'pages', label: m.topology_title(), detail: m.topology_palette_detail(), keywords: 'map topology graph diagram network tree print export pdf', icon: Network, href: '/targets?tab=map', run: go('/targets?tab=map') },
		{ id: 'page:/alerts', group: 'pages', label: m.misc_nav_alerts(), keywords: 'needs you warnings advisories', icon: Bell, href: '/alerts', run: go('/alerts') },
		{ id: 'page:/alerts?tab=automation', group: 'pages', unscoped: true, label: m.remediation_page_title(), keywords: 'actions automation remediation runbooks policies scripts restart fix', icon: Wrench, href: '/alerts?tab=automation', run: go('/alerts?tab=automation') },
		{ id: 'page:/settings/notifications#notifications-channels', group: 'pages', label: m.misc_palette_notifications(), detail: m.misc_palette_notifications_detail(), keywords: 'channels policy quiet hours alerts', icon: BellRing, href: '/settings/notifications#notifications-channels', run: go('/settings/notifications#notifications-channels') },
		{ id: 'page:/dashboards', group: 'pages', label: m.dashboards_title(), detail: m.dashboards_palette_detail(), keywords: 'dashboards dashboard board widgets charts grid custom', icon: LayoutDashboard, href: '/dashboards', run: go('/dashboards') },
		{ id: 'page:/dashboards?start=overview', group: 'pages', label: m.dashboards_from_overview(), detail: m.dashboards_from_overview_detail(), keywords: 'home page overview template customize dashboard', icon: LayoutTemplate, href: '/dashboards?start=overview', run: go('/dashboards?start=overview') },
		{ id: 'page:/explore', group: 'pages', label: m.explore_title(), detail: m.explore_palette_detail(), keywords: 'metrics explorer promql metricsql query victoriametrics labels', icon: Compass, href: '/explore', run: go('/explore') },
		{ id: 'page:/targets?tab=security', group: 'pages', label: m.misc_palette_security(), detail: m.misc_palette_security_detail(), keywords: 'security cve vulnerabilities kev nvd osv exploit patch', icon: ShieldAlert, href: '/targets?tab=security', run: go('/targets?tab=security') },
		{ id: 'page:/targets?tab=inventory', group: 'pages', label: m.inventory_title(), detail: m.inventory_palette_detail(), keywords: 'inventory serial number firmware bios hardware model packages software asset', icon: Boxes, href: '/targets?tab=inventory', run: go('/targets?tab=inventory') },
		{ id: 'page:/settings#security-score', group: 'pages', label: m.misc_palette_security_score(), detail: m.misc_palette_security_score_detail(), keywords: 'security score grade pingcastle secure score checks audit', icon: ShieldCheck, href: '/settings/monitoring#security-score', run: go('/settings/monitoring#security-score') },
		{ id: 'page:/status', module: 'status_pages', group: 'pages', label: m.misc_palette_status_pages(), detail: m.misc_palette_status_detail(), keywords: 'public incidents maintenance announcements uptime', icon: Globe, href: '/status', run: go('/status') },
		{ id: 'page:/status?tab=reports', module: 'sla_reports', group: 'pages', admin: true, label: m.reports_page_title(), detail: m.reports_palette_detail(), keywords: 'reports scheduled email history digest', icon: FileText, href: '/status?tab=reports', run: go('/status?tab=reports') },
		{ id: 'page:/status?tab=sla', module: 'sla_reports', group: 'pages', admin: true, label: m.reports_sla_page_title(), detail: m.reports_sla_palette_detail(), keywords: 'sla availability uptime report export pdf csv print client', icon: FileText, href: '/status?tab=sla', run: go('/status?tab=sla') },
		{ id: 'page:/targets?tab=logs', group: 'pages', admin: true, label: m.logsearch_title(), keywords: 'logs search logsql victorialogs errors', icon: ScrollText, href: '/targets?tab=logs', run: go('/targets?tab=logs') },
		...(visible(CLIENTS_ENTRY)
			? [{ id: 'page:/clients', group: 'pages' as Group, label: m.msp_nav_clients(), keywords: 'msp clients customers tenants', icon: Building2, href: '/clients', run: go('/clients') }]
			: []),
		{ id: 'page:/settings', group: 'pages', label: m.misc_nav_settings(), keywords: 'preferences account language password users sso agents tokens assistant appearance theme backup about', icon: Settings, href: '/settings', run: go('/settings') },
		{ id: 'page:/wall', module: 'wall', group: 'pages', unscoped: true, label: m.misc_nav_wall(), detail: m.misc_palette_wall_detail(), keywords: 'kiosk tv screen', icon: Tv, href: '/wall', run: go('/wall') },
		{ id: 'page:docs', group: 'pages', label: m.misc_palette_documentation(), keywords: 'docs help manual notifications channels', icon: BookOpen, run: () => window.open('https://dumbmonit.selfhostr.io/docs/', '_blank', 'noopener') },
		{ id: 'action:add', group: 'actions', admin: true, label: m.misc_palette_add_device(), keywords: 'new target create host', icon: Plus, run: go('/targets/new') },
		{ id: 'action:scan', group: 'actions', admin: true, label: m.misc_palette_scan(), keywords: 'discover cidr snmp', icon: Radar, run: go('/targets/new?scan=1') },
		{ id: 'action:agent', group: 'actions', admin: true, label: m.misc_palette_agent(), detail: m.misc_palette_agent_detail(), keywords: 'agent install machine server linux windows macos freebsd docker containers services disks backups token enroll', icon: Cpu, run: go('/targets/new?kind=agent') },
		{ id: 'action:relay', group: 'actions', admin: true, label: m.misc_palette_relay(), detail: m.misc_palette_relay_detail(), keywords: 'relay remote site branch office second site client customer nat firewall vpn vps network agent', icon: RadioTower, run: go('/targets/new?kind=agent&via=relay') },
		{ id: 'action:mcp', group: 'actions', admin: true, label: m.misc_palette_mcp(), detail: m.misc_palette_mcp_detail(), keywords: 'mcp ai assistant claude chatgpt cursor llm agent model context protocol', icon: Bot, run: go('/settings/system#assistant') },
		{ id: 'action:api-token', group: 'actions', admin: true, label: m.misc_palette_api_token(), detail: m.misc_palette_api_token_detail(), keywords: 'api token rest http key script automation bearer prometheus grafana federate scrape', icon: KeyRound, run: go('/settings/system#assistant') },
		{ id: 'action:audit-log', group: 'actions', admin: true, label: m.w2global_palette_audit_log(), detail: m.w2global_palette_audit_log_detail(), keywords: 'audit log security events history who changed sign-in trail', icon: ScrollText, run: go('/settings/account#security') },
		{ id: 'action:api-tokens', group: 'actions', admin: true, label: m.w2global_palette_api_tokens(), keywords: 'api tokens keys bearer revoke list manage', icon: KeyRound, run: go('/settings/system#assistant') },
		{ id: 'action:maintenance', group: 'actions', label: m.misc_palette_maintenance(), keywords: 'silence window quiet', icon: CalendarClock, run: go('/alerts#scheduled') },
		{ id: 'action:channel', group: 'actions', admin: true, label: m.misc_palette_channel(), keywords: 'slack discord telegram email webhook', icon: BellPlus, run: go('/settings/notifications#notifications-channels') },
		{ id: 'action:status-page', module: 'status_pages', group: 'actions', admin: true, label: m.misc_palette_status_page(), keywords: 'public status page create', icon: Globe, run: go('/status/new') },
		{ id: 'action:incident', module: 'status_pages', group: 'actions', admin: true, label: m.misc_palette_incident(), keywords: 'status page maintenance announcement outage', icon: Megaphone, run: go('/status#incidents') },
		...(auth.canOperate
			? [{ id: 'action:silence', group: 'actions' as Group, label: m.misc_palette_silence(), keywords: 'mute quiet maintenance snooze pause alerts', icon: BellOff, run: go('/alerts#scheduled') }]
			: []),
		{ id: 'action:shortcuts', group: 'actions', label: m.misc_shortcuts_title(), keywords: 'help keys hotkeys keyboard', icon: Keyboard, run: () => palette.openHelp() },
		...settingsSections(),
		...(auth.canSignOut
			? [{ id: 'action:logout', group: 'actions' as Group, label: m.misc_nav_sign_out(), keywords: 'logout log out sign off disconnect', icon: LogOut, run: () => void auth.logout() }]
			: [])
	] as Entry[]).filter((entry) => (!entry.admin || auth.isAdmin) && (!entry.unscoped || !auth.scoped) && (!entry.module || featuresStore.on(entry.module)));

	// Settings sections a role can see, from the same index as the settings search
	// (Team only on a protected instance for admins, reports and news for admins).
	function settingsSections(): Entry[] {
		const accounts = auth.available && auth.configured && auth.isAdmin;
		return searchIndex()
			.filter((entry) => entry.id !== 'security-score')
			.filter((entry) => (entry.tab !== 'wall' || featuresStore.on('wall')) && (entry.id !== 'modules' || auth.isAdmin))
			.filter((entry) => entry.tab !== 'team' || accounts)
			.filter((entry) => auth.isAdmin || (entry.id !== 'reports' && entry.id !== 'widgets' && entry.id !== 'logs' && entry.id !== 'storage'))
			.map((entry) => ({
				id: `action:settings-${entry.id}`,
				group: 'actions' as Group,
				label: m.misc_palette_settings_section({ section: entry.label }),
				keywords: `settings preferences ${entry.keywords}`,
				icon: Settings,
				run: go(`/settings/${entry.tab}#${entry.id}`)
			}));
	}

	let query = $state('');
	let active = $state(0);
	let input = $state<HTMLInputElement | null>(null);
	let panel = $state<HTMLDivElement | null>(null);
	let list = $state<HTMLDivElement | null>(null);

	let targets = $state<Target[]>([]);
	let probes = $state<Map<TargetId, ProbeStatus>>(new Map());
	let loadingDevices = $state(false);
	let fetchedAt = 0;

	async function loadDevices() {
		if (Date.now() - fetchedAt < CACHE_MS) return;
		loadingDevices = targets.length === 0;
		try {
			const [nextTargets, nextProbes] = await Promise.all([
				listTargets(),
				loadProbeStatuses().catch(() => new Map<TargetId, ProbeStatus>())
			]);
			targets = nextTargets;
			probes = nextProbes;
			fetchedAt = Date.now();
		} catch {
			// The palette still works for pages and actions.
		} finally {
			loadingDevices = false;
		}
	}

	const deviceEntries = $derived<Entry[]>(
		targets.map((target) => {
			const state = displayState(target, probes.get(target.id));
			return {
				id: `device:${target.id}`,
				group: 'devices',
				label: target.name,
				detail: `${target.kind} · ${target.address}`,
				keywords: STATE_LABEL[state],
				icon: kindIcon(target.kind),
				led: { tone: STATE_TONE[state], label: STATE_LABEL[state] },
				href: `/targets/${target.id}`,
				run: go(`/targets/${target.id}`)
			};
		})
	);

	let recents = $state<RecentItem[]>([]);

	/** Recents resolved against what exists now: fresh labels, no deleted device, no page the role cannot see. */
	const recentEntries = $derived.by<Entry[]>(() => {
		const pages = new Map(staticEntries().map((entry) => [entry.id, entry]));
		const devices = new Map(deviceEntries.map((entry) => [entry.id, entry]));
		const out: Entry[] = [];
		for (const item of recents) {
			const live = item.kind === 'page' ? pages.get(item.id) : devices.get(item.id);
			if (!live && (item.kind === 'page' || fetchedAt > 0)) continue;
			out.push({
				...(live ?? { label: item.label, icon: Server, run: go(item.href) }),
				id: `recent:${item.id}`,
				group: 'recent',
				href: item.href
			});
		}
		return out;
	});

	const results = $derived.by(() => {
		const words = queryWords(query);
		const groups: { name: Group; entries: Entry[] }[] = [];
		if (words.length === 0 && recentEntries.length > 0) groups.push({ name: 'recent', entries: recentEntries });
		for (const name of ['pages', 'actions', 'devices'] as Group[]) {
			const pool = name === 'devices' ? deviceEntries : staticEntries().filter((entry) => entry.group === name);
			const ranked = rank(pool, words);
			// Pages and actions are a short fixed list, all worth seeing; only devices are capped.
			const entries = name === 'devices' ? ranked.slice(0, MAX_PER_GROUP) : ranked;
			if (entries.length > 0) groups.push({ name, entries });
		}
		return groups;
	});
	const flat = $derived(results.flatMap((group) => group.entries));

	// A new query resets the cursor; the cursor never points past the list.
	$effect(() => {
		query;
		active = 0;
	});
	$effect(() => {
		if (active >= flat.length) active = Math.max(0, flat.length - 1);
	});

	// Opening: reset, focus the input, fetch devices. The layout is locked
	// behind the backdrop so the page does not scroll under it.
	$effect(() => {
		if (!palette.isOpen) return;
		query = '';
		active = 0;
		recents = loadRecents(storage());
		void loadDevices();
		void tick().then(() => input?.focus());
		const previous = document.body.style.overflow;
		document.body.style.overflow = 'hidden';
		return () => {
			document.body.style.overflow = previous;
		};
	});

	// The active option stays in view while arrowing through a long list.
	$effect(() => {
		if (!palette.isOpen) return;
		const option = list?.querySelector<HTMLElement>(`[data-index="${active}"]`);
		option?.scrollIntoView({ block: 'nearest' });
	});

	function run(entry: Entry) {
		// Pages and devices are remembered (per browser); actions and the docs link are not.
		const base = entry.id.replace(/^recent:/, '');
		if (entry.href && (base.startsWith('page:') || base.startsWith('device:'))) {
			const next = pushRecent(loadRecents(storage()), {
				id: base,
				label: entry.label,
				href: entry.href,
				kind: base.startsWith('page:') ? 'page' : 'device'
			});
			saveRecents(storage(), next);
		}
		palette.close();
		entry.run();
	}

	// The Ctrl/⌘ K shortcut itself is handled once, in the root layout (which
	// mounts this component dynamically on first use); this listener only
	// handles keys that matter while the panel is already open.
	function onWindowKeydown(event: KeyboardEvent) {
		if (!palette.isOpen) return;
		if (event.key === 'Escape') {
			event.preventDefault();
			palette.close();
			return;
		}
		// Focus trap: Tab stays inside the panel.
		if (event.key === 'Tab' && panel) {
			const focusable = [...panel.querySelectorAll<HTMLElement>('input, button, [tabindex="0"]')].filter(
				(el) => !el.hasAttribute('disabled')
			);
			if (focusable.length === 0) return;
			const first = focusable[0];
			const last = focusable[focusable.length - 1];
			const current = document.activeElement;
			if (event.shiftKey && (current === first || !panel.contains(current))) {
				event.preventDefault();
				last.focus();
			} else if (!event.shiftKey && (current === last || !panel.contains(current))) {
				event.preventDefault();
				first.focus();
			}
		}
	}

	function onInputKeydown(event: KeyboardEvent) {
		switch (event.key) {
			case 'ArrowDown':
				event.preventDefault();
				if (flat.length) active = (active + 1) % flat.length;
				break;
			case 'ArrowUp':
				event.preventDefault();
				if (flat.length) active = (active - 1 + flat.length) % flat.length;
				break;
			case 'Home':
				event.preventDefault();
				active = 0;
				break;
			case 'End':
				event.preventDefault();
				active = Math.max(0, flat.length - 1);
				break;
			case 'Enter': {
				event.preventDefault();
				const entry = flat[active];
				if (entry) run(entry);
				break;
			}
		}
	}

	const activeId = $derived(flat[active] ? `palette-option-${flat[active].id}` : undefined);
	const placeholder = $derived(m.misc_palette_placeholder());
</script>

<svelte:window onkeydown={onWindowKeydown} />

{#if palette.isOpen}
	<!-- Backdrop: a click outside the panel closes. -->
	<div
		class="palette-backdrop fixed inset-0 z-50 flex items-start justify-center bg-canvas/70 px-4 pt-[12vh] backdrop-blur-sm sm:pt-[16vh]"
		onclick={(event) => {
			if (event.target === event.currentTarget) palette.close();
		}}
		role="presentation"
	>
		<div
			bind:this={panel}
			class="palette-panel flex w-full max-w-xl flex-col overflow-hidden rounded-[var(--radius-card)] border border-line bg-surface shadow-float ring-1 ring-signal/40"
			role="dialog"
			aria-modal="true"
			aria-label={m.misc_palette_label()}
		>
			<div class="flex items-center gap-3 border-b border-line px-4">
				<Search class="size-[18px] shrink-0 text-ink-3" aria-hidden="true" />
				<input
					bind:this={input}
					bind:value={query}
					type="text"
					class="h-14 min-w-0 flex-1 bg-transparent text-base text-ink placeholder:text-ink-3"
					{placeholder}
					aria-label={placeholder}
					role="combobox"
					aria-expanded="true"
					aria-controls="palette-results"
					aria-autocomplete="list"
					aria-activedescendant={activeId}
					autocomplete="off"
					autocorrect="off"
					autocapitalize="off"
					spellcheck="false"
					onkeydown={onInputKeydown}
				/>
				<kbd
					class="hidden rounded-md border border-line bg-surface-2 px-1.5 py-0.5 text-[0.6875rem] font-semibold text-ink-3 sm:inline-block"
					>esc</kbd
				>
			</div>

			<div
				bind:this={list}
				id="palette-results"
				role="listbox"
				aria-label={m.misc_palette_results()}
				class="max-h-[min(60vh,26rem)] overflow-y-auto overscroll-contain py-2"
			>
				{#if flat.length === 0}
					<p class="px-4 py-8 text-center text-sm text-ink-2" aria-live="polite">
						{#if loadingDevices}
							{m.misc_palette_loading()}
						{:else}
							{m.misc_palette_empty({ query })}
						{/if}
					</p>
				{:else}
					{#each results as group (group.name)}
						<div class="px-2 pt-2 first:pt-0">
							<div class="label-tape px-2 pb-1.5">{GROUP_LABEL[group.name]()}</div>
							{#each group.entries as entry (entry.id)}
								{@const index = flat.indexOf(entry)}
								{@const selected = index === active}
								<button
									type="button"
									id={`palette-option-${entry.id}`}
									role="option"
									aria-selected={selected}
									data-index={index}
									tabindex="-1"
									class={`flex w-full items-center gap-3 rounded-lg px-2 py-2 text-start transition-colors ${selected ? 'bg-surface-2 text-ink' : 'text-ink-2 hover:bg-surface-2 hover:text-ink'}`}
									onmousemove={() => (active = index)}
									onclick={() => run(entry)}
								>
									<span class="flex size-8 shrink-0 items-center justify-center rounded-lg border border-line bg-surface text-ink-2">
										{#if entry.icon}
											<entry.icon class="size-4" aria-hidden="true" />
										{/if}
									</span>
									<span class="min-w-0 flex-1">
										<span class="flex items-center gap-2">
											<span class="truncate text-sm font-semibold text-ink">{entry.label}</span>
											{#if entry.led}
												<span class="inline-flex items-center gap-1.5 text-[0.75rem] text-ink-2">
													<Led tone={entry.led.tone} size="sm" />
													{entry.led.label}
												</span>
											{/if}
										</span>
										{#if entry.detail}
											<span class="block truncate text-[0.8125rem] text-ink-2">{entry.detail}</span>
										{/if}
									</span>
									{#if ENTRY_SHORTCUT[entry.id.replace(/^recent:/, '')]}
										{@const keys = shortcutKeys(ENTRY_SHORTCUT[entry.id.replace(/^recent:/, '')])}
										<span class="flex shrink-0 items-center gap-1" role="img" aria-label={m.misc_palette_shortcut({ keys: keys.join(' ') })}>
											{#each keys as key, i (i)}
												<kbd class="palette-key !me-0" aria-hidden="true">{key}</kbd>
											{/each}
										</span>
									{/if}
									{#if selected}
										<CornerDownLeft class="size-4 shrink-0 text-ink-3" aria-hidden="true" />
									{/if}
								</button>
							{/each}
						</div>
					{/each}
				{/if}
			</div>

			<div class="flex items-center gap-4 border-t border-line bg-canvas px-4 py-2 text-[0.75rem] text-ink-2">
				<span><kbd class="palette-key">↑</kbd><kbd class="palette-key">↓</kbd> {m.misc_palette_hint_navigate()}</span>
				<span><kbd class="palette-key">↵</kbd> {m.misc_palette_hint_open()}</span>
				<span><kbd class="palette-key">esc</kbd> {m.misc_palette_hint_close()}</span>
			</div>
		</div>
	</div>
{/if}

<style>
	/* The panel is the control: it carries the focus ring, the input does not.
	   (The global :focus-visible rule is unlayered, so a utility cannot beat it.) */
	.palette-panel input:focus-visible {
		outline: none;
	}
	/* 16px on phones so iOS does not zoom into the field. */
	@media (max-width: 639px) {
		.palette-panel input {
			font-size: 16px;
		}
	}

	.palette-key {
		display: inline-block;
		margin-inline-end: 0.25rem;
		min-width: 1.25rem;
		border: 1px solid var(--c-line);
		border-radius: 0.375rem;
		background: var(--c-surface-2);
		padding: 0 0.3rem;
		text-align: center;
		font-family: inherit;
		font-size: 0.6875rem;
		font-weight: 600;
		color: var(--c-ink-3);
	}

	@keyframes palette-backdrop-in {
		from {
			opacity: 0;
		}
		to {
			opacity: 1;
		}
	}
	@keyframes palette-panel-in {
		from {
			opacity: 0;
			transform: scale(0.97) translateY(-6px);
		}
		to {
			opacity: 1;
			transform: none;
		}
	}
	.palette-backdrop {
		animation: palette-backdrop-in 160ms var(--ease-out-expo) both;
	}
	.palette-panel {
		animation: palette-panel-in 160ms var(--ease-out-expo) both;
	}
	@media (prefers-reduced-motion: reduce) {
		.palette-backdrop,
		.palette-panel {
			animation: none;
		}
	}
</style>
