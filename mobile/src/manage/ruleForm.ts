/**
 * Logic of the alert rule form. No React.
 *
 * A shipped (builtin) rule can only be switched on or off or reset; a rule built from a guided
 * condition keeps it (the server derives query and threshold from it), so only its name, severity,
 * channels and switch are edited here; everything the form does not show is sent back unchanged.
 */
import type { AlertRule, AlertRulePayload, AlertSeverity, RuleOperator } from '#lib/api/types.js';

export const OPERATORS: RuleOperator[] = ['>', '>=', '<', '<='];
export const SEVERITIES: AlertSeverity[] = ['critical', 'warning', 'info'];

export interface RuleDraft {
  name: string;
  description: string;
  query: string;
  operator: string;
  threshold: string;
  forSecs: string;
  severity: string;
  enabled: boolean;
  channels: number[];
}

export function blankRule(): RuleDraft {
  return { name: '', description: '', query: '', operator: '>', threshold: '', forSecs: '300', severity: 'warning', enabled: true, channels: [] };
}

export function draftFromRule(rule: AlertRule): RuleDraft {
  return {
    name: rule.name,
    description: rule.description ?? '',
    query: rule.query,
    operator: rule.operator,
    threshold: String(rule.threshold),
    forSecs: String(rule.for_secs),
    severity: rule.severity,
    enabled: rule.enabled,
    channels: [...rule.channels]
  };
}

/** The condition cannot be edited here: a guided rule, or a kind other than a plain threshold. */
export function conditionLocked(rule: AlertRule | null): boolean {
  return !!rule && (!!rule.condition || rule.kind !== 'threshold');
}

export type RuleError = 'name' | 'query' | 'threshold' | 'for';

export function validateRule(draft: RuleDraft, rule: AlertRule | null): RuleError[] {
  const errors: RuleError[] = [];
  if (!draft.name.trim()) errors.push('name');
  if (conditionLocked(rule)) return errors;
  if (!draft.query.trim()) errors.push('query');
  if (draft.threshold.trim() === '' || !Number.isFinite(Number(draft.threshold))) errors.push('threshold');
  if (!/^\d+$/.test(draft.forSecs.trim())) errors.push('for');
  return errors;
}

export function toggleChannel(channels: number[], id: number): number[] {
  return channels.includes(id) ? channels.filter((entry) => entry !== id) : [...channels, id];
}

/** `POST` or `PUT` body. On edit, whatever the form does not show is the saved rule's value. */
export function buildRulePayload(draft: RuleDraft, rule: AlertRule | null): AlertRulePayload {
  const common = {
    name: draft.name.trim(),
    description: draft.description.trim(),
    severity: draft.severity,
    enabled: draft.enabled,
    channels: draft.channels
  };
  if (!rule) {
    return {
      ...common,
      kind: 'threshold',
      query: draft.query.trim(),
      operator: draft.operator,
      threshold: Number(draft.threshold),
      for_secs: Number(draft.forSecs.trim()),
      selector: { kind: 'all' }
    };
  }
  const kept = {
    uid: rule.uid,
    kind: rule.kind,
    clear_threshold: rule.clear_threshold,
    selector: rule.selector,
    params: rule.params,
    unit: rule.unit,
    repeat_secs: rule.repeat_secs,
    escalate_after_secs: rule.escalate_after_secs
  };
  if (conditionLocked(rule)) {
    return {
      ...common,
      ...kept,
      query: rule.query,
      operator: rule.operator,
      threshold: rule.threshold,
      for_secs: rule.for_secs,
      condition: rule.condition ?? null
    };
  }
  return {
    ...common,
    ...kept,
    query: draft.query.trim(),
    operator: draft.operator,
    threshold: Number(draft.threshold),
    for_secs: Number(draft.forSecs.trim()),
    condition: null
  };
}
