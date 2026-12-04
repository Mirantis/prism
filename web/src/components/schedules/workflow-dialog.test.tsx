// @vitest-environment jsdom
import { describe, it, expect, vi } from 'vitest';
import { fireEvent, render, screen, within } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import type { CronTask, Workflow } from '@/types';
import { WorkflowDialog } from './workflow-dialog';

const FETCH_CODE =
  "const prs = await tools.platform.list_prs({});\nreturn { next: prs.length ? 'summarize' : 'end', output: prs };";

const WORKFLOW: Workflow = {
  start: 'fetch',
  steps: [
    { id: 'fetch', name: 'Fetch open PRs', kind: 'code', code: FETCH_CODE, next: ['summarize'] },
    {
      id: 'summarize',
      name: 'Summarize',
      kind: 'agent',
      prompt: 'Summarize the PRs',
      outputSchema: { type: 'object', required: ['text'] },
      next: [],
    },
  ],
};

function task(workflow: Workflow): CronTask {
  return { id: 'task-1', name: 'PR digest', workflow } as CronTask;
}

function detail() {
  return within(screen.getByTestId('workflow-step-detail'));
}

describe('WorkflowDialog', () => {
  it('lists the steps by name and kind, and shows the start step first', () => {
    render(<WorkflowDialog task={task(WORKFLOW)} onClose={vi.fn()} />);

    expect(screen.getByRole('dialog', { name: 'Workflow: PR digest' })).toBeInTheDocument();
    const steps = within(screen.getByRole('list', { name: 'Steps' })).getAllByRole('button');
    expect(steps.map((step) => step.getAttribute('aria-label'))).toEqual([
      'Fetch open PRs (Code step)',
      'Summarize (Agent step)',
    ]);
    expect(steps[0]).toHaveAttribute('aria-pressed', 'true');
    expect(detail().getByText(/tools\.platform\.list_prs/)).toBeInTheDocument();
    expect(detail().getByText(/Goes to Summarize, or ends the run/)).toBeInTheDocument();
  });

  it('shows a selected agent step’s prompt and output schema', () => {
    render(<WorkflowDialog task={task(WORKFLOW)} onClose={vi.fn()} />);

    fireEvent.click(screen.getByRole('button', { name: 'Summarize (Agent step)' }));

    expect(screen.getByRole('button', { name: 'Summarize (Agent step)' })).toHaveAttribute('aria-pressed', 'true');
    expect(detail().getByText('Summarize the PRs')).toBeInTheDocument();
    expect(detail().getByText(/"required": \[\s*"text"\s*\]/)).toBeInTheDocument();
    expect(detail().queryByText(/tools\.platform\.list_prs/)).not.toBeInTheDocument();
  });

  it('shows a task of one agent step as that one step', () => {
    const single: Workflow = {
      start: 'instruction',
      steps: [{ id: 'instruction', name: 'Instruction', kind: 'agent', prompt: 'Check the inbox', next: [] }],
    };
    render(<WorkflowDialog task={task(single)} onClose={vi.fn()} />);

    expect(within(screen.getByRole('list', { name: 'Steps' })).getAllByRole('button')).toHaveLength(1);
    expect(detail().getByText('Check the inbox')).toBeInTheDocument();
    expect(detail().getByText(/Ends the run/)).toBeInTheDocument();
    expect(detail().queryByText('Output schema')).not.toBeInTheDocument();
  });
});
