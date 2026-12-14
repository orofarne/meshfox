import type { EdgeSide } from "./edgePorts";

export interface Point { x: number; y: number }
export interface Rect { x: number; y: number; width: number; height: number }
export interface Segment { from: Point; to: Point; allowEndJoin?: boolean }
export type RoutedPath = [path: string, labelX: number, labelY: number, points: Point[]];

const CLEARANCE = 14;
const END_STUB = 24;
const ROUTE_MARGIN = 240;
const BEND_COST = 28;
// Wider bends make branches at a shared source port visible sooner. A 24px
// source stub keeps 12px straight before the bend; short legs clamp the radius.
const CORNER_RADIUS = 16;
const LANE_GAP = 20;

function outside(point: Point, side: EdgeSide, length: number): Point {
  switch (side) {
    case "left": return { x: point.x - length, y: point.y };
    case "right": return { x: point.x + length, y: point.y };
    case "top": return { x: point.x, y: point.y - length };
    case "bottom": return { x: point.x, y: point.y + length };
  }
}

function stubLength(point: Point, side: EdgeSide, own: Rect | undefined, others: Rect[], preferred = END_STUB): number | undefined {
  const ownExit = own ? {
    left: point.x - own.x, right: own.x + own.width - point.x,
    top: point.y - own.y, bottom: own.y + own.height - point.y,
  }[side] + 2 : 0;
  let length = preferred;
  for (const r of others) {
    const transverse = side === "left" || side === "right"
      ? point.y > r.y && point.y < r.y + r.height
      : point.x > r.x && point.x < r.x + r.width;
    if (!transverse) continue;
    const distance = {
      left: point.x - (r.x + r.width), right: r.x - point.x,
      top: point.y - (r.y + r.height), bottom: r.y - point.y,
    }[side];
    if (distance >= 0) length = Math.min(length, distance - 2);
    else if (inside(point, r)) return undefined;
  }
  return length >= ownExit ? length : undefined;
}

function uniqueSorted(values: number[]): number[] {
  return [...new Set(values)].sort((a, b) => a - b);
}

function inside(p: Point, r: Rect): boolean {
  return p.x > r.x && p.x < r.x + r.width && p.y > r.y && p.y < r.y + r.height;
}

function segmentBlocked(a: Point, b: Point, obstacles: Rect[]): boolean {
  return obstacles.some((r) =>
    a.y === b.y
      ? a.y > r.y && a.y < r.y + r.height && Math.max(a.x, b.x) > r.x && Math.min(a.x, b.x) < r.x + r.width
      : a.x > r.x && a.x < r.x + r.width && Math.max(a.y, b.y) > r.y && Math.min(a.y, b.y) < r.y + r.height,
  );
}

function samePoint(a: Point, b: Point): boolean { return a.x === b.x && a.y === b.y; }

/** A route may leave/join its terminal stub at the outer end, but must not
 * cross or retrace the stub elsewhere. Without this a cheap lane detour
 * can loop back across the fixed section that is outside the search grid. */
function crossesStub(a: Point, b: Point, stub: Segment, join: Point): boolean {
  const c = stub.from, d = stub.to;
  if (samePoint(c, d)) return false;
  const horizontal = a.y === b.y, otherHorizontal = c.y === d.y;
  let intersection: Point;
  if (horizontal === otherHorizontal) {
    if (horizontal ? a.y !== c.y : a.x !== c.x) return false;
    const axis = horizontal ? "x" : "y";
    const low = Math.max(Math.min(a[axis], b[axis]), Math.min(c[axis], d[axis]));
    const high = Math.min(Math.max(a[axis], b[axis]), Math.max(c[axis], d[axis]));
    if (high < low) return false;
    if (high > low) return true;
    intersection = horizontal ? { x: low, y: a.y } : { x: a.x, y: low };
  } else {
    intersection = horizontal ? { x: c.x, y: a.y } : { x: a.x, y: c.y };
    if ([ [a, b], [c, d] ].some(([p, q]) => intersection.x < Math.min(p.x, q.x) || intersection.x > Math.max(p.x, q.x) ||
      intersection.y < Math.min(p.y, q.y) || intersection.y > Math.max(p.y, q.y))) return false;
  }
  return !(samePoint(intersection, join) && (samePoint(a, join) || samePoint(b, join)));
}

