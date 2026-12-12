import { useMemo, useState } from 'react';
import { View } from 'react-native';
import { createChannel, deleteChannel, listChannelKinds, testChannel, updateChannel, type Channel, type ChannelField, type ChannelKindInfo, type ChannelTestReport } from '../api';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space } from '../theme';
import { AppText, Banner, Button, Card, ErrorState, Field, ListRow, Loading, SectionTitle, SwitchRow, TextField } from '../ui';
import { Choices, SecretField } from './controls';
import {
  buildPayload,
  controlOf,
  destinationChanged,
  draftFromChannel,
  hasErrors,
  kindOf,
  newDraft,
  togglePayload,
  validate,
  type ChannelDraft,
  type ChannelErrors,
  type ErrorCode
} from './channelForm';
import { confirmAction, EditorHeader, EditorScroll, useGuard, type EditorProps } from './resource';

const errorText = (code: ErrorCode | undefined, label: string): string | null => {
  switch (code) {
    case undefined:
      return null;
    case 'json':
      return m.mobile_manage_err_json({ label });
    case 'number':
      return m.mobile_manage_err_number({ label });
    case 'reenter':
      return m.mobile_manage_reenter({ label });
    default:
      return m.mobile_manage_err_required({ label });
  }
};

export function ChannelEditor({ item, onSaved, onRemoved }: EditorProps<Channel>) {
  const live = useLive('manage-channel-kinds', listChannelKinds, { intervalMs: 0 });
  const [picked, setPicked] = useState<string | null>(null);
  const kinds = live.data;
  if (!kinds) {
    return live.loading ? <Loading /> : <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} />;
  }
  const info = kindOf(kinds, item?.kind ?? picked ?? '');
  if (!item && !info) return <KindPicker kinds={kinds} onPick={setPicked} />;
  return <ChannelForm key={item?.id ?? 'new'} item={item} info={info} onSaved={onSaved} onRemoved={onRemoved} />;
}

function KindPicker({ kinds, onPick }: { kinds: ChannelKindInfo[]; onPick: (kind: string) => void }) {
  const [query, setQuery] = useState('');
  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return kinds.filter((k) => !needle || `${k.label} ${k.kind} ${k.summary}`.toLowerCase().includes(needle));
  }, [kinds, query]);
  return (
    <EditorScroll>
      <EditorHeader title={m.mobile_manage_channel_pick()} />
      <Field placeholder={m.mobile_manage_search()} value={query} onChangeText={setQuery} clearButtonMode="while-editing" />
      {shown.map((k) => (
        <ListRow key={k.kind} title={k.label} subtitle={k.summary || undefined} onPress={() => onPick(k.kind)} />
      ))}
    </EditorScroll>
  );
}

