import { useEffect, useMemo, useRef, useState } from 'react';
import { PanResponder, View, type GestureResponderEvent, type LayoutChangeEvent } from 'react-native';
import { Stack } from 'expo-router';
import { SafeAreaView } from 'react-native-safe-area-context';
import Svg, { G, Line, Rect, Text as SvgText } from 'react-native-svg';
import { getTopology, type Topology } from '../api';
import { loadMonitors, monitorStatus } from '../features/data';
import { useLive } from '../hooks/useLive';
import { m } from '../i18n/messages';
import { space, useTheme } from '../theme';
import { AppText, Button, Card, EmptyState, ErrorState, Loading, StaleBanner, StatusBadge, colorOf, type StatusKind } from '../ui';
import { fitView, layoutTopology, NODE_H, NODE_W, zoomAt, type Placed, type View as MapView } from './topologyLayout';

interface TopologyData {
  topology: Topology;
  /** Status of the monitored nodes, by node id (`t<id>`). */
  status: Record<string, StatusKind>;
}

async function loadTopology(signal?: AbortSignal): Promise<TopologyData> {
  const [topology, monitors] = await Promise.all([getTopology(signal), loadMonitors(signal)]);
  const status: Record<string, StatusKind> = {};
  for (const target of monitors.targets) status[`t${target.id}`] = monitorStatus(target, monitors.statuses[String(target.id)]);
  return { topology, status };
}

/** One character that goes with the colour, so status is never colour alone. */
const MARK: Record<string, string> = { up: '✓', degraded: '!', down: '✕', paused: '‖', unknown: '?' };

const distance = (touches: GestureResponderEvent['nativeEvent']['touches']): number =>
  touches.length < 2 ? 0 : Math.hypot(touches[0].pageX - touches[1].pageX, touches[0].pageY - touches[1].pageY);

const clip = (text: string, max: number): string => (text.length > max ? `${text.slice(0, max - 1)}…` : text);

