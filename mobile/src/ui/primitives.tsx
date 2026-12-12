import type { ReactNode } from 'react';
import {
  ActivityIndicator,
  Pressable,
  RefreshControl,
  ScrollView,
  StyleSheet,
  Text,
  TextInput,
  View,
  type StyleProp,
  type TextInputProps,
  type TextStyle,
  type ViewStyle
} from 'react-native';
import { SafeAreaView } from 'react-native-safe-area-context';
import { m } from '../i18n/messages';
import { radius, space, TAP, useTheme } from '../theme';

type Variant = 'title' | 'heading' | 'body' | 'caption' | 'number';

const TEXT_STYLE: Record<Variant, TextStyle> = {
  title: { fontSize: 26, fontWeight: '700', letterSpacing: -0.3 },
  heading: { fontSize: 17, fontWeight: '600' },
  body: { fontSize: 15, lineHeight: 21 },
  caption: { fontSize: 13, lineHeight: 18 },
  number: { fontSize: 30, fontWeight: '700', fontVariant: ['tabular-nums'] }
};

export function AppText({
  variant = 'body',
  muted = false,
  style,
  children,
  numberOfLines
}: {
  variant?: Variant;
  muted?: boolean;
  style?: StyleProp<TextStyle>;
  children?: ReactNode;
  numberOfLines?: number;
}) {
  const { colors } = useTheme();
  return (
    <Text numberOfLines={numberOfLines} style={[TEXT_STYLE[variant], { color: muted ? colors.muted : colors.text }, style]}>
      {children}
    </Text>
  );
}

export function Card({ children, style }: { children?: ReactNode; style?: StyleProp<ViewStyle> }) {
  const { colors } = useTheme();
  return (
    <View style={[styles.card, { backgroundColor: colors.surface, borderColor: colors.border }, style]}>{children}</View>
  );
}

export function SectionTitle({ children }: { children: ReactNode }) {
  return (
    <AppText variant="heading" style={{ marginTop: space.lg, marginBottom: space.sm }}>
      {children}
    </AppText>
  );
}

type ButtonVariant = 'primary' | 'secondary' | 'danger' | 'ghost';

export function Button({
  label,
  onPress,
  variant = 'primary',
  disabled = false,
  busy = false,
  style
}: {
  label: string;
  onPress: () => void;
  variant?: ButtonVariant;
  disabled?: boolean;
  busy?: boolean;
  style?: StyleProp<ViewStyle>;
}) {
  const { colors } = useTheme();
  const bg = variant === 'primary' ? colors.accent : variant === 'danger' ? colors.crit : variant === 'secondary' ? colors.raised : 'transparent';
  const fg = variant === 'primary' ? colors.accentText : variant === 'danger' ? '#FFFFFF' : colors.text;
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ disabled: disabled || busy, busy }}
      disabled={disabled || busy}
      onPress={onPress}
      style={({ pressed }) => [
        styles.button,
        { backgroundColor: bg, borderColor: variant === 'ghost' ? colors.border : bg, opacity: disabled ? 0.5 : pressed ? 0.8 : 1 },
        style
      ]}
    >
      {busy ? <ActivityIndicator color={fg} /> : <Text style={{ color: fg, fontSize: 16, fontWeight: '600' }}>{label}</Text>}
    </Pressable>
  );
}

/** Filter pill; the selected one is also marked by a check, not only by colour. */
export function Chip({ label, selected, onPress }: { label: string; selected: boolean; onPress: () => void }) {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityState={{ selected }}
      onPress={onPress}
      style={[
        styles.chip,
        { backgroundColor: selected ? colors.accent : colors.surface, borderColor: selected ? colors.accent : colors.border }
      ]}
    >
      <Text style={{ color: selected ? colors.accentText : colors.text, fontSize: 14, fontWeight: selected ? '700' : '500' }}>
        {selected ? '✓ ' : ''}
        {label}
      </Text>
    </Pressable>
  );
}

