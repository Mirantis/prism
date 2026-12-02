import type { EventCheck } from '@/types';

const codeClass = 'rounded-md bg-muted/40 px-1.5 py-0.5 font-mono text-[11px] text-foreground break-all';

/** Where a task triggered by event looks for new items: its command, or its MCP server, tool, arguments and jq. */
export function EventCheckSource({ check }: { check: EventCheck }) {
  if (check.kind === 'command') {
    return (
      <dl data-testid="event-check-source" className="grid grid-cols-[auto_1fr] gap-x-2 gap-y-1 text-xs">
        <dt className="text-muted-foreground">Command</dt>
        <dd>
          <code className={codeClass}>{check.command}</code>
        </dd>
      </dl>
    );
  }
  const args = JSON.stringify(check.arguments);
  return (
    <dl data-testid="event-check-source" className="grid grid-cols-[auto_1fr] gap-x-2 gap-y-1 text-xs">
      <dt className="text-muted-foreground">MCP server</dt>
      <dd className="text-foreground">{check.server}</dd>
      <dt className="text-muted-foreground">Tool</dt>
      <dd>
        <code className={codeClass}>{check.tool}</code>
      </dd>
      {args !== '{}' && (
        <>
          <dt className="text-muted-foreground">Arguments</dt>
          <dd>
            <code className={codeClass}>{args}</code>
          </dd>
        </>
      )}
      <dt className="text-muted-foreground">jq</dt>
      <dd>
        <code className={codeClass}>{check.jq}</code>
      </dd>
    </dl>
  );
}
