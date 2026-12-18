import { ScreenShare, ScreenShareOff } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { cn } from '@/lib/utils';

interface ShareButtonProps {
  sharing: boolean;
  disabled?: boolean;
  onToggle: () => void;
}

/** The call's screen sharing control. */
export function ShareButton({ sharing, disabled, onToggle }: ShareButtonProps) {
  return (
    <Button
      type="button"
      variant="ghost"
      size="icon"
      className={cn(
        'size-9 rounded-full',
        sharing ? 'bg-sky-500/20 text-sky-200 hover:bg-sky-500/30 light:text-sky-800' : 'bg-background/60 hover:bg-background',
      )}
      title={sharing ? 'Stop sharing your screen' : 'Share your screen'}
      aria-label={sharing ? 'Stop sharing your screen' : 'Share your screen'}
      aria-pressed={sharing}
      disabled={disabled}
      onClick={onToggle}
    >
      {sharing ? <ScreenShareOff className="size-4" /> : <ScreenShare className="size-4" />}
    </Button>
  );
}
