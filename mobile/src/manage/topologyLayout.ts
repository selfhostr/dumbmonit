/**
 * Layered layout of the topology map: a link's `from` is upstream, so a node sits one layer below
 * its shallowest upstream node. Pure, so it is unit tested; the screen only draws what it returns.
 */
import type { TopologyEdge, TopologyNode } from '#lib/api/types.js';

export const COL_W = 132;
export const ROW_H = 96;
export const NODE_W = 112;
export const NODE_H = 44;

export interface Placed {
  node: TopologyNode;
  /** Centre of the node. */
  x: number;
  y: number;
  layer: number;
}

export interface Layout {
  placed: Placed[];
  /** Links whose two ends are on the map. */
  links: { from: Placed; to: Placed; edge: TopologyEdge }[];
  width: number;
  height: number;
}

export function layoutTopology(nodes: TopologyNode[], edges: TopologyEdge[]): Layout {
  const known = new Set(nodes.map((n) => n.id));
  const usable = edges.filter((e) => known.has(e.from) && known.has(e.to) && e.from !== e.to);
  const children = new Map<string, string[]>();
  const hasParent = new Set<string>();
  for (const edge of usable) {
    (children.get(edge.from) ?? children.set(edge.from, []).get(edge.from)!).push(edge.to);
    hasParent.add(edge.to);
  }

  const depth = new Map<string, number>();
  const walk = (roots: string[]) => {
    const queue = [...roots];
    for (const root of roots) if (!depth.has(root)) depth.set(root, 0);
    while (queue.length > 0) {
      const id = queue.shift() as string;
      const next = (depth.get(id) ?? 0) + 1;
      for (const child of children.get(id) ?? []) {
        if (!depth.has(child)) {
          depth.set(child, next);
          queue.push(child);
        }
      }
    }
  };
  walk(nodes.filter((n) => !hasParent.has(n.id)).map((n) => n.id));
  // What is left sits on a cycle: start from each unvisited node in turn.
  for (const node of nodes) if (!depth.has(node.id)) walk([node.id]);

  const layers = new Map<number, TopologyNode[]>();
  for (const node of nodes) {
    const d = depth.get(node.id) ?? 0;
    (layers.get(d) ?? layers.set(d, []).get(d)!).push(node);
  }
  const widest = Math.max(1, ...[...layers.values()].map((layer) => layer.length));
  const placed = new Map<string, Placed>();
  for (const [layer, members] of layers) {
    members.sort((a, b) => (a.group_name ?? '').localeCompare(b.group_name ?? '') || a.name.localeCompare(b.name));
    const offset = ((widest - members.length) * COL_W) / 2;
    members.forEach((node, index) => {
      placed.set(node.id, { node, x: offset + index * COL_W + COL_W / 2, y: layer * ROW_H + ROW_H / 2, layer });
    });
  }
  const all = nodes.map((n) => placed.get(n.id) as Placed);
  const rows = Math.max(0, ...[...layers.keys()]) + 1;
  return {
    placed: all,
    links: usable.map((edge) => ({ edge, from: placed.get(edge.from) as Placed, to: placed.get(edge.to) as Placed })),
    width: widest * COL_W,
    height: rows * ROW_H
  };
}

export interface View {
  scale: number;
  tx: number;
  ty: number;
}

export const MIN_SCALE = 0.15;
export const MAX_SCALE = 4;

export const clampScale = (scale: number): number => Math.min(MAX_SCALE, Math.max(MIN_SCALE, scale));

/** Scale and offset that fit the whole map in a viewport, centred, never above 1:1. */
export function fitView(layout: Pick<Layout, 'width' | 'height'>, viewW: number, viewH: number): View {
  if (layout.width <= 0 || layout.height <= 0 || viewW <= 0 || viewH <= 0) return { scale: 1, tx: 0, ty: 0 };
  const scale = clampScale(Math.min(viewW / layout.width, viewH / layout.height, 1));
  return { scale, tx: (viewW - layout.width * scale) / 2, ty: (viewH - layout.height * scale) / 2 };
}

/** Zoom around a point of the viewport so that the point stays under the finger. */
export function zoomAt(view: View, factor: number, cx: number, cy: number): View {
  const scale = clampScale(view.scale * factor);
  const k = scale / view.scale;
  return { scale, tx: cx - (cx - view.tx) * k, ty: cy - (cy - view.ty) * k };
}
