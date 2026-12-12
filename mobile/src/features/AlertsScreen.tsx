import { useMemo, useState } from 'react';
import { ScrollView, View } from 'react-native';
import { useRouter } from 'expo-router';
import { SafeAreaView } from 'react-native-safe-area-context';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space, useIsWide, useTheme } from '../theme';
import { AppText, Chip, ErrorState, ItemList, ListRow, Loading, MasterDetail, StaleBanner, StatusGlyph } from '../ui';
import { AlertDetail } from './AlertDetail';
import { alertTitle, formatWhen, loadAlerts, matchesFilter, severityKind, sortAlerts, type AlertFilter } from './data';

const FILTERS: AlertFilter[] = ['active', 'acked', 'muted', 'all'];

function filterLabel(filter: AlertFilter): string {
  switch (filter) {
    case 'active':
      return m.mobile_filter_active();
    case 'acked':
      return m.mobile_filter_acked();
    case 'muted':
      return m.mobile_filter_muted();
    case 'all':
      return m.mobile_all();
  }
}

export function AlertsScreen() {
  const router = useRouter();
  const wide = useIsWide();
  const { colors } = useTheme();
  const live = useLive('alerts', loadAlerts);
  const [filter, setFilter] = useState<AlertFilter>('active');
  const [selected, setSelected] = useState<string | null>(null);

  const rows = useMemo(
    () => (live.data ? sortAlerts(live.data.alerts.filter((a) => matchesFilter(a, filter))) : []),
    [live.data, filter]
  );

  const list = (
    <View style={{ flex: 1 }}>
      <StaleBanner since={live.staleSince} />
      {live.loading && !live.data ? (
        <Loading />
      ) : !live.data ? (
        <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} />
      ) : (
        <ItemList
          data={rows}
          keyExtractor={(a) => a.fingerprint}
          emptyTitle={m.mobile_alerts_empty()}
          refreshing={live.refreshing}
          onRefresh={live.refresh}
          header={
            <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: space.sm }}>
              {FILTERS.map((f) => (
                <Chip key={f} label={filterLabel(f)} selected={f === filter} onPress={() => setFilter(f)} />
              ))}
            </ScrollView>
          }
          renderItem={({ item }) => {
            const target = live.data?.targets.find((t) => t.id === item.target_id);
            return (
              <ListRow
                title={alertTitle(item, target)}
                subtitle={formatWhen(item.firing_since ?? item.condition_since)}
                leading={<StatusGlyph kind={severityKind(item.severity)} size={22} />}
                selected={wide && selected === item.fingerprint}
                onPress={() => (wide ? setSelected(item.fingerprint) : router.push(`/alert/${encodeURIComponent(item.fingerprint)}`))}
              />
            );
          }}
        />
      )}
    </View>
  );

  return (
    <SafeAreaView edges={['top']} style={{ flex: 1, backgroundColor: colors.bg }}>
      <View style={{ paddingHorizontal: space.lg, paddingTop: space.md }}>
        <AppText variant="title">{m.mobile_tab_alerts()}</AppText>
      </View>
      <MasterDetail list={list} selectedId={selected} detail={(id) => (id ? <AlertDetail key={id} fingerprint={id} /> : null)} />
    </SafeAreaView>
  );
}
