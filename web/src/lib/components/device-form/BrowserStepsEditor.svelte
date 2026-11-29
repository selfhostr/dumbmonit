<script lang="ts">
	import { m } from '#lib/paraglide/messages.js';
	/**
	 * Step editor of a browser scenario (`input: browser_steps`): one row per
	 * step, with the action, the fields that action needs, an optional name and
	 * (for a value typed into a page) a picker of the credential placeholders.
	 * The tag holds the JSON array the server reads.
	 *
	 * Rows move with the up and down buttons (or by dragging the grip with a
	 * mouse), and are removed one by one. "Run now" plays the scenario as typed
	 * and shows, on each row, how its step went, then why the run failed, the
	 * requests that were refused and the screenshot of the failure. What the
	 * server would refuse anyway is said under the row.
	 *
	 * At phone width a row stacks: the action and the buttons first, then one
	 * field per line.
	 */
	import { untrack } from 'svelte';
	import { ArrowDown, ArrowUp, GripVertical, Play, Plus, Trash2 } from 'lucide-svelte';
	import type { CollectorOption } from '#lib/api/index.js';
	import { formatLatency } from '#lib/format.js';
	import { Button, ErrorNotice, Field, StatusMark } from '#lib/ui/index.js';
	import BlockedRequests from '#lib/components/browser/BlockedRequests.svelte';
	import Screenshot from '#lib/components/browser/Screenshot.svelte';
	import StepStatus from '#lib/components/browser/StepStatus.svelte';
	import { actionLabel, errorKindLabel } from '#lib/components/browser/labels';
	import {
		ACTIONS,
		MAX_STEPS,
		SECRET_PLACEHOLDERS,
		URL_MODES,
		WAIT_MODES,
		emptyStep,
		moveStep,
		parseSteps,
		serializeSteps,
		stepIssues,
		stepsValid,
		type BrowserAction,
		type BrowserContext,
		type BrowserRunOutcome,
		type BrowserStep,
		type StepIssue,
		type UrlMode,
		type WaitMode
	} from './browser-steps';

	interface Props {
		option: CollectorOption;
		/** The tag as saved: a JSON array of steps, or nothing yet. */
		value: string | undefined;
		error?: string;
		browser?: BrowserContext;
		onchange: (value: string) => void;
	}

	let { option, value, error, browser, onchange }: Props = $props();

	interface Item {
		id: number;
		step: BrowserStep;
	}

	let nextId = 0;
	// Seeded once, like the rest of the form.
	let items = $state<Item[]>(untrack(() => parseSteps(value).map((step) => ({ id: nextId++, step }))));

	const id = $derived(`option-${option.key}`);
	const steps = $derived(items.map((item) => item.step));
	const issues = $derived(stepIssues(steps));
	const placeholders = $derived(SECRET_PLACEHOLDERS[browser?.credentialKind ?? ''] ?? []);

	function commit() {
		onchange(serializeSteps(items.map((item) => item.step)));
	}

	function edit(change: () => void) {
		change();
		commit();
	}

	function add() {
		if (items.length >= MAX_STEPS) return;
		items.push({ id: nextId++, step: emptyStep(items.length === 0 ? 'goto' : 'click') });
		commit();
	}

	function move(index: number, to: number) {
		items = moveStep(items, index, to);
		commit();
	}

	function remove(index: number) {
		items = items.filter((_, i) => i !== index);
		commit();
	}

	// Mouse drag: only the grip starts it, so text can still be selected in the fields.
	let dragFrom = $state<number | null>(null);
	let dragOver = $state<number | null>(null);

	function drop(index: number) {
		if (dragFrom !== null) move(dragFrom, index);
		dragFrom = null;
		dragOver = null;
	}

	function insertSecret(item: Item, name: string) {
		if (!name) return;
		edit(() => (item.step.value = `${item.step.value}{{secret.${name}}}`));
	}

	function fieldName(field: string): string {
		switch (field) {
			case 'url':
				return m.browser_field_url();
			case 'selector':
				return m.browser_field_selector();
			case 'value':
				return m.browser_field_value();
			case 'key':
				return m.browser_field_key();
			case 'text':
				return m.browser_field_text();
			case 'equals':
				return m.browser_urlmode_equals();
			case 'contains':
				return m.browser_urlmode_contains();
			case 'regex':
				return m.browser_urlmode_regex();
			default:
				return field;
		}
	}

	function issueText(issue: StepIssue): string {
		switch (issue.kind) {
			case 'first_goto':
				return m.browser_issue_first_goto();
			case 'missing':
				return m.browser_issue_missing({ field: fieldName(issue.field) });
			case 'too_long':
				return m.browser_issue_too_long({ field: fieldName(issue.field) });
			case 'sleep_range':
				return m.browser_issue_sleep();
			case 'regex_long':
				return m.browser_issue_regex_long();
			case 'secret_misplaced':
				return m.browser_issue_secret_misplaced({ field: fieldName(issue.field) });
			case 'secret_unknown':
				return m.browser_issue_secret_unknown({ name: issue.name });
		}
	}

	const waitLabel: Record<WaitMode, () => string> = {
		selector: () => m.browser_wait_selector(),
		text: () => m.browser_wait_text()
	};
	const urlModeLabel: Record<UrlMode, () => string> = {
		equals: () => m.browser_urlmode_equals(),
		contains: () => m.browser_urlmode_contains(),
		regex: () => m.browser_urlmode_regex()
	};

	function stateLabel(state: string): string {
		if (state === 'visible') return m.browser_state_visible();
		if (state === 'hidden') return m.browser_state_hidden();
		return m.browser_state_default();
	}

	// --- Run now ----------------------------------------------------------------
	let running = $state(false);
	let outcome = $state<BrowserRunOutcome | null>(null);
	let ranWith = $state('');
	let runError = $state<unknown>(null);

	/** The results describe the steps as they are now, not an earlier version. */
	const current = $derived(outcome !== null && ranWith === serializeSteps(steps));
	const canRun = $derived(Boolean(browser) && !browser?.blocked && stepsValid(steps));

	async function runNow() {
		if (!browser || running) return;
		running = true;
		runError = null;
		const snapshot = serializeSteps(steps);
		try {
			outcome = await browser.run(steps);
			ranWith = snapshot;
		} catch (cause) {
			outcome = null;
			runError = cause;
		} finally {
			running = false;
		}
	}

	function resultOf(index: number) {
		return current ? outcome?.run.steps.find((step) => step.index === index + 1) : undefined;
	}

	const iconButton =
		'inline-flex size-10 shrink-0 items-center justify-center rounded-md text-ink-2 hover:bg-surface-2 hover:text-ink disabled:pointer-events-none disabled:opacity-40';
	const monoInput = 'input font-mono text-[0.8125rem]';
	const noAutofill = { autocomplete: 'off', autocapitalize: 'off', spellcheck: false } as const;
