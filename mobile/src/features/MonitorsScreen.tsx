import { useMemo, useState } from 'react';
import { ScrollView, View } from 'react-native';
import { useRouter } from 'expo-router';
import { SafeAreaView } from 'react-native-safe-area-context';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space, useIsWide, useTheme } from '../theme';
import { AppText, Chip, ErrorState, Field, ItemList, ListRow, Loading, MasterDetail, StaleBanner, StatusGlyph, statusLabel, type StatusKind } from '../ui';
import { MonitorDetail } from './MonitorDetail';
import { filterMonitors, loadMonitors, monitorStatus } from './data';

const STATUS_FILTERS: (StatusKind | 'all')[] = ['all', 'down', 'degraded', 'up', 'paused'];

export function MonitorsScreen() {
  const router = useRouter();
  const wide = useIsWide();
  const { colors } = useTheme();
  const live = useLive('monitors', loadMonitors);
  const [query, setQuery] = useState('');
  const [status, setStatus] = useState<StatusKind | 'all'>('all');
  const [selected, setSelected] = useState<string | null>(null);

  const items = useMemo(() => {
    const data = live.data;
    if (!data) return [];
    const all = data.targets.map((target) => ({ target, status: monitorStatus(target, data.statuses[String(target.id)]) }));
    return filterMonitors(all, query, status);
  }, [live.data, query, status]);

  const list = (
    <View style={{ flex: 1 }}>
      <StaleBanner since={live.staleSince} />
      {live.loading && !live.data ? (
        <Loading />
      ) : !live.data ? (
        <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} />
      ) : (
        <ItemList
          data={items}
          keyExtractor={(item) => String(item.target.id)}
          emptyTitle={m.mobile_monitors_empty()}
          refreshing={live.refreshing}
          onRefresh={live.refresh}
          header={
            <View style={{ gap: space.sm }}>
              <Field placeholder={m.mobile_monitors_search()} value={query} onChangeText={setQuery} clearButtonMode="while-editing" returnKeyType="search" />
              <ScrollView horizontal showsHorizontalScrollIndicator={false} contentContainerStyle={{ gap: space.sm }}>
                {STATUS_FILTERS.map((s) => (
                  <Chip key={s} label={s === 'all' ? m.mobile_all() : statusLabel(s)} selected={s === status} onPress={() => setStatus(s)} />
                ))}
              </ScrollView>
            </View>
          }
          renderItem={({ item }) => (
            <ListRow
              title={item.target.name}
              subtitle={`${statusLabel(item.status)} · ${item.target.address}`}
              leading={<StatusGlyph kind={item.status} size={22} />}
              selected={wide && selected === String(item.target.id)}
              onPress={() => (wide ? setSelected(String(item.target.id)) : router.push(`/monitor/${item.target.id}`))}
            />
          )}
        />
      )}
    </View>
  );

  return (
    <SafeAreaView edges={['top']} style={{ flex: 1, backgroundColor: colors.bg }}>
      <View style={{ paddingHorizontal: space.lg, paddingTop: space.md }}>
        <AppText variant="title">{m.mobile_tab_monitors()}</AppText>
      </View>
      <MasterDetail list={list} selectedId={selected} detail={(id) => (id ? <MonitorDetail key={id} id={id} /> : null)} />
    </SafeAreaView>
  );
}
