<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	import '../app.css';
	import type { Component } from 'svelte';
	import { page } from '$app/state';
	import { onNavigate } from '$app/navigation';
	import { goto } from '#lib/navigation.js';
	import { routePath } from '#lib/paths.js';
	import { theme } from '#lib/stores/theme.svelte.js';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';
	import { featuresStore } from '#lib/stores/features.svelte.js';
	import { palette } from '#lib/stores/palette.svelte.js';
	import { auth, safeDestination, isPublicRoute, isStandaloneRoute } from '#lib/stores/auth.svelte.js';
	import EnterpriseShell from '#lib/components/shell/EnterpriseShell.svelte';
	import { instanceStore } from '#lib/stores/instance.svelte.js';
	import VersionTag from '#lib/components/VersionTag.svelte';
	import Logo from '#lib/components/Logo.svelte';
	import DemoBanner from '#lib/components/demo/DemoBanner.svelte';
	import CleartextBanner from '#lib/components/security/CleartextBanner.svelte';
	import DatabaseBanner from '#lib/components/settings/DatabaseBanner.svelte';
	import DemoNotice from '#lib/components/demo/DemoNotice.svelte';
	import Tour from '#lib/components/demo/Tour.svelte';
	import WhatsNew from '#lib/components/WhatsNew.svelte';
	import UpgradeNotes from '#lib/components/UpgradeNotes.svelte';
	import DismissToast from '#lib/components/alerts/DismissToast.svelte';
	import { demo } from '#lib/stores/demo.svelte.js';
	import { calmMotion } from '#lib/ui/index.js';
	import { SHORTCUTS } from '#lib/palette/shortcuts.js';
	import { handlePageKey } from '#lib/palette/page-keys.js';
	import { displayPrefs } from '#lib/stores/prefs.svelte.js';
	import { connection } from '#lib/stores/connection.svelte.js';
	import ConnectionBanner from '#lib/components/ConnectionBanner.svelte';
	import { countsAsProblem } from '#lib/alerts-attention.js';
	import { dottedFaviconHref, withCount } from '#lib/tab-title.js';
	import { docTitle } from '#lib/stores/page-title.svelte.js';
	import { createSequenceMatcher, isTypingTarget } from '#lib/palette/logic.js';
	import { hostedStatusSlug } from '#lib/status-host.js';
	import PublicStatusPage from '#lib/components/status/PublicStatusPage.svelte';
	import TotpSetupGate from '#lib/components/security/TotpSetupGate.svelte';
	import ReauthDialog from '#lib/components/security/ReauthDialog.svelte';
	import { wallDestination } from '#lib/wall/route.js';

	let { children } = $props();

	// On a status page's own public domain the server answers nothing but that
	// page: no session, no nav, no command palette — `/` shows the page itself.
	const statusHost = hostedStatusSlug;

	// The command palette (Ctrl/⌘ K) is not mounted on `/wall`, a full-screen
	// kiosk display that owns its own Escape handling and has no use for it,
	// and is otherwise loaded only on its first open: forty-odd icons and the
	// device catalogue it searches are not worth shipping to every page.
	const onWall = $derived(routePath(page.url).startsWith('/wall'));
	let CommandPalette = $state<Component | null>(null);
	$effect(() => {
		if (statusHost || onWall || CommandPalette || !palette.isOpen) return;
		void import('#lib/components/CommandPalette.svelte').then((mod) => {
			CommandPalette = mod.default;
		});
	});
	let ShortcutHelp = $state<Component | null>(null);
	$effect(() => {
		if (statusHost || onWall || ShortcutHelp || !palette.helpOpen) return;
		void import('#lib/components/ShortcutHelp.svelte').then((mod) => {
			ShortcutHelp = mod.default;
		});
	});
	// Letter shortcuts (`g o`, `?`): never inside a text field, never over a dialog.
	const sequences = createSequenceMatcher(SHORTCUTS);
	$effect(() => {
		if (statusHost || onWall) return;
		function onKeydown(event: KeyboardEvent) {
			if (palette.matches(event)) {
				event.preventDefault();
				palette.toggle();
				return;
			}
			if (event.defaultPrevented || event.repeat || palette.isOpen || palette.helpOpen) return;
			// Never under another dialog (a confirm, a drawer…): it would navigate away behind it.
			if (document.querySelector('[aria-modal="true"], dialog[open]')) return;
			if (isTypingTarget(event.target as HTMLElement | null) || !auth.canUseApi) {
				sequences.reset();
				return;
			}
			const id = sequences.feed(event, Date.now());
			const shortcut = SHORTCUTS.find((s) => s.id === id);
			if (!shortcut) {
				// Not a sequence: a key of the current page (`/`, `j`, `k`, `a`).
				if (!id && handlePageKey(event)) event.preventDefault();
				return;
			}
			if (shortcut.admin && !auth.isAdmin) return;
			event.preventDefault();
			if (shortcut.href) void goto(shortcut.href);
			else if (shortcut.id === 'help') palette.openHelp();
		}
		window.addEventListener('keydown', onKeydown);
		return () => window.removeEventListener('keydown', onKeydown);
	});

	// Display preferences (density, reduced motion) are classes on <html>.
	$effect(() => {
		displayPrefs.apply(onWall);
	});
	// "Connection lost" banner: the browser's online state and the request layer's failures.
	$effect(() => connection.watch());

	// Tab title: `(n)` open critical alerts in front of whatever title the page
	// sets, and a red dot on the icon. Read from the alerts store the nav badge
	// already polls: no request of its own.
	const criticalCount = $derived(
		statusHost || !auth.canUseApi
			? 0
			: alertsStore.alerts.filter((a) => countsAsProblem(a) && a.severity === 'critical').length
	);
	$effect(() => {
		const count = criticalCount;
		const apply = () => {
			const next = withCount(document.title, count);
			if (next !== document.title) document.title = next;
		};
		apply();
		// Pages set their own title after this runs: stamp the count on those too.
		const observer = new MutationObserver(apply);
		observer.observe(document.head, { childList: true, subtree: true, characterData: true });
		const link = document.querySelector<HTMLLinkElement>('link[rel="icon"]');
		const original = link?.dataset.dmHref ?? link?.getAttribute('href') ?? null;
		if (link && original) {
			link.dataset.dmHref = original;
			link.setAttribute('href', count > 0 ? dottedFaviconHref() : original);
		}
		return () => observer.disconnect();
	});

	// Printing keeps only the content on the alerts list and the public status page.
	$effect(() => {
		const path = routePath(page.url);
		const clean = !!statusHost || path.startsWith('/alerts') || path.startsWith('/s/');
		document.documentElement.toggleAttribute('data-print-clean', clean);
	});

	// The system theme can flip during a session (a status page in automatic
	// mode, or the console set to "System"). Applied again on every navigation:
	// the wall and the status pages have looks of their own.
	$effect(() => theme.watchSystem());
	$effect(() => {
		theme.apply();
	});
	// Whether the setup wizard is done; read before sign-in.
	$effect(() => {
		if (statusHost) return;
		void instanceStore.init();
	});
	// The setup wizard and the printable SLA sheet own the whole screen, outside the shell.
	const onWelcome = $derived(routePath(page.url).startsWith('/welcome') || routePath(page.url) === '/sla/print');
	// First sign-in of an administrator on a fresh instance: the setup wizard.
	// Asked once per page load; "Skip" or the last step marks it done on the server.
	let wizardOffered = false;
	$effect(() => {
		if (!auth.canUseApi || auth.totpSetupRequired || !auth.isAdmin || auth.demo || instanceStore.setupCompleted !== false) return;
		if (wizardOffered || onWelcome || onWall || isPublicRoute(routePath(page.url))) return;
		wizardOffered = true;
		void goto('/welcome', { replace: true });
	});

	// Session state is established once at startup; the global 401 handler is
	// installed here too, so no page has to know authentication exists.
	$effect(() => {
		if (statusHost) return;
		void auth.init();
	});

	const publicPath = $derived(isPublicRoute(routePath(page.url)));
	// The branch below that renders `EnterpriseShell`.
	const inShell = $derived(!statusHost && !publicPath && auth.canUseApi && !auth.totpSetupRequired && !auth.isWall && !onWelcome);

	// Three situations: fresh instance, no session, valid session.
	$effect(() => {
		if (!auth.checked) return;
		const path = routePath(page.url);
		// A public status page is the same for everyone: no redirect either way.
		if (isStandaloneRoute(path)) return;

		if (!auth.available) {
			if (isPublicRoute(path)) void goto('/', { replace: true });
			return;
		}
		if (!auth.configured) {
			if (path !== '/setup') void goto('/setup', { replace: true });
			return;
		}
		if (!auth.authenticated) {
			if (path === '/setup') {
				void goto('/login', { replace: true });
			} else if (!isPublicRoute(path)) {
				const target = path + page.url.search;
				void goto(`/login?redirect=${encodeURIComponent(target)}`, { replace: true });
			}
			return;
		}
		// Right after sign-in the account is not read yet: its role decides where it lands.
		if (!auth.user) return;
		// A wall-display account has the wall and nothing else, teams or not
		// (the server refuses the rest): every page, sign-in included, leads there.
		if (auth.isWall) {
			const to = wallDestination(path, isPublicRoute(path) ? page.url.searchParams.get('redirect') : null);
			if (to) void goto(to, { replace: true });
			return;
		}
		// An account limited by its teams has no overview or wall: devices first.
		// Its home (`/`) goes there too, unless it chose one of its dashboards
		// (the home page reads that choice and sends it on).
		if (auth.scoped && (path === '/overview' || path.startsWith('/wall'))) {
			void goto('/targets', { replace: true });
			return;
		}
		if (isPublicRoute(path)) {
			// `goto` rejects a path that matches no route since SvelteKit 3: land on `/` then.
			void goto(safeDestination(page.url.searchParams.get('redirect')), { replace: true }).catch(
				() => goto('/', { replace: true })
			);
		}
	});

	// Public demo: refused changes explain themselves, and the tour opens once
	// on the first visit (the banner reopens it).
	$effect(() => {
		if (!auth.demo || !auth.canUseApi) return;
		demo.install();
		// Only from the overview: a visitor landing on /wall (or any other page) is not
		// pulled away; the tour opens when they reach the overview.
		if (!demo.tourSeen && routePath(page.url) === '/') demo.openTour();
	});

	// Page changes cross-fade through the View Transitions API: the bars stay,
	// the page underneath leaves in 120 ms and the next one rises in. A new tab
	// of the same page (`?tab=`) only cross-fades, shorter; any other step
	// inside a page (`?kind=`, `#section`) swaps at once. Never under reduced
	// motion or where the API is missing.
	onNavigate((navigation) => {
		if (typeof document === 'undefined' || !('startViewTransition' in document)) return;
		if (!navigation.from || !navigation.to) return;
		const samePage = navigation.from.url.pathname === navigation.to.url.pathname;
		const tabChange =
			samePage && navigation.from.url.searchParams.get('tab') !== navigation.to.url.searchParams.get('tab');
		if (samePage && !tabChange) return;
		// Wall mode covers the bars with its own overlay: a captured bar would
		// float above it for the length of the fade.
		if ([navigation.from, navigation.to].some((end) => routePath(end.url).startsWith('/wall'))) return;
		// Phones swap pages at once: a full-screen snapshot cross-fade costs more than it shows.
		if (calmMotion()) return;
		const root = document.documentElement;
		if (tabChange) root.dataset.vt = 'tab';
		else delete root.dataset.vt;
		return new Promise<void>((resolve) => {
			const transition = document.startViewTransition(async () => {
				resolve();
				// A cancelled navigation just ends the fade; it is not an error here.
				await navigation.complete.catch(() => {});
			});
			// A transition skipped by the next click rejects these: nothing to report.
			transition.ready.catch(() => {});
			transition.finished.catch(() => {}).finally(() => {
				if (tabChange) delete root.dataset.vt;
			});
		});
	});

	// A wall-display account never gets the shell, which would otherwise read the
	// instance name for the wall's heading.
	$effect(() => {
		if (statusHost || !auth.canUseApi || !auth.isWall) return;
		void instanceStore.loadSettings();
	});

	// Which optional modules are on (Settings → System → Modules), for the rail, the tabs and the pages.
	$effect(() => {
		if (statusHost || !auth.canUseApi || auth.totpSetupRequired) return;
		void featuresStore.load();
	});

	// The alert count is shared by the whole app; it only polls once a session exists.
	$effect(() => {
		// Held at two-factor enrolment, every other route answers 403: nothing to poll.
		if (statusHost || !auth.canUseApi || auth.totpSetupRequired) return;
		return alertsStore.startPolling();
	});
