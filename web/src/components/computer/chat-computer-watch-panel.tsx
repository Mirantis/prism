import { useCallback, useEffect, useState } from 'react';
import { ScreenView } from '@/components/voice/screen-view';
import { useComputerScreen } from '@/hooks/use-computer-screen';
import { SIDE_PANEL_TRANSITION_MS } from '@/lib/side-panel-context';
import { ComputerPanelShell } from './computer-panel-shell';
import { noScreenNotice } from './no-screen-notice';

/**
 * One computer's live screen beside the chat, opened from the computer card. The reader
 * watches the agent work here; taking control stays with a help request. It stays open
 * after the turn, showing what the agent left on the screen, until the reader closes it.
 */
export function ChatComputerWatchPanel({
  computerId,
  agentName,
  onClosed,
  onLayoutChange,
  onResizingChange,
}: {
  computerId: string;
  agentName: string;
  /** Called once the panel has slid out, so its owner can unmount it. */
  onClosed: () => void;
  onLayoutChange: (width: string | null) => void;
  onResizingChange: (resizing: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const [closing, setClosing] = useState(false);
  const [width, setWidth] = useState<number | null>(null);
  const ignoreAudio = useCallback(() => {}, []);
  const screen = useComputerScreen({ enabled: true, computerId, onAudio: ignoreAudio });
  const ignoreInput = useCallback(() => {}, []);
  const viewOnly = useCallback(async () => false, []);

  // Slide in on the frame after mounting, so the transition runs.
  useEffect(() => {
    const frame = window.requestAnimationFrame(() => setOpen(true));
    return () => window.cancelAnimationFrame(frame);
  }, []);

  useEffect(() => {
    onLayoutChange(open ? (width === null ? '50vw' : `${width}px`) : null);
  }, [onLayoutChange, open, width]);

  useEffect(
    () => () => {
      onLayoutChange(null);
      onResizingChange(false);
    },
    [onLayoutChange, onResizingChange],
  );

  useEffect(() => {
    if (!closing) return;
    const timer = window.setTimeout(onClosed, SIDE_PANEL_TRANSITION_MS);
    return () => window.clearTimeout(timer);
  }, [closing, onClosed]);

  const noScreen = noScreenNotice(screen.state);

  return (
    <ComputerPanelShell
      open={open}
      width={width}
      onWidthChange={setWidth}
      onResizingChange={onResizingChange}
      label="Computer panel"
      title="Computer"
      detail={`${agentName}'s screen, live`}
      tone="primary"
      // Opened from a card or a header button, which the reader's focus would otherwise leave.
      focusOnOpen
      onClose={() => {
        // The page hears of the close in the same render, so the card that opened the panel is
        // enabled again when the panel gives focus back.
        onLayoutChange(null);
        setOpen(false);
        setClosing(true);
      }}
    >
      <div className="space-y-4">
        <ScreenView
          screenRef={screen.screenRef}
          hasScreen={screen.hasScreen}
          controllable={false}
          canTakeControl={false}
          onTakeControl={viewOnly}
          onInput={ignoreInput}
          onRelease={ignoreInput}
          connecting={!screen.message && !noScreen}
          unavailable={noScreen}
        />
        {screen.message && (
          <p role="alert" className="text-sm text-destructive">
            {screen.message}
          </p>
        )}
      </div>
    </ComputerPanelShell>
  );
}
