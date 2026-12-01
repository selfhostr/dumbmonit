<script lang="ts">
	/**
	 * Settings → Monitoring → Relay groups: several relays of one site share the
	 * monitors given to the group (Zabbix-like proxy groups). The server spreads
	 * them over the live relays, the least loaded first, hands a silent relay's
	 * monitors to the others after the failover delay, and gives a relay back its
	 * share gradually once it has stayed up as long.
	 *
	 * Composing a group decides which relays receive the credentials of which
	 * devices: administrators only (the caller decides whether to render it).
	 * Monitors join a group from their own form, under "Reached through".
	 */
	import { Pencil, Plus } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import { createRelayGroup, deleteRelayGroup, listRelayGroups, listRelays, updateRelayGroup } from '#lib/api/relay.js';
	import type { RelayAgent, RelayGroup, RelayGroupMemberStatus } from '#lib/api/types.js';
	import { Button, Confirm, DocLink, ErrorNotice, Field, Led, Panel, Skeleton } from '#lib/ui/index.js';

	/** Failover delays offered, in minutes (the server accepts 1 to 60). */
	const DELAYS = [1, 2, 5, 10, 15, 30, 60];
	const DEFAULT_DELAY_MINUTES = 2;

	let groups = $state<RelayGroup[]>([]);
	let relays = $state<RelayAgent[]>([]);
	let loading = $state(true);
	let error = $state<unknown>(null);
	let actionError = $state<unknown>(null);

	/** The group being edited: `'new'`, a group id, or nothing. */
	let editing = $state<'new' | number | null>(null);
	let name = $state('');
	let delayMinutes = $state(DEFAULT_DELAY_MINUTES);
	let members = $state<number[]>([]);
	let saving = $state(false);

	async function load(signal?: AbortSignal) {
		loading = true;
		error = null;
		try {
			const [groupList, relayList] = await Promise.all([listRelayGroups(signal), listRelays(signal)]);
			groups = groupList;
			relays = relayList;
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

	/**
	 * Relays offered in the form: agents in relay mode that are in no other group,
	 * plus the group's current members whatever their state (so they can be removed).
	 */
	const candidates = $derived.by(() => {
		const taken = new Set(groups.filter((g) => g.id !== editing).flatMap((g) => g.members.map((r) => r.agent_id)));
		const current = new Set(groups.find((g) => g.id === editing)?.members.map((r) => r.agent_id) ?? []);
		return relays
			.filter((r) => current.has(r.id) || (r.relay && !taken.has(r.id)))
			.sort((a, b) => a.name.localeCompare(b.name));
	});

	function startNew() {
		editing = 'new';
		name = '';
		delayMinutes = DEFAULT_DELAY_MINUTES;
		members = [];
		actionError = null;
	}

	function startEdit(group: RelayGroup) {
		editing = group.id;
		name = group.name;
		delayMinutes = Math.max(1, Math.round(group.failover_delay_secs / 60));
		members = group.members.map((r) => r.agent_id);
		actionError = null;
	}

	function toggleMember(id: number, on: boolean) {
		members = on ? [...members.filter((x) => x !== id), id] : members.filter((x) => x !== id);
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		if (editing === null) return;
		saving = true;
		actionError = null;
		const payload = { name: name.trim(), failover_delay_secs: delayMinutes * 60, members };
		try {
			if (editing === 'new') {
				const created = await createRelayGroup(payload);
				groups = [...groups, created].sort((a, b) => a.name.localeCompare(b.name));
			} else {
				const id = editing;
				const updated = await updateRelayGroup(id, payload);
				groups = groups.map((g) => (g.id === id ? updated : g));
			}
			editing = null;
		} catch (cause) {
			actionError = cause;
		} finally {
			saving = false;
		}
	}

	async function remove(group: RelayGroup): Promise<boolean> {
		actionError = null;
		try {
			await deleteRelayGroup(group.id);
			groups = groups.filter((g) => g.id !== group.id);
			if (editing === group.id) editing = null;
			return true;
		} catch (cause) {
			actionError = cause;
			return false;
		}
	}

	const STATUS_TONE: Record<RelayGroupMemberStatus, 'signal' | 'warning' | 'advisory' | 'ghost'> = {
		online: 'signal',
		offline: 'warning',
		not_relay: 'advisory',
		ineligible: 'ghost'
	};

	function statusLabel(status: RelayGroupMemberStatus): string {
		switch (status) {
			case 'online':
				return m.settings_relaygroups_status_online();
			case 'offline':
				return m.settings_relaygroups_status_offline();
			case 'not_relay':
				return m.settings_relaygroups_status_not_relay();
			case 'ineligible':
				return m.settings_relaygroups_status_ineligible();
		}
	}

	function relayLabel(relay: RelayAgent): string {
		return relay.site ? m.deviceform_form_relay_site({ name: relay.name, site: relay.site }) : relay.name;
	}
</script>

{#snippet editor(formId: string)}
	<form class="grid gap-3 rounded-[var(--radius-card)] border border-line p-3" onsubmit={save} aria-labelledby={`${formId}-title`}>
		<p id={`${formId}-title`} class="sr-only">{editing === 'new' ? m.settings_relaygroups_new() : m.settings_relaygroups_edit()}</p>
		<div class="grid gap-3 sm:grid-cols-2">
			<Field label={m.settings_relaygroups_name()} for={`${formId}-name`}>
				<input id={`${formId}-name`} class="input" maxlength="80" required placeholder={m.settings_relaygroups_name_placeholder()} bind:value={name} />
			</Field>
			<Field label={m.settings_relaygroups_delay()} for={`${formId}-delay`} help={m.settings_relaygroups_delay_help()}>
				<select id={`${formId}-delay`} class="input" bind:value={delayMinutes}>
					{#each DELAYS as minutes (minutes)}
						<option value={minutes}>{m.settings_relaygroups_delay_minutes({ minutes })}</option>
					{/each}
					{#if !DELAYS.includes(delayMinutes)}
						<option value={delayMinutes}>{m.settings_relaygroups_delay_minutes({ minutes: delayMinutes })}</option>
					{/if}
				</select>
			</Field>
		</div>
		<fieldset class="grid gap-1">
			<legend class="text-sm font-semibold text-ink">{m.settings_relaygroups_relays()}</legend>
			<p class="text-[0.8125rem] text-ink-2">{m.settings_relaygroups_relays_help()}</p>
			{#if candidates.length === 0}
				<p class="text-sm text-ink-2">{m.settings_relaygroups_no_relays()}</p>
			{/if}
			{#each candidates as relay (relay.id)}
				<label class="flex min-h-10 items-center gap-3 text-sm text-ink">
					<input
						type="checkbox"
						class="size-4 accent-[var(--color-signal)]"
						checked={members.includes(relay.id)}
						onchange={(e) => toggleMember(relay.id, e.currentTarget.checked)}
					/>
					<span class="min-w-0 break-words">{relayLabel(relay)}</span>
				</label>
			{/each}
		</fieldset>
		{#if actionError}<ErrorNotice error={actionError} title={m.settings_relaygroups_action_error()} />{/if}
		<div class="flex flex-wrap items-center gap-2">
			<Button type="submit" variant="secondary" loading={saving} disabled={!name.trim()}>
				{editing === 'new' ? m.settings_relaygroups_create() : m.settings_relaygroups_save()}
			</Button>
			<Button variant="ghost" onclick={() => (editing = null)}>{m.settings_relaygroups_cancel()}</Button>
		</div>
	</form>
{/snippet}

<Panel id="relay-groups" title={m.settings_relaygroups_title()} description={m.settings_relaygroups_description()}>
	{#if error}
		<ErrorNotice {error} title={m.settings_relaygroups_load_error()} onretry={() => void load()} />
	{:else if loading}
		<Skeleton class="h-10 w-full" rows={3} />
	{:else}
		<div class="grid gap-4">
			{#if groups.length === 0 && editing === null}
				<p class="text-sm text-ink-2">{m.settings_relaygroups_empty()}</p>
			{/if}
			{#each groups as group (group.id)}
				<section class="grid gap-2 rounded-lg border border-line p-3" aria-labelledby={`relay-group-${group.id}`}>
					<div class="flex flex-wrap items-start justify-between gap-2">
						<div class="min-w-0">
							<h3 id={`relay-group-${group.id}`} class="text-sm font-semibold break-words text-ink">{group.name}</h3>
							<p class="text-xs text-ink-2">{m.settings_relaygroups_delay_summary({ minutes: Math.round(group.failover_delay_secs / 60) })}</p>
						</div>
						<div class="flex flex-wrap items-center gap-2">
							<Button size="sm" variant="ghost" aria-label={m.settings_relaygroups_edit_named({ name: group.name })} onclick={() => startEdit(group)}>
								<Pencil class="size-4" aria-hidden="true" />
								{m.settings_relaygroups_edit()}
							</Button>
							<Confirm size="md" confirmLabel={m.settings_relaygroups_delete_confirm()} onconfirm={() => remove(group)}>
								{m.settings_relaygroups_delete()}
							</Confirm>
						</div>
					</div>
					{#if group.members.length === 0}
						<p class="text-sm text-warning">{m.settings_relaygroups_no_members()}</p>
					{:else}
						<ul class="grid gap-1">
							{#each group.members as member (member.agent_id)}
								<li class="flex min-h-10 flex-wrap items-center justify-between gap-x-3 gap-y-1 text-sm">
									<span class="flex min-w-0 items-center gap-2">
										<Led tone={STATUS_TONE[member.status]} size="sm" label={statusLabel(member.status)} />
										<span class="min-w-0 break-words text-ink">
											{member.site ? m.deviceform_form_relay_site({ name: member.name, site: member.site }) : member.name}
										</span>
									</span>
									<span class="text-xs text-ink-2">
										{statusLabel(member.status)} · {m.settings_relaygroups_member_monitors({ count: member.monitors })}
									</span>
								</li>
							{/each}
						</ul>
					{/if}
					{#if group.unassigned > 0}
						<p class="text-sm text-warning" role="status">{m.settings_relaygroups_unassigned({ count: group.unassigned })}</p>
					{/if}
					{#if editing === group.id}
						{@render editor(`relay-group-form-${group.id}`)}
					{/if}
				</section>
			{/each}
			{#if editing === 'new'}
				{@render editor('relay-group-form-new')}
			{:else if editing === null && actionError}
				<ErrorNotice error={actionError} title={m.settings_relaygroups_action_error()} />
			{/if}
			<div class="flex flex-wrap items-center justify-between gap-2">
				<Button variant="ghost" disabled={editing === 'new'} onclick={startNew}>
					<Plus class="size-4" aria-hidden="true" />
					{m.settings_relaygroups_new()}
				</Button>
				<DocLink page="install/remote-site/#relay-groups" />
			</div>
		</div>
	{/if}
</Panel>
