/** Maintenance windows (silences): payload building and what "end" means for each schedule kind. No React. */
import { parseServerDate } from '../features/data';
import type { Silence, SilencePayload, TargetId } from '#lib/api/types.js';

export const WINDOW_DURATIONS = [
  { id: '1h', secs: 3600 },
  { id: '4h', secs: 4 * 3600 },
  { id: '1d', secs: 24 * 3600 },
  { id: '7d', secs: 7 * 24 * 3600 }
] as const;

export type DurationId = (typeof WINDOW_DURATIONS)[number]['id'];

export interface WindowDraft {
  name: string;
  comment: string;
  /** `null`: every monitor. */
  targetId: TargetId | null;
  /** One of the presets, from now. */
  duration: DurationId;
}

export function blankWindow(): WindowDraft {
  return { name: '', comment: '', targetId: null, duration: '4h' };
}

/** A one-off window from `now` for the chosen duration. */
export function windowPayload(draft: WindowDraft, now = new Date()): SilencePayload {
  const secs = WINDOW_DURATIONS.find((entry) => entry.id === draft.duration)?.secs ?? 4 * 3600;
  const comment = draft.comment.trim();
  return {
    name: draft.name.trim(),
    ...(comment ? { comment } : {}),
    target_id: draft.targetId,
    matchers: {},
    schedule: { kind: 'once', starts_at: now.toISOString(), ends_at: new Date(now.getTime() + secs * 1000).toISOString() },
    enabled: true
  };
}

/** The saved window as a payload, with a replaced schedule or switch. */
function basePayload(silence: Silence): SilencePayload {
  return {
    name: silence.name,
    comment: silence.comment || undefined,
    target_id: silence.target_id,
    matchers: silence.matchers,
    schedule: silence.schedule,
    enabled: silence.enabled
  };
}

/**
 * End a window now. A one-off window gets `ends_at = now`; a recurring or open-ended one
 * (weekly, monthly, "until recovery") is switched off, keeping it for later.
 */
export function endPayload(silence: Silence, now = new Date()): SilencePayload {
  const base = basePayload(silence);
  if (silence.schedule.kind === 'once') {
    return { ...base, schedule: { ...silence.schedule, ends_at: now.toISOString() } };
  }
  return { ...base, enabled: false };
}

/** Can the window be ended now: it is running (or recurring and enabled). */
export function canEnd(silence: Silence): boolean {
  return silence.active_now || (silence.enabled && silence.schedule.kind !== 'once');
}

export type WindowState = 'active' | 'upcoming' | 'ended' | 'off';

export function windowState(silence: Silence, now = new Date()): WindowState {
  if (!silence.enabled) return 'off';
  if (silence.active_now) return 'active';
  if (silence.next_start_at) return 'upcoming';
  const schedule = silence.schedule;
  if (schedule.kind === 'once' && (parseServerDate(schedule.ends_at)?.getTime() ?? Infinity) <= now.getTime()) return 'ended';
  return 'upcoming';
}
