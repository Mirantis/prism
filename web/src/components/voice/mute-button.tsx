import { Mic, MicOff } from 'lucide-react';
import { cn } from '@/lib/utils';
import { CONTROL_BUTTON, CONTROL_BUTTON_IDLE } from './control-button-classes';

interface MuteButtonProps {
  muted: boolean;
  disabled?: boolean;
  onToggle: () => void;
}

/** Microphone control with a visible action label. */
export function MuteButton({ muted, disabled, onToggle }: MuteButtonProps) {
  return (
    <button
      type="button"
      aria-label={muted ? 'Unmute microphone' : 'Mute microphone'}
      aria-pressed={muted}
      disabled={disabled}
      onClick={onToggle}
      className={cn(
        CONTROL_BUTTON,
        muted ? 'bg-rose-500/15 text-rose-200 hover:bg-rose-500/25 light:text-rose-800' : CONTROL_BUTTON_IDLE,
      )}
    >
      {muted ? <MicOff className="size-4" /> : <Mic className="size-4" />}
      <span>{muted ? 'Unmute' : 'Mute'}</span>
    </button>
  );
}
