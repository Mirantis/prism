import { Monitor } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { useComputers } from '@/hooks/use-computers';
import { useOwnedComputer } from '@/hooks/use-owned-computer';

/** The chat header's computer button's name, where a closing panel gives focus back. */
export const SHOW_COMPUTER_LABEL = 'Show the computer';

/**
 * The chat header's computer button: it opens the agent's computer beside the chat. That is
 * the computer this conversation is working on, or else the first the agent lists: its own
 * when it has one. No button when the agent has no computer.
 */
export function ComputerHeaderButton({
  threadId,
  blockedReason,
  onOpen,
}: {
  threadId?: string;
  /** Why the computer cannot open beside the chat now. */
  blockedReason: string | null;
  onOpen: (computerId: string) => void;
}) {
  const { data: computers } = useComputers();
  const owned = useOwnedComputer(threadId);
  const computer = owned ?? computers?.[0];
  if (!computer) return null;

  return (
    <span className="inline-flex" title={blockedReason ?? SHOW_COMPUTER_LABEL}>
      <Button
        type="button"
        variant="ghost"
        size="icon"
        className="size-9 rounded-full text-muted-foreground hover:text-foreground"
        onClick={() => onOpen(computer.id)}
        disabled={blockedReason !== null}
        aria-label={SHOW_COMPUTER_LABEL}
      >
        <Monitor className="size-[18px]" />
      </Button>
    </span>
  );
}
