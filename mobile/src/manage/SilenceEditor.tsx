import { useMemo, useState } from 'react';
import { View } from 'react-native';
import { createSilence, deleteSilence, listTargets, updateSilence, type Silence } from '../api';
import { formatWhen } from '../features/data';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space } from '../theme';
import { AppText, Banner, Button, Card, Chip, Field, FormField, TextField } from '../ui';
import { Choices } from './controls';
import { blankWindow, canEnd, endPayload, WINDOW_DURATIONS, windowPayload, windowState, type WindowDraft, type WindowState } from './maintenance';
import { confirmAction, EditorHeader, EditorScroll, useGuard, type EditorProps } from './resource';

const durationLabel = (id: string): string =>
  id === '1h' ? m.mobile_dur_1h() : id === '4h' ? m.mobile_dur_4h() : id === '1d' ? m.mobile_dur_1d() : m.mobile_dur_7d();

export const stateLabel = (state: WindowState): string =>
  state === 'active' ? m.mobile_manage_win_active() : state === 'upcoming' ? m.mobile_manage_win_upcoming() : state === 'ended' ? m.mobile_manage_win_ended() : m.mobile_manage_win_off();

export function SilenceEditor({ item, onSaved, onRemoved }: EditorProps<Silence>) {
  const guard = useGuard();

  if (item) {
    const state = windowState(item);
    const schedule = item.schedule;
    const when =
      schedule.kind === 'once'
        ? `${formatWhen(schedule.starts_at)} → ${formatWhen(schedule.ends_at)}`
        : schedule.kind === 'recovery'
          ? m.mobile_manage_win_until_recovery()
          : m.mobile_manage_win_recurring();
    const end = async () => {
      const ok = await guard.run(async () => {
        await updateSilence(item.id, endPayload(item));
      });
      if (ok) onSaved();
    };
    const remove = async () => {
      if (!(await confirmAction(m.mobile_manage_delete_title({ name: item.name }), m.mobile_manage_delete_window_body(), m.mobile_manage_delete()))) return;
      const ok = await guard.run(() => deleteSilence(item.id));
      if (ok) onRemoved();
    };
    return (
      <EditorScroll>
        <EditorHeader title={item.name} error={guard.error} />
        <Card style={{ gap: space.xs }}>
          <AppText variant="heading">{stateLabel(state)}</AppText>
          <AppText muted>{when}</AppText>
          {item.active_until ? <AppText variant="caption" muted>{m.mobile_manage_win_until({ time: formatWhen(item.active_until) })}</AppText> : null}
          {item.next_start_at && state !== 'active' ? <AppText variant="caption" muted>{m.mobile_manage_win_next({ time: formatWhen(item.next_start_at) })}</AppText> : null}
          {item.comment ? <AppText variant="caption">{item.comment}</AppText> : null}
        </Card>
        {schedule.kind !== 'once' && schedule.kind !== 'recovery' ? <Banner tone="info">{m.mobile_manage_win_edit_web()}</Banner> : null}
        <View style={{ gap: space.sm }}>
          {canEnd(item) ? <Button label={m.mobile_manage_win_end()} onPress={() => void end()} busy={guard.busy} /> : null}
          <Button label={m.mobile_manage_delete()} variant="danger" onPress={() => void remove()} disabled={guard.busy} />
        </View>
      </EditorScroll>
    );
  }

  return <NewWindow onSaved={onSaved} guard={guard} />;
}

function NewWindow({ onSaved, guard }: { onSaved: () => void; guard: ReturnType<typeof useGuard> }) {
  const [draft, setDraft] = useState<WindowDraft>(blankWindow());
  const [submitted, setSubmitted] = useState(false);
  const [query, setQuery] = useState('');
  const targets = useLive('manage-targets', listTargets, { intervalMs: 0 });
  const patch = (change: Partial<WindowDraft>) => setDraft((current) => ({ ...current, ...change }));
  const matches = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return [];
    return (targets.data ?? []).filter((t) => `${t.name} ${t.address}`.toLowerCase().includes(needle)).slice(0, 6);
  }, [targets.data, query]);
  const chosen = targets.data?.find((t) => t.id === draft.targetId) ?? null;

  const save = async () => {
    setSubmitted(true);
    if (!draft.name.trim()) return;
    const ok = await guard.run(async () => {
      await createSilence(windowPayload(draft));
    });
    if (ok) onSaved();
  };

  return (
    <EditorScroll>
      <EditorHeader title={m.mobile_manage_win_new()} error={guard.error} />
      <TextField
        label={`${m.mobile_manage_name()} *`}
        value={draft.name}
        onChangeText={(name) => patch({ name })}
        autoCapitalize="sentences"
        error={submitted && !draft.name.trim() ? m.mobile_manage_err_required({ label: m.mobile_manage_name() }) : null}
      />
      <TextField label={m.mobile_manage_comment()} value={draft.comment} onChangeText={(comment) => patch({ comment })} autoCapitalize="sentences" />
      <Choices
        label={m.mobile_manage_win_duration()}
        choices={WINDOW_DURATIONS.map((d) => d.id)}
        labelOf={durationLabel}
        value={draft.duration}
        onChange={(duration) => patch({ duration: duration as WindowDraft['duration'] })}
      />
      <FormField label={m.mobile_manage_win_scope()} hint={chosen ? undefined : m.mobile_manage_win_scope_all()}>
        <View style={{ gap: space.sm }}>
          {chosen ? <Chip label={chosen.name} selected onPress={() => patch({ targetId: null })} /> : null}
          <Field placeholder={m.mobile_manage_win_scope_search()} value={query} onChangeText={setQuery} clearButtonMode="while-editing" />
          <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: space.sm }}>
            {matches.map((t) => (
              <Chip
                key={t.id}
                label={t.name}
                selected={t.id === draft.targetId}
                onPress={() => {
                  patch({ targetId: t.id });
                  setQuery('');
                }}
              />
            ))}
          </View>
        </View>
      </FormField>
      <Button label={m.mobile_manage_win_start()} onPress={() => void save()} busy={guard.busy} />
    </EditorScroll>
  );
}
