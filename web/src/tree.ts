// Client-side mirror of crates/core/src/tree.rs — nodes are addressed
// (and here, laid out) by `id` and `parent`, same as the Rust model.

import type { CanvasDoc, CanvasNode } from "./types";

export function findRoot(canvas: CanvasDoc): CanvasNode | undefined {
  return canvas.nodes.find((n) => !n.parent);
}

/** Node-id path from the root's children down to `nodeId`, as expected by /api/run. */
export function pathTo(canvas: CanvasDoc, nodeId: string): string[] {
  const byId = new Map(canvas.nodes.map((n) => [n.id, n]));
  const path: string[] = [];
  let current = byId.get(nodeId);
  while (current?.parent) {
    path.unshift(current.id);
    current = byId.get(current.parent);
  }
  return path;
}

/** All descendant ids of `nodeId` (children, grandchildren, ...) — used to
 * find which nodes need to move along when a group is dragged, since a
 * group's box is just the derived bounding box of its full subtree (see
 * `layout.rs`'s `layout_groups`), not something stored in its own right. */
export function subtreeIds(canvas: CanvasDoc, nodeId: string): string[] {
  const out: string[] = [];
  const stack = canvas.nodes.filter((n) => n.parent === nodeId).map((n) => n.id);
  while (stack.length > 0) {
    const id = stack.pop()!;
    out.push(id);
    for (const n of canvas.nodes) {
      if (n.parent === id) stack.push(n.id);
    }
  }
  return out;
}

/** Every node id reachable from the root without recursing into a folded
 * node's children, in document (depth-first) order — mirrors the TUI's own
 * `tree::flatten` (a folded node simply produces no rows for its subtree).
 * Shared by the fold feature's node/edge filtering and by keyboard nav's
 * j/k movement, so both walk the exact same "what's currently visible"
 * order. */
export function visibleNodeIds(canvas: CanvasDoc, foldedNodeIds: ReadonlySet<string>): string[] {
  const root = findRoot(canvas);
  if (!root) return [];
  const childrenOf = new Map<string, CanvasNode[]>();
  for (const n of canvas.nodes) {
    if (!n.parent) continue;
    const siblings = childrenOf.get(n.parent);
    if (siblings) siblings.push(n);
    else childrenOf.set(n.parent, [n]);
  }
  const out: string[] = [];
  const visit = (node: CanvasNode) => {
    out.push(node.id);
    if (foldedNodeIds.has(node.id)) return;
    for (const child of childrenOf.get(node.id) ?? []) visit(child);
  };
  visit(root);
  return out;
}

export interface DerivedEdge {
  id: string;
  source: string;
  target: string;
  /** false for the implicit nesting edge, true for a `meshfox:edge` extra. */
  extra: boolean;
  /** Structural (`extra: false`) edge: label and routing off the *target*
   * node, with no color/style/arrowheads. Extra (`extra: true`) edge: `ExtraEdgeDto`'s
   * own `label`, alongside every other styling field below. */
  label?: string;
  labelAt?: number;
  color?: string;
  style?: "solid" | "dashed" | "dotted";
  arrowStart?: "none" | "arrow";
  arrowEnd?: "none" | "arrow";
  tags?: string[];
  sourceSide?: "left" | "right" | "top" | "bottom" | null;
  targetSide?: "left" | "right" | "top" | "bottom" | null;
  via?: { x: number; y: number }[];
}

/** All edges implied by the tree (`parent`) plus `extraParents`, for rendering. */
export function deriveEdges(canvas: CanvasDoc): DerivedEdge[] {
  const byId = new Map(canvas.nodes.map((n) => [n.id, n]));
  const edges: DerivedEdge[] = [];
  for (const n of canvas.nodes) {
    if (n.parent) {
      // A group shows containment spatially (its children render inside its
      // box) — drawing a nesting line on top of that would just be clutter.
      // Extra `meshfox:edge` relations are a deliberate author statement
      // regardless of type, so those are never suppressed.
      const isGroupParent = byId.get(n.parent)?.type === "group";
      if (!isGroupParent) {
        edges.push({
          id: `${n.parent}->${n.id}`,
          source: n.parent,
          target: n.id,
          extra: false,
          label: n.edgeLabel,
          labelAt: n.edgeLabelAt,
          sourceSide: n.edgeSourceSide,
          targetSide: n.edgeTargetSide,
          via: n.edgeVia,
        });
      }
    }
    for (const extra of n.extraParents ?? []) {
      edges.push({
        id: `${extra.from}->${n.id}:extra`,
        source: extra.from,
        target: n.id,
        extra: true,
        label: extra.label,
        labelAt: extra.labelAt ?? undefined,
        color: extra.color,
        style: extra.style,
        arrowStart: extra.arrowStart,
        arrowEnd: extra.arrowEnd,
        tags: extra.tags,
        sourceSide: extra.sourceSide,
        targetSide: extra.targetSide,
        via: extra.via,
      });
    }
  }
  return edges;
}

/** The nearest ancestor-or-self of `id` that is in `visible` (what a fold
 * leaves on screen), or null when none is. */
export function visibleAncestor(
  byId: ReadonlyMap<string, { parent?: string | null }>,
  visible: ReadonlySet<string>,
  id: string,
): string | null {
  let cur: string | undefined | null = id;
  while (cur) {
    if (visible.has(cur)) return cur;
    cur = byId.get(cur)?.parent;
  }
  return null;
}

export interface LiftedEdgeGroup {
  /** The shown endpoints the hidden ones were lifted to. */
  source: string;
  target: string;
  /** Ids of the original edges folded into this one, in input order. */
  members: string[];
  /** Folded nodes that hide at least one endpoint — unfold them to see the
   * real edges. */
  hiders: string[];
}

/** Extra edges whose endpoint a fold hides are not dropped: each end moves
 * to its nearest visible ancestor, and edges that land on the same pair
 * merge into one group. An edge whose two ends lift to the same node (both
 * inside one folded subtree, or one end an ancestor of the other) vanishes.
 * `keep` lists edges with both ends visible, untouched. The terminal map
 * does the same with `child_rep` in `tui/spatial.rs`. */
export function liftEdges(
  canvas: CanvasDoc,
  visible: ReadonlySet<string>,
  edges: readonly { id: string; source: string; target: string; extra: boolean }[],
): { keep: string[]; lifted: LiftedEdgeGroup[] } {
  const byId = new Map(canvas.nodes.map((n) => [n.id, n]));
  const keep: string[] = [];
  const groups = new Map<string, LiftedEdgeGroup>();
  for (const e of edges) {
    if (visible.has(e.source) && visible.has(e.target)) {
      keep.push(e.id);
      continue;
    }
    if (!e.extra) continue;
    const s = visibleAncestor(byId, visible, e.source);
    const t = visibleAncestor(byId, visible, e.target);
    if (!s || !t || s === t) continue;
    const key = `${s}\u0000${t}`;
    let g = groups.get(key);
    if (!g) {
      g = { source: s, target: t, members: [], hiders: [] };
      groups.set(key, g);
    }
    g.members.push(e.id);
    for (const [end, shown] of [[e.source, s], [e.target, t]] as const) {
      if (end === shown) continue;
      // `shown` is itself the folded node that hides `end`.
      if (!g.hiders.includes(shown)) g.hiders.push(shown);
    }
  }
  return { keep, lifted: [...groups.values()] };
}
