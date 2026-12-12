import { useState } from 'react';
import { View } from 'react-native';
import { createAlertRule, deleteAlertRule, listChannels, resetAlertRule, setAlertRuleEnabled, updateAlertRule, type AlertRule } from '../api';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space } from '../theme';
import { AppText, Banner, Button, FormField, Chip, SwitchRow, TextField } from '../ui';
import { Choices } from './controls';
import { buildRulePayload, blankRule, conditionLocked, draftFromRule, OPERATORS, SEVERITIES, toggleChannel, validateRule, type RuleDraft, type RuleError } from './ruleForm';
import { confirmAction, EditorHeader, EditorScroll, useGuard, type EditorProps } from './resource';

const severityLabel = (value: string): string =>
  value === 'critical' ? m.mobile_sev_critical() : value === 'warning' ? m.mobile_sev_warning() : value === 'info' ? m.mobile_sev_info() : value;

export function RuleEditor({ item, onSaved, onRemoved }: EditorProps<AlertRule>) {
  const channels = useLive('manage-channels', listChannels, { intervalMs: 0 });
  const [draft, setDraft] = useState<RuleDraft>(() => (item ? draftFromRule(item) : blankRule()));
  const [errors, setErrors] = useState<RuleError[]>([]);
  const guard = useGuard();
  const patch = (change: Partial<RuleDraft>) => setDraft((current) => ({ ...current, ...change }));
  const locked = conditionLocked(item);
  const has = (error: RuleError) => errors.includes(error);
  const required = (label: string) => m.mobile_manage_err_required({ label });

  const save = async () => {
    const found = validateRule(draft, item);
    setErrors(found);
    if (found.length > 0) return;
    const ok = await guard.run(async () => {
      const payload = buildRulePayload(draft, item);
      if (item) await updateAlertRule(item.id, payload);
      else await createAlertRule(payload);
    });
    if (ok) onSaved();
  };

  const toggle = async (enabled: boolean) => {
    if (!item) return;
    patch({ enabled });
    const ok = await guard.run(async () => {
      await setAlertRuleEnabled(item.id, enabled);
    });
    if (ok) onSaved();
    else patch({ enabled: !enabled });
  };

  const reset = async () => {
    if (!item) return;
    const ok = await guard.run(async () => {
      await resetAlertRule(item.id);
    });
    if (ok) onSaved();
  };

  const remove = async () => {
    if (!item) return;
    if (!(await confirmAction(m.mobile_manage_delete_title({ name: item.name }), m.mobile_manage_delete_rule_body(), m.mobile_manage_delete()))) return;
    const ok = await guard.run(() => deleteAlertRule(item.id));
    if (ok) onRemoved();
  };

  if (item?.builtin) {
    return (
      <EditorScroll>
        <EditorHeader title={item.name} error={guard.error} />
        {item.description ? <AppText muted>{item.description}</AppText> : null}
        <Banner tone="info">{m.mobile_manage_rule_builtin()}</Banner>
        <SwitchRow label={m.mobile_manage_enabled()} value={draft.enabled} disabled={guard.busy} onValueChange={(on) => void toggle(on)} />
        <Button label={m.mobile_manage_rule_reset()} variant="secondary" onPress={() => void reset()} disabled={guard.busy} />
      </EditorScroll>
    );
  }

  return (
    <EditorScroll>
      <EditorHeader title={item ? item.name : m.mobile_manage_rule_new()} error={guard.error} />
      <TextField label={`${m.mobile_manage_name()} *`} value={draft.name} onChangeText={(name) => patch({ name })} autoCapitalize="sentences" error={has('name') ? required(m.mobile_manage_name()) : null} />
      <TextField label={m.mobile_manage_description()} value={draft.description} onChangeText={(description) => patch({ description })} autoCapitalize="sentences" />

      {locked ? (
        <>
          <Banner tone="info">{m.mobile_manage_rule_locked()}</Banner>
          <AppText variant="caption" muted>
            {item?.query}
          </AppText>
        </>
      ) : (
        <>
          <TextField
            label={`${m.mobile_manage_rule_query()} *`}
            value={draft.query}
            onChangeText={(query) => patch({ query })}
            multiline
            hint={m.mobile_manage_rule_query_hint()}
            error={has('query') ? required(m.mobile_manage_rule_query()) : null}
            style={{ minHeight: 88, textAlignVertical: 'top', paddingTop: space.sm, fontFamily: 'Courier' }}
          />
          <Choices label={m.mobile_manage_rule_operator()} choices={OPERATORS} value={draft.operator} onChange={(operator) => patch({ operator })} />
          <TextField
            label={`${m.mobile_manage_rule_threshold()} *`}
            value={draft.threshold}
            onChangeText={(threshold) => patch({ threshold })}
            keyboardType="numbers-and-punctuation"
            error={has('threshold') ? m.mobile_manage_err_number({ label: m.mobile_manage_rule_threshold() }) : null}
          />
          <TextField
            label={m.mobile_manage_rule_for()}
            value={draft.forSecs}
            onChangeText={(forSecs) => patch({ forSecs })}
            keyboardType="number-pad"
            error={has('for') ? m.mobile_manage_err_number({ label: m.mobile_manage_rule_for() }) : null}
          />
        </>
      )}

      <Choices label={m.mobile_manage_rule_severity()} choices={SEVERITIES} labelOf={severityLabel} value={draft.severity} onChange={(severity) => patch({ severity })} />

      {channels.data && channels.data.length > 0 ? (
        <FormField label={m.mobile_manage_rule_channels()} hint={m.mobile_manage_rule_channels_hint()}>
          <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: space.sm }}>
            {channels.data.map((channel) => (
              <Chip key={channel.id} label={channel.name} selected={draft.channels.includes(channel.id)} onPress={() => patch({ channels: toggleChannel(draft.channels, channel.id) })} />
            ))}
          </View>
        </FormField>
      ) : null}

      <SwitchRow label={m.mobile_manage_enabled()} value={draft.enabled} onValueChange={(enabled) => patch({ enabled })} />

      <View style={{ gap: space.sm, marginTop: space.md }}>
        <Button label={item ? m.mobile_manage_save() : m.mobile_manage_create()} onPress={() => void save()} busy={guard.busy} />
        {item ? <Button label={m.mobile_manage_delete()} variant="danger" onPress={() => void remove()} disabled={guard.busy} /> : null}
      </View>
    </EditorScroll>
  );
}
