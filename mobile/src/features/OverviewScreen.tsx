import { useMemo } from 'react';
import { View } from 'react-native';
import { useRouter } from 'expo-router';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { radius, space, useTheme } from '../theme';
import { AppText, Card, EmptyState, ErrorState, ListRow, Loading, Screen, SectionTitle, Sparkline, StaleBanner, StatusGlyph, statusLabel, type StatusKind } from '../ui';
import { alertTitle, formatWhen, loadOverview, monitorStatus, needsAction, severityKind, sortAlerts, statusesOf } from './data';
import { ServerSwitcher } from './ServerSwitcher';

const TILES: StatusKind[] = ['up', 'degraded', 'down', 'paused'];

export function OverviewScreen() {
  const router = useRouter();
  const { colors } = useTheme();
  const live = useLive('overview', loadOverview);
  const data = live.data;

  const counts = useMemo(() => {
    const out: Record<string, number> = { up: 0, degraded: 0, down: 0, paused: 0, unknown: 0 };
    if (!data) return out;
    const statuses = statusesOf(data.widgets);
    for (const target of data.targets) out[monitorStatus(target, statuses[String(target.id)])] += 1;
    return out;
  }, [data]);

  const urgent = useMemo(() => (data ? sortAlerts(data.alerts.filter(needsAction)) : []), [data]);
  const availability = data?.widgets?.availability;
  const availabilityDays = (availability?.days ?? []).map((d) => d.pct).filter((v): v is number => v !== null);
  const busiest = data?.widgets?.top.cpu.slice(0, 3) ?? [];
  const fullest = data?.widgets?.top.disk.slice(0, 3) ?? [];

  return (
    <Screen refreshing={live.refreshing} onRefresh={live.refresh}>
      <ServerSwitcher />
      <AppText variant="title">{m.mobile_tab_overview()}</AppText>
      <StaleBanner since={live.staleSince} />
      {live.loading && !data ? <Loading /> : null}
      {!data && !live.loading ? <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} /> : null}
      {data ? (
        <>
          <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: space.sm }}>
            {TILES.map((kind) => (
              <View
                key={kind}
                accessible
                accessibilityLabel={`${statusLabel(kind)}: ${counts[kind]}`}
                style={{
                  flexGrow: 1,
                  flexBasis: '45%',
                  borderRadius: radius.md,
                  borderWidth: 1,
                  borderColor: colors.border,
                  backgroundColor: colors.surface,
                  padding: space.lg,
                  gap: space.xs
                }}
              >
                <View style={{ flexDirection: 'row', alignItems: 'center', gap: space.sm }}>
                  <StatusGlyph kind={kind} size={18} />
                  <AppText variant="caption" muted>
                    {statusLabel(kind)}
                  </AppText>
                </View>
                <AppText variant="number">{counts[kind]}</AppText>
              </View>
            ))}
          </View>

          <SectionTitle>{m.mobile_overview_act_now()}</SectionTitle>
          {urgent.length === 0 ? (
            <EmptyState title={m.mobile_overview_all_clear()} />
          ) : (
            urgent.map((alert) => (
              <ListRow
                key={alert.fingerprint}
                title={alertTitle(alert, data.targets.find((t) => t.id === alert.target_id))}
                subtitle={formatWhen(alert.firing_since ?? alert.condition_since)}
                leading={<StatusGlyph kind={severityKind(alert.severity)} size={22} />}
                onPress={() => router.push(`/alert/${encodeURIComponent(alert.fingerprint)}`)}
              />
            ))
          )}

          {availabilityDays.length > 1 && availability?.avg_30d != null ? (
            <Card style={{ gap: space.sm }}>
              <AppText variant="caption" muted>
                {m.mobile_overview_availability()}
              </AppText>
              <View style={{ flexDirection: 'row', alignItems: 'flex-end', justifyContent: 'space-between' }}>
                <AppText variant="number">{availability.avg_30d.toFixed(2)} %</AppText>
                <Sparkline values={availabilityDays} width={140} height={40} />
              </View>
            </Card>
          ) : null}

          {busiest.length > 0 ? (
            <Card style={{ gap: space.sm }}>
              <AppText variant="caption" muted>
                {m.mobile_overview_busiest_cpu()}
              </AppText>
              {busiest.map((entry) => (
                <TopRow key={entry.target_id} label={entry.label} value={`${Math.round(entry.value)} ${entry.unit}`} series={entry.series} />
              ))}
            </Card>
          ) : null}

          {fullest.length > 0 ? (
            <Card style={{ gap: space.sm }}>
              <AppText variant="caption" muted>
                {m.mobile_overview_busiest_disk()}
              </AppText>
              {fullest.map((entry) => (
                <TopRow key={`${entry.target_id}-${entry.label}`} label={entry.label} value={`${Math.round(entry.value)} ${entry.unit}`} series={entry.series} />
              ))}
            </Card>
          ) : null}
        </>
      ) : null}
    </Screen>
  );
}

function TopRow({ label, value, series }: { label: string; value: string; series: number[] }) {
  return (
    <View style={{ flexDirection: 'row', alignItems: 'center', gap: space.md, minHeight: 36 }}>
      <AppText numberOfLines={1} style={{ flex: 1 }}>
        {label}
      </AppText>
      <Sparkline values={series} width={72} height={24} />
      <AppText style={{ minWidth: 56, textAlign: 'right', fontVariant: ['tabular-nums'] }}>{value}</AppText>
    </View>
  );
}
