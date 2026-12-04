<script lang="ts">
	import { withBase } from '#lib/paths.js';
	/**
	 * One line of the Alerts "Now" list: what is wrong, where, why, since when,
	 * and the actions that matter: Dismiss, a "…" menu (Ack, Snooze, "Never for
	 * this device") and Open. Everything else — every affected container or
	 * disk, who acknowledged it, why it is suppressed — waits behind a click
	 * on the row, which unfolds it in place.
	 *
	 * The status is read from the icon's shape and its hidden word, and from
	 * the group heading above (Warning, Advisory…); the row shows a plate as
	 * well whenever the heading does not already say it.
	 *
	 * In selection mode a click on the row picks it instead of unfolding it.
	 */
	import type { Alert, AlertHistoryEntry, AlertPhase, Silence } from '#lib/api/index.js';
	import type { Tone } from '#lib/ui/index.js';
	import { Button, Plate } from '#lib/ui/index.js';
	import {
		formatDateTime,
		formatDuration,
		formatFailureReason,
		formatRelative,
		parseServerDate,
		type ProbeStatus
	} from '#lib/format.js';
	import { alertDetail, coveringSilence, formatAlertValue, targetsById } from './helpers';
	import { isFlagUnit } from './rules/units';
	import { operatorSymbol, recentTransitions, secondsSince } from './facts';
	import { fingerprintsOf, type Folded } from './list';
	import { m } from '#lib/paraglide/messages.js';
	import {
		AlertTriangle,
		BellOff,
		CheckCheck,
		ChevronDown,
		CircleAlert,
		CircleDashed,
		Info,
		ArrowUpRight,
		Unplug
	} from 'lucide-svelte';
	import AlertActions from './AlertActions.svelte';
	import AckControl from './AckControl.svelte';
	import SnoozeControl from './SnoozeControl.svelte';
	import { auth } from '#lib/stores/auth.svelte.js';
	import AlertRemediation from '#lib/components/remediation/AlertRemediation.svelte';
	import { alertsStore } from '#lib/stores/alerts.svelte.js';
	import { incidentRole, symptomsText } from './correlation/summary';
	import ProblemControls from './ProblemControls.svelte';

	interface Props {
		folded: Folded;
		/** Show the row's plate (the group heading does not already carry its word). */
		showPlate?: boolean;
		/** "Open" on the row itself (off when the group heading already links the monitor). */
		showOpen?: boolean;
		silences?: Silence[];
		/** The pending or firing alert of an unreachable device, when one exists: gives the row a real acknowledgement. */
		deviceAlert?: Alert;
		/** Recent phase transitions (already loaded by the page): the mini history in the details. */
		history?: AlertHistoryEntry[];
		/** The device's last probe verdict, when it has one. */
		probe?: ProbeStatus;
		expanded?: boolean;
		ontoggle?: () => void;
		selecting?: boolean;
		selected?: boolean;
		onselect?: (on: boolean) => void;
		onchanged?: () => void;
	}

	let {
		folded,
		showPlate = false,
		showOpen = true,
		silences = [],
		deviceAlert,
		history = [],
		probe,
		expanded = false,
		ontoggle,
		selecting = false,
		selected = false,
		onselect,
		onchanged
	}: Props = $props();

	const row = $derived(folded.row);
	const alert = $derived(row.kind === 'alert' ? row.alert : null);
	const target = $derived(row.target);
	/**
	 * A stand-in alert for an unreachable device that no rule has noticed yet:
	 * it has nothing to acknowledge, but a snooze scoped to the whole device
	 * (no label matchers) quiets it and every rule of that device.
	 */
	const deviceStandIn = $derived(
		row.kind === 'device'
			? ({
					fingerprint: `device:${row.target.id}`,
					rule_uid: 'host_down',
					rule_name: row.plate,
					target_id: row.target.id,
					labels: {}
				} as unknown as Alert)
			: null
	);
	/** Tickets opened for this alert (and the folded ones) by the ticket channels. */
	const tickets = $derived.by(() => {
		if (row.kind !== 'alert') return [];
		const seen = new Set<string>();
		return [row.alert, ...folded.extra]
			.flatMap((a) => a.tickets ?? [])
			.filter((t) => {
				const key = `${t.channel_id}:${t.label}`;
				if (seen.has(key)) return false;
				seen.add(key);
				return true;
			});
	});
	const detailsId = $derived(`alert-details-${row.key.replace(/[^a-zA-Z0-9_-]/g, '_')}`);

	/** What is wrong: the rule's name, or the device's state word. */
	const title = $derived(alert ? alert.rule_name || alert.rule_uid : row.plate);
	/** Where: the device, or "No monitor" for an instance-wide alert. */
	const where = $derived(
		target?.name ??
			(alert && alert.target_id !== null
				? m.alerts_scope_device({ id: alert.target_id })
				: m.alerts_needs_no_device())
	);
	/** Every affected series, in full (the details list them all). */
	const details = $derived(
		row.kind === 'alert'
			? [row.alert, ...folded.extra].map((a) => alertDetail(a, row.rule)).filter(Boolean)
			: []
	);
	/** Why, in one line: the first detail ("and 7 more"), or the device's error. */
	const why = $derived.by(() => {
		if (row.kind === 'device') return row.detail;
		if (details.length === 0) return '';
		const more = folded.extra.length;
		if (more > 0) return m.alerts_list_and_more({ first: details[0], count: more });
		// One series: the measured value reads next to the line it crossed.
		return limit && alert?.value !== null && alert?.value !== undefined ? `${details[0]} (${m.alerts_row_limit({ limit })})` : details[0];
	});
	/** The rule's line, "> 90%": what the value is compared with. An on/off rule has none. */
	const limit = $derived(
		row.kind === 'alert' && row.rule && !isFlagUnit(row.rule.unit)
			? `${operatorSymbol(row.rule.operator)} ${formatAlertValue(row.rule.threshold, row.rule.unit)}`
			: ''
	);
	const forText = $derived(
		row.kind === 'alert' && row.rule && row.rule.for_secs > 0 ? formatDuration(row.rule.for_secs) : ''
	);
	/** How long the problem has lasted, from the moment it started. */
	const lasting = $derived.by(() => {
		const secs = secondsSince(parseServerDate(row.since), Date.now());
		return secs === null ? '' : formatDuration(secs);
	});
	/** The last verdict of the probe: the server's error, else the probe's failure reason. */
	const probeError = $derived.by(() => {
		if (row.kind !== 'alert' || !target) return '';
		if (target.last_error) {
			return target.error_kind === 'config'
				? m.alerts_detail_probe_config({ error: target.last_error })
				: target.last_error;
		}
		return probe && !probe.up ? formatFailureReason(probe.reason) : '';
	});
	const lastData = $derived(target?.last_probe_at ?? null);
	const recent = $derived(recentTransitions(history, fingerprintsOf(folded)));
	const PHASE_WORD: Record<AlertPhase, () => string> = {
		ok: () => m.alerts_history_phase_ok(),
		pending: () => m.alerts_history_phase_pending(),
		firing: () => m.alerts_history_phase_firing(),
		resolved: () => m.alerts_history_phase_resolved()
	};

	const ICON: Record<Tone, typeof AlertTriangle> = {
		warning: AlertTriangle,
		advisory: CircleAlert,
		info: Info,
		ghost: CircleDashed,
		signal: Info,
		muted: Unplug
	};
	const Icon = $derived(
		alert?.acked ? CheckCheck : alert?.silenced ? BellOff : ICON[row.tone]
	);
	const ICON_INK: Record<Tone, string> = {
		warning: 'text-warning-ink',
		advisory: 'text-advisory-ink',
		info: 'text-info-ink',
		ghost: 'text-ink-3',
		signal: 'text-signal-ink',
		muted: 'text-ink-3'
	};
	const quiet = $derived(row.tone === 'muted' || row.tone === 'ghost');

	function timeOf(value: string | null | undefined): string {
		if (!value) return '';
		const at = new Date(value);
		if (Number.isNaN(at.getTime())) return '';
		return at.toDateString() === new Date().toDateString()
			? at.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' })
			: formatDateTime(at);
	}
	const snoozeUntil = $derived(alert ? (coveringSilence(alert, silences)?.active_until ?? null) : null);
	const ackedLine = $derived(
		alert?.acked
			? m.alerts_row_acked({
					by: alert.acked_by ? m.alerts_row_acked_by({ name: alert.acked_by }) : '',
					until: timeOf(alert.acked_until) ? m.alerts_row_until({ time: timeOf(alert.acked_until) }) : '',
					note: alert.ack_note ? m.alerts_row_acked_note({ note: alert.ack_note }) : ''
				})
			: ''
	);
	/** The message split around the parent's name, so the name stays a link. */
	const suppressedParts = $derived(m.alerts_row_suppressed_by({ parent: '\u0000' }).split('\u0000'));
	const suppressed = $derived(alert?.effective_phase === 'suppressed');
	/** Its place in a correlated incident: the symptom of a cause, or the cause of symptoms. */
	const storeTargets = $derived(targetsById(alertsStore.targets));
	const incident = $derived(alert ? incidentRole(alert, alertsStore.alerts, storeTargets) : null);

	function onmain() {
		if (selecting) {
			if (alert) onselect?.(!selected);
		} else {
			ontoggle?.();
		}
	}
