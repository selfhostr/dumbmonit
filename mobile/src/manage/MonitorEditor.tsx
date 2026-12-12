import { useMemo, useState } from 'react';
import { View } from 'react-native';
import { createTarget, deleteTarget, listCollectors, testTarget, updateTarget, type CollectorInfo, type CollectorOption, type Target, type TargetTestReport } from '../api';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space } from '../theme';
import { AppText, Banner, Button, Card, ErrorState, Field, FormField, ListRow, Loading, SectionTitle, SwitchRow, TextField } from '../ui';
import { Choices, SecretField } from './controls';
import {
  buildPayload,
  canClearSecret,
  checkedValues,
  controlOf,
  credentialControl,
  draftFromTarget,
  encodeChecked,
  hasErrors,
  newDraft,
  secretPolicyOf,
  setTag,
  tagValue,
  togglePayload,
  validateDraft,
  viewOf,
  withCredKind,
  type DraftErrors,
  type ErrorCode,
  type MonitorDraft
} from './monitorForm';
import { confirmAction, EditorHeader, EditorScroll, useGuard, type EditorProps } from './resource';

const errorText = (code: ErrorCode | undefined, label: string): string | null => {
  switch (code) {
    case undefined:
      return null;
    case 'reenter':
      return m.mobile_manage_reenter({ label });
    case 'interval':
      return m.mobile_manage_err_interval();
    default:
      return m.mobile_manage_err_required({ label });
  }
};

export function MonitorEditor({ item, onSaved, onRemoved }: EditorProps<Target>) {
  const live = useLive('manage-collectors', listCollectors, { intervalMs: 0 });
  const collectors = live.data;
  const [picked, setPicked] = useState<string | null>(null);
  const kind = item?.kind ?? picked;
  if (!collectors) {
    return live.loading ? <Loading /> : <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} />;
  }
  // A type this server no longer describes still edits: name, address, interval, note.
  const collector = collectors.find((entry) => entry.kind === kind) ?? null;
  if (!item && !collector) return <CollectorPicker collectors={collectors} onPick={setPicked} />;
  return <MonitorForm key={item?.id ?? 'new'} item={item} collector={collector} onSaved={onSaved} onRemoved={onRemoved} />;
}

function CollectorPicker({ collectors, onPick }: { collectors: CollectorInfo[]; onPick: (kind: string) => void }) {
  const [query, setQuery] = useState('');
  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    return collectors.filter((c) => !needle || `${c.label} ${c.kind} ${c.summary}`.toLowerCase().includes(needle));
  }, [collectors, query]);
  return (
    <EditorScroll>
      <EditorHeader title={m.mobile_manage_monitor_pick()} />
      <Field placeholder={m.mobile_manage_search()} value={query} onChangeText={setQuery} clearButtonMode="while-editing" />
      {shown.length === 0 ? <AppText muted>{m.mobile_manage_none_match()}</AppText> : null}
      {shown.map((c) => (
        <ListRow key={c.kind} title={c.label} subtitle={c.summary || undefined} onPress={() => onPick(c.kind)} />
      ))}
    </EditorScroll>
  );
}