class MinHeap {
  private readonly items: { state: number; cost: number }[] = [];
  get length() { return this.items.length; }
  push(item: { state: number; cost: number }) {
    const a = this.items;
    let i = a.length;
    a.push(item);
    while (i > 0) {
      const p = (i - 1) >> 1;
      if (a[p].cost <= item.cost) break;
      a[i] = a[p]; i = p;
    }
    a[i] = item;
  }
  pop(): { state: number; cost: number } | undefined {
    const a = this.items;
    if (!a.length) return undefined;
    const first = a[0];
    const last = a.pop()!;
    if (a.length) {
      let i = 0;
      while (2 * i + 1 < a.length) {
        let child = 2 * i + 1;
        if (child + 1 < a.length && a[child + 1].cost < a[child].cost) child++;
        if (a[child].cost >= last.cost) break;
        a[i] = a[child]; i = child;
      }
      a[i] = last;
    }
    return first;
  }
}

function simplify(points: Point[]): Point[] {
  const out: Point[] = [];
  for (const point of points) {
    if (out.length && out.at(-1)!.x === point.x && out.at(-1)!.y === point.y) continue;
    while (out.length >= 2) {
      const a = out.at(-2)!, b = out.at(-1)!;
      if ((a.x === b.x && b.x === point.x) || (a.y === b.y && b.y === point.y)) out.pop();
      else break;
    }
    out.push(point);
  }
  return out;
}

export function draw(points: Point[]): RoutedPath {
  const lengths = points.slice(1).map((p, i) => Math.abs(p.x - points[i].x) + Math.abs(p.y - points[i].y));
  let half = lengths.reduce((a, b) => a + b, 0) / 2;
  let label = points[0];
  for (let i = 0; i < lengths.length; i++) {
    if (half <= lengths[i]) {
      const t = lengths[i] ? half / lengths[i] : 0;
      label = { x: points[i].x + (points[i + 1].x - points[i].x) * t,
        y: points[i].y + (points[i + 1].y - points[i].y) * t };
      break;
    }
    half -= lengths[i];
  }
  let path = `M${points[0].x},${points[0].y}`;
  for (let i = 1; i < points.length - 1; i++) {
    const before = points[i - 1], current = points[i], after = points[i + 1];
    const incoming = Math.hypot(current.x - before.x, current.y - before.y);
    const outgoing = Math.hypot(after.x - current.x, after.y - current.y);
    const radius = Math.min(CORNER_RADIUS, incoming / 2, outgoing / 2);
    if (radius === 0) { path += ` L${current.x},${current.y}`; continue; }
    const inPoint = { x: current.x - (current.x - before.x) / incoming * radius,
      y: current.y - (current.y - before.y) / incoming * radius };
    const outPoint = { x: current.x + (after.x - current.x) / outgoing * radius,
      y: current.y + (after.y - current.y) / outgoing * radius };
    path += ` L${inPoint.x},${inPoint.y} Q${current.x},${current.y} ${outPoint.x},${outPoint.y}`;
  }
  path += ` L${points.at(-1)!.x},${points.at(-1)!.y}`;
  return [path, label.x, label.y, points];
}

