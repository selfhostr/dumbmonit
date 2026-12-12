import { useMemo, useState } from 'react';
import { View } from 'react-native';
import { useRouter } from 'expo-router';
import { ackAlert, createSilence, deleteSilence, toApiError, unackAlert } from '../api';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space } from '../theme';
import {
  AppText,
  Banner,
  Button,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  Field,
  Loading,
  Screen,
  Sheet,
  StaleBanner,
  StatusBadge,
  StatusGlyph
} from '../ui';
import {
  ACK_DURATIONS,
  MUTE_DURATIONS,
  alertTitle,
  coveringSilence,
  formatWhen,
  loadAlerts,
  mutePayload,
  severityKind
} from './data';

function durationLabel(id: string): string {
  switch (id) {
    case '1h':
      return m.mobile_dur_1h();
    case '4h':
      return m.mobile_dur_4h();
    case '1d':
      return m.mobile_dur_1d();
    case '7d':
      return m.mobile_dur_7d();
    default:
      return m.mobile_dur_resolved();
  }
}

/** Alert detail: used by the phone route `/alert/[fingerprint]` and by the tablet's right pane. */
export function AlertDetail({ fingerprint }: { fingerprint: string }) {
  const router = useRouter();
  const live = useLive('alerts', loadAlerts);
  const [sheet, setSheet] = useState<'ack' | 'mute' | null>(null);
  const [duration, setDuration] = useState<string>('4h');
  const [text, setText] = useState('');
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);

  const alert = live.data?.alerts.find((a) => a.fingerprint === fingerprint) ?? null;
  const target = useMemo(() => live.data?.targets.find((t) => t.id === alert?.target_id), [live.data, alert]);
  const covering = alert && live.data ? coveringSilence(alert, live.data.silences) : null;

  if (live.loading && !live.data) return <Loading />;
  if (!live.data) return <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} />;
  if (!alert) return <EmptyState title={m.mobile_alerts_not_found()} />;

  const run = async (action: () => Promise<unknown>) => {
    setBusy(true);
    setFailure(null);
    try {
      await action();
      setSheet(null);
      setText('');
      live.refresh();
    } catch (cause) {
      setFailure(toApiError(cause).message);
    } finally {
      setBusy(false);
    }
  };

  const secs = (list: readonly { id: string; secs: number }[]) => list.find((d) => d.id === duration)?.secs ?? 4 * 3600;
  const ackUntil = alert.acked_until ? formatWhen(alert.acked_until) : '';
  const since = formatWhen(alert.firing_since ?? alert.condition_since);
  const options = sheet === 'ack' ? ACK_DURATIONS : MUTE_DURATIONS;

  return (
    <Screen edges={[]} refreshing={live.refreshing} onRefresh={live.refresh}>
      <StaleBanner since={live.staleSince} />
      {failure ? <Banner tone="error">{failure}</Banner> : null}
      <Card style={{ gap: space.md }}>
        <View style={{ flexDirection: 'row', gap: space.sm, alignItems: 'center' }}>
          <StatusGlyph kind={severityKind(alert.severity)} size={22} />
          <AppText variant="heading" style={{ flex: 1 }}>
            {alertTitle(alert, target)}
          </AppText>
        </View>
        <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: space.sm }}>
          <StatusBadge kind={severityKind(alert.severity)} />
          <StatusBadge kind="unknown" label={alert.effective_phase === 'suppressed' ? m.mobile_phase_suppressed() : alert.phase === 'firing' ? m.mobile_phase_firing() : alert.phase === 'pending' ? m.mobile_phase_pending() : m.mobile_phase_resolved()} />
          {alert.acked ? <StatusBadge kind="acked" /> : null}
          {alert.silenced ? <StatusBadge kind="muted" /> : null}
        </View>
        {since ? <AppText muted>{m.mobile_alerts_since({ time: since })}</AppText> : null}
        {alert.value !== null ? (
          <AppText muted>
            {m.mobile_alerts_value()}: {alert.value}
          </AppText>
        ) : null}
        {alert.acked && ackUntil ? <AppText muted>{m.mobile_alerts_acked_until({ time: ackUntil })}</AppText> : null}
        {alert.ack_note ? <AppText muted>{alert.ack_note}</AppText> : null}
        {covering?.active_until ? <AppText muted>{m.mobile_alerts_muted_until({ time: formatWhen(covering.active_until) })}</AppText> : null}
      </Card>

      <View style={{ gap: space.sm }}>
        {alert.acked ? (
          <Button label={m.mobile_alerts_unack()} variant="secondary" busy={busy} onPress={() => void run(() => unackAlert(alert.fingerprint))} />
        ) : (
          <Button label={m.mobile_alerts_ack()} onPress={() => { setDuration('4h'); setSheet('ack'); }} />
        )}
        {covering ? (
          <Button label={m.mobile_alerts_unmute()} variant="secondary" busy={busy} onPress={() => void run(() => deleteSilence(covering.id))} />
        ) : (
          <Button label={m.mobile_alerts_mute()} variant="secondary" onPress={() => { setDuration('1h'); setSheet('mute'); }} />
        )}
        {alert.target_id !== null ? (
          <Button label={m.mobile_alerts_open_monitor()} variant="ghost" onPress={() => router.push(`/monitor/${alert.target_id}`)} />
        ) : null}
      </View>

      <Sheet visible={sheet !== null} title={sheet === 'ack' ? m.mobile_alerts_ack_for() : m.mobile_alerts_mute_for()} onClose={() => setSheet(null)}>
        <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: space.sm }}>
          {options.map((d) => (
            <Chip key={d.id} label={durationLabel(d.id)} selected={duration === d.id} onPress={() => setDuration(d.id)} />
          ))}
        </View>
        <Field
          label={sheet === 'ack' ? m.mobile_alerts_ack_note() : m.mobile_alerts_mute_reason()}
          value={text}
          onChangeText={setText}
          autoCapitalize="sentences"
          maxLength={200}
        />
        {failure ? <Banner tone="error">{failure}</Banner> : null}
        <Button
          label={sheet === 'ack' ? m.mobile_alerts_ack() : m.mobile_alerts_mute_confirm()}
          busy={busy}
          onPress={() =>
            void run(() =>
              sheet === 'ack'
                ? ackAlert(alert.fingerprint, { duration_secs: secs(ACK_DURATIONS), note: text.trim() || null })
                : createSilence(mutePayload(alert, target, secs(MUTE_DURATIONS), text))
            )
          }
        />
      </Sheet>
    </Screen>
  );
}
