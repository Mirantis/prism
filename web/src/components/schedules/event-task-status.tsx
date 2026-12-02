import { EventCheckSource } from '@/components/schedules/event-check-source';
import { formatRelativeTime } from '@/lib/format';
import type { CronTask } from '@/types';

/** What an event-triggered task checks, how often, and when it last ran, read-only in its edit form. */
export function EventTaskStatus({ task }: { task: CronTask }) {
  return (
    <div data-testid="event-task-status" className="space-y-2 rounded-lg border border-border px-3 py-2.5">
      <p className="text-sm font-medium text-strong">Event-triggered task</p>
      {task.check && <EventCheckSource check={task.check} />}
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-muted-foreground">
        <span className="text-foreground">
          {task.checkIntervalMinutes ? `Checks every ${task.checkIntervalMinutes} min` : 'Checks every 5–60 min'}
        </span>
        {task.isActive && task.nextRunAt && (
          <span title={new Date(task.nextRunAt).toLocaleString()}>
            Next check {formatRelativeTime(task.nextRunAt)}
          </span>
        )}
        <span title={task.lastRunAt ? new Date(task.lastRunAt).toLocaleString() : undefined}>
          {task.lastRunAt ? `Last run ${formatRelativeTime(task.lastRunAt)}` : 'Not run yet'}
        </span>
        {task.failedChecks > 0 && (
          <span className="text-warning">
            {task.failedChecks} failed {task.failedChecks === 1 ? 'check' : 'checks'}
          </span>
        )}
      </div>
    </div>
  );
}