function sharedLaneCost(a: Point, b: Point, occupied: Segment[], separate = false, joins: Point[] = [], compressed = false): number {
  let cost = 0;
  for (const segment of occupied) {
    // An incoming tip and outgoing tree branches on the same card side
    // deliberately converge within the small terminal area. Do not force
    // an artificial knot merely to keep 20px between those local joins.
    const join = joins.at(-1);
    if (segment.allowEndJoin && join && [a, b].every(p =>
      Math.hypot(p.x - join.x, p.y - join.y) <= 2 * LANE_GAP)) continue;
    const c = segment.from, d = segment.to;
    const horizontal = a.y === b.y;
    const otherHorizontal = c.y === d.y;
    if (horizontal === otherHorizontal) {
      const distance = horizontal ? Math.abs(a.y - c.y) : Math.abs(a.x - c.x);
      if (distance >= LANE_GAP - 1e-6) continue;
      const overlap = horizontal
        ? Math.max(0, Math.min(Math.max(a.x, b.x), Math.max(c.x, d.x)) - Math.max(Math.min(a.x, b.x), Math.min(c.x, d.x)))
        : Math.max(0, Math.min(Math.max(a.y, b.y), Math.max(c.y, d.y)) - Math.max(Math.min(a.y, b.y), Math.min(c.y, d.y)));
      if (overlap) {
        if (separate) return Infinity;
        cost += (1 - distance / LANE_GAP) * (compressed ? overlap * 0.05 : overlap * 100 + 1000);
      }
    } else {
      const h1 = horizontal ? a : c, h2 = horizontal ? b : d;
      const v1 = horizontal ? c : a, v2 = horizontal ? d : b;
      const intersection = { x: v1.x, y: h1.y };
      const crosses = v1.x >= Math.min(h1.x, h2.x) && v1.x <= Math.max(h1.x, h2.x) &&
        h1.y >= Math.min(v1.y, v2.y) && h1.y <= Math.max(v1.y, v2.y);
      // A crossing beside another arrow's bend reads like a shared fork.
      // Shared terminal joins remain valid for outgoing links at one port.
      if (separate && crosses && !joins.some(join => samePoint(join, intersection)) &&
        Math.min(Math.hypot(intersection.x - c.x, intersection.y - c.y),
          Math.hypot(intersection.x - d.x, intersection.y - d.y)) < LANE_GAP) return Infinity;
      if (v1.x > Math.min(h1.x, h2.x) && v1.x < Math.max(h1.x, h2.x) &&
          h1.y > Math.min(v1.y, v2.y) && h1.y < Math.max(v1.y, v2.y)) cost += 30;
    }
  }
  return cost;
}

/** Finds an orthogonal route through the free corridors around node boxes.
 * The start/end stubs keep arrowheads perpendicular to their chosen sides;
 * rounded corners retain the authored-link look of extra edges. */
