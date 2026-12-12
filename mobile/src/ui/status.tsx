import { StyleSheet, View } from 'react-native';
import Svg, { Circle, Path, Polygon, Rect } from 'react-native-svg';
import { m } from '../i18n/messages';
import { radius, space, useTheme, type Colors } from '../theme';
import { AppText } from './primitives';

/** Every state the app shows; each has its own shape, colour and word. */
export type StatusKind = 'up' | 'degraded' | 'down' | 'paused' | 'unknown' | 'critical' | 'warning' | 'info' | 'acked' | 'muted';

function colorOf(kind: StatusKind, c: Colors): string {
  switch (kind) {
    case 'up':
      return c.ok;
    case 'degraded':
    case 'warning':
      return c.warn;
    case 'down':
    case 'critical':
      return c.crit;
    case 'info':
      return c.info;
    default:
      return c.paused;
  }
}

export function statusLabel(kind: StatusKind): string {
  switch (kind) {
    case 'up':
      return m.mobile_status_up();
    case 'degraded':
      return m.mobile_status_degraded();
    case 'down':
      return m.mobile_status_down();
    case 'paused':
      return m.mobile_status_paused();
    case 'unknown':
      return m.mobile_status_unknown();
    case 'critical':
      return m.mobile_sev_critical();
    case 'warning':
      return m.mobile_sev_warning();
    case 'info':
      return m.mobile_sev_info();
    case 'acked':
      return m.mobile_alerts_acknowledged();
    case 'muted':
      return m.mobile_alerts_silenced();
  }
}

/** Shape-coded status mark: circle+check, triangle, square+cross, bars, dashes… */
export function StatusGlyph({ kind, size = 18 }: { kind: StatusKind; size?: number }) {
  const { colors } = useTheme();
  const color = colorOf(kind, colors);
  const stroke = { stroke: color, strokeWidth: 2, strokeLinecap: 'round' as const, strokeLinejoin: 'round' as const };
  return (
    <Svg width={size} height={size} viewBox="0 0 20 20" accessibilityElementsHidden importantForAccessibility="no">
      {kind === 'up' && (
        <>
          <Circle cx="10" cy="10" r="8.5" fill={color} fillOpacity={0.16} {...stroke} />
          <Path d="M6 10.5l2.6 2.6L14 7.5" fill="none" {...stroke} />
        </>
      )}
      {(kind === 'degraded' || kind === 'warning') && (
        <>
          <Polygon points="10,2 18.5,17 1.5,17" fill={color} fillOpacity={0.16} {...stroke} />
          <Path d="M10 7.5v4.2M10 14.2v.1" fill="none" {...stroke} />
        </>
      )}
      {(kind === 'down' || kind === 'critical') && (
        <>
          <Rect x="2" y="2" width="16" height="16" rx="3" fill={color} fillOpacity={0.16} {...stroke} />
          <Path d="M7 7l6 6M13 7l-6 6" fill="none" {...stroke} />
        </>
      )}
      {kind === 'info' && (
        <>
          <Circle cx="10" cy="10" r="8.5" fill={color} fillOpacity={0.16} {...stroke} />
          <Path d="M10 9.2v5M10 6v.1" fill="none" {...stroke} />
        </>
      )}
      {kind === 'paused' && (
        <>
          <Circle cx="10" cy="10" r="8.5" fill="none" {...stroke} />
          <Path d="M8 6.8v6.4M12 6.8v6.4" fill="none" {...stroke} />
        </>
      )}
      {kind === 'unknown' && <Circle cx="10" cy="10" r="8.5" fill="none" {...stroke} strokeDasharray="3 3" />}
      {kind === 'acked' && (
        <>
          <Circle cx="10" cy="10" r="8.5" fill="none" {...stroke} />
          <Circle cx="10" cy="10" r="3" fill={color} />
        </>
      )}
      {kind === 'muted' && (
        <>
          <Circle cx="10" cy="10" r="8.5" fill="none" {...stroke} />
          <Path d="M4.5 15.5l11-11" fill="none" {...stroke} />
        </>
      )}
    </Svg>
  );
}

/** Mark + word, together: status is never conveyed by colour alone. */
export function StatusBadge({ kind, label }: { kind: StatusKind; label?: string }) {
  const { colors } = useTheme();
  return (
    <View style={[styles.badge, { borderColor: colorOf(kind, colors) }]}>
      <StatusGlyph kind={kind} size={14} />
      <AppText variant="caption" style={{ color: colors.text, fontWeight: '600' }}>
        {label ?? statusLabel(kind)}
      </AppText>
    </View>
  );
}

const styles = StyleSheet.create({
  badge: {
    flexDirection: 'row',
    alignItems: 'center',
    gap: space.xs + 2,
    paddingHorizontal: space.sm,
    paddingVertical: 3,
    borderRadius: radius.pill,
    borderWidth: 1,
    alignSelf: 'flex-start'
  }
});

export { colorOf };
