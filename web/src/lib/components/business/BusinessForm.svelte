<script lang="ts">
	/**
	 * Create or edit a business service: name, folder, the rule that adds its
	 * components' states up, whether it alerts, and its components (monitors
	 * and other business services, picked from a searchable list). A service
	 * that would contain itself, directly or through another service, is not
	 * offered: the server refuses the loop too.
	 */
	import { untrack } from 'svelte';
	import { Trash2 } from 'lucide-svelte';
	import { m } from '#lib/paraglide/messages.js';
	import {
		BUSINESS_AGGREGATIONS,
		createBusinessService,
		listTargets,
		updateBusinessService,
		type BusinessAggregation,
		type BusinessService,
		type BusinessServiceDetail,
		type Target
	} from '#lib/api/index.js';
	import { clampMinOk, formValid, loopingIds } from '#lib/business.js';
	import { Button, Combobox, ErrorNotice, Field, Panel, Segmented, Toggle, type ComboOption } from '#lib/ui/index.js';

	interface Props {
		/** `null`: a new service. */
		service: BusinessService | null;
		/** Every service, to keep loops out of the picker. */
		services: BusinessService[];
		onsaved: (saved: BusinessServiceDetail) => void;
		oncancel: () => void;
	}

	let { service, services, onsaved, oncancel }: Props = $props();

	const initial = untrack(() => service);
	const prefix = initial ? `business-${initial.id}` : 'business-new';

	let name = $state(initial?.name ?? '');
	let description = $state(initial?.description ?? '');
	let group = $state(initial?.group ?? '');
	/** The Segmented control binds a plain string: `aggregation` is that value, narrowed. */
	let rule = $state<string>(initial?.aggregation ?? 'all');
	const aggregation = $derived(rule as BusinessAggregation);
	let minOk = $state(String(initial?.min_ok ?? 1));
	let alert = $state(initial?.alert ?? true);
	let components = $state<number[]>(initial ? [...initial.components] : []);

	let targets = $state<Target[]>([]);
	$effect(() => {
		const controller = new AbortController();
		listTargets(controller.signal)
			.then((list) => (targets = Array.isArray(list) ? list : []))
			.catch(() => (targets = []));
		return () => controller.abort();
	});

	/** The service's own monitor and every service above it: they would make a loop. */
	const looping = $derived.by(() => {
		const parents = new Map<number, number[]>();
		for (const other of services) {
			for (const id of other.components) parents.set(id, [...(parents.get(id) ?? []), other.target_id]);
		}
		return loopingIds(initial?.target_id ?? null, parents);
	});

	const byId = $derived(new Map(targets.map((target) => [target.id, target])));
	const options = $derived<ComboOption[]>(
		targets
			.filter((target) => !looping.has(target.id))
			.map((target) => ({
				value: String(target.id),
				label: target.name,
				hint: target.kind === 'business' ? m.business_component_service() : `${target.kind} · ${target.address}`,
				group: target.group_name || undefined
			}))
	);

	function toggle(value: string, on: boolean) {
		const id = Number(value);
		components = on ? (components.includes(id) ? components : [...components, id]) : components.filter((c) => c !== id);
	}

	const rules = $derived(
		BUSINESS_AGGREGATIONS.map((value) => ({
			value,
			label: value === 'all' ? m.business_form_rule_all() : value === 'at_least' ? m.business_form_rule_at_least() : m.business_form_rule_worst()
		}))
	);
	const ruleHelp = $derived(
		aggregation === 'all' ? m.business_form_rule_all_help() : aggregation === 'at_least' ? m.business_form_rule_at_least_help() : m.business_form_rule_worst_help()
	);

	const threshold = $derived(clampMinOk(aggregation, Number(minOk), components.length));
	const minOkError = $derived(
		aggregation === 'at_least' && components.length > 0 && !(Number(minOk) >= 1 && Number(minOk) <= components.length)
			? m.business_form_min_ok_invalid({ total: components.length })
			: null
	);

	let nameError = $state<string | null>(null);
	let saving = $state(false);
	let error = $state<unknown>(null);

	async function submit(event: SubmitEvent) {
		event.preventDefault();
		error = null;
		nameError = name.trim() ? null : m.business_form_name_required();
		if (nameError || !formValid(name, aggregation, Number(minOk), components.length)) return;
		saving = true;
		try {
			const payload = { name: name.trim(), description: description.trim(), group: group.trim(), aggregation, min_ok: threshold, alert, components };
			onsaved(initial ? await updateBusinessService(initial.id, payload) : await createBusinessService(payload));
		} catch (cause) {
			error = cause;
		} finally {
			saving = false;
		}
	}
