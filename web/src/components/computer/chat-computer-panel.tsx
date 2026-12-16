import { useCallback, useEffect, useRef, useState } from 'react';
import { useQueryClient } from '@tanstack/react-query';
import { ScreenView } from '@/components/voice/screen-view';
import { computerAction, computerRequest } from '@/api/computer';
import { useComputerScreen } from '@/hooks/use-computer-screen';
import { useComputerStatus, useCurrentHelp } from '@/hooks/use-computer-status';
import { helpComputerId, LOCAL_COMPUTER_ID, type ComputerHelp } from '@/types';
import { ComputerHelpCard } from './computer-help-card';
import { SIDE_PANEL_TRANSITION_MS } from '@/lib/side-panel-context';
import { ComputerPanelShell } from './computer-panel-shell';
import { noScreenNotice } from './no-screen-notice';

export function ChatComputerPanel({
  requests,
  reopenRequest,
  onLayoutChange,
  onResizingChange,
}: {
  requests: ComputerHelp[];
  reopenRequest?: { id: string; token: number };
  onLayoutChange?: (width: string | null) => void;
  onResizingChange?: (resizing: boolean) => void;
}) {
  const queryClient = useQueryClient();
  const current = useCurrentHelp(requests);
  const currentRef = useRef(current);
  currentRef.current = current;
  const waiting = [...current].reverse().find((request) => request.status === 'waiting');
  const [displayed, setDisplayed] = useState<ComputerHelp | null>(waiting ?? null);
  const [open, setOpen] = useState(false);
  const openRef = useRef(open);
  openRef.current = open;
  const [width, setWidth] = useState<number | null>(null);
  const widthRef = useRef(width);
  widthRef.current = width;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const closeTimerRef = useRef<number | null>(null);
  const controlHelpIdRef = useRef<string | null>(null);
  const autoOpenedIdRef = useRef<string | null>(null);
  const ignoreAudio = useCallback(() => {}, []);
  // The panel shows the computer the displayed request is about.
  const computerId = displayed ? helpComputerId(displayed) : LOCAL_COMPUTER_ID;
  const { data } = useComputerStatus(computerId);
  const screen = useComputerScreen({ enabled: displayed !== null, computerId, onAudio: ignoreAudio });
  const state = displayed ? screen.state ?? data : data;
  const noScreen = noScreenNotice(screen.state);
  const ownControl = Boolean(displayed && screen.clientId) && state?.controller === screen.clientId;
  const anotherController = Boolean(state?.controller) && !ownControl;
  const waitingId = waiting?.id;
  const displayedCurrent =
    current.find((request) => request.id === displayed?.id) ?? displayed;
  const displayedStatus = displayedCurrent?.status;
  const displayedIdRef = useRef(displayedCurrent?.id);
  displayedIdRef.current = displayedCurrent?.id;
  const ownControlRef = useRef(ownControl);
  ownControlRef.current = ownControl;
  const busyRef = useRef(busy);
  busyRef.current = busy;
  const active = open && displayedStatus === 'waiting';
  const reopenedId = reopenRequest
    ? current.find(
        (request) => request.id === reopenRequest.id && request.status === 'waiting',
      )?.id
    : undefined;

  const showPanel = useCallback((help: ComputerHelp) => {
    if (closeTimerRef.current) {
      window.clearTimeout(closeTimerRef.current);
      closeTimerRef.current = null;
    }
    setDisplayed(help);
    const frame = window.requestAnimationFrame(() => {
      setOpen(true);
      onLayoutChange?.(widthRef.current === null ? '50vw' : `${widthRef.current}px`);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [onLayoutChange]);

  const showPanelById = useCallback(
    (id: string) => {
      if ((ownControlRef.current || busyRef.current) && id !== displayedIdRef.current) return;
      const help = currentRef.current.find(
        (request) => request.id === id && request.status === 'waiting',
      );
      if (!help) return;
      return showPanel(help);
    },
    [showPanel],
  );

  const hidePanel = useCallback((id: string) => {
    setOpen(false);
    onLayoutChange?.(null);
    onResizingChange?.(false);
    if (closeTimerRef.current) window.clearTimeout(closeTimerRef.current);
    closeTimerRef.current = window.setTimeout(
      () => {
        closeTimerRef.current = null;
        setDisplayed((value) => (value?.id === id ? null : value));
      },
      SIDE_PANEL_TRANSITION_MS,
    );
  }, [onLayoutChange, onResizingChange]);

  useEffect(() => {
    if (ownControl || busy) return;
    if (!waitingId) {
      autoOpenedIdRef.current = null;
      return;
    }
    if (autoOpenedIdRef.current === waitingId) return;
    const cancelOpen = showPanelById(waitingId);
    if (!cancelOpen) return;
    autoOpenedIdRef.current = waitingId;
    return () => {
      cancelOpen?.();
      if (!openRef.current && autoOpenedIdRef.current === waitingId) {
        autoOpenedIdRef.current = null;
      }
    };
  }, [busy, ownControl, showPanelById, waitingId]);

  useEffect(() => {
    if (!reopenRequest || !reopenedId) return;
    return showPanelById(reopenedId);
  }, [reopenRequest?.token, reopenedId, showPanelById]);

  useEffect(() => {
    if (!displayedCurrent || displayedStatus === 'waiting' || !open) return;
    if (ownControl || busy) return;
    if (waiting && waiting.id !== displayedCurrent.id) {
      showPanelById(waiting.id);
      return;
    }
    hidePanel(displayedCurrent.id);
  }, [busy, displayedCurrent, displayedStatus, hidePanel, open, ownControl, showPanelById, waiting]);

  useEffect(
    () => () => {
      if (closeTimerRef.current) window.clearTimeout(closeTimerRef.current);
      onLayoutChange?.(null);
      onResizingChange?.(false);
    },
    [onLayoutChange, onResizingChange],
  );

  const takeControl = useCallback(async () => {
    if (!displayedCurrent) return false;
    setBusy(true);
    setError(null);
    try {
      await computerAction(computerId, 'control', {
        clientId: screen.clientId,
        helpId: displayedCurrent.id,
      });
      controlHelpIdRef.current = displayedCurrent.id;
      await queryClient.invalidateQueries({ queryKey: ['computer'] });
      return true;
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
      return false;
    } finally {
      setBusy(false);
    }
  }, [computerId, displayedCurrent, queryClient, screen.clientId]);

  const finish = useCallback(async () => {
    const controlledId = controlHelpIdRef.current;
    const waitingHelp = currentRef.current.find(
      (item) => item.id === controlledId && item.status === 'waiting',
    );
    const helpId = waitingHelp?.id ?? (controlledId ? null : displayedCurrent?.id);
    if (!helpId && !controlledId) return;
    setBusy(true);
    setError(null);
    try {
      if (helpId) {
        await computerRequest(`/help/${helpId}`, { action: 'continue', clientId: screen.clientId });
      } else {
        await computerAction(computerId, 'continue', { clientId: screen.clientId });
      }
      controlHelpIdRef.current = null;
      await queryClient.invalidateQueries({ queryKey: ['computer'] });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }, [computerId, displayedCurrent?.id, queryClient, screen.clientId]);

  const closePanel = async () => {
    if (!displayedCurrent || busyRef.current) return;
    if (ownControl && screen.clientId) {
      setBusy(true);
      setError(null);
      try {
        await computerAction(computerId, 'continue', { clientId: screen.clientId });
        controlHelpIdRef.current = null;
        await queryClient.invalidateQueries({ queryKey: ['computer'] });
      } catch (cause) {
        setError(cause instanceof Error ? cause.message : String(cause));
        return;
      } finally {
        setBusy(false);
      }
    }
    hidePanel(displayedCurrent.id);
  };

  const changeWidth = (next: number) => {
    setWidth(next);
    if (open) onLayoutChange?.(`${next}px`);
  };

  if (!displayedCurrent) return null;

  return (
    <ComputerPanelShell
      open={open}
      width={width}
      onWidthChange={changeWidth}
      onResizingChange={onResizingChange}
      label="Computer help panel"
      title="Computer help"
      detail="Complete the requested step on the desktop."
      tone="warning"
      onClose={() => void closePanel()}
      closeDisabled={busy}
    >
      <div className="space-y-4">
        <ScreenView
          screenRef={screen.screenRef}
          hasScreen={screen.hasScreen}
          controllable={active && ownControl && !busy}
          canTakeControl={active && !anotherController && !busy && Boolean(screen.clientId)}
          onTakeControl={takeControl}
          onInput={screen.sendInput}
          onRelease={() => void finish()}
          connecting={!screen.message && !noScreen}
          unavailable={noScreen}
        />
        <ComputerHelpCard
          help={displayedCurrent}
          clientId={screen.clientId}
          showConversationLink={false}
          showHeader={false}
          disabled={busy || anotherController || !screen.clientId}
        />
        {(error || screen.message) && (
          <p role="alert" className="text-sm text-destructive">
            {error || screen.message}
          </p>
        )}
      </div>
    </ComputerPanelShell>
  );
}
