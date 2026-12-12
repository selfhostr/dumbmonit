import { useEffect, useMemo, useState } from 'react';
import { ScrollView, View } from 'react-native';
import { useKeepAwake } from 'expo-keep-awake';
import { Stack, useRouter } from 'expo-router';
import { StatusBar } from 'expo-status-bar';
import { SafeAreaView } from 'react-native-safe-area-context';
import { alertTitle, loadOverview, monitorStatus, needsAction, severityKind, sortAlerts, statusesOf } from '../features/data';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { radius, space, useTheme } from '../theme';
import { AppText, Button, ErrorState, Loading, StaleBanner, StatusGlyph, type StatusKind } from '../ui';

/** One line per fact: the verdict says whether anything is wrong, the tiles say what. */
export function WallScreen() {
  useKeepAwake();
  const router = useRouter();
  const live = useLive('manage-wall', loadOverview, { intervalMs: 15_000 });
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = setInterval(() => setNow(new Date()), 1000);
    return () => clearInterval(timer);
  }, []);

  const view = useMemo(() => {
    const data = live.data;
    if (!data) return null;
    const statuses = statusesOf(data.widgets);
    const targets = new Map(data.targets.map((t) => [t.id, t]));
    const problems = sortAlerts(data.alerts.filter(needsAction));
    const monitors = data.targets
      .map((target) => ({ target, status: monitorStatus(target, statuses[String(target.id)]) }))
      .sort((a, b) => rank(a.status) - rank(b.status) || a.target.name.localeCompare(b.target.name));
    return { problems, monitors, targets };
  }, [live.data]);

  const { colors: c } = useTheme();
  return (
    <SafeAreaView style={{ flex: 1, backgroundColor: c.bg }}>
      <Stack.Screen options={{ headerShown: false }} />
      <StatusBar hidden />
      <StaleBanner since={live.staleSince} />
      {live.loading && !view ? (
        <Loading />
      ) : !view ? (
        <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} />
      ) : (
        <ScrollView contentContainerStyle={{ padding: space.lg, gap: space.lg }}>
          <View style={{ flexDirection: 'row', alignItems: 'flex-start', justifyContent: 'space-between', gap: space.md }}>
            <View style={{ flex: 1, gap: space.xs }}>
              <View accessibilityRole="header" style={{ flexDirection: 'row', alignItems: 'center', gap: space.md }}>
                <StatusGlyph kind={view.problems.length === 0 ? 'up' : 'critical'} size={40} />
                <AppText variant="title" style={{ fontSize: 40, lineHeight: 46, color: c.text }}>
                  {view.problems.length === 0 ? m.mobile_manage_wall_ok() : m.mobile_manage_wall_problems({ count: view.problems.length })}
                </AppText>
              </View>
              <AppText variant="heading" style={{ color: c.muted }}>
                {now.toLocaleDateString([], { weekday: 'long', day: 'numeric', month: 'long' })}
              </AppText>
            </View>
            <View style={{ alignItems: 'flex-end', gap: space.sm }}>
              <AppText variant="number" style={{ fontSize: 44, color: c.text }}>
                {now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}
              </AppText>
              <Button label={m.mobile_manage_wall_exit()} variant="ghost" onPress={() => router.back()} />
            </View>
          </View>

          {view.problems.length > 0 ? (
            <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: space.md }}>
              {view.problems.map((alert) => (
                <Tile key={alert.fingerprint} kind={severityKind(alert.severity)} label={alertTitle(alert, view.targets.get(alert.target_id ?? -1))} big />
              ))}
            </View>
          ) : null}

          <View style={{ flexDirection: 'row', flexWrap: 'wrap', gap: space.sm }}>
            {view.monitors.map(({ target, status }) => (
              <Tile key={target.id} kind={status} label={target.name} />
            ))}
          </View>
        </ScrollView>
      )}
    </SafeAreaView>
  );
}

const rank = (kind: StatusKind): number => (kind === 'down' ? 0 : kind === 'degraded' ? 1 : kind === 'unknown' ? 2 : kind === 'paused' ? 3 : 4);

function Tile({ kind, label, big = false }: { kind: StatusKind; label: string; big?: boolean }) {
  const { colors: c } = useTheme();
  return (
    <View
      accessible
      accessibilityLabel={label}
      style={{
        flexDirection: 'row',
        alignItems: 'center',
        gap: space.sm,
        minHeight: big ? 64 : 44,
        paddingHorizontal: space.md,
        borderRadius: radius.md,
        borderWidth: 1,
        borderColor: c.border,
        backgroundColor: c.surface
      }}
    >
      <StatusGlyph kind={kind} size={big ? 28 : 20} />
      <AppText variant={big ? 'heading' : 'body'} numberOfLines={1} style={{ color: c.text, maxWidth: 260 }}>
        {label}
      </AppText>
    </View>
  );
}