</script>

<svelte:head>
	<title>{docTitle('')}</title>
</svelte:head>

<div class="flex min-h-dvh flex-col pr-[var(--safe-right)] pl-[var(--safe-left)] max-sm:pt-[var(--safe-top)]">
	<!-- Opaque strip under the status bar: pages scroll beneath it, never behind the clock. -->
	<div class="pointer-events-none fixed inset-x-0 top-0 z-[45] h-[var(--safe-top)] bg-canvas" aria-hidden="true"></div>
	{#if statusHost}
		{#if routePath(page.url) === '/'}
			<PublicStatusPage slug={statusHost} />
		{:else}
			{@render children()}
		{/if}
	{:else if publicPath}
		{#if !routePath(page.url).startsWith('/s/')}
			<!-- Sign-in and first setup: a password is about to be typed. -->
			<CleartextBanner />
		{/if}
		{@render children()}
	{:else if !auth.canUseApi}
		<main class="flex flex-1 flex-col items-center justify-center gap-4 px-4 py-16">
			<Logo class="size-10 animate-pulse" />
			<p class="text-sm text-ink-2">
				{auth.checked ? m.app_layout_signing_in() : m.app_layout_checking()}
			</p>
		</main>
	{:else if auth.totpSetupRequired}
		<!-- The instance policy requires two-factor first: the server refuses everything else. -->
		<CleartextBanner />
		<TotpSetupGate />
	{:else if auth.isWall}
		<!-- A wall display: the wall alone, no shell, no palette, no notes (the layout guard keeps it on /wall). -->
		{#if onWall}
			{@render children()}
		{/if}
	{:else}
		{#snippet banners()}
			{#if auth.demo}
				<DemoBanner />
			{/if}
			{#if !onWall}
				<CleartextBanner />
				<DatabaseBanner />
			{/if}
		{/snippet}
		{#if onWelcome}
			{@render banners()}
			{@render children()}
		{:else}
			<!-- Banners go in the page column: above the shell they would push the rail's foot off screen. -->
			<EnterpriseShell banner={banners}>{@render children()}</EnterpriseShell>
		{/if}
		{#if CommandPalette && !onWall}
			<CommandPalette />
		{/if}
		{#if ShortcutHelp && !onWall}
			<ShortcutHelp />
		{/if}
		{#if !onWall}
			<DismissToast />
		{/if}
		<!-- Password asked again before a sensitive action (403 `reauth_required`). -->
		<ReauthDialog />
		{#if !onWall}
			{#if !auth.demo}
				<WhatsNew />
				<UpgradeNotes />
			{/if}
		{/if}
		{#if auth.demo}
			<Tour />
		{/if}
	{/if}
	{#if auth.demo}
		<DemoNotice />
	{/if}
	{#if !onWall}
		<ConnectionBanner />
	{/if}
	<!-- Inside the shell the tag sits in the page column (see EnterpriseShell): under the shell it would shorten the rail's sticky course. -->
	{#if !onWall && !statusHost && !routePath(page.url).startsWith('/status') && !routePath(page.url).startsWith('/s/') && !inShell}
		<VersionTag />
	{/if}
</div>
