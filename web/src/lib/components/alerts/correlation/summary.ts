/**
 * Correlation rules and correlated alerts, said in words.
 */
import type { Alert, AlertRule, CorrelationScope, MatchCondition, Target } from '#lib/api/index.js';
import { m } from '#lib/paraglide/messages.js';
import { getLocale } from '#lib/paraglide/runtime.js';

/** "Within 5 min on the same site": the scope and the window of a rule. */
export function scopeSentence(scope: CorrelationScope, windowSecs: number): string {
	const minutes = Math.round(windowSecs / 60);
	if (scope.kind === 'tag') return m.alerts_correlation_summary_tag({ minutes, key: scope.key });
	if (scope.kind === 'site') return m.alerts_correlation_summary_site({ minutes });
	return m.alerts_correlation_summary_device({ minutes });
}

/** One condition as a short chip text: a rule's name, a device kind, `key=value`. */
export function conditionText(condition: MatchCondition, rules: Map<string, AlertRule>): string {
	if (condition.field === 'tag') return `${condition.key}=${condition.value}`;
	if (condition.field === 'rule') return rules.get(condition.value)?.name || condition.value;
	return condition.value;
}

/** What a row of the "Now" list says about its place in a correlated incident. */
export type IncidentRole =
	| { role: 'symptom'; cause: Alert | undefined; causeTarget: Target | undefined }
	| { role: 'cause'; symptoms: Alert[] }
	| { role: 'held' }
	| null;

/**
 * The alert's role in a correlated incident, read from the active alerts: a
 * symptom points at its cause (`correlated_to`), a cause is pointed at, and a
 * symptom that fired first and waits for its cause is held (suppressed by a
 * correlation rule, with no cause yet).
 */
export function incidentRole(alert: Alert, alerts: Alert[], targets: Map<number, Target>): IncidentRole {
	if (!alert.correlated_to && alert.correlation_id !== null && alert.effective_phase === 'suppressed') {
		return { role: 'held' };
	}
	if (alert.correlated_to) {
		const cause = alerts.find((other) => other.fingerprint === alert.correlated_to);
		const causeTargetId = cause ? cause.target_id : null;
		const causeTarget = causeTargetId !== null ? targets.get(causeTargetId) : undefined;
		return { role: 'symptom', cause, causeTarget };
	}
	const symptoms = alerts.filter((other) => other.correlated_to === alert.fingerprint);
	return symptoms.length > 0 ? { role: 'cause', symptoms } : null;
}

/** "HTTP down on web and Disk full on nas": the symptoms of a cause, for its row. */
export function symptomsText(symptoms: Alert[], targets: Map<number, Target>): string {
	const parts = symptoms.map((alert) => {
		const rule = alert.rule_name || alert.rule_uid;
		const target = alert.target_id !== null ? targets.get(alert.target_id) : undefined;
		return target ? m.alerts_row_correlated_item({ rule, device: target.name }) : rule;
	});
	return new Intl.ListFormat(getLocale(), { style: 'long', type: 'conjunction' }).format(parts);
}
