import { useCallback, useEffect, useState } from 'react';
import { View } from 'react-native';
import { useRouter } from 'expo-router';
import { RANGES, availability, listAlerts, loadMonitorChart, type MonitorChart, type Range } from '../api';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space } from '../theme';
import {
  AppText,
  Banner,
  Card,
  Chip,
  EmptyState,
  ErrorState,
  LineChart,
  ListRow,
  Loading,
  Screen,
  SectionTitle,
  StaleBanner,
  StatusBadge,
  StatusGlyph
} from '../ui';
import { formatWhen, loadMonitors, monitorStatus, severityKind, alertTitle, sortAlerts } from './data';

/** Monitor detail: used by `/monitor/[id]` on a phone and by the tablet's right pane. */
export function MonitorDetail({ id }: { id: string }) {
  const router = useRouter();
  const targetId = Number(id);
  const monitors = useLive('monitors', loadMonitors);
  const related = useLive('alerts-list', useCallback((signal: AbortSignal) => listAlerts(signal), []));
  const [range, setRange] = useState<Range>('24h');
  const [chart, setChart] = useState<MonitorChart | null>(null);
  const [chartError, setChartError] = useState<string | null>(null);

  useEffect(() => {
    const controller = new AbortController();
    setChart(null);
    setChartError(null);
    loadMonitorChart(targetId, range, controller.signal)
      .then((next) => !controller.signal.aborted && setChart(next))
      .catch((cause: unknown) => {
        if (!controller.signal.aborted) setChartError(cause instanceof Error ? cause.message : m.api_error_unexpected());
      });
    return () => controller.abort();
  }, [targetId, range]);

  const target = monitors.data?.targets.find((t) => t.id === targetId);
  if (monitors.loading && !monitors.data) return <Loading />;
  if (!monitors.data) return <ErrorState message={monitors.error?.message ?? ''} hint={monitors.error?.hint} onRetry={monitors.refresh} />;
  if (!target) return <EmptyState title={m.mobile_monitors_empty()} />;

  const status = monitorStatus(target, monitors.data.statuses[String(target.id)]);
  const alerts = sortAlerts((related.data ?? []).filter((a) => a.target_id === target.id && !a.dismissed));
  const uptime = chart ? availability(chart.health) : null;
  const probed = formatWhen(target.last_probe_at);

  return (
    <Screen edges={[]} refreshing={monitors.refreshing} onRefresh={monitors.refresh}>
      <StaleBanner since={monitors.staleSince} />
      <Card style={{ gap: space.sm }}>
        <AppText variant="heading">{target.name}</AppText>
        <StatusBadge kind={status} />
        <AppText muted>{target.address}</AppText>
        {probed ? <AppText variant="caption" muted>{m.mobile_monitor_last_probe({ time: probed })}</AppText> : null}
        {target.last_error ? <Banner tone={target.error_kind === 'down' ? 'error' : 'warn'}>{target.last_error}</Banner> : null}
      </Card>

      <View style={{ flexDirection: 'row', gap: space.sm }}>
        {RANGES.map((r) => (
          <Chip key={r.id} label={r.id} selected={r.id === range} onPress={() => setRange(r.id)} />
        ))}
      </View>

      <Card style={{ gap: space.md }}>
        <AppText variant="heading">{m.mobile_monitor_latency()}</AppText>
        {chartError ? (
          <Banner tone="error">{chartError}</Banner>
        ) : !chart ? (
          <Loading />
        ) : chart.latency.length < 2 ? (
          <AppText muted>{m.mobile_monitor_no_data()}</AppText>
        ) : (
          <LineChart points={chart.latency} unit=" ms" />
        )}
        {uptime !== null ? (
          <AppText muted>
            {m.mobile_monitor_availability()}: {uptime.toFixed(uptime >= 99.95 ? 0 : 2)} %
          </AppText>
        ) : null}
      </Card>

      <SectionTitle>{m.mobile_monitor_related_alerts()}</SectionTitle>
      {alerts.length === 0 ? (
        <AppText muted>{m.mobile_alerts_empty()}</AppText>
      ) : (
        alerts.map((alert) => (
          <ListRow
            key={alert.fingerprint}
            title={alertTitle(alert, undefined)}
            subtitle={formatWhen(alert.firing_since ?? alert.condition_since)}
            leading={<StatusGlyph kind={severityKind(alert.severity)} size={22} />}
            onPress={() => router.push(`/alert/${encodeURIComponent(alert.fingerprint)}`)}
          />
        ))
      )}
    </Screen>
  );
}
