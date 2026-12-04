import { useId, useMemo } from 'react';
import { Bot, Braces } from 'lucide-react';
import {
  END_HEIGHT,
  END_WIDTH,
  NODE_HEIGHT,
  NODE_WIDTH,
  STEP_KIND_LABELS,
  layoutWorkflow,
} from '@/lib/workflow-layout';
import { cn } from '@/lib/utils';
import type { Workflow } from '@/types';

/** A workflow drawn top to bottom: one button per step, an arrow per link, and the end below. */
export function WorkflowGraph({
  workflow,
  selectedId,
  onSelect,
}: {
  workflow: Workflow;
  selectedId: string;
  onSelect: (id: string) => void;
}) {
  const layout = useMemo(() => layoutWorkflow(workflow), [workflow]);
  // A marker is referenced by id, and React's ids contain characters a `url(#…)` reference does not take.
  const arrowId = `workflow-arrow-${useId().replace(/[^\w-]/g, '')}`;
  const startStep = layout.nodes[0];

  return (
    <div className="max-w-full overflow-x-auto">
      <div className="relative" style={{ width: layout.width, height: layout.height }}>
        <svg
          aria-hidden="true"
          className="absolute inset-0 text-muted-foreground"
          width={layout.width}
          height={layout.height}
        >
          <defs>
            <marker
              id={arrowId}
              viewBox="0 0 8 8"
              refX="7"
              refY="4"
              markerWidth="7"
              markerHeight="7"
              orient="auto-start-reverse"
            >
              <path d="M 0 0 L 8 4 L 0 8 z" fill="currentColor" />
            </marker>
          </defs>
          <circle cx={layout.start.x} cy={layout.start.y} r="4" fill="currentColor" />
          {startStep && (
            <path
              d={`M ${layout.start.x} ${layout.start.y + 4} V ${startStep.y}`}
              stroke="currentColor"
              strokeWidth="1.5"
              markerEnd={`url(#${arrowId})`}
            />
          )}
          {layout.edges.map((edge) => (
            <path
              key={`${edge.from}->${edge.to}`}
              d={edge.path}
              fill="none"
              stroke="currentColor"
              strokeWidth="1.5"
              strokeLinejoin="round"
              strokeDasharray={edge.optional ? '4 3' : undefined}
              markerEnd={`url(#${arrowId})`}
            />
          ))}
        </svg>
        <div role="list" aria-label="Steps">
          {layout.nodes.map(({ step, x, y }) => {
            const Icon = step.kind === 'code' ? Braces : Bot;
            const selected = step.id === selectedId;
            return (
              <div key={step.id} role="listitem" className="absolute" style={{ left: x, top: y }}>
                <button
                  type="button"
                  aria-label={`${step.name} (${STEP_KIND_LABELS[step.kind]} step)`}
                  aria-pressed={selected}
                  onClick={() => onSelect(step.id)}
                  style={{ width: NODE_WIDTH, height: NODE_HEIGHT }}
                  className={cn(
                    'flex flex-col justify-center gap-1 rounded-xl border bg-card px-3 text-left transition-colors outline-none',
                    'focus-visible:ring-[3px] focus-visible:ring-ring/50',
                    selected ? 'border-primary bg-primary/15' : 'border-control-border hover:bg-accent/60',
                  )}
                >
                  <span className="flex items-center gap-2">
                    <span className="min-w-0 flex-1 truncate text-sm font-medium text-strong">{step.name}</span>
                    {step.id === workflow.start && (
                      <span className="shrink-0 rounded-full bg-muted px-1.5 text-[10px] font-medium text-muted-foreground uppercase">
                        Start
                      </span>
                    )}
                  </span>
                  <span className="flex items-center gap-1.5 text-xs text-muted-foreground">
                    <Icon aria-hidden="true" className="size-3.5" />
                    {STEP_KIND_LABELS[step.kind]}
                  </span>
                </button>
              </div>
            );
          })}
        </div>
        <div
          className="absolute grid place-items-center rounded-full border border-control-border bg-muted text-xs font-medium text-foreground"
          style={{ left: layout.end.x, top: layout.end.y, width: END_WIDTH, height: END_HEIGHT }}
        >
          End
        </div>
      </div>
    </div>
  );
}