export function TopologyScreen() {
  const { colors } = useTheme();
  const live = useLive('manage-topology', loadTopology, { intervalMs: 60_000 });
  const layout = useMemo(() => (live.data ? layoutTopology(live.data.topology.nodes, live.data.topology.edges) : null), [live.data]);
  const [size, setSize] = useState({ w: 0, h: 0 });
  const [view, setView] = useState<MapView>({ scale: 1, tx: 0, ty: 0 });
  const [selected, setSelected] = useState<string | null>(null);
  const fitted = useRef(false);
  const viewRef = useRef(view);
  viewRef.current = view;
  const sizeRef = useRef(size);
  sizeRef.current = size;

  // Fit the whole map once, when both the data and the viewport are known.
  useEffect(() => {
    if (layout && size.w > 0 && !fitted.current) {
      fitted.current = true;
      setView(fitView(layout, size.w, size.h));
    }
  }, [layout, size]);

  const base = useRef({ view, n: 0, dist: 0, dx: 0, dy: 0 });
  const pan = useMemo(
    () =>
      PanResponder.create({
        onStartShouldSetPanResponder: () => false,
        onMoveShouldSetPanResponder: (_e, g) => Math.abs(g.dx) + Math.abs(g.dy) > 6,
        onMoveShouldSetPanResponderCapture: (e) => e.nativeEvent.touches.length >= 2,
        onPanResponderGrant: (e, g) => {
          base.current = { view: viewRef.current, n: e.nativeEvent.touches.length, dist: distance(e.nativeEvent.touches), dx: g.dx, dy: g.dy };
        },
        onPanResponderMove: (e, g) => {
          const touches = e.nativeEvent.touches;
          const b = base.current;
          // A finger came or went: measure from here.
          if (touches.length !== b.n) {
            base.current = { view: viewRef.current, n: touches.length, dist: distance(touches), dx: g.dx, dy: g.dy };
            return;
          }
          const start = touches.length >= 2 && b.dist > 0 ? zoomAt(b.view, distance(touches) / b.dist, sizeRef.current.w / 2, sizeRef.current.h / 2) : b.view;
          setView({ scale: start.scale, tx: start.tx + g.dx - b.dx, ty: start.ty + g.dy - b.dy });
        },
        onPanResponderTerminationRequest: () => true
      }),
    []
  );

  const onLayout = (event: LayoutChangeEvent) => setSize({ w: event.nativeEvent.layout.width, h: event.nativeEvent.layout.height });
  const zoom = (factor: number) => setView((current) => zoomAt(current, factor, size.w / 2, size.h / 2));

  const body = () => {
    if (live.loading && !live.data) return <Loading />;
    if (!live.data || !layout) return <ErrorState message={live.error?.message ?? ''} hint={live.error?.hint} onRetry={live.refresh} />;
    if (layout.placed.length === 0) return <EmptyState title={m.mobile_manage_topo_empty()} />;
    const status = live.data.status;
    const current: Placed | undefined = layout.placed.find((p) => p.node.id === selected);
    return (
      <>
        <View style={{ flex: 1, backgroundColor: colors.surface }} onLayout={onLayout} {...pan.panHandlers} accessibilityLabel={m.mobile_manage_topo_map()}>
          {size.w > 0 ? (
            <Svg width={size.w} height={size.h}>
              <G transform={`translate(${view.tx} ${view.ty}) scale(${view.scale})`}>
                {layout.links.map(({ from, to, edge }, index) => (
                  <Line key={`${edge.from}-${edge.to}-${index}`} x1={from.x} y1={from.y} x2={to.x} y2={to.y} stroke={colors.border} strokeWidth={2} strokeDasharray={edge.origin === 'manual' ? '6 4' : undefined} />
                ))}
                {layout.placed.map((p) => {
                  const kind: StatusKind = status[p.node.id] ?? (p.node.running === false ? 'down' : 'unknown');
                  const color = colorOf(kind, colors);
                  const on = p.node.id === selected;
                  return (
                    <G key={p.node.id} onPress={() => setSelected(on ? null : p.node.id)}>
                      <Rect x={p.x - NODE_W / 2} y={p.y - NODE_H / 2} width={NODE_W} height={NODE_H} rx={10} fill={on ? colors.raised : colors.bg} stroke={color} strokeWidth={on ? 3 : 2} />
                      <SvgText x={p.x} y={p.y - 3} fontSize={12} fontWeight="600" fill={colors.text} textAnchor="middle">
                        {`${MARK[kind] ?? '?'} ${clip(p.node.name, 14)}`}
                      </SvgText>
                      <SvgText x={p.x} y={p.y + 13} fontSize={10} fill={colors.muted} textAnchor="middle">
                        {clip(p.node.kind, 18)}
                      </SvgText>
                    </G>
                  );
                })}
              </G>
            </Svg>
          ) : null}
        </View>
        <View style={{ flexDirection: 'row', gap: space.sm, padding: space.sm }}>
          <Button label={m.mobile_manage_topo_zoom_in()} variant="secondary" style={{ flex: 1 }} onPress={() => zoom(1.4)} />
          <Button label={m.mobile_manage_topo_zoom_out()} variant="secondary" style={{ flex: 1 }} onPress={() => zoom(1 / 1.4)} />
          <Button label={m.mobile_manage_topo_fit()} variant="secondary" style={{ flex: 1 }} onPress={() => layout && setView(fitView(layout, size.w, size.h))} />
        </View>
        {current ? (
          <Card style={{ margin: space.sm, gap: space.xs }}>
            <AppText variant="heading">{current.node.name}</AppText>
            <StatusBadge kind={status[current.node.id] ?? (current.node.running === false ? 'down' : 'unknown')} />
            <AppText variant="caption" muted>
              {[current.node.kind, current.node.group_name, current.node.subnet].filter(Boolean).join(' · ')}
            </AppText>
          </Card>
        ) : (
          <AppText variant="caption" muted style={{ textAlign: 'center', paddingBottom: space.sm }}>
            {m.mobile_manage_topo_hint()}
          </AppText>
        )}
      </>
    );
  };

  return (
    <SafeAreaView edges={['bottom']} style={{ flex: 1, backgroundColor: colors.bg }}>
      <Stack.Screen options={{ title: m.mobile_manage_topology() }} />
      <StaleBanner since={live.staleSince} />
      {body()}
    </SafeAreaView>
  );
}
