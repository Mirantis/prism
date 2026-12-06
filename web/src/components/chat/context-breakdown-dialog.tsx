import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { formatTokens } from '@/lib/format';
import { modelDisplayName } from '@/lib/model-id';
import { contextSlices, countOf, formatShare } from '@/lib/context-breakdown';
import { cn } from '@/lib/utils';
import type { ContextBreakdown } from '@/types';
import ContextPie, { sliceColor } from './context-pie';

/** What fills the thread's context, as `/context` shows it. */
export default function ContextBreakdownDialog({
  breakdown,
  onClose,
}: {
  breakdown: ContextBreakdown | null;
  onClose: () => void;
}) {
  return (
    <Dialog open={breakdown !== null} onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="sm:max-w-xl">{breakdown && <Breakdown breakdown={breakdown} />}</DialogContent>
    </Dialog>
  );
}

function Breakdown({ breakdown }: { breakdown: ContextBreakdown }) {
  const { windowTokens, usedTokens, compactionThresholdPercent } = breakdown;
  const slices = contextSlices(breakdown);
  const total = windowTokens
    ? `${formatTokens(usedTokens)}/${formatTokens(windowTokens)} tokens (${formatShare(usedTokens, windowTokens)})`
    : `${formatTokens(usedTokens)} tokens`;

  return (
    <>
      <DialogHeader className="pr-6">
        <DialogTitle>Context usage</DialogTitle>
        <DialogDescription>
          <span title={breakdown.modelId}>{modelDisplayName(breakdown.modelId)}</span> · {total}
          {!breakdown.measured && ', estimated'}
        </DialogDescription>
      </DialogHeader>
      <div className="flex flex-col items-center gap-5 sm:flex-row sm:items-start">
        <ContextPie slices={slices} ringed={windowTokens !== null} />
        <div className="flex min-w-0 flex-1 flex-col gap-1.5">
          <p className="text-xs font-medium text-muted-foreground">Estimated tokens by category</p>
          <ul className="flex flex-col gap-1">
            {slices.map((slice) => (
              <li key={slice.label} className="flex items-center gap-2 tabular-nums">
                <span aria-hidden className={cn('size-2.5 shrink-0 rounded-[2px]', sliceColor(slice.kind, 'swatch'))} />
                <span>
                  {slice.label}: {formatTokens(slice.tokens)}
                  {windowTokens !== null && ` (${formatShare(slice.tokens, windowTokens)})`}
                </span>
              </li>
            ))}
          </ul>
        </div>
      </div>
      <div className="flex flex-col gap-1 text-xs text-muted-foreground">
        <p>
          {compactionThresholdPercent === null
            ? 'Auto-compaction is off'
            : `Auto-compaction at ${compactionThresholdPercent}% of the window`}
        </p>
        <p>
          {countOf(breakdown.mcpTools, 'MCP tool')} ({breakdown.deferredTools} loaded on demand) · {countOf(breakdown.skills, 'skill')}
        </p>
      </div>
    </>
  );
}
