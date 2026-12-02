import { Clock, Pause, Pencil, Play, Trash2, Zap } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { IconTile } from '@/components/shared/icon-tile';
import { EventCheckSource } from '@/components/schedules/event-check-source';
import { describeSchedule } from '@/lib/cron-presets';
import { DELIVER_LABELS, slackChannelNames } from '@/lib/delivery-labels';
import { useSlackChannels } from '@/hooks/use-slack-channels';
import { formatRelativeTime } from '@/lib/format';
import { cn } from '@/lib/utils';
import type { CronTask } from '@/types';

/** One scheduled task: what it does, when or on what it runs, and whether it is running at all. */
export function ScheduledTaskItem({
  task,
  onEdit,
  onDelete,
  onToggleActive,
  isToggling = false,
}: {
  task: CronTask;
  onEdit: () => void;
  onDelete: () => void;
  onToggleActive: () => void;
  isToggling?: boolean;
}) {
  const isEvent = task.trigger === 'event';
  const described = isEvent ? null : describeSchedule(task.schedule);
  const { data: slackChannels } = useSlackChannels();
  // Every connected channel is the usual target, so the row names only another one.
  const delivery =
    task.threadId || task.deliverTo === 'all'
      ? null
      : [DELIVER_LABELS[task.deliverTo], slackChannelNames(task.channelIds, slackChannels?.channels ?? [])]
          .filter(Boolean)
          .join(': ');
  return (
    <li
      data-testid="scheduled-task"
      className="group/task flex gap-4 px-4 py-4 transition-colors hover:bg-accent/40 sm:px-5"
    >
      <IconTile
        icon={isEvent ? Zap : Clock}
        tone={task.isActive ? 'warning' : 'neutral'}
        size="md"
        className="mt-0.5"
      />
      <div className="min-w-0 flex-1 space-y-1.5">
        <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1">
          <h3 className="text-sm font-medium text-strong">{task.name}</h3>
          <span className="inline-flex items-center gap-1.5 text-xs text-muted-foreground">
            <span
              aria-hidden="true"
              className={cn('size-1.5 rounded-full', task.isActive ? 'bg-success' : 'bg-muted-foreground')}
            />
            {task.isActive ? 'Active' : 'Paused'}
          </span>
          {isEvent && <span className="text-xs text-muted-foreground">Runs on new items</span>}
        </div>
        {task.instruction && (
          <p className="line-clamp-2 text-sm text-muted-foreground text-pretty">{task.instruction}</p>
        )}
        {isEvent && task.check && <EventCheckSource check={task.check} />}
        <div className="flex flex-wrap items-center gap-x-3 gap-y-1 pt-0.5 text-xs text-muted-foreground">
          {isEvent ? (
            <>
              <span
                className="text-foreground"
                title={
                  task.checkIntervalMinutes
                    ? undefined
                    : 'Every 5 minutes after a new item, then less often while nothing is new, up to once an hour'
                }
              >
                {task.checkIntervalMinutes
                  ? `Checks every ${task.checkIntervalMinutes} min`
                  : 'Checks every 5–60 min'}
              </span>
              {task.isActive && task.nextRunAt && (
                <span title={new Date(task.nextRunAt).toLocaleString()}>
                  Next check {formatRelativeTime(task.nextRunAt)}
                </span>
              )}
              {task.failedChecks > 0 && (
                <span data-testid="scheduled-task-failed-checks" className="text-warning">
                  {task.failedChecks} failed {task.failedChecks === 1 ? 'check' : 'checks'}
                </span>
              )}
            </>
          ) : (
            <>
              {described && <span className="text-foreground">{described}</span>}
              <code className="rounded-md bg-muted/40 px-1.5 py-0.5 font-mono text-[11px] text-foreground">
                {task.schedule}
              </code>
              {task.isActive && task.nextRunAt && (
                <span title={new Date(task.nextRunAt).toLocaleString()}>
                  Next run {formatRelativeTime(task.nextRunAt)}
                </span>
              )}
            </>
          )}
          <span title={task.lastRunAt ? new Date(task.lastRunAt).toLocaleString() : undefined}>
            {task.lastRunAt ? `Last run ${formatRelativeTime(task.lastRunAt)}` : 'Not run yet'}
          </span>
          {delivery && (
            <span data-testid="scheduled-task-delivery">
              {task.deliverTo === 'none' ? 'Delivers nowhere' : `Delivers to ${delivery}`}
            </span>
          )}
        </div>
      </div>
      <div className="flex shrink-0 items-start gap-1">
        <Button
          variant="ghost"
          size="icon-sm"
          title={task.isActive ? 'Pause' : 'Resume'}
          aria-label={`${task.isActive ? 'Pause' : 'Resume'} ${task.name}`}
          className="text-muted-foreground"
          disabled={isToggling}
          onClick={onToggleActive}
        >
          {task.isActive ? <Pause className="size-4" /> : <Play className="size-4" />}
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          title="Edit"
          aria-label={`Edit ${task.name}`}
          className="text-muted-foreground"
          onClick={onEdit}
        >
          <Pencil className="size-4" />
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          aria-label={`Delete ${task.name}`}
          className="text-muted-foreground hover:text-destructive"
          onClick={onDelete}
        >
          <Trash2 className="size-4" />
        </Button>
      </div>
    </li>
  );
}
