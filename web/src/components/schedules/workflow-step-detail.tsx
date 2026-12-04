import CodeBlock from '@/components/chat/code-block';
import { STEP_KIND_LABELS } from '@/lib/workflow-layout';
import type { WorkflowStep } from '@/types';

/** Where a run goes after the step, in words. */
function nextSummary(step: WorkflowStep, names: Map<string, string>): string {
  if (step.next.length === 0) return 'Ends the run';
  const targets = step.next.map((id) => names.get(id) ?? id).join(' or ');
  return step.kind === 'code' ? `Goes to ${targets}, or ends the run` : `Goes to ${targets}`;
}

/** One step of a workflow: its kind, where it goes next, and its code or its prompt and output schema. */
export function WorkflowStepDetail({ step, names }: { step: WorkflowStep; names: Map<string, string> }) {
  return (
    <section aria-label={`Step ${step.name}`} data-testid="workflow-step-detail" className="min-w-0 space-y-3">
      <div className="space-y-1">
        <h3 className="text-sm font-medium break-words text-strong">{step.name}</h3>
        <p className="text-xs text-muted-foreground">
          {STEP_KIND_LABELS[step.kind]} step · {nextSummary(step, names)}
        </p>
      </div>
      {step.kind === 'code' ? (
        <CodeBlock>
          <code className="language-javascript">{step.code}</code>
        </CodeBlock>
      ) : (
        <>
          <div className="space-y-1.5">
            <h4 className="text-xs font-medium text-muted-foreground">Prompt</h4>
            <p className="rounded-xl bg-muted/40 p-3 text-sm break-words whitespace-pre-wrap text-foreground">
              {step.prompt}
            </p>
          </div>
          {step.outputSchema && (
            <div className="space-y-1.5">
              <h4 className="text-xs font-medium text-muted-foreground">Output schema</h4>
              <CodeBlock>
                <code className="language-json">{JSON.stringify(step.outputSchema, null, 2)}</code>
              </CodeBlock>
            </div>
          )}
        </>
      )}
    </section>
  );
}
