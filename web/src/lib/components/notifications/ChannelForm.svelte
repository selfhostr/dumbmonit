<script lang="ts">
	/**
	 * Add or edit a notification channel, in two steps: pick a kind, then fill
	 * only the fields that kind asks for. Nothing is hard-coded: kinds and
	 * fields come from the server catalogue.
	 *
	 * Secrets are never read back. On edit they show empty and are only sent
	 * when typed again: the payload then omits `secrets` and the server keeps
	 * what it has. Keys sent in `secrets` replace their stored value, keys left
	 * out are kept, `null` clears one key and `{}` clears them all.
	 */
	import { untrack } from 'svelte';
	import { ExternalLink, Search, ChevronLeft } from 'lucide-svelte';
	import {
		createChannel,
		updateChannel,
		INTERACTIVE_KEY,
		MESSAGE_BODY_TEMPLATE_KEY,
		MESSAGE_TITLE_TEMPLATE_KEY,
		type AlertSeverity,
		type Channel,
		type ChannelMatcher,
		type ChannelPayload,
		type QuietHours
	} from '#lib/api/index.js';
	import { Button, ClickSpark, ErrorNotice, Field, Toggle } from '#lib/ui/index.js';
	import { kindDocUrl, kindIcon, type KindField, type KindInfo } from './kinds';
	import ChannelFieldInput from './ChannelFieldInput.svelte';
	import QuietHoursEditor from './QuietHoursEditor.svelte';
	import MatcherEditor from './MatcherEditor.svelte';
	import MessageTemplateEditor from './MessageTemplateEditor.svelte';
	import InteractiveCallback from './InteractiveCallback.svelte';
	import UnsavedBadge from '#lib/components/settings/UnsavedBadge.svelte';
	import { useDirtyTracker } from '#lib/settings/unsaved.svelte.js';
	import { matcherIsEmpty } from '#lib/components/alerts/helpers.js';
	import { m } from '#lib/paraglide/messages.js';

	interface Props {
		kinds: KindInfo[];
		/** Present when editing, absent when adding. */
		channel?: Channel;
		/** Adding: the channel to copy. Its settings and policy are prefilled; secrets are never copied. */
		copyOf?: Channel;
		/** Adding: opens straight on this kind's fields (the setup wizard's one-click kinds). */
		initialKind?: string;
		/** Adding: values typed in advance, by setting key (an ntfy topic, for one). */
		initialSettings?: Record<string, string>;
		onsaved: (channel: Channel) => void;
		oncancel: () => void;
	}

	let { kinds, channel, copyOf, initialKind, initialSettings, onsaved, oncancel }: Props = $props();
	const editing = $derived(channel !== undefined);

	type Value = string | boolean;

	/** Turns a stored value into what its input edits: text, lines, JSON or a boolean. */
	function toField(field: KindField, raw: unknown): Value {
		if (field.input === 'boolean') return raw === true;
		if (raw === null || raw === undefined) return '';
		if (field.shape === 'list') return Array.isArray(raw) ? raw.map(String).join('\n') : String(raw);
		if (field.shape === 'object') return typeof raw === 'string' ? raw : JSON.stringify(raw, null, 2);
		return typeof raw === 'string' ? raw : String(raw);
	}

	function startingSettings(): Record<string, Value> {
		const seed = channel ?? copyOf;
		if (!seed) return { ...(initialSettings ?? {}) };
		const fields = kinds.find((k) => k.kind === seed.kind)?.settings ?? [];
		const initial: Record<string, Value> = {};
		for (const field of fields) initial[field.key] = toField(field, seed.settings?.[field.key]);
		return initial;
	}

	// The initial state is frozen when the form opens: it must not follow list
	// refreshes while the user types. `untrack` says this one-time read is meant.
	/** A preset kind counts only when the catalogue has it: otherwise the picker shows. */
	const presetKind = untrack(() => (!channel && initialKind && kinds.some((k) => k.kind === initialKind) ? initialKind : ''));
	/** What the fields start from: the channel being edited, or the one being copied. */
	const seed = untrack(() => channel ?? copyOf);
	let kind = $state(untrack(() => seed?.kind ?? presetKind));
	let name = $state(untrack(() => (channel ? channel.name : copyOf ? m.w1alerts_channels_copy_name({ name: copyOf.name }) : '')));
	let enabled = $state(untrack(() => seed?.enabled ?? true));
	let settings = $state<Record<string, Value>>(untrack(() => (presetKind || seed ? startingSettings() : {})));
	let secrets = $state<Record<string, string>>({});
	let clearSecrets = $state(false);
	/** Message templates, kept outside the catalogue fields; empty = the usual message. */
	function seedTemplate(key: string): string {
		const raw = seed?.settings?.[key];
		return typeof raw === 'string' ? raw : '';
	}
	let titleTemplate = $state(untrack(() => seedTemplate(MESSAGE_TITLE_TEMPLATE_KEY)));
	let bodyTemplate = $state(untrack(() => seedTemplate(MESSAGE_BODY_TEMPLATE_KEY)));

	// Delivery policy: what this channel accepts and when. The bulletin's ladder
	// words map onto the API severities (Advisory = warning, Warning = critical).
	const SEVERITY_FLOORS: { id: AlertSeverity; label: string }[] = $derived([
		{ id: 'info', label: m.notifications_form_floor_info() },
		{ id: 'warning', label: m.notifications_form_floor_warning() },
		{ id: 'critical', label: m.notifications_form_floor_critical() }
	]);
	const INTERVALS: { value: number; label: string }[] = $derived([
		{ value: 0, label: m.notifications_form_no_minimum() },
		{ value: 300, label: m.alerts_span_min({ minutes: 5 }) },
		{ value: 900, label: m.alerts_span_min({ minutes: 15 }) },
		{ value: 3600, label: m.alerts_span_h({ hours: 1 }) },
		{ value: 21600, label: m.alerts_span_h({ hours: 6 }) }
	]);
	let minSeverity = $state<AlertSeverity>(untrack(() => seed?.policy?.min_severity ?? 'info'));
	let notifyResolved = $state(untrack(() => seed?.policy?.notify_resolved ?? true));
	let minInterval = $state(untrack(() => seed?.policy?.min_interval_secs ?? 0));
	let quietHours = $state<QuietHours | null>(untrack(() => seed?.policy?.quiet_hours ?? null));
	let matcher = $state<ChannelMatcher | null>(
		untrack(() => (matcherIsEmpty(seed?.policy?.matcher) ? null : seed!.policy.matcher))
	);
	let showDelivery = $state(
		untrack(
			() =>
				seed !== undefined &&
				(seed.policy?.min_severity !== 'info' ||
					seed.policy?.notify_resolved === false ||
					(seed.policy?.min_interval_secs ?? 0) > 0 ||
					seed.policy?.quiet_hours != null ||
					!matcherIsEmpty(seed.policy?.matcher))
		)
	);
	const intervalOptions = $derived(
		INTERVALS.some((o) => o.value === minInterval)
			? INTERVALS
			: [...INTERVALS, { value: minInterval, label: m.notifications_form_interval_current({ seconds: minInterval }) }].sort((a, b) => a.value - b.value)
	);

	let step = $state<'kind' | 'fields'>(untrack(() => (seed || presetKind ? 'fields' : 'kind')));
	let search = $state('');
	let searchBox = $state<HTMLInputElement | null>(null);
	// The picker opens with the cursor in the search box, every time it shows.
	$effect(() => {
		if (step === 'kind') searchBox?.focus();
	});

	const info = $derived(kinds.find((k) => k.kind === kind));
	const settingFields = $derived(info?.settings ?? []);
	const templateFormat = $derived(info?.template_format || '');
	const interactiveOn = $derived((kind === 'slack' || kind === 'telegram') && settings[INTERACTIVE_KEY] === true);
	const secretFields = $derived(info?.secrets ?? []);
	/** Normalised for comparison: blank and absent are the same (the server's default). */
	function destinationValue(field: KindField, value: Value | undefined): string {
		if (value === undefined || isBlank(value)) return '';
		return typeof value === 'string' ? value.trim() : String(value);
	}
	/**
	 * Saved secrets never follow a channel to a new destination: once the type
	 * or a destination field (server address, host, port...) changes, the server
	 * wants the secrets again, so the form asks for them.
	 */
	const destinationChanged = $derived.by(() => {
		if (!channel || !channel.has_secret) return false;
		if (kind !== channel.kind) return true;
		return settingFields.some(
			(field) =>
				field.destination === true &&
				destinationValue(field, settings[field.key]) !==
					destinationValue(field, toField(field, channel.settings?.[field.key]))
		);
	});
	const keepsSecrets = $derived(editing && channel?.has_secret === true && !clearSecrets && !destinationChanged);

	const filteredKinds = $derived.by(() => {
		const q = search.trim().toLowerCase();
		if (!q) return kinds;
		return kinds.filter((k) => `${k.label} ${k.kind} ${k.summary}`.toLowerCase().includes(q));
	});

	function pickKind(next: string) {
		if (next !== kind) {
			kind = next;
			// Fields belong to a kind: switching kinds starts from a blank sheet.
			settings = {};
			secrets = {};
		}
		step = 'fields';
		fieldErrors = {};
	}

	// --- Validation and payload -----------------------------------------------

	let fieldErrors = $state<Record<string, string>>({});
	let nameError = $state<string | null>(null);
	let apiError = $state<unknown>(null);
	let saving = $state(false);

	function isBlank(value: Value | undefined): boolean {
		return value === undefined || (typeof value === 'string' && value.trim() === '');
	}

	/** Converts a field value to what the server expects. Throws a message when it cannot. */
	function toServer(field: KindField, value: Value): unknown {
		if (field.input === 'boolean') return value === true;
		if (typeof value !== 'string') return value;
		const text = value.trim();
		if (field.shape === 'list') {
			return text
				.split(/\r?\n/)
				.map((line) => line.trim())
				.filter(Boolean);
		}
		if (field.shape === 'object') {
			let parsed: unknown;
			try {
				parsed = JSON.parse(text);
			} catch {
				throw new Error(m.notifications_form_error_json());
			}
			if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
				throw new Error(m.notifications_form_error_json_object());
			}
			return parsed;
		}
		if (field.input === 'number') {
			const n = Number(text);
			if (Number.isNaN(n)) throw new Error(m.notifications_form_error_number());
			return n;
		}
		return text;
	}

	function validate(): boolean {
		const errors: Record<string, string> = {};
		// A new channel left unnamed takes its kind's name ("ntfy"): one field less
		// on the way to the first alert. A saved channel keeps asking for one.
		if (!editing && !name.trim()) name = info?.label ?? kind;
		nameError = name.trim() ? null : m.notifications_form_error_name();

		for (const field of settingFields) {
			if (field.input === 'boolean') continue;
			const value = settings[field.key];
			if (field.required && isBlank(value)) {
				errors[`setting-${field.key}`] = m.notifications_form_error_required();
				continue;
			}
			if (isBlank(value)) continue;
			try {
				toServer(field, value ?? '');
			} catch (cause) {
				errors[`setting-${field.key}`] = cause instanceof Error ? cause.message : m.notifications_form_error_invalid();
			}
		}
		// A required secret may stay blank on edit: the server keeps the one it has,
		// unless the user asked to clear the saved secrets.
		for (const field of secretFields) {
			if (field.required && isBlank(secrets[field.key]) && !keepsSecrets) {
				errors[`secret-${field.key}`] = m.notifications_form_error_secret_required();
			}
		}
		fieldErrors = errors;
		return !nameError && Object.keys(errors).length === 0;
	}

	function buildPayload(): ChannelPayload {
		// Editing without changing the kind keeps settings the catalogue does not
		// describe (yet); anything else starts clean.
		const outSettings: Record<string, unknown> = channel && channel.kind === kind ? { ...channel.settings } : {};
		for (const field of settingFields) {
			const value = settings[field.key];
			if (field.input !== 'boolean' && isBlank(value)) {
				delete outSettings[field.key];
				continue;
			}
			outSettings[field.key] = toServer(field, value ?? '');
		}
		const templates: [string, string][] = [
			[MESSAGE_TITLE_TEMPLATE_KEY, titleTemplate],
			[MESSAGE_BODY_TEMPLATE_KEY, bodyTemplate]
		];
		for (const [key, value] of templates) {
			if (templateFormat && value.trim() !== '') outSettings[key] = value;
			else delete outSettings[key];
		}

		const typed: Record<string, unknown> = {};
		for (const field of secretFields) {
			const value = secrets[field.key];
			if (!isBlank(value)) typed[field.key] = value.trim();
			// The server merges secrets key by key: clearing must name every key
			// it should drop, or the untyped ones would be kept.
			else if (editing && clearSecrets) typed[field.key] = null;
		}

		const payload: ChannelPayload = {
			name: name.trim(),
			kind,
			enabled,
			settings: outSettings,
			policy: {
				min_severity: minSeverity,
				notify_resolved: notifyResolved,
				min_interval_secs: minInterval,
				quiet_hours: quietHours,
				matcher
			}
		};
		// Rules: on create, always send `secrets` (possibly `{}`). On edit, send
		// them only if something was typed or a clear was requested — an omitted
		// `secrets` keeps the stored ones, an omitted key keeps its value.
		if (!editing || clearSecrets || destinationChanged || Object.keys(typed).length > 0) payload.secrets = typed;
		return payload;
	}

	async function save(event: SubmitEvent) {
		event.preventDefault();
		apiError = null;
		if (!validate()) return;

		saving = true;
		try {
			const payload = buildPayload();
			const saved = channel ? await updateChannel(channel.id, payload) : await createChannel(payload);
			tracker.markClean();
			onsaved(saved);
		} catch (cause) {
			apiError = cause;
		} finally {
			saving = false;
		}
	}

	const KindIcon = $derived(kindIcon(kind));

	// Warns before leaving with unsaved edits (navigation, reload, tab close).
	// Secrets count as one flag each, so a typed token is never copied into the snapshot.
	const tracker = useDirtyTracker(() => ({
		kind,
		name,
		enabled,
		settings,
		typedSecrets: Object.keys(secrets).filter((key) => secrets[key] !== ''),
		clearSecrets,
		titleTemplate,
		bodyTemplate,
		minSeverity,
		notifyResolved,
		minInterval,
		quietHours,
		matcher
	}));
	tracker.markClean();
