import { describe, expect, it } from 'vitest';
import type { AlertRule, Channel, ChannelKindInfo, CollectorInfo, Silence, Target } from '../src/api';
import * as channels from '../src/manage/channelForm';
import { canEnd, endPayload, windowPayload, windowState, blankWindow } from '../src/manage/maintenance';
import * as monitors from '../src/manage/monitorForm';
import { buildRulePayload, conditionLocked, draftFromRule, validateRule } from '../src/manage/ruleForm';
import { hasPdf, pdfName, schedulePayload } from '../src/manage/reports';

// --- Monitors: the form is whatever GET /api/collectors says ------------------------------------

const option = (over: Record<string, unknown>) => ({ key: 'k', label: 'K', help: '', placeholder: '', default: '', required: false, input: 'text', choices: [], group: '', items: [], columns: [], ...over });

const collector = (over: Partial<CollectorInfo> = {}): CollectorInfo =>
  ({
    kind: 'proxmox',
    label: 'Proxmox',
    summary: '',
    examples: [],
    credential_types: ['api_token', 'none'],
    credentials: [
      {
        kind: 'api_token',
        label: 'API token',
        help: '',
        fields: [
          { key: 'token_id', label: 'Token ID', help: '', placeholder: '', input: 'text', choices: [], required: true },
          { key: 'secret', label: 'Secret', help: '', placeholder: '', input: 'password', choices: [], required: true }
        ]
      },
      { kind: 'none', label: 'None', help: '', fields: [] }
    ],
    address_hint: '',
    default_port: 8006,
    setup: { title: '', steps: [], warning: '', doc_url: '' },
    options: [
      option({ key: 'verify', input: 'boolean' }),
      option({ key: 'mode', input: 'select', choices: ['a', 'b'] }),
      option({ key: 'scan', input: 'checklist', items: [{ value: 'x', label: 'X', help: '', badges: [] }, { value: 'y', label: 'Y', help: '', badges: [] }] }),
      option({ key: 'future', input: 'hologram' }),
      option({ key: 'rows', input: 'rows' })
    ],
    requirements: [],
    metrics: [],
    views: [],
    beta: false,
    ...over
  }) as unknown as CollectorInfo;

const target = (over: Partial<Target> = {}): Target =>
  ({
    id: 7,
    name: 'pve',
    address: 'pve.lan',
    kind: 'proxmox',
    profile_id: null,
    interval_secs: 60,
    enabled: true,
    tags: { verify: 'true', legacy: 'keep' },
    credential_kind: 'API token',
    has_secret: true,
    credential_public: { token_id: 'root@pam!dm' },
    group_name: '',
    ...over
  }) as unknown as Target;

describe('monitor form: secrets', () => {
  it('never prefills a secret and keeps the public parts', () => {
    const draft = monitors.draftFromTarget(target(), collector());
    expect(draft.credKind).toBe('api_token');
    expect(draft.cred.token_id).toBe('root@pam!dm');
    expect(draft.cred.secret).toBe('');
  });

  it('leaves the credential out of an edit when nothing changed (the server keeps the secret)', () => {
    const c = collector();
    const draft = monitors.draftFromTarget(target(), c);
    expect(monitors.buildPayload(draft, c, target()).credential).toBeUndefined();
  });

  it('a blank secret with only another field changed is omitted, not sent empty', () => {
    const c = collector();
    const draft = { ...monitors.draftFromTarget(target(), c), name: 'renamed', note: 'x' };
    expect(monitors.hasErrors(monitors.validateDraft(draft, c, target()))).toBe(false);
    expect(monitors.buildPayload(draft, c, target()).credential).toBeUndefined();
  });

  it('a typed secret is sent', () => {
    const c = collector();
    const draft = monitors.draftFromTarget(target(), c);
    draft.cred.secret = 'abc';
    expect(monitors.buildPayload(draft, c, target()).credential).toEqual({ type: 'api_token', token_id: 'root@pam!dm', secret: 'abc' });
  });

  it('a changed token ID without a new secret asks for the secret again and sends nothing blank', () => {
    const c = collector();
    const draft = monitors.draftFromTarget(target(), c);
    draft.cred.token_id = 'other@pam!x';
    const errors = monitors.validateDraft(draft, c, target());
    expect(errors.cred.secret).toBe('reenter');
  });

  it('a moved address voids the saved secret too', () => {
    const c = collector();
    const draft = { ...monitors.draftFromTarget(target(), c), address: 'elsewhere.lan' };
    expect(monitors.validateDraft(draft, c, target()).cred.secret).toBe('reenter');
  });

  it('a new monitor needs its required fields', () => {
    const c = collector();
    const errors = monitors.validateDraft(monitors.newDraft(c), c, null);
    expect(errors.name).toBe('name');
    expect(errors.address).toBe('address');
    expect(errors.cred.secret).toBe('required');
    expect(errors.cred.token_id).toBe('required');
  });

  it('clearing is explicit: the credential becomes none and no field is required', () => {
    const c = collector();
    expect(monitors.canClearSecret(c, target())).toBe(true);
    expect(monitors.canClearSecret(c, target({ has_secret: false }))).toBe(false);
    const draft = { ...monitors.draftFromTarget(target(), c), clearSecret: true };
    expect(monitors.hasErrors(monitors.validateDraft(draft, c, target()))).toBe(false);
    expect(monitors.buildPayload(draft, c, target()).credential).toEqual({ type: 'none' });
  });

  it('cannot clear when the type has no "none" family', () => {
    const c = collector({ credentials: collector().credentials.slice(0, 1) });
    expect(monitors.canClearSecret(c, target())).toBe(false);
  });

  it('maps the label the server returns back to a family', () => {
    expect(monitors.kindFromLabel('SNMP community', 'x')).toBe('snmp_community');
    expect(monitors.kindFromLabel("Jeton d'API", 'x')).toBe('api_token');
    expect(monitors.kindFromLabel('something new', 'fallback')).toBe('fallback');
  });
});

