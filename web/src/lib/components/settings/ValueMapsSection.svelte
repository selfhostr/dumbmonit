<script lang="ts">
	/**
	 * Settings → Value maps: words for the codes a metric reports (`1` → OK,
	 * `2` → Degraded), with a tone. A map applies to the metric families it
	 * lists: device pages then show the word and its colour instead of the
	 * number; the series and the alert rules keep the code. Maps can be read
	 * from a Zabbix template export (its `valuemaps`), the way the template
	 * import already reads them. Administrators only: the caller decides.
	 */
	import { FileUp, Pencil, Plus, Trash2 } from 'lucide-svelte';
	import {
		createValueMap,
		deleteValueMap,
		importZabbixValueMaps,
		listValueMaps,
		updateValueMap,
		type ValueMap,
		type ValueMapPayload,
		type ValueMapTone,
		type ZabbixValueMapImport
	} from '#lib/api/index.js';
	import { Button, Confirm, ErrorNotice, Field, Panel, Plate, Skeleton, type Tone } from '#lib/ui/index.js';
	import { m } from '#lib/paraglide/messages.js';

	interface Row {
		value: string;
		label: string;
		tone: ValueMapTone;
	}

	const TONES: ValueMapTone[] = ['neutral', 'ok', 'warning', 'critical'];
	const MAX_IMPORT_BYTES = 2 * 1024 * 1024;

	let maps = $state<ValueMap[]>([]);
	let loading = $state(true);
	let error = $state<unknown>(null);
	let actionError = $state<unknown>(null);

	let editing = $state<number | null>(null);
	let formOpen = $state(false);
	let name = $state('');
	let rows = $state<Row[]>([]);
	let metrics = $state('');
	let saving = $state(false);

	let importing = $state(false);
	let imported = $state<ZabbixValueMapImport | null>(null);
	let fileInput = $state<HTMLInputElement | null>(null);

	async function load(signal?: AbortSignal) {
		loading = true;
		error = null;
		try {
			maps = await listValueMaps(signal);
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

	function toneLabel(tone: ValueMapTone): string {
		switch (tone) {
			case 'ok':
				return m.settings_valuemaps_tone_ok();
			case 'warning':
				return m.settings_valuemaps_tone_warning();
			case 'critical':
				return m.settings_valuemaps_tone_critical();
			default:
				return m.settings_valuemaps_tone_neutral();
		}
	}

	/** The plate tone of a mapping: the word is always written, colour only adds to it. */
	function plateTone(tone: string): Tone {
		if (tone === 'ok') return 'signal';
		if (tone === 'warning') return 'advisory';
		if (tone === 'critical') return 'warning';
		return 'muted';
	}

	function openNew() {
		editing = null;
		name = '';
		rows = [{ value: '1', label: '', tone: 'ok' }];
		metrics = '';
		actionError = null;
		formOpen = true;
	}

	function openEdit(map: ValueMap) {
		editing = map.id;
		name = map.name;
		rows = map.mappings.map((item) => ({
			value: String(item.value),
			label: item.label,
			tone: (TONES as string[]).includes(item.tone) ? (item.tone as ValueMapTone) : 'neutral'
		}));
		metrics = map.metrics.join(', ');
		actionError = null;
		formOpen = true;
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		saving = true;
		actionError = null;
		const payload: ValueMapPayload = {
			name: name.trim(),
			mappings: rows
				.filter((row) => row.value.trim() !== '' || row.label.trim() !== '')
				.map((row) => ({ value: Number(row.value.trim()), label: row.label.trim(), tone: row.tone })),
			metrics: metrics
				.split(/[\s,]+/)
				.map((item) => item.trim())
				.filter((item) => item !== '')
		};
		try {
			if (editing === null) await createValueMap(payload);
			else await updateValueMap(editing, payload);
			formOpen = false;
			await load();
		} catch (cause) {
			actionError = cause;
		} finally {
			saving = false;
		}
	}

	async function remove(map: ValueMap): Promise<boolean> {
		actionError = null;
		try {
			await deleteValueMap(map.id);
			maps = maps.filter((item) => item.id !== map.id);
			return true;
		} catch (cause) {
			actionError = cause;
			return false;
		}
	}

	async function importFile(event: Event) {
		const input = event.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		input.value = '';
		if (!file) return;
		actionError = null;
		imported = null;
		if (file.size > MAX_IMPORT_BYTES) {
			actionError = new Error(m.settings_valuemaps_import_too_big());
			return;
		}
		importing = true;
		try {
			imported = await importZabbixValueMaps(await file.text());
			await load();
		} catch (cause) {
			actionError = cause;
		} finally {
			importing = false;
		}
	}
</script>

<Panel id="value-maps" title={m.settings_valuemaps_title()} description={m.settings_valuemaps_description()}>
	{#if error}
		<ErrorNotice {error} title={m.settings_valuemaps_load_error()} onretry={() => void load()} />
	{:else if loading}
		<Skeleton class="h-10 w-full" rows={3} />
	{:else}
		<div class="grid gap-4">
			{#if maps.length === 0}
				<p class="text-sm text-ink-2">{m.settings_valuemaps_empty()}</p>
			{:else}
				<ul class="grid gap-2">
					{#each maps as map (map.id)}
						<li class="grid gap-2 rounded-lg border border-line p-3">
							<p class="text-sm font-semibold break-words text-ink">{map.name}</p>
							<ul class="flex flex-wrap gap-1.5" aria-label={m.settings_valuemaps_values()}>
								{#each map.mappings as item (item.value)}
									<li class="flex items-center gap-1 text-sm">
										<code class="tnum font-mono text-ink-2">{item.value}</code>
										<span class="text-ink-3" aria-hidden="true">→</span>
										<Plate tone={plateTone(item.tone)} label={item.label} />
									</li>
								{/each}
							</ul>
							<p class="text-xs break-words text-ink-2">
								{#if map.metrics.length > 0}
									{m.settings_valuemaps_applies_to({ metrics: map.metrics.join(', ') })}
								{:else}
									{m.settings_valuemaps_applies_nowhere()}
								{/if}
							</p>
							<div class="flex flex-wrap items-center gap-2">
								<Button size="sm" variant="ghost" class="h-10 sm:h-8" onclick={() => openEdit(map)}>
									<Pencil class="size-3.5" aria-hidden="true" />
									{m.settings_valuemaps_edit()}
								</Button>
								<Confirm confirmLabel={m.settings_valuemaps_delete_confirm()} onconfirm={() => remove(map)} class="h-10 sm:h-8">
									{m.settings_valuemaps_delete()}
								</Confirm>
							</div>
						</li>
					{/each}
				</ul>
			{/if}

			{#if imported}
				<div class="rise-in grid gap-1 rounded-[var(--radius-card)] border border-line bg-surface-2 p-3 text-sm" role="status">
					<p class="text-ink">
						{imported.created.length > 0
							? m.settings_valuemaps_imported({ names: imported.created.join(', ') })
							: m.settings_valuemaps_imported_none()}
					</p>
					{#if imported.existing.length > 0}
						<p class="text-ink-2">{m.settings_valuemaps_imported_existing({ names: imported.existing.join(', ') })}</p>
					{/if}
					{#if imported.skipped_mappings > 0}
						<p class="text-ink-2">{m.settings_valuemaps_imported_skipped({ count: imported.skipped_mappings })}</p>
					{/if}
				</div>
			{/if}

			{#if formOpen}
				<form class="rise-in grid gap-3 rounded-[var(--radius-card)] border border-line p-3" onsubmit={save}>
					<Field label={m.settings_valuemaps_name()} for="valuemap-name">
						<input id="valuemap-name" class="input" maxlength="80" required bind:value={name} />
					</Field>
					<fieldset class="grid gap-2">
						<legend class="mb-1 text-sm font-semibold text-ink">{m.settings_valuemaps_values()}</legend>
						{#each rows as row, index (index)}
							<div class="grid grid-cols-[5rem_minmax(0,1fr)_auto] gap-2 sm:grid-cols-[6rem_minmax(0,1fr)_10rem_auto]">
								<input
									class="input tnum font-mono"
									inputmode="decimal"
									aria-label={m.settings_valuemaps_value()}
									bind:value={row.value}
								/>
								<input class="input" maxlength="80" aria-label={m.settings_valuemaps_meaning()} placeholder={m.settings_valuemaps_meaning()} bind:value={row.label} />
								<select class="input max-sm:col-span-2 max-sm:row-start-2" aria-label={m.settings_valuemaps_tone()} bind:value={row.tone}>
									{#each TONES as tone (tone)}
										<option value={tone}>{toneLabel(tone)}</option>
									{/each}
								</select>
								<button
									type="button"
									class="inline-flex size-10 items-center justify-center rounded-md text-ink-3 hover:bg-surface-2 hover:text-ink"
									aria-label={m.settings_valuemaps_remove_value({ value: row.value || '…' })}
									onclick={() => (rows = rows.filter((_, at) => at !== index))}
								>
									<Trash2 class="size-4" aria-hidden="true" />
								</button>
							</div>
						{/each}
						<div>
							<Button size="sm" variant="ghost" class="h-10 sm:h-8" onclick={() => (rows = [...rows, { value: '', label: '', tone: 'neutral' }])}>
								<Plus class="size-3.5" aria-hidden="true" />
								{m.settings_valuemaps_add_value()}
							</Button>
						</div>
					</fieldset>
					<Field label={m.settings_valuemaps_metrics()} for="valuemap-metrics" help={m.settings_valuemaps_metrics_help()}>
						<input id="valuemap-metrics" class="input font-mono" spellcheck="false" autocomplete="off" bind:value={metrics} />
					</Field>
					{#if actionError}<ErrorNotice error={actionError} title={m.settings_valuemaps_action_error()} />{/if}
					<div class="flex flex-wrap items-center gap-2">
						<Button type="submit" variant="secondary" loading={saving}>{m.settings_valuemaps_save()}</Button>
						<Button variant="ghost" onclick={() => (formOpen = false)}>{m.settings_valuemaps_cancel()}</Button>
					</div>
				</form>
			{:else}
				{#if actionError}<ErrorNotice error={actionError} title={m.settings_valuemaps_action_error()} />{/if}
				<div class="flex flex-wrap items-center gap-2">
					<Button variant="ghost" onclick={openNew}>
						<Plus class="size-4" aria-hidden="true" />
						{m.settings_valuemaps_add()}
					</Button>
					<Button variant="ghost" loading={importing} onclick={() => fileInput?.click()}>
						<FileUp class="size-4" aria-hidden="true" />
						{m.settings_valuemaps_import()}
					</Button>
					<input
						bind:this={fileInput}
						type="file"
						accept=".yaml,.yml,.xml,application/xml,text/yaml"
						class="sr-only"
						tabindex="-1"
						aria-hidden="true"
						onchange={importFile}
					/>
				</div>
			{/if}
		</div>
	{/if}
</Panel>
