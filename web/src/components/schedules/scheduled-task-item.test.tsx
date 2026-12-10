// @vitest-environment jsdom
import { describe, it, expect, vi } from 'vitest';
import { fireEvent, render, screen } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import type { CronTask } from '@/types';

vi.mock('@/hooks/use-slack-channels', () => ({ useSlackChannels: () => ({ data: undefined }) }));

import { ScheduledTaskItem } from './scheduled-task-item';

function task(hasWorkflow: boolean): CronTask {
  return {
    id: 'task-1',
    userId: 'user-1',
    agentId: 'agent-1',
    name: 'PR digest',
    schedule: '0 9 * * *',
    recurring: true,
    instruction: 'Summarize the open PRs',
    isActive: true,
    lastRunAt: null,
    nextRunAt: null,
    threadId: null,
    deliverTo: 'all',
    channelIds: [],
    createdAt: '2026-12-01T09:00:00.000Z',
    updatedAt: '2026-12-01T09:00:00.000Z',
    trigger: 'scheduled',
    check: null,
    checkIntervalMinutes: null,
    lastCheckAt: null,
    failedChecks: 0,
    workflow: {
      start: 'instruction',
      steps: [{ id: 'instruction', name: 'Instruction', kind: 'agent', prompt: 'Summarize the open PRs', next: [] }],
    },
    hasWorkflow,
  };
}

function renderItem(hasWorkflow: boolean) {
  const onViewWorkflow = vi.fn();
  render(
    <ul>
      <ScheduledTaskItem
        task={task(hasWorkflow)}
        onViewWorkflow={onViewWorkflow}
        onEdit={vi.fn()}
        onDelete={vi.fn()}
        onToggleActive={vi.fn()}
      />
    </ul>,
  );
  return onViewWorkflow;
}

describe('ScheduledTaskItem', () => {
  it('opens the workflow of a task that stores one', () => {
    const onViewWorkflow = renderItem(true);

    fireEvent.click(screen.getByRole('button', { name: 'View workflow' }));

    expect(onViewWorkflow).toHaveBeenCalledOnce();
  });

  it('offers no workflow for a task that runs its instruction', () => {
    renderItem(false);

    expect(screen.getByRole('button', { name: 'Edit PR digest' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'View workflow' })).not.toBeInTheDocument();
  });
});
