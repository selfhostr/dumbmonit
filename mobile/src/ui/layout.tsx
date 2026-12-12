import type { ReactNode } from 'react';
import { FlatList, Modal, Pressable, StyleSheet, View, type FlatListProps } from 'react-native';
import { SafeAreaView } from 'react-native-safe-area-context';
import { m } from '../i18n/messages';
import { radius, space, TAP, useIsWide, useTheme } from '../theme';
import { AppText, Button, EmptyState } from './primitives';

/** A tappable list row, at least 44 pt tall; `leading` and `trailing` hold marks (status glyph, chevron, sparkline). */
export function ListRow({
  title,
  subtitle,
  leading,
  trailing,
  selected = false,
  onPress,
  accessibilityLabel
}: {
  title: string;
  subtitle?: string;
  leading?: ReactNode;
  trailing?: ReactNode;
  selected?: boolean;
  onPress?: () => void;
  accessibilityLabel?: string;
}) {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={accessibilityLabel ?? title}
      onPress={onPress}
      style={({ pressed }) => [
        styles.row,
        { backgroundColor: selected ? colors.raised : colors.surface, borderColor: selected ? colors.accent : colors.border, opacity: pressed ? 0.85 : 1 }
      ]}
    >
      {leading}
      <View style={{ flex: 1, gap: 2 }}>
        <AppText variant="body" numberOfLines={1} style={{ fontWeight: '600' }}>
          {title}
        </AppText>
        {subtitle ? (
          <AppText variant="caption" muted numberOfLines={2}>
            {subtitle}
          </AppText>
        ) : null}
      </View>
      {trailing}
    </Pressable>
  );
}

/** Standard list for list screens: separators by gap, pull to refresh, empty state. */
export function ItemList<T>({
  emptyTitle,
  header,
  ...props
}: Omit<FlatListProps<T>, 'ItemSeparatorComponent' | 'ListEmptyComponent'> & { emptyTitle: string; header?: ReactNode }) {
  return (
    <FlatList
      contentContainerStyle={{ padding: space.lg, gap: space.sm, paddingBottom: space.xxl }}
      ListHeaderComponent={header ? <View style={{ marginBottom: space.sm }}>{header}</View> : undefined}
      ListEmptyComponent={<EmptyState title={emptyTitle} />}
      keyboardShouldPersistTaps="handled"
      {...props}
    />
  );
}

/**
 * List + detail. On a phone only the list shows (rows navigate to a detail
 * route). From 768 pt wide the list sits on the left and the selected item's
 * detail on the right; `renderDetail(null)` draws the empty pane.
 */
export function MasterDetail({
  list,
  detail,
  selectedId
}: {
  list: ReactNode;
  detail: (id: string | null) => ReactNode;
  selectedId: string | null;
}) {
  const wide = useIsWide();
  const { colors } = useTheme();
  if (!wide) return <>{list}</>;
  return (
    <View style={{ flex: 1, flexDirection: 'row' }}>
      <View style={{ width: 380, borderRightWidth: StyleSheet.hairlineWidth * 2, borderRightColor: colors.border }}>{list}</View>
      <View style={{ flex: 1 }}>
        {selectedId === null ? <EmptyState title={m.mobile_detail_empty()} /> : detail(selectedId)}
      </View>
    </View>
  );
}

/** Bottom sheet for short forms (mute, acknowledge…). */
export function Sheet({
  visible,
  title,
  onClose,
  children
}: {
  visible: boolean;
  title: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const { colors } = useTheme();
  return (
    <Modal visible={visible} transparent animationType="slide" onRequestClose={onClose}>
      <Pressable accessibilityLabel={m.mobile_close()} style={{ flex: 1, backgroundColor: colors.overlay }} onPress={onClose} />
      <SafeAreaView edges={['bottom']} style={[styles.sheet, { backgroundColor: colors.bg, borderColor: colors.border }]}>
        <View style={{ padding: space.lg, gap: space.md }}>
          <AppText variant="heading">{title}</AppText>
          {children}
          <Button label={m.mobile_cancel()} variant="ghost" onPress={onClose} />
        </View>
      </SafeAreaView>
    </Modal>
  );
}

const styles = StyleSheet.create({
  row: {
    minHeight: TAP + 8,
    flexDirection: 'row',
    alignItems: 'center',
    gap: space.md,
    padding: space.md,
    borderRadius: radius.md,
    borderWidth: 1
  },
  sheet: { borderTopLeftRadius: radius.lg, borderTopRightRadius: radius.lg, borderTopWidth: 1 }
});
