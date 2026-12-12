import { queryRange } from '#lib/api/core.js';
import type { MetricSeries } from '#lib/api/types.js';

export type Range = '1h' | '24h' | '7d';

export const RANGES: { id: Range; ms: number; step: number }[] = [
  { id: '1h', ms: 3600_000, step: 30 },
  { id: '24h', ms: 24 * 3600_000, step: 300 },
  { id: '7d', ms: 7 * 24 * 3600_000, step: 1800 }
];

export interface Point {
  t: number;
  v: number;
}

/** The series with the most points, as numbers (NaN dropped); `scale` multiplies each value. */
export function bestSeries(series: MetricSeries[], scale = 1): Point[] {
  let best: Point[] = [];
  for (const serie of series) {
    const points: Point[] = [];
    for (const [t, raw] of serie.values ?? []) {
      const v = Number(raw) * scale;
      if (Number.isFinite(v)) points.push({ t: t * 1000, v });
    }
    if (points.length > best.length) best = points;
  }
  return best;
}

export interface MonitorChart {
  latency: Point[];
  health: Point[];
}

/** Latency (ms) and up/down (1/0) of one monitor over a range, from VictoriaMetrics through the server. */
export async function loadMonitorChart(targetId: number, range: Range, signal?: AbortSignal): Promise<MonitorChart> {
  const spec = RANGES.find((r) => r.id === range) ?? RANGES[1];
  const end = Date.now();
  const start = end - spec.ms;
  const [latency, health] = await Promise.all([
    queryRange({ query: `dumbmonit_probe_duration_seconds{target="${targetId}"}`, start, end, step: spec.step }, signal),
    queryRange(
      { query: `{__name__=~"dumbmonit_probe_success|dumbmonit_up",target="${targetId}"}`, start, end, step: spec.step },
      signal
    )
  ]);
  return { latency: bestSeries(latency, 1000), health: bestSeries(health) };
}

/** Share of healthy samples, 0-100, or null without data. */
export function availability(health: Point[]): number | null {
  if (health.length === 0) return null;
  return (health.filter((p) => p.v >= 0.5).length / health.length) * 100;
}