describe('monitor form: unknown types fall back to text', () => {
  it('draws known option inputs and everything else as text', () => {
    const byKey = Object.fromEntries(collector().options.map((o) => [o.key, monitors.controlOf(o)]));
    expect(byKey).toEqual({ verify: 'boolean', mode: 'select', scan: 'checklist', future: 'text', rows: 'text' });
  });

  it('a select without choices is text', () => {
    expect(monitors.controlOf(option({ input: 'select', choices: [] }) as never)).toBe('text');
  });

  it('credential fields: password, select, and unknown inputs as text', () => {
    const field = (input: string, choices: string[] = []) => ({ key: 'k', label: 'K', help: '', placeholder: '', input, choices, required: false }) as never;
    expect(monitors.credentialControl(field('password'))).toBe('password');
    expect(monitors.credentialControl(field('select', ['a']))).toBe('select');
    expect(monitors.credentialControl(field('select'))).toBe('text');
    expect(monitors.credentialControl(field('fingerprint'))).toBe('text');
  });

  it('a type the server does not describe still edits (no credentials, no options)', () => {
    const draft = monitors.draftFromTarget(target({ kind: 'mystery' }), null);
    const payload = monitors.buildPayload({ ...draft, name: 'n2' }, null, target({ kind: 'mystery' }));
    expect(payload.name).toBe('n2');
    expect(payload.kind).toBe('mystery');
    expect(payload.credential).toBeUndefined();
  });

  it('an unknown credential family sends its fields as they are', () => {
    const c = collector({
      credentials: [{ kind: 'quantum', label: 'Quantum', help: '', fields: [{ key: 'key', label: 'Key', help: '', placeholder: '', input: 'qubit', choices: [], required: true } as never] }]
    });
    const draft = monitors.newDraft(c);
    draft.name = 'a';
    draft.address = 'b';
    draft.cred.key = 'v';
    expect(monitors.validateDraft(draft, c, null).cred).toEqual({});
    expect(monitors.buildPayload(draft, c, null).credential).toEqual({ type: 'quantum', key: 'v' });
  });
});

describe('monitor form: tags', () => {
  it('an empty value removes the tag, other tags are kept', () => {
    const c = collector();
    let draft = monitors.draftFromTarget(target(), c);
    draft = monitors.setTag(draft, 'mode', 'b');
    expect(monitors.buildPayload(draft, c, target()).tags).toEqual({ verify: 'true', legacy: 'keep', mode: 'b' });
    draft = monitors.setTag(draft, 'mode', '');
    draft = monitors.setTag(draft, 'verify', '');
    expect(monitors.buildPayload(draft, c, target()).tags).toEqual({ legacy: 'keep' });
  });

  it('a checklist is blank when everything is ticked and "-" when nothing is', () => {
    const scan = collector().options.find((o) => o.key === 'scan') as never;
    expect(monitors.encodeChecked(scan, ['x', 'y'])).toBe('');
    expect(monitors.encodeChecked(scan, [])).toBe('-');
    expect(monitors.encodeChecked(scan, ['y'])).toBe('y');
    expect(monitors.checkedValues(scan, undefined)).toEqual(['x', 'y']);
    expect(monitors.checkedValues(scan, '-')).toEqual([]);
  });

  it('checks the interval bounds', () => {
    const c = collector();
    const base = { ...monitors.newDraft(c), name: 'a', address: 'b', clearSecret: true };
    expect(monitors.validateDraft({ ...base, interval: '5' }, c, null).interval).toBe('interval');
    expect(monitors.validateDraft({ ...base, interval: 'abc' }, c, null).interval).toBe('interval');
    expect(monitors.validateDraft({ ...base, interval: '30' }, c, null).interval).toBeUndefined();
  });

  it('pausing keeps every saved value and sends no credential', () => {
    const payload = monitors.togglePayload(target(), false);
    expect(payload.enabled).toBe(false);
    expect(payload.tags).toEqual({ verify: 'true', legacy: 'keep' });
    expect(payload.credential).toBeUndefined();
  });
});

