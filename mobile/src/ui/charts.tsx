import { useState } from 'react';
import { View, type LayoutChangeEvent } from 'react-native';
import Svg, { Line, Path } from 'react-native-svg';
import { space, useTheme } from '../theme';
import { AppText } from './primitives';

/** Builds an SVG path `d` for values scaled into a box; null values break the line. */
export function linePath(values: (number | null)[], width: number, height: number, min: number, max: number, pad = 2): string {
  if (values.length === 0) return '';
  const span = max - min || 1;
  const step = values.length > 1 ? (width - pad * 2) / (values.length - 1) : 0;
  let d = '';
  let pen = false;
  values.forEach((value, i) => {
    if (value === null || !Number.isFinite(value)) {
      pen = false;
      return;
    }
    const x = pad + i * step;
    const y = pad + (height - pad * 2) * (1 - (value - min) / span);
    d += `${pen ? 'L' : 'M'}${x.toFixed(1)} ${y.toFixed(1)}`;
    pen = true;
  });
  return d;
}

/** Tiny trend line with no axes, from numbers the server already computed. */
export function Sparkline({
  values,
  width = 96,
  height = 28,
  color
}: {
  values: number[];
  width?: number;
  height?: number;
  color?: string;
}) {
  const { colors } = useTheme();
  if (values.length < 2) return <View style={{ width, height }} />;
  const min = Math.min(...values);
  const max = Math.max(...values);
  return (
    <Svg width={width} height={height} accessibilityElementsHidden importantForAccessibility="no">
      <Path d={linePath(values, width, height, min, max)} fill="none" stroke={color ?? colors.accent} strokeWidth={1.75} strokeLinejoin="round" strokeLinecap="round" />
    </Svg>
  );
}

export interface ChartPoint {
  t: number;
  v: number;
}

function niceLabel(value: number, unit: string): string {
  const rounded = Math.abs(value) >= 100 ? Math.round(value) : Math.round(value * 10) / 10;
  return `${rounded}${unit}`;
}

/** Line chart with min / max labels and the time span, drawn with react-native-svg. */
export function LineChart({
  points,
  unit = '',
  height = 140,
  color,
  fixedMax
}: {
  points: ChartPoint[];
  unit?: string;
  height?: number;
  color?: string;
  fixedMax?: number;
}) {
  const { colors } = useTheme();
  const [width, setWidth] = useState(0);
  const onLayout = (event: LayoutChangeEvent) => setWidth(Math.floor(event.nativeEvent.layout.width));
  const values = points.map((p) => p.v);
  const min = 0;
  const max = fixedMax ?? Math.max(1, ...values) * 1.1;
  const first = points[0]?.t;
  const last = points[points.length - 1]?.t;
  const time = (t: number | undefined) =>
    t === undefined ? '' : new Date(t).toLocaleString([], { hour: '2-digit', minute: '2-digit', day: '2-digit', month: '2-digit' });
  return (
    <View onLayout={onLayout} style={{ gap: space.xs }}>
      <View style={{ flexDirection: 'row', justifyContent: 'space-between' }}>
        <AppText variant="caption" muted>
          {niceLabel(max, unit)}
        </AppText>
      </View>
      {width > 0 ? (
        <Svg width={width} height={height}>
          <Line x1={0} y1={height - 1} x2={width} y2={height - 1} stroke={colors.border} strokeWidth={1} />
          <Line x1={0} y1={1} x2={width} y2={1} stroke={colors.border} strokeWidth={1} strokeDasharray="3 4" />
          <Path d={linePath(values, width, height, min, max)} fill="none" stroke={color ?? colors.accent} strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" />
        </Svg>
      ) : (
        <View style={{ height }} />
      )}
      <View style={{ flexDirection: 'row', justifyContent: 'space-between' }}>
        <AppText variant="caption" muted>
          {time(first)}
        </AppText>
        <AppText variant="caption" muted>
          {time(last)}
        </AppText>
      </View>
    </View>
  );
}
