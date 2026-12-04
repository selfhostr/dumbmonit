<script lang="ts">
	/**
	 * Settings → System → SNMPv3 trap users: who may send SNMPv3 traps to the
	 * receiver. Each user has an authentication protocol (SHA or SHA-2) and
	 * password, and optionally a privacy protocol (AES-128, AES-192, AES-256
	 * with either key extension, legacy DES) and password (authPriv). The
	 * passwords are encrypted on the server and never shown again; a change
	 * applies to the receiver at once. Below the users, the receiver's engine
	 * ID, which SNMPv3 informs are keyed on. Administrators only: the caller
	 * decides.
	 */
	import { Pencil, Plus } from 'lucide-svelte';
	import {
		createTrapUser,
		deleteTrapUser,
		getTrapEngine,
		listTrapUsers,
		updateTrapUser,
		type TrapAuthProtocol,
		type TrapPrivProtocol,
		type TrapUser,
		type TrapUserPayload
	} from '#lib/api/index.js';
	import { Button, Confirm, ErrorNotice, Field, Panel, Plate, Skeleton, Toggle } from '#lib/ui/index.js';
	import { m } from '#lib/paraglide/messages.js';

	const PROTOCOLS: { id: TrapAuthProtocol; label: string }[] = [
		{ id: 'sha', label: 'SHA-1' },
		{ id: 'sha224', label: 'SHA-224' },
		{ id: 'sha256', label: 'SHA-256' },
		{ id: 'sha384', label: 'SHA-384' },
		{ id: 'sha512', label: 'SHA-512' }
	];

	const PRIV_PROTOCOLS: { id: TrapPrivProtocol; label: () => string }[] = [
		{ id: 'aes', label: () => 'AES-128' },
		{ id: 'aes192', label: () => m.settings_trapusers_priv_blumenthal({ protocol: 'AES-192' }) },
		{ id: 'aes192c', label: () => m.settings_trapusers_priv_reeder({ protocol: 'AES-192' }) },
		{ id: 'aes256', label: () => m.settings_trapusers_priv_blumenthal({ protocol: 'AES-256' }) },
		{ id: 'aes256c', label: () => m.settings_trapusers_priv_reeder({ protocol: 'AES-256' }) },
		{ id: 'des', label: () => m.settings_trapusers_priv_legacy({ protocol: 'DES' }) }
	];

	let users = $state<TrapUser[]>([]);
	let engineId = $state<string | null>(null);
	let loading = $state(true);
	let error = $state<unknown>(null);
	let actionError = $state<unknown>(null);

	let editing = $state<number | null>(null);
	let formOpen = $state(false);
	let name = $state('');
	let protocol = $state<TrapAuthProtocol>('sha256');
	let authPassword = $state('');
	let privacy = $state(true);
	let privProtocol = $state<TrapPrivProtocol>('aes');
	let privPassword = $state('');
	let saving = $state(false);

	const editedPrivacy = $derived(editing !== null && !!users.find((u) => u.id === editing)?.priv_protocol);

	async function load(signal?: AbortSignal) {
		loading = true;
		error = null;
		try {
			users = await listTrapUsers(signal);
		} catch (cause) {
			if (cause instanceof DOMException && cause.name === 'AbortError') return;
			error = cause;
		} finally {
			loading = false;
		}
	}

	async function loadEngine(signal?: AbortSignal) {
		try {
			engineId = (await getTrapEngine(signal)).engine_id;
		} catch {
			// Informational only: the users stay usable without it.
			engineId = null;
		}
	}

	$effect(() => {
		const controller = new AbortController();
		void load(controller.signal);
		void loadEngine(controller.signal);
		return () => controller.abort();
	});

	function protocolLabel(id: string): string {
		return PROTOCOLS.find((p) => p.id === id)?.label ?? id;
	}

	function privLabel(id: string): string {
		return PRIV_PROTOCOLS.find((p) => p.id === id)?.label() ?? id;
	}

	function openNew() {
		editing = null;
		name = '';
		protocol = 'sha256';
		authPassword = '';
		privacy = true;
		privProtocol = 'aes';
		privPassword = '';
		actionError = null;
		formOpen = true;
	}

	function openEdit(user: TrapUser) {
		editing = user.id;
		name = user.name;
		protocol = user.auth_protocol;
		authPassword = '';
		privacy = user.priv_protocol !== '';
		privProtocol = user.priv_protocol || 'aes';
		privPassword = '';
		actionError = null;
		formOpen = true;
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		actionError = null;
		const payload: TrapUserPayload = { name: name.trim(), auth_protocol: protocol, privacy };
		if (authPassword) payload.auth_password = authPassword;
		if (privacy) payload.priv_protocol = privProtocol;
		if (privacy && privPassword) payload.priv_password = privPassword;
		try {
			users = editing === null ? await createTrapUser(payload) : await updateTrapUser(editing, payload);
			formOpen = false;
			authPassword = '';
			privPassword = '';
		} catch (cause) {
			actionError = cause;
		} finally {
			saving = false;
		}
	}

	async function remove(user: TrapUser): Promise<boolean> {
		actionError = null;
		try {
			await deleteTrapUser(user.id);
			users = users.filter((item) => item.id !== user.id);
			return true;
		} catch (cause) {
			actionError = cause;
			return false;
		}
	}
</script>