// --- Channels: the form is whatever GET /api/notify/kinds says ----------------------------------

const field = (over: Record<string, unknown>) => ({ key: 'k', label: 'K', required: false, input: 'text', help: '', placeholder: '', options: [], shape: 'scalar', default: '', ...over });

const kind = (over: Partial<ChannelKindInfo> = {}): ChannelKindInfo =>
  ({
    kind: 'webhook',
    label: 'Webhook',
    summary: '',
    doc_url: '',
    settings: [
      field({ key: 'url', input: 'url', required: true, destination: true }),
      field({ key: 'to', input: 'text', shape: 'list' }),
      field({ key: 'headers', input: 'text', shape: 'object' }),
      field({ key: 'port', input: 'number' }),
      field({ key: 'tls', input: 'boolean' }),
      field({ key: 'odd', input: 'holographic' })
    ],
    secrets: [field({ key: 'token', input: 'password', required: true })],
    ...over
  }) as unknown as ChannelKindInfo;

const channel = (over: Partial<Channel> = {}): Channel =>
  ({ id: 3, name: 'ops', kind: 'webhook', enabled: true, settings: { url: 'https://x', to: ['a', 'b'], headers: { k: 'v' }, port: 25, tls: true }, has_secret: true, last_error: null, last_sent_at: null, ...over }) as unknown as Channel;

describe('channel form', () => {
  it('draws unknown input types as text and lists / objects as multiline', () => {
    const info = kind();
    const by = Object.fromEntries(info.settings.map((f) => [f.key, channels.controlOf(f)]));
    expect(by).toEqual({ url: 'text', to: 'multiline', headers: 'multiline', port: 'number', tls: 'boolean', odd: 'text' });
    expect(channels.controlOf(info.secrets[0], true)).toBe('password');
  });

  it('reads saved settings back as text, never the secret', () => {
    const draft = channels.draftFromChannel(channel(), kind());
    expect(draft.settings.to).toBe('a\nb');
    expect(draft.settings.headers).toBe('{\n  "k": "v"\n}');
    expect(draft.settings.port).toBe('25');
    expect(draft.secrets).toEqual({});
  });

  it('an edit with no typed secret omits `secrets` (the server keeps them)', () => {
    const info = kind();
    const draft = channels.draftFromChannel(channel(), info);
    const payload = channels.buildPayload(draft, info, channel());
    expect('secrets' in payload).toBe(false);
    expect(payload.settings).toMatchObject({ url: 'https://x', to: ['a', 'b'], headers: { k: 'v' }, port: 25 });
  });

  it('sends only the secret keys that were typed', () => {
    const info = kind({ secrets: [field({ key: 'token', input: 'password' }), field({ key: 'other', input: 'password' })] as never });
    const draft = { ...channels.draftFromChannel(channel(), info), secrets: { token: 'n', other: '' } };
    expect(channels.buildPayload(draft, info, channel()).secrets).toEqual({ token: 'n' });
  });

  it('clearing the secrets is explicit: `secrets: {}`', () => {
    const info = kind();
    const draft = { ...channels.draftFromChannel(channel(), info), clearSecrets: true };
    expect(channels.buildPayload(draft, info, channel()).secrets).toEqual({});
    expect(channels.hasErrors(channels.validate(draft, info, channel()))).toBe(true); // the secret is required and now gone
  });

  it('a new channel needs its required secret and settings', () => {
    const info = kind();
    const errors = channels.validate({ ...channels.newDraft(info), name: 'x' }, info, null);
    expect(errors.settings.url).toBe('required');
    expect(errors.secrets.token).toBe('required');
  });

  it('moving the destination demands the secrets again', () => {
    const info = kind();
    const draft = channels.draftFromChannel(channel(), info);
    draft.settings.url = 'https://elsewhere';
    expect(channels.destinationChanged(draft, channel(), info)).toBe(true);
    expect(channels.validate(draft, info, channel()).secrets.token).toBe('reenter');
    draft.secrets.token = 'again';
    expect(channels.validate(draft, info, channel()).secrets.token).toBeUndefined();
  });

  it('rejects an object setting that is not JSON and a bad number', () => {
    const info = kind();
    const draft = channels.draftFromChannel(channel(), info);
    draft.settings.headers = '{nope';
    draft.settings.port = 'abc';
    const errors = channels.validate(draft, info, channel());
    expect(errors.settings.headers).toBe('json');
    expect(errors.settings.port).toBe('number');
  });

  it('a kind the server does not describe: toggle keeps the saved settings', () => {
    expect(channels.kindOf([kind()], 'mystery')).toBeNull();
    expect(channels.togglePayload(channel(), false)).toEqual({ name: 'ops', kind: 'webhook', enabled: false, settings: channel().settings });
  });
});

