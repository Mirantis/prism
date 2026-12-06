import type { ContextBreakdown } from '@/types';

/** A slice of the pie: a category by its index in `categories`, or free space. */
export type SliceKind = number | 'free';

export interface ContextSlice {
  kind: SliceKind;
  label: string;
  tokens: number;
}

/** The categories in order, then free space when the runtime gives it. */
export function contextSlices(breakdown: ContextBreakdown): ContextSlice[] {
  const slices: ContextSlice[] = breakdown.categories.map((category, index) => ({
    kind: index,
    label: category.label,
    tokens: category.tokens,
  }));
  if (breakdown.freeTokens !== null) slices.push({ kind: 'free', label: 'Free space', tokens: breakdown.freeTokens });
  return slices;
}

/** The point `turn` of the way round a circle of radius `r` centred on (c, c), clockwise from twelve o'clock. */
function pointAt(turn: number, r: number, c: number): string {
  const round = (n: number) => Math.round(n * 1000) / 1000;
  const angle = turn * 2 * Math.PI;
  return `${round(c + r * Math.sin(angle))} ${round(c - r * Math.cos(angle))}`;
}

/**
 * The SVG path of the arc of radius `r` around (c, c) from `start` to `end` of a
 * turn, clockwise from twelve o'clock.
 */
export function arcPath(start: number, end: number, r: number, c: number): string {
  // An arc cannot end where it starts, so a whole circle is two halves.
  if (end - start >= 1) {
    return `M ${pointAt(0, r, c)} A ${r} ${r} 0 1 1 ${pointAt(0.5, r, c)} A ${r} ${r} 0 1 1 ${pointAt(0, r, c)}`;
  }
  const large = end - start > 0.5 ? 1 : 0;
  return `M ${pointAt(start, r, c)} A ${r} ${r} 0 ${large} 1 ${pointAt(end, r, c)}`;
}

/**
 * The SVG path of the part of a circle of radius `r`, centred on (r, r), from
 * `start` to `end` of a turn, clockwise from twelve o'clock.
 */
export function slicePath(start: number, end: number, r: number): string {
  const arc = arcPath(start, end, r, r);
  return end - start >= 1 ? `${arc} Z` : `M ${r} ${r} L ${arc.slice(2)} Z`;
}

/** Each slice's start and end, as shares of a turn. A slice of no tokens takes no room. */
export function sliceTurns(slices: ContextSlice[]): { start: number; end: number }[] {
  const total = slices.reduce((sum, slice) => sum + Math.max(0, slice.tokens), 0);
  let at = 0;
  return slices.map((slice) => {
    const start = at;
    at += total > 0 ? Math.max(0, slice.tokens) / total : 0;
    return { start, end: at };
  });
}

/** A share of the window: "<0.1%" for a sliver, "0.7%" under one percent, "4%" from there. */
export function formatShare(tokens: number, windowTokens: number): string {
  const percent = (tokens / windowTokens) * 100;
  if (percent > 0 && percent < 0.05) return '<0.1%';
  return percent > 0 && percent < 1 ? `${percent.toFixed(1)}%` : `${Math.round(percent)}%`;
}

/** "1 skill", "61 skills". */
export function countOf(n: number, noun: string): string {
  return `${n} ${noun}${n === 1 ? '' : 's'}`;
}