</script>

<li data-list-row class={`group/row relative ${selected ? 'row-selected bg-signal-soft/60' : ''}`}>
	<div class={`flex min-h-14 items-center gap-1 pe-1.5 ps-3 sm:gap-2 sm:pe-2 sm:ps-4 ${selecting ? '' : 'max-sm:flex-wrap'}`}>
		{#if selecting}
			<label class="-ms-1 inline-flex size-10 shrink-0 cursor-pointer items-center justify-center">
				<input
					type="checkbox"
					class="size-4 accent-[var(--c-signal)] disabled:opacity-30"
					checked={selected}
					disabled={!alert}
					aria-label={m.alerts_bulk_select_row({ name: `${title} — ${where}` })}
					onchange={(e) => onselect?.((e.currentTarget as HTMLInputElement).checked)}
				/>
			</label>
		{/if}

		<button
			type="button"
			class={`flex min-w-0 flex-1 items-center gap-3 self-stretch rounded-md py-2.5 text-start focus-visible:outline-offset-2 ${selecting ? '' : 'max-sm:basis-full'}`}
			aria-expanded={selecting ? undefined : expanded}
			aria-controls={selecting ? undefined : detailsId}
			aria-pressed={selecting && alert ? selected : undefined}
			onclick={onmain}
		>
			<Icon class={`size-[1.125rem] shrink-0 ${ICON_INK[row.tone]}`} aria-hidden="true" />
			<span class="sr-only">{row.plate}:</span>
			<span class="min-w-0 flex-1">
				<span class="flex min-w-0 items-center gap-2">
					<span class={`min-w-0 font-semibold max-sm:line-clamp-2 sm:truncate ${quiet ? 'text-ink-2' : 'text-ink'}`} dir="auto">{title}</span>
					{#if showPlate && row.kind === 'alert'}
						<Plate tone={row.tone} label={row.plate} bare class="shrink-0 max-sm:hidden" />
					{/if}
					{#if row.since}
						<time class="tnum ms-auto shrink-0 text-[0.75rem] text-ink-2 sm:hidden" datetime={row.since}>
							{formatRelative(row.since)}
						</time>
					{/if}
				</span>
				<span class="mt-0.5 flex min-w-0 items-baseline gap-1.5 text-[0.8125rem] text-ink-2">
					<span class={`min-w-0 truncate font-medium ${why ? 'max-w-[55%] shrink-0' : ''}`} dir="auto">{where}</span>
					{#if why}
						<span class="text-ink-3" aria-hidden="true">·</span>
						<span class={`min-w-0 truncate ${row.kind === 'device' && row.state !== 'misconfigured' ? 'text-warning-ink' : ''}`} dir="auto">{why}</span>
					{/if}
				</span>
			</span>
			{#if row.since}
				<time
					class="tnum shrink-0 text-[0.8125rem] text-ink-2 max-sm:hidden"
					datetime={row.since}
					title={formatDateTime(row.since)}
				>
					{formatRelative(row.since)}
				</time>
			{/if}
		</button>

		{#if !selecting}
			<div class="flex shrink-0 items-center gap-0.5 max-sm:-mt-1 max-sm:w-full max-sm:justify-end max-sm:pb-1">
				{#if alert}
					<AlertActions
						{alert}
						extra={folded.extra}
						{target}
						rule={row.kind === 'alert' ? row.rule : undefined}
						{silences}
						onchanged={() => onchanged?.()}
					/>
				{/if}
				{#if deviceStandIn && auth.canOperate}
					<!-- Same two icons as an alert row: acknowledge (check) and snooze (bell). -->
					{#if deviceAlert}
						<AckControl alert={deviceAlert} iconOnly floating onchanged={() => onchanged?.()} />
					{/if}
					<SnoozeControl
						alert={deviceStandIn}
						target={row.kind === 'device' ? row.target : undefined}
						{silences}
						iconOnly
						onchanged={() => onchanged?.()}
					/>
				{/if}
				{#if target && showOpen}
					<Button
						size="sm"
						variant="ghost"
						href={`/targets/${target.id}`}
						aria-label={m.alerts_list_open_named({ name: target.name })}
						title={m.alerts_list_open_named({ name: target.name })}
						class="!w-10 !px-0 sm:!w-8"
					>
						<ArrowUpRight class="size-4" aria-hidden="true" />
					</Button>
				{/if}
				<button
					type="button"
					tabindex="-1"
					aria-hidden="true"
					class="inline-flex h-10 w-6 items-center justify-center rounded-lg text-ink-3 transition-colors hover:bg-surface-2 hover:text-ink sm:size-8"
					onclick={() => ontoggle?.()}
				>
					<ChevronDown class={`size-4 transition-transform duration-200 ${expanded ? 'rotate-180' : ''}`} />
				</button>
			</div>
		{/if}
	</div>

	{#if expanded && !selecting}
		<div id={detailsId} class="border-t border-line bg-canvas-deep/40 px-4 pt-3 pb-4 text-[0.8125rem] sm:ps-[3.25rem]">
			<dl class="grid gap-x-6 gap-y-1.5 sm:grid-cols-[auto_minmax(0,1fr)]">
				<dt class="text-ink-3">{m.alerts_list_detail_state()}</dt>
				<dd class="text-ink">{row.plate}</dd>
				{#if row.since}
					<dt class="text-ink-3">
						{row.kind === 'device' ? m.alerts_list_detail_last_report() : m.alerts_list_detail_since()}
					</dt>
					<dd class="tnum text-ink">{formatDateTime(row.since)} · {formatRelative(row.since)}</dd>
				{:else if row.kind === 'device'}
					<dt class="text-ink-3">{m.alerts_list_detail_last_report()}</dt>
					<dd class="text-ink">{m.alerts_device_never_reported()}</dd>
				{/if}
				{#if alert && row.kind === 'alert'}
					{#if lasting}
						<dt class="text-ink-3">{m.alerts_detail_lasting()}</dt>
						<dd class="tnum text-ink">{lasting}</dd>
					{/if}
					{#if target}
						<dt class="text-ink-3">{m.alerts_detail_monitor()}</dt>
						<dd class="break-words text-ink">
							<a
								href={withBase(`/targets/${target.id}`)}
								class="font-medium underline decoration-line-strong underline-offset-2 hover:decoration-ink"
								>{target.name}</a
							>
							<span class="text-ink-2"> · <bdi>{target.address}</bdi></span>
						</dd>
					{/if}
					{#if alert.labels.slo_id && /^\d+$/.test(alert.labels.slo_id)}
						<dt class="text-ink-3">{m.w3tech_alerts_detail_slo()}</dt>
						<dd class="break-words text-ink">
							<a
								href={withBase(`/status?tab=slo&slo=${alert.labels.slo_id}`)}
								class="font-medium underline decoration-line-strong underline-offset-2 hover:decoration-ink"
								>{alert.labels.slo || `#${alert.labels.slo_id}`}</a
							>
						</dd>
					{/if}
					<dt class="text-ink-3">{m.alerts_detail_rule()}</dt>
					<dd class="break-words text-ink">{title}</dd>
					{#if alert.value !== null && Number.isFinite(alert.value) && !isFlagUnit(row.rule?.unit)}
						<dt class="text-ink-3">{m.alerts_detail_value()}</dt>
						<dd class="tnum text-ink">
							{formatAlertValue(alert.value, row.rule?.unit)}{#if limit}<span class="text-ink-2">
									· {forText ? m.alerts_detail_limit_for({ limit, duration: forText }) : m.alerts_row_limit({ limit })}</span
								>{/if}
						</dd>
					{:else if limit}
						<dt class="text-ink-3">{m.alerts_detail_limit()}</dt>
						<dd class="tnum text-ink">{forText ? m.alerts_detail_limit_for({ limit, duration: forText }) : limit}</dd>
					{/if}
					{#if alert.last_eval_at}
						<dt class="text-ink-3">{m.alerts_detail_checked()}</dt>
						<dd class="tnum text-ink">{formatRelative(alert.last_eval_at)}</dd>
					{/if}
					{#if lastData}
						<dt class="text-ink-3">{m.alerts_detail_last_data()}</dt>
						<dd class="tnum text-ink">{formatRelative(lastData)}</dd>
					{/if}
					{#if probeError}
						<dt class="text-ink-3">{m.alerts_detail_probe_error()}</dt>
						<dd class="break-words text-warning-ink">{probeError}</dd>
					{/if}
					<dt class="text-ink-3">{m.alerts_detail_notified()}</dt>
					<dd class="text-ink">
						{#if alert.notify_count > 0 && alert.last_notified_at}
							{m.alerts_detail_notified_value({ count: alert.notify_count, when: formatRelative(alert.last_notified_at) })}
						{:else}
							{m.alerts_detail_notified_none()}
						{/if}
					</dd>
				{/if}
				{#if row.kind === 'device'}
					<dt class="text-ink-3">{m.alerts_list_detail_address()}</dt>
					<dd class="break-all text-ink">{row.target.address}</dd>
					{#if row.detail}
						<dt class="text-ink-3">{m.alerts_list_detail_cause()}</dt>
						<dd class="break-words text-ink">{row.detail}</dd>
					{/if}
				{/if}
				{#if details.length > 0}
					<dt class="text-ink-3">{m.alerts_list_detail_affected({ count: details.length })}</dt>
					<dd>
						<ul class="space-y-0.5">
							{#each details as line, i (i)}
								<li class="break-words text-ink">{line}</li>
							{/each}
						</ul>
					</dd>
				{/if}
			</dl>

			{#if row.kind === 'alert'}
				<div class="mt-3">
					<p class="text-ink-3">{m.alerts_detail_recent()}</p>
					{#if recent.length === 0}
						<p class="mt-0.5 text-ink-2">{m.alerts_detail_recent_none()}</p>
					{:else}
						<ol class="mt-1 space-y-1 border-s border-line ps-3">
							{#each recent as entry (entry.id)}
								<li class="flex flex-wrap items-baseline gap-x-2 text-ink">
									<span class="font-medium">
										{m.alerts_detail_recent_move({
											before: PHASE_WORD[entry.from_phase](),
											after: PHASE_WORD[entry.to_phase]()
										})}
									</span>
									{#if entry.value !== null && Number.isFinite(entry.value)}
										<span class="tnum text-ink-2">{formatAlertValue(entry.value, row.rule?.unit)}</span>
									{/if}
									<time class="tnum text-ink-3" datetime={entry.at} title={formatDateTime(entry.at)}>
										{formatRelative(entry.at)}
									</time>
								</li>
							{/each}
						</ol>
					{/if}
				</div>
			{/if}

			{#if alert?.learning}
				<p class="mt-2 text-ink-2">
					{suppressed ? m.alerts_row_learning_suppressed() : m.alerts_row_learning({ days: 14 })}
				</p>
			{/if}
			{#if incident?.role === 'symptom'}
				<p class="mt-2 text-ink-2">
					{incident.cause && incident.causeTarget
						? m.alerts_row_correlated_symptom({
								cause: incident.cause.rule_name || incident.cause.rule_uid,
								device: incident.causeTarget.name
							})
						: m.alerts_row_correlated_symptom_unknown()}
				</p>
			{:else if incident?.role === 'held'}
				<p class="mt-2 text-ink-2">{m.alerts_row_correlated_held()}</p>
			{:else if suppressed && row.kind === 'alert' && row.parent && row.parent.id === alert?.target_id}
				<p class="mt-2 text-ink-2">{m.alerts_row_suppressed_self()}</p>
			{:else if suppressed && row.kind === 'alert' && row.parent}
				<p class="mt-2 text-ink-2">
					{suppressedParts[0]}<a href={withBase(`/targets/${row.parent.id}`)} class="font-medium text-ink underline decoration-line-strong underline-offset-2 hover:decoration-ink">{row.parent.name}</a>{suppressedParts[1]}
				</p>
			{/if}
			{#if incident?.role === 'cause'}
				<p class="mt-2 text-ink-2">
					{m.alerts_row_correlated_cause({ symptoms: symptomsText(incident.symptoms, storeTargets) })}
				</p>
			{/if}
			{#if alert?.acked}
				<p class="mt-2 text-ink-2">{ackedLine}</p>
			{:else if alert?.silenced}
				<p class="mt-2 text-ink-2">
					{m.alerts_row_snoozed({
						until: timeOf(snoozeUntil) ? m.alerts_row_until({ time: timeOf(snoozeUntil) }) : ''
					})}
				</p>
			{/if}

			{#if alert?.after_change}
				<p class="mt-2 text-ink-2">{m.w5annot_alert_after_change({ title: alert.after_change.title })}</p>
			{/if}

			{#if tickets.length > 0}
				<p class="mt-2 text-ink-2">
					{m.alerts_row_tickets()}
					{#each tickets as ticket (`${ticket.channel_id}:${ticket.label}`)}
						{#if /^https?:\/\//.test(ticket.url)}
							<a
								href={withBase(ticket.url)}
								target="_blank"
								rel="noopener noreferrer"
								class="font-medium text-ink underline decoration-line-strong underline-offset-2 hover:decoration-ink"
								>{ticket.label}</a
							>
						{:else}
							<span class="font-medium text-ink">{ticket.label}</span>
						{/if}
						<span class="me-2">
							({ticket.channel_name}{ticket.state === 'closed' ? `, ${m.alerts_row_ticket_closed()}` : ''})</span
						>
					{/each}
				</p>
			{/if}
			{#if alert}
				<AlertRemediation fingerprint={alert.fingerprint} />
			{/if}
			{#if alert && row.kind === 'alert'}
				<div class="mt-3">
					<ProblemControls {alert} ruleSeverity={row.rule?.severity} onchanged={() => onchanged?.()} />
				</div>
			{/if}

			<div class="mt-3 flex flex-wrap items-start gap-2">
				{#if target}
					<Button size="sm" variant="secondary" href={`/targets/${target.id}`}>
						{m.alerts_row_open_device()}
						<ArrowUpRight class="size-3.5" aria-hidden="true" />
					</Button>
				{/if}
			</div>
		</div>
	{/if}
</li>
