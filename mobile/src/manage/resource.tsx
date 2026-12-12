/**
 * The list / editor pattern shared by every management section: a list (with a "new" row) that
 * opens an editor, in two panes from 768 pt and on separate routes below. A section is one
 * `ResourceConfig`; its list route renders `<ResourceList>` and its `[id]` route `<ResourceDetail>`.
 */
import { useCallback, useMemo, useState, type ComponentType, type ReactNode } from 'react';
import { Alert, ScrollView, View } from 'react-native';
import { Stack, useRouter } from 'expo-router';
import { SafeAreaView } from 'react-native-safe-area-context';
import { toApiError } from '../api';
import { useLive, type Live } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space, useIsWide, useTheme } from '../theme';
import {
  AppText,
  Banner,
  Button,
  EmptyState,
  ErrorState,
  Field,
  ItemList,
  ListRow,
  Loading,
  MasterDetail,
  StaleBanner,
  StatusGlyph,
  type StatusKind
} from '../ui';

export const NEW_ID = 'new';

export interface EditorProps<T> {
  /** `null`: creating. */
  item: T | null;
  /** Saved: the list refreshes and the editor closes (phone) or shows the item (tablet). */
  onSaved: () => void;
  /** Deleted: the list refreshes and the editor closes. */
  onRemoved: () => void;
}

export interface Row {
  title: string;
  subtitle?: string;
  status?: StatusKind;
}

export interface ResourceConfig<T> {
  /** Cache key of the list, also its `useLive` key. */
  cacheKey: string;
  title: () => string;
  /** Route prefix, `/manage/monitors`. */
  routeBase: string;
  load: (signal: AbortSignal) => Promise<T[]>;
  idOf: (item: T) => string;
  row: (item: T) => Row;
  Editor: ComponentType<EditorProps<T>>;
  emptyTitle: () => string;
  /** Label of the "new" button; absent: the section cannot create (rules are, windows are...). */
  newLabel?: () => string;
  /** Text a search matches an item on; absent: no search field. */
  search?: (item: T) => string;
}

/** Runs an async action with a busy flag and a message; the shape every editor needs. */
export function useGuard() {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const run = useCallback(async (action: () => Promise<void>): Promise<boolean> => {
    setBusy(true);
    setError(null);
    try {
      await action();
      return true;
    } catch (cause) {
      setError(toApiError(cause).message);
      return false;
    } finally {
      setBusy(false);
    }
  }, []);
  return { busy, error, setError, run };
}

/** A native confirmation for destructive actions. */
export function confirmAction(title: string, message: string, confirmLabel: string): Promise<boolean> {
  return new Promise((resolve) => {
    Alert.alert(title, message, [
      { text: m.mobile_cancel(), style: 'cancel', onPress: () => resolve(false) },
      { text: confirmLabel, style: 'destructive', onPress: () => resolve(true) }
    ], { cancelable: true, onDismiss: () => resolve(false) });
  });
}

function Pane<T>({
  config,
  id,
  items,
  onSaved,
  onRemoved
}: {
  config: ResourceConfig<T>;
  id: string;
  items: T[];
  onSaved: () => void;
  onRemoved: () => void;
}) {
  const item = id === NEW_ID ? null : (items.find((entry) => config.idOf(entry) === id) ?? undefined);
  if (item === undefined) return <EmptyState title={m.mobile_manage_not_found()} />;
  const Editor = config.Editor;
  return <Editor item={item} onSaved={onSaved} onRemoved={onRemoved} />;
}

function Body<T>({ live, children }: { live: Live<T[]>; children: (items: T[]) => ReactNode }) {
  if (live.loading && !live.data) return <Loading />;
  if (!live.data) return <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} />;
  return <>{children(live.data)}</>;
}

export function ResourceList<T>({ config }: { config: ResourceConfig<T> }) {
  const router = useRouter();
  const wide = useIsWide();
  const { colors } = useTheme();
  const live = useLive(config.cacheKey, config.load);
  const [selected, setSelected] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    const all = live.data ?? [];
    return config.search && needle ? all.filter((item) => (config.search as (i: T) => string)(item).toLowerCase().includes(needle)) : all;
  }, [live.data, query, config]);
  const open = (id: string) => (wide ? setSelected(id) : router.push(`${config.routeBase}/${id}`));

  const list = (
    <View style={{ flex: 1 }}>
      <StaleBanner since={live.staleSince} />
      <Body live={live}>
        {() => (
          <ItemList
            data={shown}
            keyExtractor={(item) => config.idOf(item)}
            emptyTitle={config.emptyTitle()}
            refreshing={live.refreshing}
            onRefresh={live.refresh}
            header={
              <View style={{ gap: space.sm }}>
                {config.newLabel ? <Button label={config.newLabel()} onPress={() => open(NEW_ID)} /> : null}
                {config.search ? (
                  <Field placeholder={m.mobile_manage_search()} value={query} onChangeText={setQuery} clearButtonMode="while-editing" returnKeyType="search" />
                ) : null}
              </View>
            }
            renderItem={({ item }) => {
              const row = config.row(item);
              const id = config.idOf(item);
              return (
                <ListRow
                  title={row.title}
                  subtitle={row.subtitle}
                  leading={row.status ? <StatusGlyph kind={row.status} size={22} /> : undefined}
                  selected={wide && selected === id}
                  onPress={() => open(id)}
                />
              );
            }}
          />
        )}
      </Body>
    </View>
  );

  const afterChange = (clear: boolean) => {
    live.refresh();
    if (clear) setSelected(null);
  };

  return (
    <SafeAreaView edges={['bottom']} style={{ flex: 1, backgroundColor: colors.bg }}>
      <Stack.Screen options={{ title: config.title() }} />
      <MasterDetail
        list={list}
        selectedId={selected}
        detail={(id) =>
          id && live.data ? (
            <Pane
              key={id}
              config={config}
              id={id}
              items={live.data}
              onSaved={() => afterChange(id === NEW_ID)}
              onRemoved={() => afterChange(true)}
            />
          ) : null
        }
      />
    </SafeAreaView>
  );
}

/** The phone route of one item (`/manage/<section>/<id>`, `new` to create). */
export function ResourceDetail<T>({ config, id }: { config: ResourceConfig<T>; id: string }) {
  const router = useRouter();
  const { colors } = useTheme();
  const live = useLive(config.cacheKey, config.load);
  const done = () => {
    live.refresh();
    router.back();
  };
  return (
    <SafeAreaView edges={['bottom']} style={{ flex: 1, backgroundColor: colors.bg }}>
      <Stack.Screen options={{ title: id === NEW_ID ? (config.newLabel?.() ?? config.title()) : config.title() }} />
      <StaleBanner since={live.staleSince} />
      <Body live={live}>{(items) => <Pane config={config} id={id} items={items} onSaved={done} onRemoved={done} />}</Body>
    </SafeAreaView>
  );
}

/** Title and error banner shared by the editors. */
export function EditorHeader({ title, error }: { title: string; error?: string | null }) {
  return (
    <View style={{ gap: space.sm }}>
      <AppText variant="title">{title}</AppText>
      {error ? <Banner tone="error">{error}</Banner> : null}
    </View>
  );
}

/** Scrolling body of an editor: forms keep the keyboard from hiding the fields. */
export function EditorScroll({ children }: { children: ReactNode }) {
  return (
    <ScrollView
      keyboardShouldPersistTaps="handled"
      keyboardDismissMode="on-drag"
      contentContainerStyle={{ padding: space.lg, gap: space.md, paddingBottom: space.xxl * 2 }}
    >
      {children}
    </ScrollView>
  );
}
