<script lang="ts">
	/**
	 * Two gestures on a problem that is still going on, shown in its unfolded
	 * details: change its severity by hand (for this occurrence only: it goes
	 * back to the rule's once the condition clears), and close it by hand. A
	 * closed problem leaves the list at once without a resolution message, and
	 * stays closed while its condition holds: it only comes back, as a new
	 * alert, after things went back to normal. Both are recorded in the audit
	 * log. Hidden for viewers.
	 */
	import type { Alert, AlertSeverity } from '#lib/api/index.js';
	import { closeAlert, setAlertSeverity } from '#lib/api/index.js';
	import { Confirm } from '#lib/ui/index.js';
	import { auth } from '#lib/stores/auth.svelte.js';
	import { m } from '#lib/paraglide/messages.js';
	import { severityWord } from './helpers';

	interface Props {
		alert: Alert;
		/** The rule's own severity, offered as "back to the rule's". */
		ruleSeverity?: AlertSeverity;
		/** Something changed: the page reloads its list. */
		onchanged?: () => void;
	}

	let { alert, ruleSeverity, onchanged }: Props = $props();

	const LEVELS: AlertSeverity[] = ['info', 'warning', 'critical'];
	const RULE = '';

	let busy = $state(false);
	let error = $state<string | null>(null);
	const selectId = $derived(`severity-${alert.fingerprint.replace(/[^a-zA-Z0-9_-]/g, '_')}`);
	const current = $derived(alert.severity_override ?? RULE);

	async function changeSeverity(event: Event) {
		const value = (event.currentTarget as HTMLSelectElement).value;
		busy = true;
		error = null;
		try {
			await setAlertSeverity(alert.fingerprint, value === RULE ? null : (value as AlertSeverity));
			onchanged?.();
		} catch (cause) {
			error = cause instanceof Error ? cause.message : m.alerts_problem_error();
		} finally {
			busy = false;
		}
	}

	async function close() {
		busy = true;
		error = null;
		try {
			await closeAlert(alert.fingerprint);
			onchanged?.();
		} catch (cause) {
			error = cause instanceof Error ? cause.message : m.alerts_problem_error();
		} finally {
			busy = false;
		}
	}
</script>

{#if auth.canOperate}
	<div class="flex flex-wrap items-end gap-2">
		<label class="flex flex-col gap-1" for={selectId}>
			<span class="text-ink-3">{m.alerts_problem_severity()}</span>
			<select id={selectId} class="input h-10 min-w-40 sm:h-8" value={current} disabled={busy} onchange={changeSeverity}>
				<option value={RULE}>
					{ruleSeverity ? m.alerts_problem_severity_rule_named({ severity: severityWord(ruleSeverity) }) : m.alerts_problem_severity_rule()}
				</option>
				{#each LEVELS as level (level)}
					<option value={level}>{severityWord(level)}</option>
				{/each}
			</select>
		</label>
		<Confirm variant="secondary" confirmLabel={m.alerts_problem_close_confirm()} loading={busy} onconfirm={close} class="h-10 sm:h-8">
			{m.alerts_problem_close()}
		</Confirm>
	</div>
	{#if alert.severity_override && alert.severity_set_by}
		<p class="mt-1 text-ink-2">{m.alerts_problem_severity_set_by({ who: alert.severity_set_by })}</p>
	{/if}
	<p class="mt-1 text-ink-3">{m.alerts_problem_close_hint()}</p>
	{#if error}
		<p class="mt-1 text-warning-ink" role="alert">{error}</p>
	{/if}
{/if}
