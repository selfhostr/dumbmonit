<script lang="ts">
	/**
	 * Settings → System → SNMPv3 trap users: who may send SNMPv3 traps to the
	 * receiver. Each user has an authentication protocol (SHA or SHA-2) and
	 * password, and optionally an AES-128 privacy password (authPriv). The
	 * passwords are encrypted on the server and never shown again; a change
	 * applies to the receiver at once. Administrators only: the caller decides.
	 */
	import { Pencil, Plus } from 'lucide-svelte';
	import {
		createTrapUser,
		deleteTrapUser,
		listTrapUsers,
		updateTrapUser,
		type TrapAuthProtocol,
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

	let users = $state<TrapUser[]>([]);
	let loading = $state(true);
	let error = $state<unknown>(null);
	let actionError = $state<unknown>(null);

	let editing = $state<number | null>(null);
	let formOpen = $state(false);
	let name = $state('');
	let protocol = $state<TrapAuthProtocol>('sha256');
	let authPassword = $state('');
	let privacy = $state(true);
	let privPassword = $state('');
	let saving = $state(false);

	const editedPrivacy = $derived(editing !== null && users.find((u) => u.id === editing)?.priv_protocol === 'aes');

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

	$effect(() => {
		const controller = new AbortController();
		void load(controller.signal);
		return () => controller.abort();
	});

	function protocolLabel(id: string): string {
		return PROTOCOLS.find((p) => p.id === id)?.label ?? id;
	}

	function openNew() {
		editing = null;
		name = '';
		protocol = 'sha256';
		authPassword = '';
		privacy = true;
		privPassword = '';
		actionError = null;
		formOpen = true;
	}

	function openEdit(user: TrapUser) {
		editing = user.id;
		name = user.name;
		protocol = user.auth_protocol;
		authPassword = '';
		privacy = user.priv_protocol === 'aes';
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
									tone={user.priv_protocol === 'aes' ? 'signal' : 'muted'}
									label={user.priv_protocol === 'aes' ? m.settings_trapusers_auth_priv() : m.settings_trapusers_auth_no_priv()}
								/>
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
		</div>
	{/if}
</Panel>
