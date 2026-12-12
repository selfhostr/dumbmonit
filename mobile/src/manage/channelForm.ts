/**
 * Logic of the notification channel form, driven by `GET /api/notify/kinds`. No React.
 *
 * Secrets never come back from the server (`has_secret` only). On edit a blank secret field is
 * left out of `secrets`, which keeps the stored value (the server merges keys); clearing is
 * explicit (`secrets: {}`). Omitting `secrets` altogether keeps everything. A channel whose kind
 * this build does not describe is shown generically (read-only settings, switch, test, delete).
 */
import type { Channel, ChannelField, ChannelKindInfo, ChannelPayload } from '#lib/api/types.js';

export interface ChannelDraft {
  name: string;
  kind: string;
  enabled: boolean;
  /** Text of every setting, by key. */
  settings: Record<string, string>;
  /** Text of every secret typed, by key; blank = untouched. */
  secrets: Record<string, string>;
  clearSecrets: boolean;
}

export type ControlKind = 'text' | 'number' | 'boolean' | 'select' | 'multiline' | 'password';

/** The control for a field; an input type this build does not know is text. */
export function controlOf(field: ChannelField, secret = false): ControlKind {
  if (secret || field.input === 'password') return 'password';
  switch (field.input) {
    case 'number':
    case 'boolean':
      return field.input;
    case 'select':
      return field.options.length > 0 ? 'select' : 'text';
    case 'textarea':
      return 'multiline';
    default:
      // `list` and `object` values are edited as text, one entry per line / JSON.
      return field.shape !== 'scalar' ? 'multiline' : 'text';
  }
}

export function stringify(value: unknown, field: ChannelField): string {
  if (value === undefined || value === null) return '';
  if (field.shape === 'list') return Array.isArray(value) ? value.map(String).join('\n') : String(value);
  if (field.shape === 'object') {
    if (typeof value === 'string') return value;
    try {
      return JSON.stringify(value, null, 2);
    } catch {
      return '';
    }
  }
  return typeof value === 'object' ? JSON.stringify(value) : String(value);
}

export function kindOf(kinds: ChannelKindInfo[], kind: string): ChannelKindInfo | null {
  return kinds.find((entry) => entry.kind === kind) ?? null;
}

export function newDraft(info: ChannelKindInfo): ChannelDraft {
  const settings: Record<string, string> = {};
  for (const field of info.settings) settings[field.key] = field.default ?? '';
  return { name: '', kind: info.kind, enabled: true, settings, secrets: {}, clearSecrets: false };
}

export function draftFromChannel(channel: Channel, info: ChannelKindInfo | null): ChannelDraft {
  const settings: Record<string, string> = {};
  if (info) {
    for (const field of info.settings) settings[field.key] = stringify(channel.settings[field.key], field);
  }
  return { name: channel.name, kind: channel.kind, enabled: channel.enabled, settings, secrets: {}, clearSecrets: false };
}

/** A destination field changed: the stored secrets cannot follow, they must be typed again. */
export function destinationChanged(draft: ChannelDraft, channel: Channel | null, info: ChannelKindInfo | null): boolean {
  if (!channel || !info) return false;
  return info.settings.some(
    (field) => field.destination === true && (draft.settings[field.key] ?? '') !== stringify(channel.settings[field.key], field)
  );
}

export type ErrorCode = 'name' | 'required' | 'json' | 'number' | 'reenter';

export interface ChannelErrors {
  name?: ErrorCode;
  settings: Record<string, ErrorCode>;
  secrets: Record<string, ErrorCode>;
}

export function validate(draft: ChannelDraft, info: ChannelKindInfo | null, channel: Channel | null): ChannelErrors {
  const errors: ChannelErrors = { settings: {}, secrets: {} };
  if (!draft.name.trim()) errors.name = 'name';
  if (!info) return errors;
  for (const field of info.settings) {
    const value = (draft.settings[field.key] ?? '').trim();
    if (field.required && !value && field.input !== 'boolean') errors.settings[field.key] = 'required';
    else if (value && field.input === 'number' && !Number.isFinite(Number(value))) errors.settings[field.key] = 'number';
    else if (value && field.shape === 'object' && parseObject(value) === null) errors.settings[field.key] = 'json';
  }
  const moved = destinationChanged(draft, channel, info);
  for (const field of info.secrets) {
    const value = draft.secrets[field.key] ?? '';
    if (draft.clearSecrets && !channel) continue;
    const stored = !!channel?.has_secret && !draft.clearSecrets;
    if (value) continue;
    if (moved && channel?.has_secret) errors.secrets[field.key] = 'reenter';
    else if (field.required && !stored) errors.secrets[field.key] = 'required';
  }
  return errors;
}

export function hasErrors(errors: ChannelErrors): boolean {
  return !!errors.name || Object.keys(errors.settings).length > 0 || Object.keys(errors.secrets).length > 0;
}

function parseObject(text: string): Record<string, unknown> | null {
  try {
    const value: unknown = JSON.parse(text);
    return value && typeof value === 'object' && !Array.isArray(value) ? (value as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

function settingValue(field: ChannelField, text: string): unknown {
  const value = text.trim();
  if (field.shape === 'list') {
    return text
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter(Boolean);
  }
  if (field.shape === 'object') return parseObject(value) ?? {};
  if (field.input === 'number') return Number(value);
  if (field.input === 'boolean') return value === 'true';
  return value;
}

/** The body of `POST /api/notify/channels` or `PUT /api/notify/channels/{id}`. */
export function buildPayload(draft: ChannelDraft, info: ChannelKindInfo, channel: Channel | null): ChannelPayload {
  const settings: Record<string, unknown> = {};
  for (const field of info.settings) {
    const text = draft.settings[field.key] ?? '';
    // A blank setting is left out: the server applies the field's default.
    if (text.trim() === '' && field.input !== 'boolean') continue;
    settings[field.key] = settingValue(field, text);
  }
  const typed: Record<string, string> = {};
  for (const field of info.secrets) {
    const value = draft.secrets[field.key] ?? '';
    if (value !== '') typed[field.key] = value;
  }
  const payload: ChannelPayload = { name: draft.name.trim(), kind: draft.kind, enabled: draft.enabled, settings };
  // Clearing sends `{}`; secrets typed at the same time replace the stored ones key by key.
  if (Object.keys(typed).length > 0 || !channel) payload.secrets = typed;
  else if (draft.clearSecrets) payload.secrets = {};
  return payload;
}

/** Enable or disable: the saved settings are sent back as they are, `secrets` is omitted so the server keeps it. */
export function togglePayload(channel: Channel, enabled: boolean): ChannelPayload {
  return { name: channel.name, kind: channel.kind, enabled, settings: channel.settings };
}