<Panel id="trap-users" title={m.settings_trapusers_title()} description={m.settings_trapusers_description()}>
	{#if error}
		<ErrorNotice {error} title={m.settings_trapusers_load_error()} onretry={() => void load()} />
	{:else if loading}
		<Skeleton class="h-10 w-full" rows={2} />
	{:else}
		<div class="grid gap-4">
			{#if users.length === 0}
				<p class="text-sm text-ink-2">{m.settings_trapusers_empty()}</p>
			{:else}
				<ul class="grid gap-2">
					{#each users as user (user.id)}
						<li class="flex flex-wrap items-center justify-between gap-2 rounded-lg border border-line p-3">
							<div class="flex min-w-0 flex-wrap items-center gap-2">
								<code class="font-mono text-sm font-semibold break-all text-ink">{user.name}</code>
								<span class="text-sm text-ink-2">{protocolLabel(user.auth_protocol)}</span>
								<Plate
									tone={user.priv_protocol ? 'signal' : 'muted'}
									label={user.priv_protocol ? m.settings_trapusers_auth_priv() : m.settings_trapusers_auth_no_priv()}
								/>
								{#if user.priv_protocol}
									<span class="text-sm text-ink-2">{privLabel(user.priv_protocol)}</span>
								{/if}
							</div>
							<div class="flex flex-wrap items-center gap-2">
								<Button size="sm" variant="ghost" class="h-10 sm:h-8" onclick={() => openEdit(user)}>
									<Pencil class="size-3.5" aria-hidden="true" />
									{m.settings_trapusers_edit()}
								</Button>
								<Confirm confirmLabel={m.settings_trapusers_delete_confirm()} onconfirm={() => remove(user)} class="h-10 sm:h-8">
									{m.settings_trapusers_delete()}
								</Confirm>
							</div>
						</li>
					{/each}
				</ul>
			{/if}

			{#if formOpen}
				<form class="rise-in grid gap-3 rounded-[var(--radius-card)] border border-line p-3" onsubmit={save}>
					<div class="grid gap-3 sm:grid-cols-2">
						<Field label={m.settings_trapusers_name()} for="trap-user-name">
							<input id="trap-user-name" class="input font-mono" maxlength="32" spellcheck="false" autocomplete="off" required bind:value={name} />
						</Field>
						<Field label={m.settings_trapusers_protocol()} for="trap-user-protocol">
							<select id="trap-user-protocol" class="input" bind:value={protocol}>
								{#each PROTOCOLS as item (item.id)}
									<option value={item.id}>{item.label}</option>
								{/each}
							</select>
						</Field>
					</div>
					<Field
						label={m.settings_trapusers_auth_password()}
						for="trap-user-auth"
						help={editing !== null ? m.settings_trapusers_password_keep() : m.settings_trapusers_password_help()}
					>
						<input
							id="trap-user-auth"
							class="input"
							type="password"
							minlength="8"
							maxlength="256"
							autocomplete="new-password"
							required={editing === null}
							bind:value={authPassword}
						/>
					</Field>
					<Field label={m.settings_trapusers_privacy()} for="trap-user-privacy" help={m.settings_trapusers_privacy_help()} inline>
						<Toggle id="trap-user-privacy" bind:checked={privacy} label={m.settings_trapusers_privacy()} />
					</Field>
					{#if privacy}
						<Field label={m.settings_trapusers_priv_protocol()} for="trap-user-priv-protocol" help={m.settings_trapusers_priv_protocol_help()}>
							<select id="trap-user-priv-protocol" class="input" bind:value={privProtocol}>
								{#each PRIV_PROTOCOLS as item (item.id)}
									<option value={item.id}>{item.label()}</option>
								{/each}
							</select>
						</Field>
						<Field
							label={m.settings_trapusers_priv_password()}
							for="trap-user-priv"
							help={editedPrivacy ? m.settings_trapusers_password_keep() : m.settings_trapusers_password_help()}
						>
							<input
								id="trap-user-priv"
								class="input"
								type="password"
								minlength="8"
								maxlength="256"
								autocomplete="new-password"
								required={!editedPrivacy}
								bind:value={privPassword}
							/>
						</Field>
					{/if}
					{#if actionError}<ErrorNotice error={actionError} title={m.settings_trapusers_action_error()} />{/if}
					<div class="flex flex-wrap items-center gap-2">
						<Button type="submit" variant="secondary" loading={saving}>{m.settings_trapusers_save()}</Button>
						<Button variant="ghost" onclick={() => (formOpen = false)}>{m.settings_trapusers_cancel()}</Button>
					</div>
				</form>
			{:else}
				{#if actionError}<ErrorNotice error={actionError} title={m.settings_trapusers_action_error()} />{/if}
				<div>
					<Button variant="ghost" onclick={openNew}>
						<Plus class="size-4" aria-hidden="true" />
						{m.settings_trapusers_add()}
					</Button>
				</div>
			{/if}

			{#if engineId}
				<div class="grid gap-1 border-t border-line pt-3">
					<p class="text-sm font-medium text-ink">{m.settings_trapusers_engine_title()}</p>
					<code class="font-mono text-sm break-all text-ink select-all">{engineId}</code>
					<p class="text-sm text-ink-2">{m.settings_trapusers_engine_help()}</p>
				</div>
			{/if}
		</div>
	{/if}
</Panel>
