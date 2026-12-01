<script lang="ts">
	import { docTitle } from '#lib/stores/page-title.svelte.js';
	import { withBase } from '#lib/paths.js';
	/**
	 * Settings, in six tabs, each its own URL: My account (language,
	 * password, two-factor, push), Team & access (users, custom roles, single sign-on),
	 * Monitoring (agents, packs), Notifications (channels, policy), Wall display and
	 * System (backup, DumbMonit itself, API & assistants, about). A rail on
	 * wide screens, a strip of chips on narrow ones, and a search box over the
	 * section names.
	 *
	 * Sections keep their old anchor ids: `/settings#agents` is sent to
	 * `/settings/monitoring#agents`. The old `/alerts#notifications` link forwards
	 * here too; `/settings/status` and `/settings/reports` (and their anchors)
	 * forward to the Status pages and Reports pages.
	 */
	import { goto } from '#lib/navigation.js';
	import { page } from '$app/state';
	import type { Component } from 'svelte';
	import { BellRing, HardDrive, Search, Server, Tv, UserRound, Users } from 'lucide-svelte';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { PageHeader } from '#lib/ui/index.js';
	import ModulesSection from '#lib/components/settings/ModulesSection.svelte';
	import { featuresStore } from '#lib/stores/features.svelte.js';
	import GeneralSection from '#lib/components/settings/GeneralSection.svelte';
	import { m } from '#lib/paraglide/messages.js';
	import {
		DEFAULT_TAB,
		MOVED,
		SECTION_TAB,
		TAB_IDS,
		isTab,
		searchIndex,
		searchSettings,
		tabLabel,
		type SettingsTab
	} from '#lib/components/settings/tabs.js';
	import SecuritySection from '#lib/components/settings/SecuritySection.svelte';
	import HttpsSection from '#lib/components/settings/HttpsSection.svelte';
	import PortsSection from '#lib/components/settings/PortsSection.svelte';
	import SecurityScoreSection from '#lib/components/settings/SecurityScoreSection.svelte';
	import LocationsSection from '#lib/components/settings/LocationsSection.svelte';
	import UsersSection from '#lib/components/settings/UsersSection.svelte';
	import TeamsSection from '#lib/components/settings/TeamsSection.svelte';
	import RolesSection from '#lib/components/settings/roles/RolesSection.svelte';
	import ClientsSection from '#lib/components/settings/ClientsSection.svelte';
	import SamlSection from '#lib/components/settings/SamlSection.svelte';
	import ScimSection from '#lib/components/settings/ScimSection.svelte';
	import SsoSection from '#lib/components/settings/SsoSection.svelte';
	import LdapSection from '#lib/components/settings/LdapSection.svelte';
	import AgentsSection from '#lib/components/settings/AgentsSection.svelte';
	import RelayGroupsSection from '#lib/components/settings/RelayGroupsSection.svelte';
	import AssistantSection from '#lib/components/settings/AssistantSection.svelte';
	import AppearanceSection from '#lib/components/settings/AppearanceSection.svelte';
	import BackupSection from '#lib/components/settings/BackupSection.svelte';
	import AuditLogSection from '#lib/components/settings/AuditLogSection.svelte';
	import ConfigFilesSection from '#lib/components/settings/ConfigFilesSection.svelte';
	import SelfMonitoringSection from '#lib/components/settings/SelfMonitoringSection.svelte';
	import StorageSection from '#lib/components/settings/StorageSection.svelte';
	import DatabaseSection from '#lib/components/settings/DatabaseSection.svelte';
	import LogsSection from '#lib/components/settings/LogsSection.svelte';
	import FlowsSection from '#lib/components/settings/FlowsSection.svelte';
	import PacksSection from '#lib/components/settings/PacksSection.svelte';
	import TelegrafSection from '#lib/components/settings/TelegrafSection.svelte';
	import VariablesSection from '#lib/components/settings/VariablesSection.svelte';
	import ValueMapsSection from '#lib/components/settings/ValueMapsSection.svelte';
	import TrapUsersSection from '#lib/components/settings/TrapUsersSection.svelte';
	import AboutSection from '#lib/components/settings/AboutSection.svelte';
	import WallModeSection from '#lib/components/settings/WallModeSection.svelte';
	import WallWeatherSection from '#lib/components/settings/WallWeatherSection.svelte';
	import PushSection from '#lib/components/settings/PushSection.svelte';
	import ChannelsSection from '#lib/components/notifications/ChannelsSection.svelte';
	import NotificationPolicySection from '#lib/components/notifications/NotificationPolicySection.svelte';
	import MailServerSection from '#lib/components/settings/MailServerSection.svelte';
	import MyNotificationsSection from '#lib/components/account/MyNotificationsSection.svelte';
	import InvitationsSection from '#lib/components/account/InvitationsSection.svelte';

	// Accounts only exist once the instance is protected; viewers never see that tab.
	const showAccounts = $derived(auth.available && auth.configured && auth.isAdmin);

	const ICONS: Record<SettingsTab, typeof UserRound> = {
		account: UserRound,
		team: Users,
		monitoring: Server,
		notifications: BellRing,
		wall: Tv,
		system: HardDrive
	};

	// An account limited by its teams keeps its own preferences.
	const tabs = $derived(
		TAB_IDS.filter(
			(id) =>
				(id !== 'team' || showAccounts) &&
				(id !== 'wall' || !featuresStore.loaded || featuresStore.on('wall')) &&
				(!auth.scoped || id === 'account')
		)
	);
	const asked = $derived(page.params.tab);
	// Status pages and reports have their own pages now.
	const MOVED_TABS: Record<string, string> = { status: '/status', reports: '/status?tab=reports', general: '/settings/system' };
	const tab = $derived<SettingsTab>(isTab(asked) && tabs.includes(asked) ? asked : DEFAULT_TAB);

	/** The sections of each tab, top to bottom. */
	const SECTIONS = $derived<Record<SettingsTab, Component[]>>({
		account: [AppearanceSection, SecuritySection, PushSection, ...(auth.configured ? [MyNotificationsSection] : [])],
		team: [UsersSection, ...(auth.isAdmin ? [RolesSection, InvitationsSection] : []), TeamsSection, ...(auth.isAdmin ? [ClientsSection] : []), SsoSection, SamlSection, ScimSection, LdapSection, ...(auth.isAdmin ? [AuditLogSection] : [])],
		monitoring: [AgentsSection, ...(auth.isAdmin ? [RelayGroupsSection] : []), PacksSection, ...(auth.isAdmin ? [TelegrafSection] : []), SecurityScoreSection, ...(auth.isAdmin ? [LocationsSection] : [])],
		monitoring: [AgentsSection, PacksSection, ...(auth.isAdmin ? [TelegrafSection] : []), SecurityScoreSection, ...(auth.isAdmin ? [LocationsSection, VariablesSection, ValueMapsSection] : [])],
		notifications: [ChannelsSection, ...(auth.isAdmin ? [MailServerSection] : []), NotificationPolicySection],
		wall: [WallModeSection, WallWeatherSection],
		system: [...(auth.isAdmin ? [GeneralSection, ModulesSection] : []), BackupSection, ...(auth.isAdmin ? [ConfigFilesSection] : []), SelfMonitoringSection, ...(auth.isAdmin ? [HttpsSection, PortsSection, StorageSection, DatabaseSection, LogsSection, TrapUsersSection, FlowsSection] : []), AssistantSection, AboutSection]
	});

	const sections = $derived(SECTIONS[tab]);

	// An unknown tab (or one this account cannot see) lands on the first one.
	$effect(() => {
		const away = asked ? MOVED_TABS[asked] : undefined;
		if (away) {
			void goto(`${away}${page.url.search}${page.url.hash}`, { replace: true });
			return;
		}
		if (asked !== undefined && asked !== tab) void goto(`/settings/${tab}${page.url.search}${page.url.hash}`, { replace: true });
	});

	// A deep link (`/settings/system#about`) lands on its section after the
	// sections rendered; an anchor from another tab, or from before tabs
	// existed, goes to the tab that holds it; one that moved out of Settings
	// goes where it lives now. Sections above the target grow as their data
	// replaces the skeletons, so the landing is repeated on each growth for a
	// few seconds — unless the reader has started scrolling.
	let column = $state<HTMLDivElement | null>(null);
	$effect(() => {
		const hash = page.url.hash.slice(1);
		if (!hash || !column) return;
		const moved = MOVED[hash];
		if (moved) {
			void goto(moved, { replace: true });
			return;
		}
		const home = SECTION_TAB[hash];
		if (home && home !== tab && tabs.includes(home)) {
			void goto(`/settings/${home}${page.url.search}#${hash}`, { replace: true });
			return;
		}
		const land = () => document.getElementById(hash)?.scrollIntoView();
		land();
		const observer = new ResizeObserver(land);
		observer.observe(column);
		const stop = () => observer.disconnect();
		const timer = setTimeout(stop, 4000);
		const opts = { passive: true, once: true } as const;
		window.addEventListener('wheel', stop, opts);
		window.addEventListener('touchmove', stop, opts);
		return () => {
			clearTimeout(timer);
			stop();
			window.removeEventListener('wheel', stop);
			window.removeEventListener('touchmove', stop);
		};
	});

	// --- Search over section names and a few words each ------------------------
	let query = $state('');
	const results = $derived(
		searchSettings(searchIndex(), query).filter(
			(entry) => tabs.includes(entry.tab) && (auth.isAdmin || (entry.id !== 'locations' && entry.id !== 'modules' && entry.id !== 'logs' && entry.id !== 'storage' && entry.id !== 'email-server'))
		)
	);
	const href = (entry: { tab: SettingsTab; id: string }) => `/settings/${entry.tab}#${entry.id}`;

	function onsearchkey(event: KeyboardEvent) {
		if (event.key === 'Enter' && results[0]) {
			event.preventDefault();
			void goto(href(results[0]));
			query = '';
		} else if (event.key === 'Escape') {
			query = '';
		}
	}
