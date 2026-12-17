import { useCallback } from 'react';
import { Maximize2, Monitor } from 'lucide-react';
import { useComputerScreen } from '@/hooks/use-computer-screen';
import { cn } from '@/lib/utils';
import { LOCAL_COMPUTER_ID, type ComputerSummary } from '@/types';
import { noScreenNotice } from './no-screen-notice';

/**
 * The computer a conversation is working on, as a small live picture in the conversation.
 * Pressing it opens the computer beside the chat. While a panel beside the chat is open, the
 * card shows no picture and says so, so the page holds one screen stream.
 */
export function ChatComputerCard({
  computer,
  agentName,
  beside,
  onOpen,
}: {
  computer: ComputerSummary;
  agentName: string;
  /** Which panel is open beside the chat: one showing this computer, or a help request. */
  beside: 'watch' | 'help' | null;
  onOpen: (computerId: string) => void;
}) {
  const ignoreAudio = useCallback(() => {}, []);
  const screen = useComputerScreen({
    enabled: beside === null,
    computerId: computer.id,
    preview: true,
    onAudio: ignoreAudio,
  });
  const noScreen = noScreenNotice(screen.state);
  const besideText =
    beside === 'help' ? 'Computer help is open beside the chat' : beside === 'watch' ? 'Shown beside the chat' : null;
  const where = computer.id === LOCAL_COMPUTER_ID ? 'its computer' : computer.name;

  return (
    <section
      aria-label="Computer in use"
      className="w-full max-w-md overflow-hidden rounded-2xl bg-muted/25 p-3 ring-1 ring-border ring-inset animate-in fade-in-0 duration-300"
      data-testid="chat-computer-card"
    >
      <div className="flex items-center gap-3 px-1 pb-3">
        <span className="flex size-9 shrink-0 items-center justify-center rounded-full bg-primary/10 text-primary">
          <Monitor className="size-4" aria-hidden="true" />
        </span>
        <div className="min-w-0">
          <p className="text-sm font-medium text-foreground">Computer</p>
          <p className="truncate text-xs text-muted-foreground">
            {agentName} is using {where}
          </p>
        </div>
      </div>
      <button
        type="button"
        onClick={() => onOpen(computer.id)}
        disabled={beside !== null}
        aria-label={besideText ?? 'Open computer'}
        className="group relative block aspect-video w-full overflow-hidden rounded-xl bg-black focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      >
        {beside ? (
          <span className="flex h-full items-center justify-center text-xs text-white/70">
            {besideText}
          </span>
        ) : (
          <>
            <canvas
              ref={screen.screenRef}
              aria-hidden="true"
              className={cn('size-full object-contain', !screen.hasScreen && 'invisible')}
              data-testid="chat-computer-card-screen"
              data-has-screen={screen.hasScreen ? 'true' : undefined}
            />
            {!screen.hasScreen && (
              <span className="absolute inset-0 flex items-center justify-center text-xs text-white/70">
                {noScreen?.title ?? screen.message ?? 'Connecting…'}
              </span>
            )}
          </>
        )}
        {!beside && (
          <span className="absolute right-2 bottom-2 flex size-7 items-center justify-center rounded-full bg-black/60 text-white opacity-80 transition-opacity group-hover:opacity-100">
            <Maximize2 className="size-3.5" aria-hidden="true" />
          </span>
        )}
      </button>
    </section>
  );
}