</script>

<Panel title={initial ? m.business_form_title_edit({ name: initial.name }) : m.business_form_title_new()}>
	<form class="grid gap-5" onsubmit={submit} novalidate>
		<div class="grid gap-5 lg:grid-cols-2">
			<div class="grid content-start gap-4">
				<Field label={m.business_form_name()} for={`${prefix}-name`} error={nameError} required>
					<input
						id={`${prefix}-name`}
						type="text"
						class="input"
						bind:value={name}
						oninput={() => (nameError = null)}
						placeholder={m.business_form_name_placeholder()}
						maxlength="80"
						autocomplete="off"
						disabled={saving}
						aria-invalid={nameError ? 'true' : undefined}
					/>
				</Field>
				<Field label={m.business_form_description()} for={`${prefix}-description`}>
					<textarea id={`${prefix}-description`} class="input min-h-10" rows="2" bind:value={description} maxlength="500" disabled={saving}></textarea>
				</Field>
				<Field label={m.business_form_folder()} for={`${prefix}-folder`} help={m.business_form_folder_help()}>
					<input id={`${prefix}-folder`} type="text" class="input" bind:value={group} maxlength="80" autocomplete="off" disabled={saving} />
				</Field>
				<Segmented legend={m.business_form_rule()} options={rules} bind:value={rule} name={`${prefix}-rule`} help={ruleHelp} disabled={saving} />
				{#if aggregation === 'at_least'}
					<Field label={m.business_form_min_ok()} for={`${prefix}-min`} error={minOkError} help={m.business_form_min_ok_help()}>
						<input
							id={`${prefix}-min`}
							type="text"
							inputmode="numeric"
							class="input max-w-24 tnum"
							bind:value={minOk}
							autocomplete="off"
							disabled={saving}
							aria-invalid={minOkError ? 'true' : undefined}
						/>
					</Field>
				{/if}
				<Field label={m.business_form_alert()} for={`${prefix}-alert`} help={m.business_form_alert_help()} inline>
					<Toggle id={`${prefix}-alert`} bind:checked={alert} disabled={saving} label={m.business_form_alert()} />
				</Field>
			</div>

			<div class="grid content-start gap-3">
				<div>
					<p class="text-sm font-semibold text-ink">{m.business_form_components()}</p>
					<p class="mt-0.5 text-[0.8125rem] text-ink-2">{m.business_form_components_help()}</p>
				</div>
				<Combobox
					id={`${prefix}-components`}
					{options}
					selected={components.map(String)}
					ontoggle={toggle}
					label={m.business_form_components_search()}
					emptyText={m.business_form_components_no_match()}
					summary={components.length > 0 ? m.business_form_components_selected({ count: components.length }) : ''}
					disabled={saving}
				/>
				{#if components.length === 0}
					<p class="text-[0.8125rem] text-ink-2">{m.business_form_components_none()}</p>
				{:else}
					<ul class="divide-y divide-line rounded-lg border border-line bg-surface" role="list" aria-label={m.business_form_components()}>
						{#each components as id (id)}
							{@const target = byId.get(id)}
							<li class="flex min-h-10 items-center justify-between gap-2 ps-3 pe-1">
								<span class="min-w-0 text-sm text-ink">
									<span class="break-words">{target?.name ?? `#${id}`}</span>
									{#if target?.kind === 'business'}<span class="ms-1.5 text-[0.8125rem] text-ink-2">{m.business_component_service()}</span>{/if}
								</span>
								<button
									type="button"
									class="inline-flex size-10 shrink-0 items-center justify-center rounded-lg text-ink-2 hover:bg-surface-2 hover:text-ink focus-visible:outline-2 focus-visible:outline-signal"
									aria-label={m.business_form_component_remove({ name: target?.name ?? `#${id}` })}
									disabled={saving}
									onclick={() => toggle(String(id), false)}
								>
									<Trash2 class="size-4" aria-hidden="true" />
								</button>
							</li>
						{/each}
					</ul>
				{/if}
			</div>
		</div>

		{#if error}
			<ErrorNotice {error} title={m.business_form_error()} />
		{/if}
		<div class="flex flex-wrap items-center gap-2 border-t border-line pt-4">
			<Button type="submit" variant="primary" loading={saving} disabled={!formValid(name, aggregation, Number(minOk), components.length)}>
				{initial ? m.business_form_save() : m.business_form_create()}
			</Button>
			<Button variant="ghost" onclick={oncancel} disabled={saving}>{m.business_form_cancel()}</Button>
		</div>
	</form>
</Panel>
