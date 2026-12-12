/**
 * Logic of the monitor form, driven by `GET /api/collectors`: no React, so it is unit tested.
 *
 * Rules that matter:
 *  - a secret is never read back (the server sends `has_secret` only). On edit a blank secret field
 *    is left out of the payload, which keeps the saved secret; clearing is explicit (`clearSecret`);
 *  - an option or credential field whose input type this build does not know is edited as text;
 *  - tags are strings; options this form does not handle are kept as they are.
 */
import { checkedValues, encodeChecked } from '#lib/components/device-form/option-values.js';
import {
  secretDisabled,
  secretPolicy,
  toCredential,
  blankDraft,
  prefillDraft,
  draftChanged,
  type Draft,
  type SavedCredential,
  type SecretPolicy
} from '#lib/components/device-form/credential-edit.js';
import { MIN_INTERVAL_SECS, MAX_INTERVAL_SECS } from '#lib/components/device-form/interval.js';
import type {
  CollectorInfo,
  CollectorOption,
  Credential,
  CredentialField,
  CredentialView,
  Target,
  TargetPayload
} from '#lib/api/types.js';

export { checkedValues, encodeChecked };

/** The family label the server returns on read, mapped back to a family kind (English and French builds). */
const KIND_BY_LABEL: Record<string, string> = {
  'snmp community': 'snmp_community',
  'communauté snmp': 'snmp_community',
  'snmp v3': 'snmp_v3',
  'api token': 'api_token',
  "jeton d'api": 'api_token',
  'username / password': 'username_password',
  'utilisateur / mot de passe': 'username_password',
  radius: 'radius',
  'ssh login': 'ssh_login',
  'web login': 'web_login',
  none: 'none',
  aucune: 'none'
};

export function kindFromLabel(label: string | undefined, fallback: string): string {
  const key = label?.trim().toLowerCase().replace(/\s+/g, ' ') ?? '';
  return KIND_BY_LABEL[key] ?? fallback;
}

export interface MonitorDraft {
  name: string;
  address: string;
  kind: string;
  /** Seconds, typed. */
  interval: string;
  group: string;
  note: string;
  enabled: boolean;
  tags: Record<string, string>;
  credKind: string;
  cred: Draft;
  /** Explicit "forget the saved secret": the credential becomes `none`. */
  clearSecret: boolean;
}

/** Controls the form can draw. Anything else the server describes is drawn as text. */
export type ControlKind = 'text' | 'number' | 'boolean' | 'select' | 'checklist';

export function controlOf(option: CollectorOption): ControlKind {
  switch (option.input) {
    case 'number':
    case 'boolean':
    case 'checklist':
      return option.input;
    case 'select':
      return option.choices.length > 0 ? 'select' : 'text';
    default:
      return 'text';
  }
}

export function credentialControl(field: CredentialField): 'text' | 'password' | 'select' {
  if (field.input === 'password') return 'password';
  if (field.input === 'select' && field.choices.length > 0) return 'select';
  return 'text';
}

export function viewOf(collector: CollectorInfo | null, kind: string): CredentialView | null {
  return collector?.credentials.find((view) => view.kind === kind) ?? null;
}

/** The credential family shown first: the one the target uses, else the server's first. */
export function initialCredKind(collector: CollectorInfo | null, target: Target | null): string {
  const views = collector?.credentials ?? [];
  const first = views[0]?.kind ?? 'none';
  if (!target) return first;
  const kind = kindFromLabel(target.credential_kind, first);
  return views.some((view) => view.kind === kind) ? kind : first;
}

export function savedCredential(target: Target | null, kind: string): SavedCredential | null {
  return target ? { kind, has_secret: target.has_secret, public: target.credential_public ?? {} } : null;
}

export function newDraft(collector: CollectorInfo): MonitorDraft {
  const credKind = initialCredKind(collector, null);
  const view = viewOf(collector, credKind);
  const tags: Record<string, string> = {};
  for (const option of collector.options) {
    if (option.input === 'checklist' && option.default.trim()) tags[option.key] = option.default.trim();
  }
  return {
    name: '',
    address: '',
    kind: collector.kind,
    interval: '60',
    group: '',
    note: '',
    enabled: true,
    tags,
    credKind,
    cred: view ? blankDraft(view) : {},
    clearSecret: false
  };
}

export function draftFromTarget(target: Target, collector: CollectorInfo | null): MonitorDraft {
  const credKind = initialCredKind(collector, target);
  const view = viewOf(collector, credKind);
  return {
    name: target.name,
    address: target.address,
    kind: target.kind,
    interval: String(target.interval_secs),
    group: target.group_name ?? '',
    note: target.note ?? '',
    enabled: target.enabled,
    tags: { ...target.tags },
    credKind,
    cred: view ? prefillDraft(view, savedCredential(target, credKind)) : {},
    clearSecret: false
  };
}

