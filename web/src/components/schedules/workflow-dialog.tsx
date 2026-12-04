import { useMemo, useState } from 'react';
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from '@/components/ui/dialog';
import { WorkflowGraph } from '@/components/schedules/workflow-graph';
import { WorkflowStepDetail } from '@/components/schedules/workflow-step-detail';
import type { CronTask } from '@/types';

/** A scheduled task's workflow, read-only: the graph of its steps and the selected step's code or prompt. */
export function WorkflowDialog({ task, onClose }: { task: CronTask; onClose: () => void }) {
  const { workflow } = task;
  const [selectedId, setSelectedId] = useState(workflow.start);
  const names = useMemo(() => new Map(workflow.steps.map((step) => [step.id, step.name])), [workflow]);
  const selected = workflow.steps.find((step) => step.id === selectedId);

  return (
    <Dialog open onOpenChange={(open) => !open && onClose()}>
      <DialogContent className="flex max-h-[calc(100dvh-2rem)] flex-col sm:max-w-[720px]">
        <DialogHeader className="shrink-0 pr-6">
          <DialogTitle className="break-words leading-snug">Workflow: {task.name}</DialogTitle>
          <DialogDescription>Select a step to see its code or prompt.</DialogDescription>
        </DialogHeader>
        <div className="-mx-1 grid min-h-0 grid-cols-[minmax(0,1fr)] gap-4 overflow-y-auto px-1 pb-1 sm:grid-cols-[auto_minmax(0,1fr)]">
          <WorkflowGraph workflow={workflow} selectedId={selectedId} onSelect={setSelectedId} />
          {selected && <WorkflowStepDetail step={selected} names={names} />}
        </div>
      </DialogContent>
    </Dialog>
  );
}
