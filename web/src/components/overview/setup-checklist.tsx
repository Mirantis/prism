import { Link } from '@tanstack/react-router';
import { ArrowRight, Check, TriangleAlert } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { Card } from '@/components/ui/card';
import { EmptyState } from '@/components/shared/empty-state';
import { IconTile } from '@/components/shared/icon-tile';
import { SectionHeader } from '@/components/layout/section-header';
import { cn } from '@/lib/utils';
import type { SetupSteps } from '@/hooks/use-setup-steps';

/** The setup steps, each ticked off once it is done, and the one to do next. */
export function SetupChecklist({ setup }: { setup: SetupSteps }) {
  const { steps, failed, retry } = setup;
  const doneCount = steps.filter((s) => s.done).length;
  const nextKey = steps.find((s) => !s.done)?.key;

  if (failed) {
    return (
      <section className="space-y-3" data-testid="setup-checklist">
        <SectionHeader title="Set up your agent" />
        <Card>
          <EmptyState
            icon={TriangleAlert}
            title="Setup status could not be read"
            action={
              <Button variant="outline" size="sm" onClick={retry}>
                Try again
              </Button>
            }
            className="py-8"
          />
        </Card>
      </section>
    );
  }

  return (
    <section className="space-y-3" data-testid="setup-checklist">
      <SectionHeader
        title={doneCount === steps.length ? 'Your agent is set up' : 'Set up your agent'}
        actions={
          <span className="text-xs text-muted-foreground tabular-nums" data-testid="setup-progress">
            {doneCount} of {steps.length} done
          </span>
        }
      />
      <div
        className="h-1 overflow-hidden rounded-full bg-muted/40"
        role="progressbar"
        aria-label="Setup progress"
        aria-valuemin={0}
        aria-valuemax={steps.length}
        aria-valuenow={doneCount}
      >
        <div
          className="h-full rounded-full bg-primary transition-[width] duration-500"
          style={{ width: `${(doneCount / steps.length) * 100}%` }}
        />
      </div>
      <div className="grid gap-2.5">
        {steps.map((step) => (
          <Link
            key={step.key}
            to={step.to}
            data-testid="setup-step"
            data-step={step.key}
            data-done={step.done ? 'true' : undefined}
            className={cn(
              'group/step flex min-w-0 items-center gap-3 rounded-xl bg-card p-3 ring-1 ring-foreground/10 transition-all hover:bg-card/80 hover:ring-foreground/20',
              step.key === nextKey && 'ring-primary/35',
            )}
          >
            {step.done ? (
              <span
                aria-hidden="true"
                className="flex size-10 shrink-0 items-center justify-center rounded-xl bg-success/12 text-success ring-1 ring-success/20 ring-inset"
              >
                <Check className="size-[18px]" />
              </span>
            ) : (
              <IconTile icon={step.icon} tone={step.tone} size="md" />
            )}
            <div className="min-w-0 flex-1 space-y-0.5">
              <div className={cn('text-sm font-medium', step.done ? 'text-muted-foreground' : 'text-strong')}>
                {step.title}
                {step.done && <span className="sr-only"> (done)</span>}
              </div>
              <div className="truncate text-xs text-muted-foreground">{step.description}</div>
            </div>
            {step.key === nextKey ? (
              <span className="shrink-0 rounded-full bg-primary/12 px-2 py-0.5 text-[11px] font-medium text-primary">
                Next
              </span>
            ) : (
              <ArrowRight className="size-4 shrink-0 text-muted-foreground transition-transform group-hover/step:translate-x-0.5 group-hover/step:text-strong" />
            )}
          </Link>
        ))}
      </div>
    </section>
  );
}