</script>

<div class="rounded-[var(--radius-card)] border border-signal/40 bg-surface shadow-lift" role="region" aria-label={editing ? m.alerts_rules_edit_aria({ name: channel?.name ?? '' }) : m.notifications_channels_add()}>
	{#if step === 'kind'}
		<div class="border-b border-line px-5 py-4">
			<div class="flex flex-wrap items-start justify-between gap-3">
				<div>
					<h3 class="text-base font-semibold tracking-tight text-ink">{editing ? m.notifications_form_change_type_title() : m.notifications_form_pick_title()}</h3>
					<p class="mt-0.5 text-sm text-ink-2">{m.notifications_form_pick_hint()}</p>
				</div>
				<Button variant="ghost" size="sm" onclick={editing ? () => (step = 'fields') : oncancel}>
					{editing ? m.notifications_form_keep_type() : m.alerts_form_cancel()}
				</Button>
			</div>
			<div class="relative mt-3 max-w-sm">
				<Search class="pointer-events-none absolute top-1/2 inset-s-3 size-4 -translate-y-1/2 text-ink-3" aria-hidden="true" />
				<input
					bind:this={searchBox}
					type="search"
					class="input !ps-9"
					placeholder={m.notifications_form_search_placeholder()}
					bind:value={search}
					autocomplete="off"
					aria-label={m.notifications_form_search_label()}
				/>
			</div>
		</div>
		<div class="px-5 py-4">
			{#if filteredKinds.length === 0}
				<p class="ghost-cell rounded-lg border border-dashed border-line px-4 py-8 text-center text-sm text-ink-2">
					{m.notifications_form_no_match({ query: search })}
				</p>
			{:else}
				<ul class="grid gap-2 sm:grid-cols-2 xl:grid-cols-3" role="list">
					{#each filteredKinds as option, i (option.kind)}
						{@const Icon = kindIcon(option.kind)}
						<li class="rise-in" style="--rise-delay: {Math.min(i, 12) * 25}ms">
							<button
								type="button"
								class={`faceplate flex w-full items-start gap-3 px-3.5 py-3 text-start ${option.kind === kind ? '!border-signal ring-2 ring-signal/30' : ''}`}
								data-interactive
								onclick={() => pickKind(option.kind)}
								aria-pressed={option.kind === kind}
							>
								<span class="mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-lg bg-signal-soft text-signal-ink">
									<Icon class="size-4" aria-hidden="true" />
								</span>
								<span class="min-w-0">
									<span class="block text-sm font-semibold text-ink">{option.label}</span>
									<span class="mt-0.5 line-clamp-2 block text-[0.8125rem] leading-snug text-ink-2">{option.summary}</span>
								</span>
							</button>
						</li>
					{/each}
				</ul>
			{/if}
		</div>
	{:else}
		<form onsubmit={save} novalidate>
			<div class="flex flex-wrap items-center justify-between gap-3 border-b border-line px-5 py-4">
				<div class="flex min-w-0 items-center gap-3">
					<span class="flex size-9 shrink-0 items-center justify-center rounded-lg bg-signal-soft text-signal-ink">
						<KindIcon class="size-4" aria-hidden="true" />
					</span>
					<div class="min-w-0">
						<h3 class="truncate text-base font-semibold tracking-tight text-ink">
							{editing
								? m.notifications_form_edit_title({ name: channel?.name ?? '' })
								: m.notifications_form_new_title({ kind: info?.label ?? kind })}
						</h3>
						{#if info?.summary}<p class="mt-0.5 text-sm text-ink-2">{info.summary}</p>{/if}
						{#if info?.actions === 'buttons'}
							<p class="mt-0.5 text-[0.8125rem] text-ink-2">{m.notifications_form_actions_buttons()}</p>
						{:else if info?.actions === 'links'}
							<p class="mt-0.5 text-[0.8125rem] text-ink-2">{m.notifications_form_actions_links()}</p>
						{:else if info?.actions === 'none'}
							<p class="mt-0.5 text-[0.8125rem] text-ink-2">{m.notifications_form_actions_none()}</p>
						{/if}
					</div>
				</div>
				<div class="flex flex-wrap items-center gap-1">
					<UnsavedBadge dirty={tracker.dirty} />
					<Button variant="ghost" size="sm" onclick={() => (step = 'kind')} disabled={saving}>
						<ChevronLeft class="size-4" aria-hidden="true" />
						{m.notifications_form_change_type()}
					</Button>
					<Button variant="ghost" size="sm" href={kindDocUrl(info)} target="_blank" rel="noopener">
						{m.notifications_form_documentation()}
						<ExternalLink class="size-3.5" aria-hidden="true" />
					</Button>
				</div>
			</div>

			<div class="grid gap-5 px-5 py-5">
				<Field label={m.alerts_form_name()} for="channel-name" required={editing} error={nameError} help={m.notifications_form_name_help()}>
					<input
						id="channel-name"
						type="text"
						class="input"
						bind:value={name}
						placeholder={info ? m.notifications_form_name_placeholder_kind({ kind: info.label }) : m.notifications_form_name_placeholder()}
						autocomplete="off"
						disabled={saving}
						aria-invalid={nameError ? 'true' : undefined}
						oninput={() => (nameError = null)}
					/>
				</Field>

				{#if settingFields.length > 0}
					<fieldset class="grid gap-4 border-t border-line pt-5">
						<legend class="sr-only">{m.notifications_form_settings()}</legend>
						{#each settingFields as field (field.key)}
							<ChannelFieldInput
								{field}
								idPrefix="setting"
								value={settings[field.key] ?? (field.input === 'boolean' ? false : '')}
								error={fieldErrors[`setting-${field.key}`] ?? null}
								disabled={saving}
								onchange={(value) => {
									settings[field.key] = value;
									delete fieldErrors[`setting-${field.key}`];
								}}
							/>
						{/each}
					</fieldset>
				{/if}

				{#if interactiveOn}
					<InteractiveCallback {kind} {channel} />
				{/if}

				{#if secretFields.length > 0}
					<fieldset class="grid gap-4 border-t border-line pt-5">
						<legend class="mb-1 text-sm font-semibold text-ink">{m.notifications_form_secrets()}</legend>
						<p class="-mt-3 text-[0.8125rem] text-ink-2">
							{m.notifications_form_secrets_note()}
							{#if destinationChanged}{m.notifications_form_secrets_destination_changed()}{:else if editing && channel?.has_secret}{m.notifications_form_secrets_saved()}{/if}
						</p>
						{#each secretFields as field (field.key)}
							<ChannelFieldInput
								{field}
								idPrefix="secret"
								value={secrets[field.key] ?? ''}
								note={keepsSecrets ? m.notifications_form_secrets_keep() : undefined}
								error={fieldErrors[`secret-${field.key}`] ?? null}
								disabled={saving}
								onchange={(value) => {
									secrets[field.key] = typeof value === 'string' ? value : '';
									delete fieldErrors[`secret-${field.key}`];
								}}
							/>
						{/each}
						{#if editing && channel?.has_secret}
							<Field label={m.notifications_form_clear_secrets()} for="clear-secrets" inline help={m.notifications_form_clear_secrets_help()}>
								<Toggle id="clear-secrets" bind:checked={clearSecrets} disabled={saving} label={m.notifications_form_clear_secrets()} />
							</Field>
						{/if}
					</fieldset>
				{/if}

				{#if templateFormat}
					<div class="border-t border-line pt-5">
						<MessageTemplateEditor
							{kind}
							format={templateFormat}
							title={titleTemplate}
							body={bodyTemplate}
							disabled={saving}
							onchange={(nextTitle, nextBody) => {
								titleTemplate = nextTitle;
								bodyTemplate = nextBody;
							}}
						/>
					</div>
				{/if}

				<div class="border-t border-line pt-5">
					<Field label={m.notifications_channels_enabled()} for="channel-enabled" inline help={m.notifications_form_enabled_help()}>
						<Toggle id="channel-enabled" bind:checked={enabled} disabled={saving} label={m.notifications_channels_enabled()} />
					</Field>
				</div>

				<fieldset class="grid gap-4 border-t border-line pt-5">
					<legend class="sr-only">{m.notifications_form_delivery()}</legend>
					<button
						type="button"
						class="inline-flex min-h-10 w-fit flex-wrap items-center gap-x-1.5 text-start text-sm font-semibold text-ink sm:min-h-0"
						aria-expanded={showDelivery}
						aria-controls="channel-delivery"
						onclick={() => (showDelivery = !showDelivery)}
					>
						{showDelivery ? m.notifications_form_delivery_hide() : m.notifications_form_delivery_show()}
						<span class="font-normal text-ink-2">{m.notifications_form_delivery_hint()}</span>
					</button>
					{#if showDelivery}
						<div id="channel-delivery" class="grid gap-4">
							<div class="grid gap-4 sm:grid-cols-2">
								<Field label={m.notifications_form_send()} for="channel-min-severity" help={m.notifications_form_send_help()}>
									<select id="channel-min-severity" class="input" bind:value={minSeverity} disabled={saving}>
										{#each SEVERITY_FLOORS as option (option.id)}
											<option value={option.id}>{option.label}</option>
										{/each}
									</select>
								</Field>
								<Field label={m.notifications_form_interval()} for="channel-min-interval" help={m.notifications_form_interval_help()}>
									<select id="channel-min-interval" class="input" bind:value={minInterval} disabled={saving}>
										{#each intervalOptions as option (option.value)}
											<option value={option.value}>{option.label}</option>
										{/each}
									</select>
								</Field>
							</div>
							<Field label={m.notifications_form_resolved()} for="channel-resolved" inline help={m.notifications_form_resolved_help()}>
								<Toggle id="channel-resolved" bind:checked={notifyResolved} disabled={saving} label={m.notifications_form_resolved()} />
							</Field>
							<QuietHoursEditor value={quietHours} idPrefix="channel-quiet" disabled={saving} onchange={(next) => (quietHours = next)} />
							<MatcherEditor value={matcher} {minSeverity} disabled={saving} onchange={(next) => (matcher = next)} />
						</div>
					{/if}
				</fieldset>

				{#if apiError}
					<ErrorNotice error={apiError} title={m.notifications_form_error_save()} />
				{/if}
			</div>

			<div class="flex flex-wrap items-center justify-end gap-2 border-t border-line px-5 py-4">
				<Button variant="ghost" onclick={oncancel} disabled={saving}>{m.alerts_form_cancel()}</Button>
				<ClickSpark>
					<Button type="submit" variant="primary" loading={saving}>
						{editing ? m.alerts_rules_edit_save() : m.notifications_channels_add()}
					</Button>
				</ClickSpark>
			</div>
		</form>
	{/if}
</div>