// --- Rules, windows, reports ---------------------------------------------------------------------

const rule = (over: Partial<AlertRule> = {}): AlertRule =>
  ({
    id: 1,
    uid: 'u',
    name: 'CPU',
    description: '',
    kind: 'threshold',
    query: 'up',
    operator: '>',
    threshold: 90,
    clear_threshold: null,
    for_secs: 300,
    severity: 'warning',
    selector: { kind: 'all' },
    channels: [2],
    params: {},
    unit: '%',
    repeat_secs: null,
    escalate_after_secs: null,
    enabled: true,
    builtin: false,
    overrides: [],
    last_fired_at: null,
    ...over
  }) as unknown as AlertRule;

describe('alert rules', () => {
  it('an edit sends back what the form does not show', () => {
    const payload = buildRulePayload({ ...draftFromRule(rule()), threshold: '95' }, rule());
    expect(payload).toMatchObject({ uid: 'u', unit: '%', selector: { kind: 'all' }, threshold: 95, channels: [2], condition: null });
  });

  it('a guided rule keeps its condition and its derived query', () => {
    const guided = rule({ condition: { any: 'thing' } as never });
    expect(conditionLocked(guided)).toBe(true);
    const payload = buildRulePayload({ ...draftFromRule(guided), name: 'Renamed', query: 'ignored' }, guided);
    expect(payload.query).toBe('up');
    expect(payload.condition).toEqual({ any: 'thing' });
    expect(payload.name).toBe('Renamed');
  });

  it('validates a new rule', () => {
    expect(validateRule({ ...draftFromRule(rule()), name: '', query: '', threshold: 'x', forSecs: '-1' }, null).sort()).toEqual(['for', 'name', 'query', 'threshold']);
  });
});

const silence = (over: Partial<Silence> = {}): Silence =>
  ({ id: 1, name: 'w', comment: '', target_id: null, matchers: {}, schedule: { kind: 'once', starts_at: '2026-01-01T10:00:00Z', ends_at: '2026-01-01T12:00:00Z' }, enabled: true, active_now: true, active_until: null, next_start_at: null, ...over }) as unknown as Silence;

describe('maintenance windows', () => {
  it('schedules a one-off window from now', () => {
    const now = new Date('2026-03-01T08:00:00Z');
    const payload = windowPayload({ ...blankWindow(), name: ' Upgrade ', duration: '1d' }, now);
    expect(payload.name).toBe('Upgrade');
    expect(payload.schedule).toEqual({ kind: 'once', starts_at: '2026-03-01T08:00:00.000Z', ends_at: '2026-03-02T08:00:00.000Z' });
  });

  it('ends a one-off window now, and switches a recurring one off', () => {
    const now = new Date('2026-01-01T11:00:00Z');
    const once = endPayload(silence(), now);
    expect(once.schedule).toMatchObject({ kind: 'once', ends_at: '2026-01-01T11:00:00.000Z' });
    const weekly = silence({ schedule: { kind: 'weekly', days: [0], start_minute: 0, end_minute: 60, utc_offset_minutes: 0 } });
    expect(endPayload(weekly, now).enabled).toBe(false);
    expect(canEnd(weekly)).toBe(true);
    expect(canEnd(silence({ active_now: false }))).toBe(false);
  });

  it('names the state', () => {
    expect(windowState(silence())).toBe('active');
    expect(windowState(silence({ enabled: false }))).toBe('off');
    expect(windowState(silence({ active_now: false }), new Date('2027-01-01T00:00:00Z'))).toBe('ended');
    expect(windowState(silence({ active_now: false, next_start_at: '2030-01-01T00:00:00' }))).toBe('upcoming');
  });
});

describe('reports', () => {
  it('a PUT replaces the schedule: every saved value goes back, only `enabled` changes', () => {
    const schedule = { id: 4, name: 'Monthly SLA', enabled: true, frequency: 'monthly', weekday: 0, day_of_month: 1, hour: 7, timezone: 'UTC', recipients: ['a@b.c'], channel_id: null, kind: 'sla', attach_pdf: true, attach_csv: false, page_id: null, objective: 99.9, layout: 'plain', scope: 'all' } as never;
    expect(schedulePayload(schedule, false)).toMatchObject({ name: 'Monthly SLA', enabled: false, recipients: ['a@b.c'], objective: 99.9, kind: 'sla' });
    expect(hasPdf(schedule)).toBe(true);
    expect(pdfName(schedule)).toBe('monthly-sla-4.pdf');
  });
});
