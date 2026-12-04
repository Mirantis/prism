import { ScreenShare, ScreenShareOff } from 'lucide-react';
import { cn } from '@/lib/utils';
import { CONTROL_BUTTON, CONTROL_BUTTON_IDLE } from './control-button-classes';

interface ShareButtonProps {
  sharing: boolean;
  disabled?: boolean;
  onToggle: () => void;
}

/** Screen sharing control with a visible action label. */
export function ShareButton({ sharing, disabled, onToggle }: ShareButtonProps) {
  return (
    <button
      type="button"
      aria-label={sharing ? 'Stop sharing your screen' : 'Share your screen'}
      aria-pressed={sharing}
      disabled={disabled}
      onClick={onToggle}
      className={cn(
        CONTROL_BUTTON,
        sharing ? 'bg-sky-500/20 text-sky-200 hover:bg-sky-500/30 light:text-sky-900' : CONTROL_BUTTON_IDLE,
      )}
    >
      {sharing ? <ScreenShareOff className="size-4" /> : <ScreenShare className="size-4" />}
      <span>{sharing ? 'Stop sharing' : 'Share screen'}</span>
    </button>
  );
}