export function routeAroundNodes(
  start: Point, startSide: EdgeSide, end: Point, endSide: EdgeSide,
  boxes: Rect[], sourceBox?: Rect, targetBox?: Rect, occupied: Segment[] = [],
  noStartStub = false, noEndStub = false,
  labelClearance = CLEARANCE,
): RoutedPath | undefined {
  // Adjacent rows have a 25 px gap, narrower than two default clearance
  // envelopes. Keep an exit corridor even when the next card is an
  // intermediate obstacle rather than the link's target.
  let clearance = CLEARANCE;
  const facingGap = startSide === "right" && endSide === "left" ? end.x - start.x
    : startSide === "left" && endSide === "right" ? start.x - end.x
    : startSide === "bottom" && endSide === "top" ? end.y - start.y
    : startSide === "top" && endSide === "bottom" ? start.y - end.y : 0;
  if (facingGap > 0 && sourceBox && targetBox && !noStartStub && !noEndStub) {
    clearance = Math.min(clearance, Math.max(0, facingGap / 2 - 2));
  }
  for (const [point, side, own, skip] of [
    [start, startSide, sourceBox, noStartStub],
    [end, endSide, targetBox, noEndStub],
  ] as const) {
    if (!own || skip) continue;
    for (const other of [...boxes, sourceBox, targetBox]) {
      if (!other || other === own) continue;
      const transverse = side === "left" || side === "right"
        ? point.y >= other.y && point.y <= other.y + other.height
        : point.x >= other.x && point.x <= other.x + other.width;
      if (!transverse) continue;
      const gap = side === "bottom" ? other.y - own.y - own.height
        : side === "top" ? own.y - other.y - other.height
        : side === "right" ? other.x - own.x - own.width
        : own.x - other.x - other.width;
      if (gap > 0) clearance = Math.min(clearance, Math.max(0, gap / 2 - 2));
    }
  }
  const bounds = {
    left: Math.min(start.x, end.x) - ROUTE_MARGIN, right: Math.max(start.x, end.x) + ROUTE_MARGIN,
    top: Math.min(start.y, end.y) - ROUTE_MARGIN, bottom: Math.max(start.y, end.y) + ROUTE_MARGIN,
  };
  const horizontalClearance = labelClearance > CLEARANCE ? Math.max(clearance, labelClearance) : clearance;
  const allBoxes = [...boxes, sourceBox, targetBox].filter((r): r is Rect => !!r);
  const expand = (r: Rect): Rect => {
    let vertical = clearance;
    // Preserve passages between intermediate rows too, not only beside
    // the two terminals. Padded boxes must not close a real open corridor.
    for (const other of allBoxes) {
      if (other === r || Math.min(r.x + r.width, other.x + other.width) <= Math.max(r.x, other.x)) continue;
      const gap = Math.max(other.y - r.y - r.height, r.y - other.y - other.height);
      if (gap > 0) vertical = Math.min(vertical, Math.max(0, gap / 2 - 2));
    }
    return { x: r.x - horizontalClearance, y: r.y - vertical,
      width: r.width + 2 * horizontalClearance, height: r.height + 2 * vertical };
  };
  const obstacles = boxes
    .filter((r) => r.x < bounds.right && r.x + r.width > bounds.left && r.y < bounds.bottom && r.y + r.height > bounds.top)
    .map(expand);
  const sourceObstacle = sourceBox && expand(sourceBox);
  const targetObstacle = targetBox && expand(targetBox);
  if (sourceObstacle) obstacles.push(sourceObstacle);
  if (targetObstacle) obstacles.push(targetObstacle);
  const preferredStub = (side: EdgeSide) => side === "left" || side === "right"
    ? Math.max(startSide === "right" && endSide === "right" ? 36 : END_STUB, horizontalClearance + 10)
    : Math.max(END_STUB, clearance + 10);
  // Facing ports share the available corridor even when their transverse
  // coordinates differ. Overlapping full-length stubs otherwise force a
  // backwards jog, or a trip around a card once another lane occupies it.
  const preferred = (side: EdgeSide) => facingGap > 0 && !noStartStub && !noEndStub
    ? Math.min(preferredStub(side), facingGap / 2) : preferredStub(side);
  const startLength = noStartStub ? 0 : stubLength(start, startSide, sourceObstacle, obstacles.filter((r) => r !== sourceObstacle), preferred(startSide));
  const endLength = noEndStub ? 0 : stubLength(end, endSide, targetObstacle, obstacles.filter((r) => r !== targetObstacle), preferred(endSide));
  if (startLength === undefined || endLength === undefined) return undefined;
  const from = outside(start, startSide, startLength);
  const to = outside(end, endSide, endLength);
  const stubs = [
    { segment: { from: start, to: from }, join: from },
    { segment: { from: to, to: end }, join: to },
  ];
  if (obstacles.some((r) => inside(from, r) || inside(to, r)) ||
      segmentBlocked(start, from, obstacles.filter((r) => r !== sourceObstacle)) ||
      segmentBlocked(to, end, obstacles.filter((r) => r !== targetObstacle))) return undefined;

  // Facing ports in a narrow gap can have overlapping stubs. They form one
  // straight connector, not two forbidden segments that need a detour.
  const facing = start.y === end.y && (
    (startSide === "right" && endSide === "left" && start.x < end.x && from.x >= to.x) ||
    (startSide === "left" && endSide === "right" && start.x > end.x && from.x <= to.x)) ||
    start.x === end.x && (
    (startSide === "bottom" && endSide === "top" && start.y < end.y && from.y >= to.y) ||
    (startSide === "top" && endSide === "bottom" && start.y > end.y && from.y <= to.y));
  if (facing && !segmentBlocked(start, end, obstacles.filter(r => r !== sourceObstacle && r !== targetObstacle))) {
    return draw([start, end]);
  }
  // Close perpendicular ports can have intersecting fixed stubs as well.
  // Join at their intersection instead of completing a rectangle around it.
  if (startLength > 0 && endLength > 0 && (start.y === from.y) !== (to.y === end.y)) {
    const joint = start.y === from.y ? { x: end.x, y: start.y } : { x: start.x, y: end.y };
    const on = (a: Point, b: Point) => joint.x >= Math.min(a.x, b.x) && joint.x <= Math.max(a.x, b.x) &&
      joint.y >= Math.min(a.y, b.y) && joint.y <= Math.max(a.y, b.y);
    if (on(start, from) && on(to, end)) return draw(simplify([start, joint, end]));
  }

  const nearby = occupied.filter(({ from: a, to: b }) =>
    Math.max(a.x, b.x) >= bounds.left && Math.min(a.x, b.x) <= bounds.right &&
    Math.max(a.y, b.y) >= bounds.top && Math.min(a.y, b.y) <= bounds.bottom);
  const xs = uniqueSorted([from.x, to.x, bounds.left, bounds.right,
    ...obstacles.flatMap((r) => [r.x, r.x + r.width]),
    ...nearby.flatMap((s) => [s.from.x - LANE_GAP, s.from.x + LANE_GAP, s.to.x - LANE_GAP, s.to.x + LANE_GAP])]);
  const ys = uniqueSorted([from.y, to.y, bounds.top, bounds.bottom,
    ...obstacles.flatMap((r) => [r.y, r.y + r.height]),
    ...nearby.flatMap((s) => [s.from.y - LANE_GAP, s.from.y + LANE_GAP, s.to.y - LANE_GAP, s.to.y + LANE_GAP])]);
  const nx = xs.length, ny = ys.length;
  const point = (index: number): Point => ({ x: xs[index % nx], y: ys[Math.floor(index / nx)] });
  const free = new Uint8Array(nx * ny);
  for (let i = 0; i < free.length; i++) free[i] = obstacles.some((r) => inside(point(i), r)) ? 0 : 1;
  const startIndex = ys.indexOf(from.y) * nx + xs.indexOf(from.x);
  const endIndex = ys.indexOf(to.y) * nx + xs.indexOf(to.x);
  const costs = new Float64Array(nx * ny * 3).fill(Infinity);
  const previous = new Int32Array(costs.length).fill(-1);
  const initial = startIndex * 3;
  let found = -1;
  let strictPoints: Point[] | undefined;
  const pathPoints = (last: number): Point[] => {
    const reversed: Point[] = [];
    for (let state = last; state >= 0; state = previous[state]) reversed.push(point(Math.floor(state / 3)));
    return simplify([start, ...reversed.reverse(), end]);
  };
  const length = (points: Point[]) => points.slice(1).reduce((sum, p, i) =>
    sum + Math.abs(p.x - points[i].x) + Math.abs(p.y - points[i].y), 0);
  // A soft penalty still allowed paths a pixel apart beside an obstacle.
  // Search with real lane clearance first; relax only when the corridor
  // cannot accommodate it. Terminal stubs stay protected in both passes.
  for (const separate of [true, false]) {
    found = -1;
    costs.fill(Infinity);
    previous.fill(-1);
    const heap = new MinHeap();
    costs[initial] = 0;
    heap.push({ state: initial, cost: 0 });
    while (heap.length) {
      const current = heap.pop()!;
      if (current.cost !== costs[current.state]) continue;
      const index = Math.floor(current.state / 3), direction = current.state % 3;
      if (index === endIndex) { found = current.state; break; }
      const x = index % nx, y = Math.floor(index / nx);
      for (const [next, nextDirection] of [
        [x > 0 ? index - 1 : -1, 1], [x + 1 < nx ? index + 1 : -1, 1],
        [y > 0 ? index - nx : -1, 2], [y + 1 < ny ? index + nx : -1, 2],
      ]) {
        if (next < 0 || !free[next] || segmentBlocked(point(index), point(next), obstacles) ||
          stubs.some(({ segment, join }) => crossesStub(point(index), point(next), segment, join))) continue;
        const a = point(index), b = point(next);
        const nextCost = current.cost + Math.abs(a.x - b.x) + Math.abs(a.y - b.y) +
          (direction && direction !== nextDirection ? BEND_COST : 0) + sharedLaneCost(a, b, nearby, separate, [from, to], !!strictPoints);
        const state = next * 3 + nextDirection;
        if (nextCost >= costs[state]) continue;
        costs[state] = nextCost;
        previous[state] = current.state;
        heap.push({ state, cost: nextCost });
      }
    }
    if (found >= 0) {
      const points = pathPoints(found);
      // In a tight facing corridor, strict lanes can only be reached by
      // wrapping around the terminal cards. Prefer a compressed corridor
      // over that detour, while keeping full lane separation elsewhere.
      if (separate && facingGap > 0 && facingGap < 2 * END_STUB &&
          length(points) > Math.abs(end.x - start.x) + Math.abs(end.y - start.y) + 2 * BEND_COST) {
        strictPoints = points;
        continue;
      }
      return draw(strictPoints && length(strictPoints) < length(points) ? strictPoints : points);
    }
  }
  return strictPoints ? draw(strictPoints) : undefined;
}
