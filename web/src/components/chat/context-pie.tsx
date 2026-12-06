import { cn } from '@/lib/utils';
import { type ContextSlice, type SliceKind, arcPath, slicePath, sliceTurns } from '@/lib/context-breakdown';

/**
 * Each category's colour by its place in the list, as a fill, a stroke and a legend
 * swatch: a categorical palette whose neighbours stay apart for colour-blind readers,
 * in its steps for the dark and the light surface. The terminal UI draws the same
 * colours.
 */
const CATEGORY_COLORS = {
  fill: [
    'fill-[#338ced] light:fill-[#257de0]',
    'fill-[#e76624] light:fill-[#f47230]',
    'fill-[#00a888] light:fill-[#00b894]',
    'fill-[#d28e05] light:fill-[#f2a600]',
    'fill-[#e24d8b] light:fill-[#ee7fac]',
    'fill-[#0aac23] light:fill-[#008a17]',
    'fill-[#9887ef] light:fill-[#6a4ce2]',
  ],
  stroke: [
    'stroke-[#338ced] light:stroke-[#257de0]',
    'stroke-[#e76624] light:stroke-[#f47230]',
    'stroke-[#00a888] light:stroke-[#00b894]',
    'stroke-[#d28e05] light:stroke-[#f2a600]',
    'stroke-[#e24d8b] light:stroke-[#ee7fac]',
    'stroke-[#0aac23] light:stroke-[#008a17]',
    'stroke-[#9887ef] light:stroke-[#6a4ce2]',
  ],
  swatch: [
    'bg-[#338ced] light:bg-[#257de0]',
    'bg-[#e76624] light:bg-[#f47230]',
    'bg-[#00a888] light:bg-[#00b894]',
    'bg-[#d28e05] light:bg-[#f2a600]',
    'bg-[#e24d8b] light:bg-[#ee7fac]',
    'bg-[#0aac23] light:bg-[#008a17]',
    'bg-[#9887ef] light:bg-[#6a4ce2]',
  ],
};

const FREE_COLORS = { fill: 'fill-muted', stroke: 'stroke-muted', swatch: 'bg-muted' };

/** The colour of a slice as a fill or a stroke in the chart, or as its swatch in the legend. */
export function sliceColor(kind: SliceKind, role: keyof typeof FREE_COLORS): string {
  if (kind === 'free') return FREE_COLORS[role];
  const colors = CATEGORY_COLORS[role];
  return colors[kind % colors.length];
}

const SIZE = 120;
const DISC = 44;
const RING = 54;
const RING_WIDTH = 10;

/**
 * What is in use as a pie by category, clockwise from twelve o'clock in legend
 * order. When the window is known, a ring around it shows how full the window is.
 */
export default function ContextPie({ slices, ringed }: { slices: ContextSlice[]; ringed: boolean }) {
  const categories = slices.filter((slice) => typeof slice.kind === 'number');
  const disc = ringed ? DISC : SIZE / 2;
  const discTurns = sliceTurns(categories);
  const ringTurns = sliceTurns(slices);
  return (
    <svg data-testid="context-pie" aria-hidden viewBox={`0 0 ${SIZE} ${SIZE}`} className="size-32 shrink-0">
      <g transform={`translate(${SIZE / 2 - disc} ${SIZE / 2 - disc})`}>
        {categories.map((slice, index) =>
          discTurns[index].end > discTurns[index].start ? (
            <path
              key={slice.label}
              d={slicePath(discTurns[index].start, discTurns[index].end, disc)}
              className={cn(sliceColor(slice.kind, 'fill'), 'stroke-background')}
              strokeWidth={2}
            />
          ) : null,
        )}
      </g>
      {ringed &&
        slices.map((slice, index) =>
          ringTurns[index].end > ringTurns[index].start ? (
            <path
              key={slice.label}
              d={arcPath(ringTurns[index].start, ringTurns[index].end, RING, SIZE / 2)}
              className={sliceColor(slice.kind, 'stroke')}
              fill="none"
              strokeWidth={RING_WIDTH}
            />
          ) : null,
        )}
    </svg>
  );
}
