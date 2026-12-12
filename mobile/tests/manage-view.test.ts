import { describe, expect, it } from 'vitest';
import type { TopologyEdge, TopologyNode } from '../src/api';
import { downloadUrl, safeFileName } from '../src/manage/files';
import { clampScale, fitView, layoutTopology, MAX_SCALE, MIN_SCALE, zoomAt } from '../src/manage/topologyLayout';

const node = (id: string, name = id, group = ''): TopologyNode => ({ id, name, group_name: group, kind: 'host', target_id: null }) as unknown as TopologyNode;
const edge = (from: string, to: string): TopologyEdge => ({ from, to, source: 'parent' }) as unknown as TopologyEdge;

describe('topology layout', () => {
  it('puts a node one layer below its upstream node', () => {
    const layout = layoutTopology([node('a'), node('b'), node('c')], [edge('a', 'b'), edge('b', 'c')]);
    const layer = Object.fromEntries(layout.placed.map((p) => [p.node.id, p.layer]));
    expect(layer).toEqual({ a: 0, b: 1, c: 2 });
    expect(layout.links).toHaveLength(2);
    expect(layout.height).toBeGreaterThan(0);
  });

  it('uses the shallowest path when a node has two parents', () => {
    const layout = layoutTopology([node('a'), node('b'), node('c')], [edge('a', 'b'), edge('b', 'c'), edge('a', 'c')]);
    expect(layout.placed.find((p) => p.node.id === 'c')?.layer).toBe(1);
  });

  it('survives a cycle and a link to an unknown node', () => {
    const layout = layoutTopology([node('a'), node('b')], [edge('a', 'b'), edge('b', 'a'), edge('a', 'ghost')]);
    expect(layout.placed).toHaveLength(2);
    expect(layout.links).toHaveLength(2);
    expect(layout.placed.every((p) => Number.isFinite(p.x) && Number.isFinite(p.y))).toBe(true);
  });

  it('places every node of a layer on its own spot', () => {
    const layout = layoutTopology([node('r'), node('x', 'x'), node('y', 'y')], [edge('r', 'x'), edge('r', 'y')]);
    const xs = layout.placed.filter((p) => p.layer === 1).map((p) => p.x);
    expect(new Set(xs).size).toBe(2);
  });

  it('is empty for an empty map', () => {
    const layout = layoutTopology([], []);
    expect(layout.placed).toEqual([]);
  });
});

describe('map view', () => {
  it('fits the map inside the viewport, centred, never above 1:1', () => {
    const view = fitView({ width: 1000, height: 500 }, 400, 400);
    expect(view.scale).toBeCloseTo(0.4);
    expect(view.tx).toBeCloseTo(0);
    expect(view.ty).toBeCloseTo(100);
    expect(fitView({ width: 100, height: 100 }, 400, 400).scale).toBe(1);
  });

  it('zooms around a point and stays inside the limits', () => {
    const start = { scale: 1, tx: 0, ty: 0 };
    const zoomed = zoomAt(start, 2, 100, 50);
    expect(zoomed.scale).toBe(2);
    // The point under the finger does not move.
    expect(100 * zoomed.scale + zoomed.tx).toBeCloseTo(100);
    expect(zoomAt(start, 1000, 0, 0).scale).toBe(MAX_SCALE);
    expect(clampScale(0)).toBe(MIN_SCALE);
  });
});

describe('downloads', () => {
  it('builds the API url without doubling slashes', () => {
    expect(downloadUrl('https://dm.lan/', '/backup/local/files/a.json')).toBe('https://dm.lan/api/backup/local/files/a.json');
    expect(downloadUrl('https://dm.lan', 'reports/1/pdf')).toBe('https://dm.lan/api/reports/1/pdf');
  });

  it('makes a safe file name', () => {
    expect(safeFileName('../../etc/passwd', 'x')).toBe('_.._etc_passwd');
    expect(safeFileName('', 'fallback')).toBe('fallback');
    expect(safeFileName('dumbmonit-20260101.json', 'x')).toBe('dumbmonit-20260101.json');
  });
});