function MonitorForm({
  item,
  collector,
  onSaved,
  onRemoved
}: EditorProps<Target> & { collector: CollectorInfo | null }) {
  const [draft, setDraft] = useState<MonitorDraft>(() => (item ? draftFromTarget(item, collector) : newDraft(collector as CollectorInfo)));
  const [submitted, setSubmitted] = useState(false);
  const [report, setReport] = useState<TargetTestReport | null>(null);
  const guard = useGuard();
  const patch = (change: Partial<MonitorDraft>) => setDraft((current) => ({ ...current, ...change }));

  const errors = validateDraft(draft, collector, item);
  const show: DraftErrors = submitted ? errors : { cred: {} };
  const view = draft.clearSecret ? null : viewOf(collector, draft.credKind);
  const policy = secretPolicyOf(draft, collector, item);
  const views = collector?.credentials ?? [];

  const save = async () => {
    setSubmitted(true);
    if (hasErrors(errors)) return;
    const ok = await guard.run(async () => {
      const payload = buildPayload(draft, collector, item);
      if (item) await updateTarget(item.id, payload);
      else await createTarget(payload);
    });
    if (ok) onSaved();
  };

  const test = async () => {
    setSubmitted(true);
    if (hasErrors(errors)) return;
    setReport(null);
    await guard.run(async () => {
      const payload = buildPayload(draft, collector, item);
      setReport(await testTarget(item ? { ...payload, id: item.id } : payload));
    });
  };

  const toggle = async () => {
    if (!item) return;
    const ok = await guard.run(async () => {
      await updateTarget(item.id, togglePayload(item, !item.enabled));
    });
    if (ok) onSaved();
  };

  const remove = async () => {
    if (!item) return;
    if (!(await confirmAction(m.mobile_manage_delete_title({ name: item.name }), m.mobile_manage_delete_monitor_body(), m.mobile_manage_delete()))) return;
    const ok = await guard.run(() => deleteTarget(item.id));
    if (ok) onRemoved();
  };

  return (
    <EditorScroll>
      <EditorHeader title={item ? item.name : (collector?.label ?? m.mobile_manage_monitor_new())} error={guard.error} />
      {collector?.beta ? <Banner tone="warn">{m.mobile_manage_beta()}</Banner> : null}
      {collector?.requirements.some((r) => !r.satisfied) ? <Banner tone="warn">{m.mobile_manage_requirements()}</Banner> : null}

      <TextField label={`${m.mobile_manage_name()} *`} value={draft.name} onChangeText={(name) => patch({ name })} error={errorText(show.name, m.mobile_manage_name())} />
      <TextField
        label={`${m.mobile_manage_address()} *`}
        value={draft.address}
        onChangeText={(address) => patch({ address })}
        hint={collector?.address_hint || undefined}
        placeholder={collector?.examples[0]}
        keyboardType="url"
        error={errorText(show.address, m.mobile_manage_address())}
      />
      <TextField
        label={m.mobile_manage_interval()}
        value={draft.interval}
        onChangeText={(interval) => patch({ interval })}
        keyboardType="number-pad"
        error={errorText(show.interval, m.mobile_manage_interval())}
      />
      <TextField label={m.mobile_manage_folder()} value={draft.group} onChangeText={(group) => patch({ group })} autoCapitalize="sentences" />
      <TextField label={m.mobile_manage_note()} value={draft.note} onChangeText={(note) => patch({ note })} multiline autoCapitalize="sentences" style={{ minHeight: 88, textAlignVertical: 'top', paddingTop: space.sm }} />
      <SwitchRow label={m.mobile_manage_enabled()} value={draft.enabled} onValueChange={(enabled) => patch({ enabled })} />

      {views.length > 0 ? (
        <>
          <SectionTitle>{m.mobile_manage_credentials()}</SectionTitle>
          {views.length > 1 ? (
            <Choices
              label={m.mobile_manage_credential_type()}
              choices={views.map((v) => v.kind)}
              labelOf={(kindValue) => views.find((v) => v.kind === kindValue)?.label ?? kindValue}
              value={draft.clearSecret ? '' : draft.credKind}
              onChange={(next) => setDraft((current) => withCredKind(current, collector, item, next))}
            />
          ) : null}
          {draft.clearSecret ? <Banner tone="warn">{m.mobile_manage_secret_will_clear()}</Banner> : null}
          {view?.help ? (
            <AppText variant="caption" muted>
              {view.help}
            </AppText>
          ) : null}
          {view?.fields.map((field) => {
            const control = credentialControl(field);
            const value = draft.cred[field.key] ?? '';
            const setValue = (next: string) => setDraft((current) => ({ ...current, cred: { ...current.cred, [field.key]: next } }));
            const error = errorText(show.cred[field.key], field.label);
            if (control === 'password') {
              return (
                <SecretField
                  key={field.key}
                  label={field.label}
                  value={value}
                  onChange={setValue}
                  saved={!!item?.has_secret && !!policy?.kept.includes(field.key)}
                  required={field.required}
                  error={error}
                  hint={field.help || undefined}
                  placeholder={field.placeholder || undefined}
                />
              );
            }
            if (control === 'select') {
              return <Choices key={field.key} label={field.label} choices={field.choices} value={value} onChange={setValue} hint={field.help || undefined} />;
            }
            return (
              <TextField
                key={field.key}
                label={field.required ? `${field.label} *` : field.label}
                value={value}
                onChangeText={setValue}
                placeholder={field.placeholder || undefined}
                hint={field.help || undefined}
                error={error}
              />
            );
          })}
          {canClearSecret(collector, item) ? (
            <SwitchRow
              label={m.mobile_manage_secret_clear()}
              hint={m.mobile_manage_secret_clear_hint()}
              value={draft.clearSecret}
              onValueChange={(clearSecret) => patch({ clearSecret })}
            />
          ) : null}
        </>
      ) : null}

      {collector && collector.options.length > 0 ? (
        <>
          <SectionTitle>{m.mobile_manage_options()}</SectionTitle>
          {collector.options.map((option) => (
            <OptionControl key={option.key} option={option} draft={draft} onChange={(next) => setDraft(next)} />
          ))}
        </>
      ) : null}

      {report ? (
        <Banner tone={report.ok ? 'info' : 'error'}>
          {report.ok ? `${m.mobile_manage_test_ok()}${report.sysname ? ` · ${report.sysname}` : ''}` : (report.error ?? m.mobile_manage_test_failed())}
        </Banner>
      ) : null}

      <View style={{ gap: space.sm, marginTop: space.md }}>
        <Button label={item ? m.mobile_manage_save() : m.mobile_manage_create()} onPress={() => void save()} busy={guard.busy} />
        <Button label={m.mobile_manage_test()} variant="secondary" onPress={() => void test()} disabled={guard.busy} />
        {item ? (
          <>
            <Button label={item.enabled ? m.mobile_manage_pause() : m.mobile_manage_resume()} variant="secondary" onPress={() => void toggle()} disabled={guard.busy} />
            <Button label={m.mobile_manage_delete()} variant="danger" onPress={() => void remove()} disabled={guard.busy} />
          </>
        ) : null}
      </View>
    </EditorScroll>
  );
}

