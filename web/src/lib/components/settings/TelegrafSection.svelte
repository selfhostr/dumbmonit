<script lang="ts">
	/**
	 * Settings → Telegraf: ingestion tokens (created here, shown once, revoked
	 * here), a ready-to-paste output for telegraf.conf, and the table that sends
	 * a Telegraf `host` tag to a device when names do not match. Hosts refused
	 * for want of a device are listed with a shortcut to map them.
	 * Administrators only: the caller decides whether to render it.
	 */
	import { KeyRound, Plus, Trash2 } from 'lucide-svelte';
	import { page } from '$app/state';
	import {
		createTelegrafToken,
		getTelegrafHosts,
		listTargets,
		listTelegrafTokens,
		revokeTelegrafToken,
		saveTelegrafHosts,
		type Target,
		type TelegrafHostMapping,
		type TelegrafToken,
		type TelegrafUnmatched
	} from '#lib/api/index.js';
	import { formatDateTime } from '#lib/format.js';
	import { Button, Confirm, CopyBlock, ErrorNotice, Field, Panel, Plate, Skeleton } from '#lib/ui/index.js';
	import { m } from '#lib/paraglide/messages.js';

	let tokens = $state<TelegrafToken[]>([]);
	let mappings = $state<TelegrafHostMapping[]>([]);
	let saved = $state<string>('[]');
	let unmatched = $state<TelegrafUnmatched[]>([]);
	let devices = $state<Target[]>([]);
	let loading = $state(true);
	let error = $state<unknown>(null);
	let actionError = $state<unknown>(null);
	/** Secret of the token just created: kept in memory only, until the page is left. */
	let secret = $state<string | null>(null);
	let name = $state('');
	let creating = $state(false);
	let saving = $state(false);
	let savedOk = $state(false);

	const endpoint = $derived(`${page.url.origin}/api/telegraf`);
	const snippet = $derived(
		`[[outputs.influxdb_v2]]\n  urls = ["${endpoint}"]\n  token = "${secret ?? 'dmi_...'}"\n  organization = "dumbmonit"\n  bucket = "telegraf"`
	);
	const dirty = $derived(JSON.stringify(mappings) !== saved);
	const sortedDevices = $derived([...devices].sort((a, b) => a.name.localeCompare(b.name)));

	function fillHosts(hosts: TelegrafHostMapping[], list: TelegrafUnmatched[]) {
		mappings = hosts.map((item) => ({ ...item }));
		saved = JSON.stringify(mappings);
		unmatched = list;
	}

	async function load(signal?: AbortSignal) {
		loading = true;
		error = null;
		try {
			const [tokenList, hosts, targets] = await Promise.all([listTelegrafTokens(signal), getTelegrafHosts(signal), listTargets(signal)]);
			tokens = tokenList;
			devices = targets;
			fillHosts(hosts.hosts, hosts.unmatched);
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

	async function create(event: SubmitEvent) {
		event.preventDefault();
		creating = true;
		actionError = null;
		try {
			const created = await createTelegrafToken(name.trim());
			const { secret: shown, ...token } = created;
			secret = shown;
			tokens = [...tokens, token];
			name = '';
		} catch (cause) {
			actionError = cause;
		} finally {
			creating = false;
		}
	}

	async function revoke(token: TelegrafToken): Promise<boolean> {
		actionError = null;
		try {
			await revokeTelegrafToken(token.id);
			tokens = tokens.filter((item) => item.id !== token.id);
			return true;
		} catch (cause) {
			actionError = cause;
			return false;
		}
	}

	function addMapping(host = '') {
		mappings = [...mappings, { host, target_id: sortedDevices[0]?.id ?? 0 }];
		savedOk = false;
	}

	function removeMapping(index: number) {
		mappings = mappings.filter((_, at) => at !== index);
		savedOk = false;
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		savedOk = false;
		actionError = null;
		try {
			const reply = await saveTelegrafHosts(mappings.filter((item) => item.host.trim() !== ''));
			fillHosts(reply.hosts, reply.unmatched);
			savedOk = true;
		} catch (cause) {
			actionError = cause;
		} finally {
			saving = false;
		}
	}
</script>

<Panel id="telegraf" title={m.settings_telegraf_title()} description={m.settings_telegraf_description()}>
	{#if error}
		<ErrorNotice {error} title={m.settings_telegraf_load_error()} onretry={() => void load()} />
	{:else if loading}
		<Skeleton class="h-10 w-full" rows={4} />
	{:else}
		<div class="grid gap-6">
			<div>
				<p class="mb-1.5 text-sm font-semibold text-ink">{m.settings_telegraf_url()}</p>
				<CopyBlock value={endpoint} label={m.settings_telegraf_copy_url()} />
				<p class="mt-1.5 text-sm text-ink-2">{m.settings_telegraf_url_help()}</p>
			</div>

			<section class="grid gap-3" aria-labelledby="telegraf-tokens-heading">
				<h3 id="telegraf-tokens-heading" class="text-sm font-semibold text-ink">{m.settings_telegraf_tokens()}</h3>
				{#if secret}
					<div class="rise-in grid gap-2 rounded-[var(--radius-card)] border border-advisory/40 bg-advisory-soft p-3" role="status">
						<p class="text-sm font-semibold text-ink">{m.settings_telegraf_token_once()}</p>
						<CopyBlock value={secret} label={m.settings_telegraf_copy_token()} />
					</div>
				{/if}
				{#if tokens.length === 0}
					<p class="text-sm text-ink-2">{m.settings_telegraf_no_tokens()}</p>
				{:else}
					<ul class="grid gap-2">
						{#each tokens as token (token.id)}
							<li class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-line p-3">
								<div class="min-w-0">
									<p class="truncate text-sm font-medium text-ink">{token.name}</p>
									<p class="text-xs break-words text-ink-2">
										<code>{token.prefix}…</code>
										· {m.settings_telegraf_token_created({ date: formatDateTime(token.created_at), user: token.created_by })}
									</p>
									<p class="text-xs text-ink-2">
										{#if token.last_used_at}
											{m.settings_telegraf_token_used({ date: formatDateTime(token.last_used_at) })}
										{:else}
											{m.settings_telegraf_token_unused()}
										{/if}
									</p>
								</div>
								<Confirm size="md" confirmLabel={m.settings_telegraf_revoke_confirm()} onconfirm={() => revoke(token)}>
									{m.settings_telegraf_revoke()}
								</Confirm>
							</li>
						{/each}
					</ul>
				{/if}
				<form class="flex flex-wrap items-end gap-2" onsubmit={create}>
					<Field label={m.settings_telegraf_token_name()} for="telegraf-token-name" class="min-w-0 flex-1">
						<input id="telegraf-token-name" class="input" maxlength="80" placeholder={m.settings_telegraf_token_name_placeholder()} bind:value={name} />
					</Field>
					<Button type="submit" variant="secondary" loading={creating}>
						<KeyRound class="size-4" aria-hidden="true" />
						{m.settings_telegraf_create()}
					</Button>
				</form>
			</section>

			<section class="grid gap-2" aria-labelledby="telegraf-snippet-heading">
				<h3 id="telegraf-snippet-heading" class="text-sm font-semibold text-ink">{m.settings_telegraf_snippet()}</h3>
				<p class="text-sm text-ink-2">{m.settings_telegraf_snippet_help()}</p>
				<CopyBlock value={snippet} label={m.settings_telegraf_copy_snippet()} />
			</section>

			<form class="grid gap-3" aria-labelledby="telegraf-hosts-heading" onsubmit={save}>
				<h3 id="telegraf-hosts-heading" class="text-sm font-semibold text-ink">{m.settings_telegraf_hosts()}</h3>
				<p class="text-sm text-ink-2">{m.settings_telegraf_hosts_help()}</p>
				{#if unmatched.length > 0}
					<div class="grid gap-2 rounded-[var(--radius-card)] border border-advisory/40 bg-advisory-soft p-3">
						<p class="text-sm font-semibold text-ink">{m.settings_telegraf_unmatched()}</p>
						<ul class="grid gap-1">
							{#each unmatched as item (item.host)}
								<li class="flex flex-wrap items-center justify-between gap-2 text-sm">
									<span class="min-w-0 break-words text-ink">
										<code>{item.host}</code>
										<span class="text-ink-2">· {m.settings_telegraf_unmatched_line({ count: item.lines, date: formatDateTime(new Date(item.last_seen_ms)) })}</span>
									</span>
									{#if !mappings.some((row) => row.host.trim().toLowerCase() === item.host)}
										<Button size="sm" variant="secondary" disabled={sortedDevices.length === 0} onclick={() => addMapping(item.host)}>
											{m.settings_telegraf_map()}
										</Button>
									{/if}
								</li>
							{/each}
						</ul>
					</div>
				{/if}
				{#if mappings.length === 0}
					<p class="text-sm text-ink-2">{m.settings_telegraf_no_mappings()}</p>
				{/if}
				{#each mappings as row, index (index)}
					<div class="grid gap-2 rounded-lg border border-line p-3 sm:grid-cols-[1fr_1fr_auto] sm:items-end">
						<Field label={m.settings_telegraf_host()} for={`telegraf-host-${index}`}>
							<input id={`telegraf-host-${index}`} class="input" maxlength="253" spellcheck="false" bind:value={row.host} oninput={() => (savedOk = false)} />
						</Field>
						<Field label={m.settings_telegraf_device()} for={`telegraf-device-${index}`}>
							<select id={`telegraf-device-${index}`} class="input" bind:value={row.target_id} onchange={() => (savedOk = false)}>
								{#each sortedDevices as device (device.id)}
									<option value={device.id}>{device.name} ({device.kind})</option>
								{/each}
							</select>
						</Field>
						<button
							type="button"
							class="inline-flex size-10 items-center justify-center justify-self-end rounded-md text-ink-3 hover:bg-surface-2 hover:text-ink"
							aria-label={m.settings_telegraf_remove({ host: row.host || '…' })}
							onclick={() => removeMapping(index)}
						>
							<Trash2 class="size-4" aria-hidden="true" />
						</button>
					</div>
				{/each}
				{#if actionError}<ErrorNotice error={actionError} title={m.settings_telegraf_action_error()} />{/if}
				<div class="flex flex-wrap items-center gap-2" aria-live="polite">
					<Button variant="ghost" disabled={sortedDevices.length === 0} onclick={() => addMapping()}>
						<Plus class="size-4" aria-hidden="true" />
						{m.settings_telegraf_add()}
					</Button>
					<Button type="submit" variant="secondary" loading={saving} success={savedOk} disabled={!dirty}>{m.settings_telegraf_save()}</Button>
					{#if savedOk && !dirty}<Plate tone="signal" label={m.settings_telegraf_saved()} draw />{/if}
				</div>
			</form>
		</div>
	{/if}
</Panel>
