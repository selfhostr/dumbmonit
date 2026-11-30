<script lang="ts">
	import { withBase } from '#lib/paths.js';
	/**
	 * Strip for administrators when the server finds SQLite too small for this
	 * instance (size, number of monitors, lock contention, high availability):
	 * PostgreSQL is recommended, with a link to Settings → Database. Dismissed
	 * per browser and per set of reasons: a new reason shows it again.
	 */
	import { Database } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { getDatabaseStatus } from '#lib/api/database.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { dismissKey, displayReasons, type DatabaseReason } from './database.js';

	let reasons = $state<string[] | null>(null);
	let dismissed = $state(false);

	const admin = $derived(auth.canUseApi && auth.isAdmin && !auth.demo && !auth.scoped);

	$effect(() => {
		if (!admin) return;
		const controller = new AbortController();
		getDatabaseStatus(controller.signal)
			.then((status) => {
				const suggest = status.recommendation.suggest_postgres && !status.managed_by_env && status.engine === 'sqlite';
				reasons = suggest ? status.recommendation.reasons : null;
			})
			.catch(() => {
				reasons = null;
			});
		return () => controller.abort();
	});

	$effect(() => {
		if (reasons === null) return;
		try {
			dismissed = localStorage.getItem(dismissKey(reasons)) === '1';
		} catch {
			dismissed = false;
		}
	});

	function dismiss() {
		dismissed = true;
		if (reasons === null) return;
		try {
			localStorage.setItem(dismissKey(reasons), '1');
		} catch {
			// Storage blocked: dismissed until the next load.
		}
	}

	function reasonText(code: DatabaseReason): string {
		switch (code) {
			case 'database_size':
				return m.database_reason_sqlite_size();
			case 'monitor_count':
				return m.database_reason_monitors();
			case 'lock_contention':
				return m.database_reason_lock_contention();
			case 'high_availability':
				return m.database_reason_ha();
		}
	}

	const known = $derived(reasons === null ? [] : displayReasons(reasons));
	const text = $derived(known.length ? m.database_banner_text_reasons({ reasons: known.map(reasonText).join(m.database_reason_separator()) }) : m.database_banner_text());
	const link = 'inline-flex min-h-10 items-center rounded-md px-2 font-semibold text-signal-ink underline-offset-2 hover:underline';
</script>

{#if reasons !== null && !dismissed}
	<div role="status" class="border-b border-line bg-surface-2 text-[0.8125rem]">
		<div class="mx-auto flex max-w-7xl flex-wrap items-center gap-x-3 gap-y-1 px-4 py-1.5 sm:px-6">
			<p class="flex min-w-0 flex-1 items-start gap-2 text-ink">
				<Database class="mt-0.5 size-4 shrink-0 text-ink-2" aria-hidden="true" />
				<span class="min-w-0">{text}</span>
			</p>
			<div class="flex flex-wrap items-center gap-1">
				<a class={link} href={withBase('/settings/system#database')}>{m.database_banner_open()}</a>
				<button type="button" class="inline-flex min-h-10 items-center rounded-md px-2 text-ink-2 hover:bg-surface hover:text-ink" onclick={dismiss}>
					{m.database_banner_dismiss()}
				</button>
			</div>
		</div>
	</div>
{/if}