export function Field({ label, style, ...props }: TextInputProps & { label?: string }) {
  const { colors } = useTheme();
  return (
    <View style={{ gap: space.xs }}>
      {label ? (
        <AppText variant="caption" muted>
          {label}
        </AppText>
      ) : null}
      <TextInput
        placeholderTextColor={colors.muted}
        autoCapitalize="none"
        autoCorrect={false}
        {...props}
        style={[styles.input, { color: colors.text, backgroundColor: colors.surface, borderColor: colors.border }, style]}
      />
    </View>
  );
}

export function Banner({ tone = 'info', children }: { tone?: 'info' | 'error' | 'warn'; children: ReactNode }) {
  const { colors } = useTheme();
  const accent = tone === 'error' ? colors.crit : tone === 'warn' ? colors.warn : colors.info;
  return (
    <View style={[styles.banner, { backgroundColor: colors.raised, borderLeftColor: accent }]} accessibilityRole="alert">
      <AppText variant="caption">{children}</AppText>
    </View>
  );
}

/** "Offline, showing data from …" strip over cached screens. */
export function StaleBanner({ since }: { since: number | null }) {
  if (since === null) return null;
  return <Banner tone="warn">{m.mobile_stale_banner({ time: new Date(since).toLocaleString() })}</Banner>;
}

export function ErrorState({ message, hint, onRetry }: { message: string; hint?: string; onRetry?: () => void }) {
  return (
    <View style={styles.empty}>
      <AppText variant="heading">{message}</AppText>
      {hint ? (
        <AppText muted style={{ textAlign: 'center' }}>
          {hint}
        </AppText>
      ) : null}
      {onRetry ? <Button label={m.mobile_retry()} onPress={onRetry} variant="secondary" /> : null}
    </View>
  );
}

export function EmptyState({ title, body }: { title: string; body?: string }) {
  return (
    <View style={styles.empty}>
      <AppText variant="heading" style={{ textAlign: 'center' }}>
        {title}
      </AppText>
      {body ? (
        <AppText muted style={{ textAlign: 'center' }}>
          {body}
        </AppText>
      ) : null}
    </View>
  );
}

export function Loading() {
  const { colors } = useTheme();
  return (
    <View style={styles.empty}>
      <ActivityIndicator color={colors.accent} />
    </View>
  );
}

/** Safe-area page with optional pull-to-refresh. `scroll={false}` for screens that hold their own list. */
export function Screen({
  children,
  scroll = true,
  refreshing = false,
  onRefresh,
  edges = ['top'],
  contentStyle
}: {
  children: ReactNode;
  scroll?: boolean;
  refreshing?: boolean;
  onRefresh?: () => void;
  edges?: ('top' | 'bottom' | 'left' | 'right')[];
  contentStyle?: StyleProp<ViewStyle>;
}) {
  const { colors } = useTheme();
  return (
    <SafeAreaView edges={edges} style={{ flex: 1, backgroundColor: colors.bg }}>
      {scroll ? (
        <ScrollView
          contentContainerStyle={[{ padding: space.lg, gap: space.md, paddingBottom: space.xxl }, contentStyle]}
          refreshControl={onRefresh ? <RefreshControl refreshing={refreshing} onRefresh={onRefresh} tintColor={colors.accent} /> : undefined}
        >
          {children}
        </ScrollView>
      ) : (
        <View style={{ flex: 1 }}>{children}</View>
      )}
    </SafeAreaView>
  );
}

const styles = StyleSheet.create({
  card: { borderRadius: radius.md, borderWidth: StyleSheet.hairlineWidth * 2, padding: space.lg },
  button: {
    minHeight: TAP,
    paddingHorizontal: space.lg,
    borderRadius: radius.md,
    borderWidth: 1,
    alignItems: 'center',
    justifyContent: 'center'
  },
  chip: {
    minHeight: TAP,
    paddingHorizontal: space.md,
    borderRadius: radius.pill,
    borderWidth: 1,
    alignItems: 'center',
    justifyContent: 'center'
  },
  input: { minHeight: TAP, borderRadius: radius.md, borderWidth: 1, paddingHorizontal: space.md, fontSize: 16 },
  banner: { borderLeftWidth: 4, borderRadius: radius.sm, padding: space.md },
  empty: { alignItems: 'center', justifyContent: 'center', gap: space.md, padding: space.xl }
});