/** Switches credential family: fresh fields (prefilled when it is the saved family). */
export function withCredKind(draft: MonitorDraft, collector: CollectorInfo | null, target: Target | null, kind: string): MonitorDraft {
  const view = viewOf(collector, kind);
  return {
    ...draft,
    credKind: kind,
    cred: view ? prefillDraft(view, savedCredential(target, kind)) : {},
    clearSecret: false
  };
}

/** An empty value removes the tag, so the server default applies. */
export function setTag(draft: MonitorDraft, key: string, value: string): MonitorDraft {
  const tags = { ...draft.tags };
  if (value === '') delete tags[key];
  else tags[key] = value;
  return { ...draft, tags };
}

export function tagValue(draft: MonitorDraft, option: CollectorOption): string {
  return draft.tags[option.key] ?? '';
}

export function secretPolicyOf(draft: MonitorDraft, collector: CollectorInfo | null, target: Target | null): SecretPolicy | null {
  const view = viewOf(collector, draft.credKind);
  if (!view || !target) return null;
  const destinationChanged = draft.address.trim() !== target.address || draft.kind !== target.kind;
  return secretPolicy(view, draft.cred, savedCredential(target, draft.credKind), destinationChanged);
}

/** True when a saved secret exists and clearing it is possible (the family `none` exists). */
export function canClearSecret(collector: CollectorInfo | null, target: Target | null): boolean {
  return !!target && target.has_secret && !!collector?.credentials.some((view) => view.kind === 'none');
}

export type ErrorCode = 'name' | 'address' | 'interval' | 'required' | 'reenter';

export interface DraftErrors {
  name?: ErrorCode;
  address?: ErrorCode;
  interval?: ErrorCode;
  /** Credential field key -> reason. */
  cred: Record<string, ErrorCode>;
}

export function validateDraft(draft: MonitorDraft, collector: CollectorInfo | null, target: Target | null): DraftErrors {
  const errors: DraftErrors = { cred: {} };
  if (!draft.name.trim()) errors.name = 'name';
  if (!draft.address.trim()) errors.address = 'address';
  const text = draft.interval.trim();
  const secs = Number(text);
  if (!/^\d+$/.test(text) || secs < MIN_INTERVAL_SECS || secs > MAX_INTERVAL_SECS) errors.interval = 'interval';
  const view = draft.clearSecret ? null : viewOf(collector, draft.credKind);
  if (view) {
    const policy = secretPolicyOf(draft, collector, target);
    for (const field of view.fields) {
      const raw = draft.cred[field.key] ?? '';
      const value = field.input === 'password' ? raw : raw.trim();
      if (secretDisabled(field.key, draft.cred)) continue;
      if (policy?.kept.includes(field.key) && !value) continue;
      if (policy?.reenter[field.key] && !value) errors.cred[field.key] = 'reenter';
      else if (field.required && !value) errors.cred[field.key] = 'required';
    }
  }
  return errors;
}

export function hasErrors(errors: DraftErrors): boolean {
  return !!errors.name || !!errors.address || !!errors.interval || Object.keys(errors.cred).length > 0;
}

/** What an edit of the credential sends: nothing when untouched (the server keeps it). */
export function credentialToSend(draft: MonitorDraft, collector: CollectorInfo | null, target: Target | null): Credential | undefined {
  if (draft.clearSecret) return { type: 'none' };
  const view = viewOf(collector, draft.credKind);
  if (!view) return undefined;
  if (!target) return toCredential(view, draft.cred, []);
  const saved = savedCredential(target, draft.credKind);
  const unchanged =
    draft.credKind === initialCredKind(collector, target) &&
    !draftChanged(draft.cred, prefillDraft(view, saved)) &&
    draft.address.trim() === target.address &&
    draft.kind === target.kind;
  if (unchanged) return undefined;
  const policy = secretPolicyOf(draft, collector, target);
  return toCredential(view, draft.cred, policy?.kept ?? []);
}

/** The body of `POST /api/targets` or `PUT /api/targets/{id}`. */
export function buildPayload(draft: MonitorDraft, collector: CollectorInfo | null, target: Target | null): TargetPayload {
  const payload: TargetPayload = {
    name: draft.name.trim(),
    address: draft.address.trim(),
    kind: draft.kind,
    interval_secs: Number(draft.interval.trim()),
    enabled: draft.enabled,
    tags: cleanTags(draft.tags),
    group_name: draft.group.trim(),
    note: draft.note.trim()
  };
  if (target?.profile_id) payload.profile_id = target.profile_id;
  const credential = credentialToSend(draft, collector, target);
  if (credential) payload.credential = credential;
  return payload;
}

function cleanTags(tags: Record<string, string>): Record<string, string> {
  return Object.fromEntries(Object.entries(tags).filter(([, value]) => value !== ''));
}

/** Pause or resume: the saved values with only `enabled` changed (no credential: the server keeps it). */
export function togglePayload(target: Target, enabled: boolean): TargetPayload {
  return {
    name: target.name,
    address: target.address,
    kind: target.kind,
    profile_id: target.profile_id,
    interval_secs: target.interval_secs,
    enabled,
    tags: target.tags,
    group_name: target.group_name ?? '',
    note: target.note ?? ''
  };
}
