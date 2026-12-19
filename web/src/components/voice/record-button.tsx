import { Circle, Square } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

interface RecordButtonProps {
  recording: boolean;
  /** How long the running recording has been going, shown while it runs. */
  elapsedMs: number;
  disabled?: boolean;
  onToggle: () => void;
}

/** `0:07` — the elapsed time on the button while a recording runs. */
function clock(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, '0')}`;
}

/** The call's screen recording control, with the recording's length while it runs. */
export function RecordButton({ recording, elapsedMs, disabled, onToggle }: RecordButtonProps) {
  return (
    <Button
      type="button"
      variant="ghost"
      size={recording ? 'sm' : 'icon'}
      className={cn(
        'h-9 rounded-full',
        recording
          ? 'gap-1.5 bg-rose-500/20 px-3 text-rose-200 hover:bg-rose-500/30 light:text-rose-800'
          : 'size-9 bg-background/60 hover:bg-background',
      )}
      title={recording ? 'Stop recording your screen' : 'Record your screen'}
      aria-label={recording ? 'Stop recording your screen' : 'Record your screen'}
      aria-pressed={recording}
      disabled={disabled}
      onClick={onToggle}
    >
      {recording ? <Square className="size-3.5 fill-current" /> : <Circle className="size-4 fill-current text-rose-500" />}
      {recording && <span className="tabular-nums">{clock(elapsedMs)}</span>}
    </Button>
  );
}
