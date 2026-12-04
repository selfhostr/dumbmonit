<script lang="ts">
	/**
	 * Settings → Variables: values written once and cited as `{$NAME}` in any
	 * monitor or pack setting (address, options, credentials). The server puts
	 * the value in when it probes, so changing a variable changes every monitor
	 * that cites it. A secret variable is never shown again and only lands in
	 * credentials and secret-named options. Administrators only: the caller
	 * decides whether to render it.
	 */
	import { Pencil, Plus } from 'lucide-svelte';
	import {
		createVariable,
		deleteVariable,
		listVariables,
		updateVariable,
		type GlobalVariable,
		type GlobalVariablePayload
	} from '#lib/api/index.js';
	import { Button, Confirm, CopyBlock, ErrorNotice, Field, Panel, Plate, Skeleton, Toggle } from '#lib/ui/index.js';
	import { m } from '#lib/paraglide/messages.js';

	let variables = $state<GlobalVariable[]>([]);
	let loading = $state(true);
	let error = $state<unknown>(null);
	let actionError = $state<unknown>(null);

	/** `null`: the form adds; an id: it edits that variable. */
	let editing = $state<number | null>(null);
	let formOpen = $state(false);
	let name = $state('');
	let description = $state('');
	let secret = $state(false);
	let value = $state('');
	let saving = $state(false);

	const editedSecret = $derived(editing !== null && (variables.find((v) => v.id === editing)?.secret ?? false));

	async function load(signal?: AbortSignal) {
		loading = true;
		error = null;
		try {
			variables = await listVariables(signal);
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

	function openNew() {
		editing = null;
		name = '';
		description = '';
		secret = false;
		value = '';
		actionError = null;
		formOpen = true;
	}

	function openEdit(variable: GlobalVariable) {
		editing = variable.id;
		name = variable.name;
		description = variable.description;
		secret = variable.secret;
		value = variable.secret ? '' : (variable.value ?? '');
		actionError = null;
		formOpen = true;
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		actionError = null;
		const payload: GlobalVariablePayload = { name: name.trim(), description: description.trim(), secret };
		// A secret left blank on edit keeps its stored value.
		if (editing === null || !editedSecret || value !== '') payload.value = value;
		try {
			if (editing === null) await createVariable(payload);
			else await updateVariable(editing, payload);
			formOpen = false;
			await load();
		} catch (cause) {
			actionError = cause;
		} finally {
			saving = false;
		}
	}

	async function remove(variable: GlobalVariable): Promise<boolean> {
		actionError = null;
		try {
			await deleteVariable(variable.id);
			variables = variables.filter((item) => item.id !== variable.id);
			return true;
		} catch (cause) {
			actionError = cause;
			return false;
		}
	}
</script>

<Panel id="variables" title={m.settings_variables_title()} description={m.settings_variables_description()}>
	{#if error}
		<ErrorNotice {error} title={m.settings_variables_load_error()} onretry={() => void load()} />
	{:else if loading}
		<Skeleton class="h-10 w-full" rows={3} />
	{:else}
		<div class="grid gap-4">
			<p class="text-sm text-ink-2">{m.settings_variables_help()}</p>
			{#if variables.length === 0}
				<p class="text-sm text-ink-2">{m.settings_variables_empty()}</p>
			{:else}
				<ul class="grid gap-2">
					{#each variables as variable (variable.id)}
						<li class="grid gap-2 rounded-lg border border-line p-3">
							<div class="flex flex-wrap items-center gap-2">
								<code class="min-w-0 font-mono text-sm font-semibold break-all text-ink">{variable.reference}</code>
								{#if variable.secret}
									<Plate tone="muted" label={m.settings_variables_secret()} />
								{/if}
							</div>
							{#if variable.description}
								<p class="text-sm break-words text-ink-2">{variable.description}</p>
							{/if}
							<p class="text-sm break-all text-ink">
								{#if variable.secret}
									<span class="text-ink-2">{m.settings_variables_hidden()}</span>
								{:else}
									<code class="font-mono">{variable.value}</code>
								{/if}
							</p>
							<p class="text-xs break-words text-ink-2">
								{#if variable.used_by && variable.used_by.length > 0}
									{m.settings_variables_used_by({ names: variable.used_by.map((u) => u.name).join(', ') })}
								{:else}
									{m.settings_variables_unused()}
								{/if}
							</p>
							<div class="flex flex-wrap items-center gap-2">
								<CopyBlock value={variable.reference} label={m.settings_variables_copy()} />
								<Button size="sm" variant="ghost" class="h-10 sm:h-8" onclick={() => openEdit(variable)}>
									<Pencil class="size-3.5" aria-hidden="true" />
									{m.settings_variables_edit()}
								</Button>
								<Confirm
									confirmLabel={variable.used_by && variable.used_by.length > 0 ? m.settings_variables_delete_used_confirm() : m.settings_variables_delete_confirm()}
									onconfirm={() => remove(variable)}
									class="h-10 sm:h-8"
								>
									{m.settings_variables_delete()}
								</Confirm>
							</div>
						</li>
					{/each}
				</ul>
			{/if}

			{#if formOpen}
				<form class="rise-in grid gap-3 rounded-[var(--radius-card)] border border-line p-3" onsubmit={save}>
					<div class="grid gap-3 sm:grid-cols-2">
						<Field label={m.settings_variables_name()} for="variable-name" help={m.settings_variables_name_help()}>
							<input id="variable-name" class="input font-mono" maxlength="64" spellcheck="false" autocomplete="off" required bind:value={name} />
						</Field>
						<Field
							label={m.settings_variables_value()}
							for="variable-value"
							help={editing !== null && editedSecret ? m.settings_variables_value_keep() : undefined}
						>
							<input
								id="variable-value"
								class="input font-mono"
								type={secret ? 'password' : 'text'}
								maxlength="8192"
								spellcheck="false"
								autocomplete="off"
								required={editing === null || !editedSecret}
								bind:value
							/>
						</Field>
					</div>
					<Field label={m.settings_variables_description_label()} for="variable-description">
						<input id="variable-description" class="input" maxlength="300" bind:value={description} />
					</Field>
					<Field label={m.settings_variables_secret_label()} for="variable-secret" help={m.settings_variables_secret_help()} inline>
						<Toggle id="variable-secret" bind:checked={secret} label={m.settings_variables_secret_label()} />
					</Field>
					{#if actionError}<ErrorNotice error={actionError} title={m.settings_variables_action_error()} />{/if}
					<div class="flex flex-wrap items-center gap-2">
						<Button type="submit" variant="secondary" loading={saving}>{m.settings_variables_save()}</Button>
						<Button variant="ghost" onclick={() => (formOpen = false)}>{m.settings_variables_cancel()}</Button>
					</div>
				</form>
			{:else}
				{#if actionError}<ErrorNotice error={actionError} title={m.settings_variables_action_error()} />{/if}
				<div>
					<Button variant="ghost" onclick={openNew}>
						<Plus class="size-4" aria-hidden="true" />
						{m.settings_variables_add()}
					</Button>
				</div>
			{/if}
		</div>
	{/if}
</Panel>
