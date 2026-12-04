<script lang="ts">
	/**
	 * Settings → System → Database (administrators): which engine holds the
	 * monitors, alerts and accounts, and a guided move between SQLite and
	 * PostgreSQL. The move is scheduled, then runs at the next start: the data is
	 * copied and the copy verified, the old database stays untouched. When the
	 * engine is fixed by `DUMBMONIT_DATABASE_URL`, only an explanation shows.
	 */
	import { m } from '#lib/paraglide/messages.js';
	import {
		cancelDatabaseSwitch,
		getDatabaseStatus,
		restartServer,
		scheduleDatabaseSwitch,
		testDatabase,
		waitForServer
	} from '#lib/api/database.js';
	import type { DatabaseStatus, DatabaseTestResult } from '#lib/api/types.js';
	import { formatBinaryBytes, formatDateTime, formatGroupedCount } from '#lib/format.js';
	import { Button, DocLink, ErrorNotice, Field, Panel, Plate, Skeleton } from '#lib/ui/index.js';
	import PasswordInput from './PasswordInput.svelte';

	const DOC = 'install/postgresql/';
	const NAMES = { sqlite: 'SQLite', postgres: 'PostgreSQL' } as const;
	const name = (engine: string): string => (engine === 'sqlite' || engine === 'postgres' ? NAMES[engine] : engine);

	let view = $state<DatabaseStatus | null>(null);
	let loading = $state(true);
	let error = $state<unknown>(null);

	let url = $state('');
	let password = $state('');
	let tested = $state<DatabaseTestResult | null>(null);
	let testing = $state(false);
	let busy = $state(false);
	let restarting = $state(false);
	let testError = $state<unknown>(null);
	let actionError = $state<unknown>(null);

	async function load(signal?: AbortSignal) {
		loading = true;
		error = null;
		try {
			view = await getDatabaseStatus(signal);
		} catch (cause) {
			if (cause instanceof DOMException && cause.name === 'AbortError') return;
			error = cause;
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		const controller = new AbortController();
		void load(controller.signal);
		return () => controller.abort();
	});

	async function test(event: SubmitEvent) {
		event.preventDefault();
		if (!url.trim() || testing) return;
		testing = true;
		testError = null;
		tested = null;
		try {
			tested = await testDatabase(url.trim());
		} catch (cause) {
			testError = cause;
		} finally {
			testing = false;
		}
	}

	const onSqlite = $derived(view?.engine === 'sqlite');
	const target = $derived(onSqlite ? 'postgres' : 'sqlite');
	const canMove = $derived(!busy && password.length > 0 && (!onSqlite || tested?.ok === true));

	async function schedule(event: SubmitEvent) {
		event.preventDefault();
		if (!view || !canMove) return;
		busy = true;
		actionError = null;
		try {
			view = await scheduleDatabaseSwitch(onSqlite ? { to: 'postgres', url: url.trim(), password } : { to: 'sqlite', password });
			password = '';
			url = '';
			tested = null;
		} catch (cause) {
			actionError = cause;
		} finally {
			busy = false;
		}
	}

	async function cancel() {
		busy = true;
		actionError = null;
		try {
			await cancelDatabaseSwitch();
			await load();
		} catch (cause) {
			actionError = cause;
		} finally {
			busy = false;
		}
	}

	async function restart(event: SubmitEvent) {
		event.preventDefault();
		if (!password || busy) return;
		busy = true;
		actionError = null;
		try {
			await restartServer(password);
			password = '';
			restarting = true;
			await waitForServer();
			window.location.reload();
		} catch (cause) {
			actionError = cause;
			restarting = false;
		} finally {
			busy = false;
		}
	}
</script>