</script>

<svelte:head><title>{docTitle(`${tabLabel(tab)} · ${m['settings.page.title']()}`)}</title></svelte:head>

{#snippet searchBox(id: string)}
	<div class="relative">
		<label for={id} class="sr-only">{m.settings_search_label()}</label>
		<Search class="pointer-events-none absolute top-1/2 inset-s-3 size-4 -translate-y-1/2 text-ink-3" aria-hidden="true" />
		<input
			{id}
			type="search"
			data-page-search
			class="input h-10 w-full !ps-9"
			placeholder={m.settings_search_placeholder()}
			autocomplete="off"
			bind:value={query}
			onkeydown={onsearchkey}
		/>
	</div>
	{#if query.trim()}
		<div class="mt-2" aria-live="polite">
			{#if results.length === 0}
				<p class="px-1 text-[0.8125rem] text-ink-2">{m.settings_search_none()}</p>
			{:else}
				<ul class="space-y-0.5">
					{#each results as entry (entry.id)}
						<li>
							<a
								href={withBase(href(entry))}
								class="flex min-h-10 flex-col justify-center rounded-md px-2.5 py-1.5 text-sm hover:bg-surface-2"
								onclick={() => (query = '')}
							>
								<span class="font-semibold text-ink">{entry.label}</span>
								<span class="text-[0.75rem] text-ink-2">{tabLabel(entry.tab)}</span>
							</a>
						</li>
					{/each}
				</ul>
			{/if}
		</div>
	{/if}
{/snippet}

<PageHeader title={m['settings.page.title']()} />

<!-- Tablets: the search, then wrapping chips, one per tab. Phones: a native select, never a scroller. -->
<div class="mb-5 max-sm:hidden lg:hidden">
	{@render searchBox('settings-search-mobile')}
</div>
<nav class="sticky top-[var(--safe-top)] z-20 -mx-4 mb-5 border-b border-line bg-canvas/90 px-4 backdrop-blur-md max-sm:mb-3 max-sm:bg-canvas max-sm:backdrop-blur-none sm:top-[calc(3.5rem+var(--safe-top))] sm:-mx-6 sm:px-6 lg:hidden" aria-label={m['settings.nav.aria_label']()}>
	<div class="py-2 sm:hidden">
		<select
			aria-label={m['settings.nav.aria_label']()}
			value={tab}
			onchange={(e) => goto(`/settings/${e.currentTarget.value}`)}
			class="h-11 w-full min-w-0 rounded-lg border border-line-strong bg-surface px-3 text-sm font-semibold text-ink"
		>
			{#each tabs as id (id)}
				<option value={id}>{tabLabel(id)}</option>
			{/each}
		</select>
	</div>
	<ul class="flex flex-wrap gap-1.5 py-2 max-sm:hidden">
		{#each tabs as id (id)}
			<li class="min-w-0">
				<a
					href={withBase(`/settings/${id}`)}
					data-tab={id}
					class={`inline-flex h-10 items-center rounded-full border px-3.5 text-[0.8125rem] font-semibold transition-colors ${tab === id ? 'border-line-strong bg-surface-2 text-ink' : 'border-line text-ink-2 hover:text-ink'}`}
					aria-current={tab === id ? 'page' : undefined}
				>
					{tabLabel(id)}
				</a>
			</li>
		{/each}
	</ul>
</nav>

<div class="lg:grid lg:grid-cols-[14rem_minmax(0,1fr)] lg:gap-10">
	<aside class="hidden lg:block">
		<div class="sticky top-20">
			{@render searchBox('settings-search')}
			<nav class="mt-4" aria-label={m['settings.nav.aria_label']()}>
				<ul class="space-y-0.5 text-sm">
					{#each tabs as id (id)}
						{@const Icon = ICONS[id]}
						<li>
							<a
								href={withBase(`/settings/${id}`)}
								class={`flex h-10 items-center gap-2.5 rounded-md px-2.5 transition-colors hover:bg-surface-2 hover:text-ink ${tab === id ? 'bg-surface-2 font-semibold text-ink' : 'text-ink-2'}`}
								aria-current={tab === id ? 'page' : undefined}
							>
								<Icon class="size-4 shrink-0" aria-hidden="true" />
								{tabLabel(id)}
							</a>
						</li>
					{/each}
				</ul>
			</nav>
		</div>
	</aside>

	<div bind:this={column} class="grid min-w-0 content-start gap-6 max-sm:gap-3 [&_section[id]]:scroll-mt-20 sm:[&_section[id]]:scroll-mt-32 lg:[&_section[id]]:scroll-mt-20">
		<h2 class="sr-only">{tabLabel(tab)}</h2>
		{#key tab}
			{#each sections as Section, i (i)}
				<div class="min-w-0 rise-in" style={`--rise-delay: ${i * 40}ms`}><Section /></div>
			{/each}
		{/key}
	</div>
</div>
