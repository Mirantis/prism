import type { Workflow, WorkflowStep } from '@/types';

export const STEP_KIND_LABELS: Record<WorkflowStep['kind'], string> = { code: 'Code', agent: 'Agent' };

/** The id of the terminal node every ending step links to; no step can have it. */
export const END_ID = 'end';

export const NODE_WIDTH = 224;
export const NODE_HEIGHT = 56;
export const END_WIDTH = 64;
export const END_HEIGHT = 28;
const ROW_GAP = 36;
const LANE_GAP = 14;
const PADDING = 12;
/** Room above the first row for the start marker. */
const START_HEIGHT = 28;
/** How far from a box's middle a side link leaves it, and how far the other way one enters. */
const PORT_OFFSET = 8;

/**
 * How a link is drawn: `down` to the next row, `forward` around the right side to a
 * later row, `loop` around the left side back to the same or an earlier row.
 */
export type EdgeRoute = 'down' | 'forward' | 'loop';

export interface LaidOutEdge {
  from: string;
  to: string;
  route: EdgeRoute;
  /** A code step's link to the end when it lists next steps: its code may end the run. */
  optional: boolean;
  /** The SVG path data. */
  path: string;
}

export interface LaidOutNode {
  step: WorkflowStep;
  x: number;
  y: number;
}

export interface WorkflowLayout {
  width: number;
  height: number;
  /** The steps top to bottom. */
  nodes: LaidOutNode[];
  end: { x: number; y: number };
  /** The start marker's centre; a link goes from it to the start step. */
  start: { x: number; y: number };
  edges: LaidOutEdge[];
}

/** The steps in breadth-first order from the start step. */
export function bfsOrder(workflow: Workflow): WorkflowStep[] {
  const byId = new Map(workflow.steps.map((step) => [step.id, step]));
  const order: WorkflowStep[] = [];
  const seen = new Set([workflow.start]);
  const queue = [workflow.start];
  for (let id = queue.shift(); id !== undefined; id = queue.shift()) {
    const step = byId.get(id);
    if (!step) continue;
    order.push(step);
    for (const next of step.next) {
      if (seen.has(next)) continue;
      seen.add(next);
      queue.push(next);
    }
  }
  return order;
}

interface Link {
  from: number;
  to: number;
  fromId: string;
  toId: string;
  optional: boolean;
}

/** Gives each side link the innermost lane whose rows it shares with no other link. */
function assignLanes(links: Link[]): Map<Link, number> {
  const span = (link: Link) => [Math.min(link.from, link.to), Math.max(link.from, link.to)] as const;
  const sorted = [...links].sort((a, b) => {
    const [a0, a1] = span(a);
    const [b0, b1] = span(b);
    return a1 - a0 - (b1 - b0) || a0 - b0;
  });
  const lanes: (readonly [number, number])[][] = [];
  const assigned = new Map<Link, number>();
  for (const link of sorted) {
    const [lo, hi] = span(link);
    let lane = lanes.findIndex((taken) => taken.every(([t0, t1]) => hi < t0 || lo > t1));
    if (lane === -1) lane = lanes.push([]) - 1;
    lanes[lane].push([lo, hi]);
    assigned.set(link, lane);
  }
  return assigned;
}

/** Places the steps in one column in breadth-first order, with the end node below, and routes every link. */
export function layoutWorkflow(workflow: Workflow): WorkflowLayout {
  const order = bfsOrder(workflow);
  const row = new Map(order.map((step, i) => [step.id, i]));
  const endRow = order.length;
  row.set(END_ID, endRow);

  const links: Link[] = [];
  for (const [from, step] of order.entries()) {
    const targets = step.next.length === 0 ? [END_ID] : step.next;
    for (const toId of targets) {
      const to = row.get(toId);
      if (to === undefined) continue;
      links.push({ from, to, fromId: step.id, toId, optional: false });
    }
    if (step.kind === 'code' && step.next.length > 0) {
      links.push({ from, to: endRow, fromId: step.id, toId: END_ID, optional: true });
    }
  }
  const routeOf = (link: Link): EdgeRoute =>
    link.to === link.from + 1 ? 'down' : link.to > link.from ? 'forward' : 'loop';
  const leftLanes = assignLanes(links.filter((link) => routeOf(link) === 'loop'));
  const rightLanes = assignLanes(links.filter((link) => routeOf(link) === 'forward'));
  const laneCount = (lanes: Map<Link, number>) => (lanes.size === 0 ? 0 : Math.max(...lanes.values()) + 1);

  const columnLeft = PADDING + laneCount(leftLanes) * LANE_GAP;
  const columnRight = columnLeft + NODE_WIDTH;
  const centerX = columnLeft + NODE_WIDTH / 2;
  const rowTop = (r: number) => PADDING + START_HEIGHT + r * (NODE_HEIGHT + ROW_GAP);
  const nodes = order.map((step, i) => ({ step, x: columnLeft, y: rowTop(i) }));
  const end = { x: centerX - END_WIDTH / 2, y: rowTop(endRow) };

  const edges = links.map((link): LaidOutEdge => {
    const route = routeOf(link);
    const toEnd = link.to === endRow;
    const fromMid = rowTop(link.from) + NODE_HEIGHT / 2;
    const toMid = rowTop(link.to) + (toEnd ? END_HEIGHT : NODE_HEIGHT) / 2;
    let path: string;
    if (route === 'down') {
      path = `M ${centerX} ${rowTop(link.from) + NODE_HEIGHT} V ${rowTop(link.to)}`;
    } else if (route === 'forward') {
      const laneX = columnRight + LANE_GAP * ((rightLanes.get(link) ?? 0) + 1);
      const entryX = toEnd ? end.x + END_WIDTH : columnRight;
      const entryY = toEnd ? toMid : toMid + PORT_OFFSET;
      path = `M ${columnRight} ${fromMid - PORT_OFFSET} H ${laneX} V ${entryY} H ${entryX}`;
    } else {
      const laneX = columnLeft - LANE_GAP * ((leftLanes.get(link) ?? 0) + 1);
      path = `M ${columnLeft} ${fromMid - PORT_OFFSET} H ${laneX} V ${toMid + PORT_OFFSET} H ${columnLeft}`;
    }
    return { from: link.fromId, to: link.toId, route, optional: link.optional, path };
  });

  return {
    width: columnRight + laneCount(rightLanes) * LANE_GAP + PADDING,
    height: rowTop(endRow) + END_HEIGHT + PADDING,
    nodes,
    end,
    start: { x: centerX, y: PADDING + 4 },
    edges,
  };
}