<Panel id="database" title={m.database_title()} description={m.database_description()}>
	{#if error}
		<ErrorNotice {error} title={m.database_read_error()} onretry={() => void load()} />
	{:else if loading && !view}
		<Skeleton class="h-32 w-full" />
	{:else if view}
		<div class="grid max-w-xl gap-4">
			<dl class="grid grid-cols-3 gap-x-4 gap-y-1 text-sm">
				<div class="min-w-0">
					<dt class="text-ink-3">{m.database_engine()}</dt>
					<dd class="font-semibold text-ink">{name(view.engine)}</dd>
				</div>
				{#if view.engine === 'sqlite'}
					<div class="min-w-0">
						<dt class="text-ink-3">{m.database_size()}</dt>
						<dd class="tnum text-ink">{formatBinaryBytes(view.sqlite_size_bytes)}</dd>
					</div>
				{/if}
				<div class="min-w-0">
					<dt class="text-ink-3">{m.database_monitors()}</dt>
					<dd class="tnum text-ink">{formatGroupedCount(view.monitors)}</dd>
				</div>
			</dl>

			{#if view.managed_by_env}
				<p class="max-w-prose text-sm text-ink-2">{m.database_env_managed()}</p>
				<DocLink page={DOC} label={m.database_doc_label()} />
			{:else}
				<p class="max-w-prose text-sm text-ink-2">{m.database_verified()}</p>

				{#if view.pending?.state === 'failed'}
					<div class="grid gap-2 rounded-[var(--radius-card)] border border-warning bg-surface p-4" role="alert">
						<div><Plate tone="warning" label={m.database_state_failed()} /></div>
						<p class="break-words text-sm text-ink">{m.database_failed({ error: view.pending.error ?? '' })}</p>
						<div>
							<Button variant="secondary" disabled={busy} onclick={() => cancel()}>{m.database_failed_dismiss()}</Button>
						</div>
					</div>
				{/if}

				{#if restarting}
					<p class="flex flex-wrap items-center gap-2 text-sm text-ink" role="status">
						<Plate tone="info" pulse label={m.database_state_restarting()} />
						{m.database_restarting()}
					</p>
				{:else if view.pending?.state === 'scheduled'}
					<form class="grid gap-3 rounded-[var(--radius-card)] border border-line bg-surface-2 p-4" onsubmit={restart}>
						<div><Plate tone="info" label={m.database_state_scheduled()} /></div>
						<p class="text-sm text-ink">{m.database_scheduled({ engine: name(view.pending.to) })}</p>
						<Field label={m.database_password()} for="database-restart-password" help={m.database_restart_password_help()}>
							<PasswordInput id="database-restart-password" bind:value={password} autocomplete="current-password" disabled={busy} />
						</Field>
						<div class="flex flex-wrap gap-3">
							<Button type="submit" variant="primary" loading={busy} disabled={!password}>{m.database_restart_now()}</Button>
							<Button variant="ghost" disabled={busy} onclick={() => cancel()}>{m.database_cancel()}</Button>
						</div>
					</form>
				{:else}
					{#if onSqlite}
						<form class="grid gap-3" onsubmit={test} novalidate>
							<Field label={m.database_url()} for="database-url" help={m.database_url_help()}>
								<input
									id="database-url"
									type="text"
									class="input font-mono"
									bind:value={url}
									oninput={() => (tested = null)}
									placeholder="postgres://user:password@host:5432/dumbmonit"
									autocomplete="off"
									autocapitalize="off"
									spellcheck="false"
									disabled={busy || testing}
								/>
							</Field>
							<div class="flex flex-wrap items-center gap-3" aria-live="polite">
								<Button type="submit" variant="secondary" loading={testing} disabled={!url.trim() || busy}>{m.database_test()}</Button>
								{#if tested?.ok}
									<Plate tone="signal" draw label={m.database_test_ok({ version: tested.server_version ?? '?' })} />
								{:else if tested}
									<Plate tone="warning" label={m.database_test_failed({ error: tested.error ?? '' })} class="max-w-full break-words" />
								{/if}
							</div>
							{#if testError}
								<ErrorNotice error={testError} title={m.database_test_error()} />
							{/if}
						</form>
					{/if}

					{#if !onSqlite || tested?.ok}
						<form class="grid gap-3" onsubmit={schedule}>
							<Field label={m.database_password()} for="database-password" help={m.database_password_help()}>
								<PasswordInput id="database-password" bind:value={password} autocomplete="current-password" disabled={busy} />
							</Field>
							<div>
								<Button type="submit" variant="primary" loading={busy} disabled={!canMove}>
									{target === 'postgres' ? m.database_move_pg() : m.database_move_sqlite()}
								</Button>
							</div>
						</form>
					{/if}
				{/if}

				{#if actionError}
					<ErrorNotice error={actionError} title={m.database_action_error()} />
				{/if}

				{#if view.last_switch}
					<p class="text-[0.8125rem] text-ink-3">
						{m.database_last_switch({
							from: name(view.last_switch.from),
							to: name(view.last_switch.to),
							date: formatDateTime(view.last_switch.at),
							rows: formatGroupedCount(view.last_switch.rows)
						})}
					</p>
				{/if}
				<DocLink page={DOC} label={m.database_doc_label()} />
			{/if}
		</div>
	{/if}
</Panel>
