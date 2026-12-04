import { Circle, Square } from 'lucide-react';
import { cn } from '@/lib/utils';
import { CONTROL_BUTTON, CONTROL_BUTTON_IDLE } from './control-button-classes';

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

/** Screen recording control with a visible action label. */
export function RecordButton({ recording, elapsedMs, disabled, onToggle }: RecordButtonProps) {
  return (
    <button
      type="button"
      aria-label={recording ? 'Stop recording your screen' : 'Record your screen'}
      aria-pressed={recording}
      disabled={disabled}
      onClick={onToggle}
      className={cn(
        CONTROL_BUTTON,
        recording ? 'bg-rose-500/20 text-rose-200 hover:bg-rose-500/30 light:text-rose-800' : CONTROL_BUTTON_IDLE,
      )}
    >
      {recording ? <Square className="size-4 fill-current" /> : <Circle className="size-4 fill-current" />}
      <span>{recording ? `Stop recording · ${clock(elapsedMs)}` : 'Record'}</span>
    </button>
  );
}