function ChannelForm({ item, info, onSaved, onRemoved }: EditorProps<Channel> & { info: ChannelKindInfo | null }) {
  const [draft, setDraft] = useState<ChannelDraft>(() => (item ? draftFromChannel(item, info) : newDraft(info as ChannelKindInfo)));
  const [submitted, setSubmitted] = useState(false);
  const [report, setReport] = useState<ChannelTestReport | null>(null);
  const guard = useGuard();
  const patch = (change: Partial<ChannelDraft>) => setDraft((current) => ({ ...current, ...change }));

  const errors = validate(draft, info, item);
  const shown: ChannelErrors = submitted ? errors : { settings: {}, secrets: {} };
  const moved = destinationChanged(draft, item, info);

  const save = async () => {
    setSubmitted(true);
    if (hasErrors(errors) || !info) return;
    const ok = await guard.run(async () => {
      const payload = buildPayload(draft, info, item);
      if (item) await updateChannel(item.id, payload);
      else await createChannel(payload);
    });
    if (ok) onSaved();
  };

  const test = async () => {
    if (!item) return;
    setReport(null);
    await guard.run(async () => setReport(await testChannel(item.id)));
  };

  const toggle = async () => {
    if (!item) return;
    const ok = await guard.run(async () => {
      await updateChannel(item.id, togglePayload(item, !item.enabled));
    });
    if (ok) onSaved();
  };

  const remove = async () => {
    if (!item) return;
    if (!(await confirmAction(m.mobile_manage_delete_title({ name: item.name }), m.mobile_manage_delete_channel_body(), m.mobile_manage_delete()))) return;
    const ok = await guard.run(() => deleteChannel(item.id));
    if (ok) onRemoved();
  };

  const settingControl = (field: ChannelField) => {
    const value = draft.settings[field.key] ?? '';
    const setValue = (next: string) => setDraft((current) => ({ ...current, settings: { ...current.settings, [field.key]: next } }));
    const control = controlOf(field);
    const label = field.required ? `${field.label} *` : field.label;
    const hint = field.help || undefined;
    const error = errorText(shown.settings[field.key], field.label);
    if (control === 'boolean') {
      return <SwitchRow key={field.key} label={field.label} hint={hint} value={value === 'true'} onValueChange={(on) => setValue(on ? 'true' : 'false')} />;
    }
    if (control === 'select') {
      return <Choices key={field.key} label={label} hint={hint} choices={field.options} value={value} onChange={setValue} />;
    }
    return (
      <TextField
        key={field.key}
        label={label}
        hint={field.shape === 'list' ? (hint ? `${hint} ${m.mobile_manage_one_per_line()}` : m.mobile_manage_one_per_line()) : hint}
        value={value}
        onChangeText={setValue}
        placeholder={field.placeholder || undefined}
        multiline={control === 'multiline'}
        keyboardType={control === 'number' ? 'numbers-and-punctuation' : field.input === 'url' ? 'url' : 'default'}
        error={error}
        style={control === 'multiline' ? { minHeight: 96, textAlignVertical: 'top', paddingTop: space.sm } : undefined}
      />
    );
  };

  return (
    <EditorScroll>
      <EditorHeader title={item ? item.name : (info?.label ?? m.mobile_manage_channel_new())} error={guard.error} />
      {item && item.last_error ? <Banner tone="warn">{item.last_error}</Banner> : null}
      {info?.summary ? (
        <AppText variant="caption" muted>
          {info.summary}
        </AppText>
      ) : null}

      <TextField label={`${m.mobile_manage_name()} *`} value={draft.name} onChangeText={(name) => patch({ name })} error={shown.name ? m.mobile_manage_err_required({ label: m.mobile_manage_name() }) : null} />
      <SwitchRow label={m.mobile_manage_enabled()} value={draft.enabled} onValueChange={(enabled) => patch({ enabled })} />

      {info ? (
        <>
          {info.settings.map(settingControl)}
          {info.secrets.length > 0 ? <SectionTitle>{m.mobile_manage_secrets()}</SectionTitle> : null}
          {moved && item?.has_secret ? <Banner tone="warn">{m.mobile_manage_destination_moved()}</Banner> : null}
          {info.secrets.map((field) => (
            <SecretField
              key={field.key}
              label={field.label}
              value={draft.secrets[field.key] ?? ''}
              onChange={(next) => setDraft((current) => ({ ...current, secrets: { ...current.secrets, [field.key]: next } }))}
              saved={!!item?.has_secret && !draft.clearSecrets && !moved}
              required={field.required}
              error={errorText(shown.secrets[field.key], field.label)}
              hint={field.help || undefined}
              placeholder={field.placeholder || undefined}
            />
          ))}
          {item?.has_secret && info.secrets.length > 0 ? (
            <SwitchRow label={m.mobile_manage_secret_clear()} hint={m.mobile_manage_secret_clear_hint()} value={draft.clearSecrets} onValueChange={(clearSecrets) => patch({ clearSecrets })} />
          ) : null}
        </>
      ) : item ? (
        // A kind this server does not describe: its saved settings, read-only.
        <Card style={{ gap: space.xs }}>
          <AppText variant="heading">{item.kind}</AppText>
          <AppText variant="caption" muted>
            {m.mobile_manage_unknown_kind()}
          </AppText>
          {Object.entries(item.settings).map(([key, value]) => (
            <AppText key={key} variant="caption">
              {key}: {typeof value === 'object' ? JSON.stringify(value) : String(value)}
            </AppText>
          ))}
        </Card>
      ) : null}

      {report ? <Banner tone={report.ok ? 'info' : 'error'}>{report.message}</Banner> : null}

      <View style={{ gap: space.sm, marginTop: space.md }}>
        {info ? <Button label={item ? m.mobile_manage_save() : m.mobile_manage_create()} onPress={() => void save()} busy={guard.busy} /> : null}
        {item ? (
          <>
            <Button label={m.mobile_manage_test_send()} variant="secondary" onPress={() => void test()} disabled={guard.busy} />
            <Button label={item.enabled ? m.mobile_manage_disable() : m.mobile_manage_enable()} variant="secondary" onPress={() => void toggle()} disabled={guard.busy} />
            <Button label={m.mobile_manage_delete()} variant="danger" onPress={() => void remove()} disabled={guard.busy} />
          </>
        ) : null}
      </View>
    </EditorScroll>
  );
}