function OptionControl({ option, draft, onChange }: { option: CollectorOption; draft: MonitorDraft; onChange: (draft: MonitorDraft) => void }) {
  const control = controlOf(option);
  const raw = tagValue(draft, option);
  const hint = option.help || undefined;
  const label = option.required ? `${option.label} *` : option.label;
  switch (control) {
    case 'boolean': {
      const current = raw === '' ? option.default === 'true' : raw === 'true';
      return <SwitchRow label={option.label} hint={hint} value={current} onValueChange={(value) => onChange(setTag(draft, option.key, value ? 'true' : 'false'))} />;
    }
    case 'select':
      return <Choices label={label} hint={hint} choices={option.choices} value={raw || option.default} onChange={(value) => onChange(setTag(draft, option.key, value))} />;
    case 'checklist': {
      const checked = checkedValues(option, raw);
      return (
        <FormField label={label} hint={hint}>
          <Card style={{ gap: space.xs }}>
            {option.items.map((entry) => (
              <SwitchRow
                key={entry.value}
                label={entry.label}
                hint={entry.help || undefined}
                value={checked.includes(entry.value)}
                onValueChange={(on) => {
                  const next = on ? [...checked, entry.value] : checked.filter((value) => value !== entry.value);
                  // `encodeChecked` is blank when every box is ticked: the server then takes them all.
                  onChange(setTag(draft, option.key, encodeChecked(option, next)));
                }}
              />
            ))}
          </Card>
        </FormField>
      );
    }
    default:
      // text, number, and every input this build does not know (rows, steps, agent…): edited as text.
      return (
        <TextField
          label={label}
          hint={hint}
          value={raw}
          placeholder={option.placeholder || option.default || undefined}
          keyboardType={control === 'number' ? 'numbers-and-punctuation' : 'default'}
          multiline={option.input === 'rows' || option.input === 'steps' || option.input === 'browser_steps'}
          onChangeText={(value) => onChange(setTag(draft, option.key, value))}
        />
      );
  }
}