</script>

<fieldset class="grid gap-2" aria-describedby={option.help ? `${id}-help` : undefined}>
	<legend class="mb-1 flex w-full flex-wrap items-center justify-between gap-x-4 gap-y-1">
		<span class="text-sm font-semibold text-ink">
			{option.label}{#if option.required}<span class="ml-0.5 text-warning" aria-hidden="true">*</span>{/if}
		</span>
		<Button variant="secondary" size="sm" onclick={add} disabled={items.length >= MAX_STEPS}>
			<Plus class="size-4" aria-hidden="true" />{m.browser_steps_add()}
		</Button>
	</legend>
	{#if option.help}
		<p id={`${id}-help`} class="text-[0.8125rem] text-ink-2">{option.help}</p>
	{/if}
	<p class="text-[0.8125rem] text-ink-2">
		{m.browser_steps_secrets_hint({ username: '{{secret.username}}', password: '{{secret.password}}', totp: '{{secret.totp}}', token: '{{secret.token}}' })}
	</p>

	{#if items.length === 0}
		<p class="text-[0.8125rem] text-ink-3">{m.browser_steps_empty()}</p>
		{#if error}<p class="text-[0.8125rem] font-medium text-warning-ink" role="alert">{error}</p>{/if}
	{/if}

	<ol class="grid gap-2">
		{#each items as item, index (item.id)}
			{@const found = issues.get(index) ?? []}
			{@const body = `${id}-step-${item.id}`}
			{@const number = String(index + 1)}
			{@const result = resultOf(index)}
			{@const step = item.step}
			<li
				class={`min-w-0 rounded-lg border bg-surface ${dragOver === index && dragFrom !== null && dragFrom !== index ? 'border-signal' : 'border-line'} ${dragFrom === index ? 'opacity-60' : ''}`}
				ondragover={(event) => {
					if (dragFrom === null) return;
					event.preventDefault();
					dragOver = index;
				}}
				ondrop={(event) => {
					event.preventDefault();
					drop(index);
				}}
			>
				<div class="flex flex-wrap items-center gap-1 p-1">
					<span
						class="inline-flex size-10 shrink-0 cursor-grab items-center justify-center rounded-md text-ink-3 hover:bg-surface-2 active:cursor-grabbing max-sm:hidden"
						role="presentation"
						draggable="true"
						ondragstart={(event) => {
							dragFrom = index;
							event.dataTransfer?.setData('text/plain', number);
							if (event.dataTransfer) event.dataTransfer.effectAllowed = 'move';
						}}
						ondragend={() => {
							dragFrom = null;
							dragOver = null;
						}}
					>
						<GripVertical class="size-4" aria-hidden="true" />
					</span>
					<span class="tnum inline-flex size-6 shrink-0 items-center justify-center rounded-full border border-line text-[0.75rem] font-semibold text-ink-2" aria-hidden="true">{number}</span>
					<select
						id={`${body}-action`}
						class="input min-w-[9rem] flex-1"
						aria-label={m.browser_field_action({ number })}
						value={step.action}
						onchange={(e) => edit(() => (step.action = e.currentTarget.value as BrowserAction))}
					>
						{#each ACTIONS as action (action)}
							<option value={action}>{actionLabel(action)}</option>
						{/each}
					</select>
					<div class="flex shrink-0 items-center">
						<button type="button" class={iconButton} aria-label={m.browser_steps_move_up({ number })} disabled={index === 0} onclick={() => move(index, index - 1)}>
							<ArrowUp class="size-4" aria-hidden="true" />
						</button>
						<button
							type="button"
							class={iconButton}
							aria-label={m.browser_steps_move_down({ number })}
							disabled={index === items.length - 1}
							onclick={() => move(index, index + 1)}
						>
							<ArrowDown class="size-4" aria-hidden="true" />
						</button>
						<button type="button" class={iconButton} aria-label={m.browser_steps_remove({ number })} onclick={() => remove(index)}>
							<Trash2 class="size-4" aria-hidden="true" />
						</button>
					</div>
				</div>

				<div id={body} class="grid gap-3 border-t border-line px-3 py-3 sm:grid-cols-2">
					{#if step.action === 'goto'}
						<Field label={m.browser_field_url()} for={`${body}-url`} help={m.browser_field_url_help()} required class="sm:col-span-2">
							<input
								id={`${body}-url`}
								class={monoInput}
								type="text"
								{...noAutofill}
								placeholder="/login"
								value={step.url}
								oninput={(e) => edit(() => (step.url = e.currentTarget.value))}
							/>
						</Field>
					{/if}

					{#if step.action === 'click' || step.action === 'fill' || step.action === 'select' || step.action === 'press' || step.action === 'assert_text'}
						{@const selectorRequired = step.action !== 'press' && step.action !== 'assert_text'}
						<Field
							label={m.browser_field_selector()}
							for={`${body}-selector`}
							help={m.browser_field_selector_help()}
							required={selectorRequired}
							class={step.action === 'fill' || step.action === 'select' ? '' : 'sm:col-span-2'}
						>
							<input
								id={`${body}-selector`}
								class={monoInput}
								type="text"
								{...noAutofill}
								placeholder={step.action === 'assert_text' || step.action === 'press' ? m.browser_field_selector_optional() : '#login, text=Sign in'}
								value={step.selector}
								oninput={(e) => edit(() => (step.selector = e.currentTarget.value))}
							/>
						</Field>
					{/if}

					{#if step.action === 'fill' || step.action === 'select'}
						<Field label={m.browser_field_value()} for={`${body}-value`} class="sm:col-span-1">
							<div class="flex items-center gap-2">
								<input
									id={`${body}-value`}
									class={`${monoInput} min-w-0 flex-1`}
									type="text"
									{...noAutofill}
									value={step.value}
									oninput={(e) => edit(() => (step.value = e.currentTarget.value))}
								/>
								{#if placeholders.length > 0}
									<select
										class="input w-auto max-w-[9rem] shrink-0"
										aria-label={m.browser_secret_insert()}
										value=""
										onchange={(e) => {
											insertSecret(item, e.currentTarget.value);
											e.currentTarget.value = '';
										}}
									>
										<option value="">{m.browser_secret_insert()}</option>
										{#each placeholders as name (name)}
											<option value={name}>{`{{secret.${name}}}`}</option>
										{/each}
									</select>
								{/if}
							</div>
						</Field>
					{/if}

					{#if step.action === 'press'}
						<Field label={m.browser_field_key()} for={`${body}-key`} help={m.browser_field_key_help()} required>
							<input
								id={`${body}-key`}
								class={monoInput}
								type="text"
								{...noAutofill}
								placeholder="Enter"
								value={step.key}
								oninput={(e) => edit(() => (step.key = e.currentTarget.value))}
							/>
						</Field>
					{/if}

					{#if step.action === 'wait_for'}
						<Field label={m.browser_field_wait_for()} for={`${body}-wait`}>
							<select id={`${body}-wait`} class="input" value={step.waitMode} onchange={(e) => edit(() => (step.waitMode = e.currentTarget.value as WaitMode))}>
								{#each WAIT_MODES as mode (mode)}
									<option value={mode}>{waitLabel[mode]()}</option>
								{/each}
							</select>
						</Field>
						{#if step.waitMode === 'text'}
							<Field label={m.browser_field_text()} for={`${body}-text`} required>
								<input id={`${body}-text`} class="input" type="text" {...noAutofill} value={step.text} oninput={(e) => edit(() => (step.text = e.currentTarget.value))} />
							</Field>
						{:else}
							<Field label={m.browser_field_selector()} for={`${body}-selector`} help={m.browser_field_selector_help()} required>
								<input
									id={`${body}-selector`}
									class={monoInput}
									type="text"
									{...noAutofill}
									placeholder="#welcome"
									value={step.selector}
									oninput={(e) => edit(() => (step.selector = e.currentTarget.value))}
								/>
							</Field>
						{/if}
						<Field label={m.browser_field_state()} for={`${body}-state`}>
							<select id={`${body}-state`} class="input" value={step.state} onchange={(e) => edit(() => (step.state = e.currentTarget.value))}>
								{#each ['', 'visible', 'hidden'] as state (state)}
									<option value={state}>{stateLabel(state)}</option>
								{/each}
							</select>
						</Field>
					{/if}

					{#if step.action === 'assert_text'}
						<Field label={m.browser_field_text()} for={`${body}-text`} required>
							<input id={`${body}-text`} class="input" type="text" {...noAutofill} value={step.text} oninput={(e) => edit(() => (step.text = e.currentTarget.value))} />
						</Field>
						<label class="flex min-h-10 items-center gap-2 text-sm text-ink sm:col-span-2">
							<input type="checkbox" class="size-5" checked={step.negate} onchange={(e) => edit(() => (step.negate = e.currentTarget.checked))} />
							{m.browser_field_negate()}
						</label>
					{/if}

					{#if step.action === 'assert_url'}
						<Field label={m.browser_field_url_mode()} for={`${body}-urlmode`}>
							<select id={`${body}-urlmode`} class="input" value={step.urlMode} onchange={(e) => edit(() => (step.urlMode = e.currentTarget.value as UrlMode))}>
								{#each URL_MODES as mode (mode)}
									<option value={mode}>{urlModeLabel[mode]()}</option>
								{/each}
							</select>
						</Field>
						<Field label={m.browser_field_pattern()} for={`${body}-pattern`} required>
							<input
								id={`${body}-pattern`}
								class={monoInput}
								type="text"
								{...noAutofill}
								placeholder={step.urlMode === 'regex' ? '^https://.*/home$' : '/home'}
								value={step.pattern}
								oninput={(e) => edit(() => (step.pattern = e.currentTarget.value))}
							/>
						</Field>
					{/if}

					{#if step.action === 'sleep'}
						<Field label={m.browser_field_ms()} for={`${body}-ms`} help={m.browser_field_ms_help()}>
							<input
								id={`${body}-ms`}
								class="input tnum"
								type="text"
								inputmode="numeric"
								autocomplete="off"
								value={step.ms}
								oninput={(e) => edit(() => (step.ms = e.currentTarget.value))}
							/>
						</Field>
					{/if}

					<Field label={m.browser_field_name()} for={`${body}-name`} class="sm:col-span-2">
						<input
							id={`${body}-name`}
							class="input"
							type="text"
							autocomplete="off"
							placeholder={m.browser_field_name_placeholder()}
							value={step.name}
							oninput={(e) => edit(() => (step.name = e.currentTarget.value))}
						/>
					</Field>
				</div>

				{#if result || found.length > 0}
					<div class="grid gap-1 border-t border-line px-3 py-2">
						{#if result}
							<StepStatus ok={result.ok} durationMs={result.duration_ms} status={result.status} />
							{#if result.ok === false && result.error}
								<p class="break-words text-[0.8125rem] font-medium text-warning-ink" role="alert">{result.error}</p>
							{/if}
						{/if}
						{#each found as issue, i (i)}
							<p class="flex items-start gap-2 text-[0.8125rem] font-medium text-warning-ink" role="alert">
								<StatusMark glyph="bang" tone="warning" label={m.browser_steps_needs_fixing()} class="mt-0.5" />
								<span>{issueText(issue)}</span>
							</p>
						{/each}
					</div>
				{/if}
			</li>
		{/each}
	</ol>

	{#if items.length >= MAX_STEPS}
		<p class="text-[0.8125rem] text-ink-2">{m.browser_steps_limit({ max: String(MAX_STEPS) })}</p>
	{/if}

	{#if browser}
		<div class="mt-2 grid gap-3 rounded-lg border border-line bg-surface-2 p-3" aria-live="polite">
			<div class="flex flex-wrap items-center gap-3">
				<Button variant="secondary" onclick={() => void runNow()} disabled={!canRun || running} loading={running}>
					<Play class="size-4" aria-hidden="true" />{running ? m.browser_run_running() : m.browser_run_now()}
				</Button>
				{#if browser.blocked}
					<span class="text-[0.8125rem] text-ink-2">{browser.blocked}</span>
				{:else if !stepsValid(steps)}
					<span class="text-[0.8125rem] text-ink-2">{m.browser_run_need_steps()}</span>
				{/if}
			</div>

			{#if runError}
				<ErrorNotice error={runError} title={m.browser_run_error()} />
			{/if}

			{#if outcome}
				{@const run = outcome.run}
				{#if !current}
					<p class="text-[0.8125rem] text-ink-2" role="status">{m.browser_run_stale()}</p>
				{/if}
				<div class="grid gap-3">
					<p class="flex flex-wrap items-center gap-x-2 text-sm font-semibold text-ink" role="status">
						<StatusMark glyph={run.ok ? 'none' : 'cross'} tone={run.ok ? 'signal' : 'warning'} label={run.ok ? m.browser_result_passed() : m.browser_result_failed()} />
						{#if run.ok}
							{m.browser_run_ok({ duration: formatLatency(run.duration_ms / 1000) })}
						{:else if run.failed_step}
							{m.browser_run_failed_step({ step: String(run.failed_step), duration: formatLatency(run.duration_ms / 1000) })}
						{:else}
							{m.browser_run_failed({ duration: formatLatency(run.duration_ms / 1000) })}
						{/if}
					</p>
					{#if run.error}
						<p class="break-words text-sm font-medium text-warning-ink">
							<span class="font-semibold">{errorKindLabel(run.error.kind)}</span>
							<span class="block">{run.error.message}</span>
						</p>
					{/if}
					{#if run.final_url}
						<p class="min-w-0 text-[0.8125rem] text-ink-2">{m.browser_last_final_url()} <span class="break-all font-mono">{run.final_url}</span></p>
					{/if}
					<BlockedRequests requests={run.blocked_requests} />
					{#if outcome.image}
						<Screenshot src={outcome.image} step={run.failed_step} />
					{/if}
				</div>
			{/if}
		</div>
	{/if}
</fieldset>
