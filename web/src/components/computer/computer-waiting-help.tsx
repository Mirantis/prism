import { Link } from '@tanstack/react-router';
import { MessageSquare } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { helpComputerId, webThreadId, type ComputerHelp } from '@/types';

/**
 * The help requests waiting on one computer. A request of another web conversation is
 * answered there. Every other one opens beside this chat: one of this conversation, one from
 * a channel, and one with no conversation.
 */
export function ComputerWaitingHelp({
  requests,
  threadId,
  disabled,
  onOpen,
}: {
  requests: ComputerHelp[];
  /** The conversation on screen. */
  threadId?: string;
  disabled: boolean;
  onOpen: (help: ComputerHelp) => void;
}) {
  if (requests.length === 0) return null;
  return (
    <section aria-label="Waiting help requests" className="space-y-2 rounded-xl border p-3">
      <h3 className="text-xs font-medium text-muted-foreground">Waiting for you · {requests.length}</h3>
      <ul className="space-y-1">
        {requests.map((request) => (
          <li key={request.id} className="flex items-start justify-between gap-3 rounded-lg p-2 text-sm hover:bg-muted">
            <span className="min-w-0 break-words leading-relaxed">{request.reason}</span>
            <HelpAction request={request} threadId={threadId} disabled={disabled} onOpen={onOpen} />
          </li>
        ))}
      </ul>
    </section>
  );
}

function HelpAction({
  request,
  threadId,
  disabled,
  onOpen,
}: {
  request: ComputerHelp;
  threadId?: string;
  disabled: boolean;
  onOpen: (help: ComputerHelp) => void;
}) {
  const requestThreadId = webThreadId(request);
  if (requestThreadId && requestThreadId !== threadId) {
    return (
      <Link
        to="/chat/$threadId"
        params={{ threadId: requestThreadId }}
        search={{ help: request.id, computer: helpComputerId(request) }}
        className="inline-flex shrink-0 items-center gap-1 text-xs text-muted-foreground hover:text-foreground"
      >
        <MessageSquare className="size-3.5" /> Open conversation
      </Link>
    );
  }
  return (
    <Button size="sm" variant="outline" className="shrink-0" disabled={disabled} onClick={() => onOpen(request)}>
      Help
    </Button>
  );
}
