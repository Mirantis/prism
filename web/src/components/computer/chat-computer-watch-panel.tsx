import { useEffect, useRef, useState } from 'react';
import { Link } from '@tanstack/react-router';
import { MessageSquare, Play, Square, Volume2, VolumeX } from 'lucide-react';
import { computerAction } from '@/api/computer';
import { Button } from '@/components/ui/button';
import { ScreenView } from '@/components/voice/screen-view';
import { useComputerAudio } from '@/hooks/use-computer-audio';
import { useComputerControl } from '@/hooks/use-computer-control';
import { useComputerScreen } from '@/hooks/use-computer-screen';
import { useComputerStatus } from '@/hooks/use-computer-status';
import { useComputers } from '@/hooks/use-computers';
import { SIDE_PANEL_TRANSITION_MS } from '@/lib/side-panel-context';
import { cn } from '@/lib/utils';
import { webThreadId, type ComputerHelp } from '@/types';
import { ComputerControlHint } from './computer-control-hint';
import { ComputerList } from './computer-list';
import { ComputerWaitingHelp } from './computer-waiting-help';
import { ComputerPanelShell } from './computer-panel-shell';
import { computerStatus, STATUS_DOT } from './computer-status';
import { noScreenNotice } from './no-screen-notice';

/**
 * One computer's live screen beside the chat, opened from the computer card or the chat
 * header. The reader watches the agent work, or clicks the screen to take the mouse and
 * keyboard and presses Esc to hand them back. It stays open after the turn until the reader
 * closes it; closing it hands control back first.
 *
 * With more than one computer, or a remote one, the panel lists them to choose from, rename
 * or remove. It lists the help requests waiting on the shown computer, and links to the
 * conversation using it.
 */
export function ChatComputerWatchPanel({
  computerId,
  agentName,
  threadId,
  onSelectComputer,
  onOpenHelp,
  onClosed,
  onLayoutChange,
  onResizingChange,
}: {
  computerId: string;
  agentName: string;
  /** The conversation on screen. */
  threadId?: string;
  onSelectComputer: (computerId: string) => void;
  /** Open a waiting help request beside the chat. */
  onOpenHelp: (help: ComputerHelp) => void;
  /** Called once the panel has slid out, so its owner can unmount it. */
  onClosed: () => void;
  onLayoutChange: (width: string | null) => void;
  onResizingChange: (resizing: boolean) => void;
}) {
  const [open, setOpen] = useState(false);
  const [closing, setClosing] = useState(false);
  const [width, setWidth] = useState<number | null>(null);
  // The help request this viewer's takeover answers.
  const [answeringId, setAnsweringId] = useState<string | undefined>(undefined);
  // The desktop's sound starts off beside a chat, which has a call of its own.
  const audio = useComputerAudio(true);
  const screen = useComputerScreen({ enabled: true, computerId, onAudio: audio.enqueue });
  const { data } = useComputerStatus(computerId);
  const { data: computers } = useComputers();
  const computer = computers?.find((item) => item.id === computerId);
  const remote = computer?.kind === 'remote';
  const computerName = computer?.name ?? 'the computer';
  const state = screen.state ?? data;
  const control = useComputerControl(computerId, screen.clientId);
  const ownControl = Boolean(screen.clientId) && state?.controller === screen.clientId;
  const anotherController = Boolean(state?.controller) && !ownControl;
  // A computer the loaded list leaves out is there while its screen shows.
  const connected = !computer
    ? computers === undefined || screen.hasScreen
    : !remote || (screen.state?.connection ?? computer.connection) === 'connected';
  // Whether this viewer holds the computer, from the takeover's answer until the screen's
  // state says otherwise.
  const holding = useRef(false);
  const waitingHelpRef = useRef<ComputerHelp[]>([]);
  const viewer = useRef({ computerId, clientId: screen.clientId });
  viewer.current = { computerId, clientId: screen.clientId };
  const sharing = connected && screen.state?.screen !== false;
  const status = computerStatus({
    agentName,
    computerName,
    connected,
    sharing,
    hasScreen: screen.hasScreen,
    ownControl,
    anotherController,
    secure: state?.secure,
    controller: state?.controller,
    paused: state?.paused,
    working: Boolean(state?.owner),
    waitingForYou: false,
  });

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
    holding.current = ownControl;
  }, [ownControl]);

  // A panel that goes without its close button, as when the reader opens another
  // conversation, hands the computer back too.
  useEffect(
    () => () => {
      if (!holding.current) return;
      holding.current = false;
      const { computerId: id, clientId } = viewer.current;
      void computerAction(id, 'continue', { clientId }).catch(() => {});
    },
    [],
  );

  // A takeover answers the first waiting request that has a Help button here, as that Help
  // does. A request of another web conversation is answered there.
  const takeControl = async () => {
    const help = waitingHelpRef.current.find((item) => {
      const helpThreadId = webThreadId(item);
      return helpThreadId === undefined || helpThreadId === threadId;
    });
    const taken = await control.action('control', help?.id);
    if (taken) {
      holding.current = true;
      setAnsweringId(help?.id);
    }
    return taken;
  };

  const handBack = async () => {
    const handed = await control.handBack(waitingHelpRef.current);
    if (handed) holding.current = false;
    return handed;
  };

  useEffect(() => {
    if (!closing) return;
    const timer = window.setTimeout(onClosed, SIDE_PANEL_TRANSITION_MS);
    return () => window.clearTimeout(timer);
  }, [closing, onClosed]);

  const close = async () => {
    // The agent gets its computer back before the panel goes. A failed hand-back keeps the
    // panel open with the reason while the screen says this viewer holds the computer.
    if (holding.current && !(await handBack()) && ownControl) return;
    // The page hears of the close in the same render, so the card that opened the panel is
    // enabled again when the panel gives focus back.
    onLayoutChange(null);
    setOpen(false);
    setClosing(true);
  };

  const noScreen = noScreenNotice(screen.state);
  const problem = control.error || screen.message || audio.error;
  const waitingHelp = data?.help?.filter((help) => help.status === 'waiting') ?? [];
  waitingHelpRef.current = waitingHelp;
  const waitingCount = state?.waiting.length ?? 0;
  const ownerThreadId = state?.owner ? webThreadId(state.owner) : undefined;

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
      onClose={() => void close()}
      closeDisabled={control.busy}
    >
      <div className="space-y-3">
        {computers && (computers.length > 1 || remote) && (
          <ComputerList
            computers={computers}
            selectedId={computerId}
            selectDisabled={ownControl || control.busy}
            onSelect={onSelectComputer}
            onEmpty={() => void close()}
            // The reader gives a computer they hold back before it goes.
            beforeRemove={async (id) => id !== computerId || !holding.current || handBack()}
          />
        )}
        <ScreenView
          screenRef={screen.screenRef}
          hasScreen={screen.hasScreen}
          controllable={ownControl && !control.busy && !closing}
          canTakeControl={!anotherController && !control.busy && !closing && Boolean(screen.clientId)}
          onTakeControl={takeControl}
          onInput={screen.sendInput}
          onRelease={() => void handBack()}
          connecting={sharing && !screen.message && !noScreen}
          unavailable={noScreen}
        />
        <div aria-label="Computer controls" className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex flex-wrap items-center gap-2">
            <div className="flex items-center gap-2 text-sm font-medium" role="status">
              <span className={cn('size-2 shrink-0 rounded-full', STATUS_DOT[status.tone])} />
              {status.label}
              {waitingCount > 0 && (
                <span className="rounded-md bg-muted px-2 py-0.5 text-xs font-normal text-muted-foreground">
                  {waitingCount} waiting
                </span>
              )}
            </div>
            {ownerThreadId && ownerThreadId !== threadId && (
              <Link
                to="/chat/$threadId"
                params={{ threadId: ownerThreadId }}
                className="inline-flex items-center gap-1.5 text-xs text-muted-foreground hover:text-foreground"
              >
                <MessageSquare className="size-3.5" /> Open conversation
              </Link>
            )}
          </div>
          <div className="ml-auto flex items-center gap-1">
            {state?.owner && (
              <Button
                size="sm"
                variant="ghost"
                aria-label="Stop current task"
                disabled={control.busy}
                onClick={() => void control.action('stop')}
              >
                <Square className="size-3" /> Stop
              </Button>
            )}
            {state?.paused && !anotherController && (
              <Button
                size="sm"
                disabled={control.busy || !screen.clientId}
                onClick={() => void handBack()}
              >
                <Play className="size-3.5" /> Return control
              </Button>
            )}
            {computer?.kind === 'local' && (
              <Button
                size="sm"
                variant="ghost"
                aria-label={audio.enabled ? 'Mute sound' : 'Play sound'}
                aria-pressed={audio.enabled}
                onClick={() => void audio.toggle()}
              >
                {audio.enabled ? <Volume2 className="size-4" /> : <VolumeX className="size-4" />}
                Sound {audio.enabled ? 'on' : 'off'}
              </Button>
            )}
          </div>
        </div>
        {sharing && (
          <ComputerControlHint
            agentName={agentName}
            computerName={computerName}
            controller={state?.controller}
            ownControl={ownControl}
            anotherController={anotherController}
            helpReason={waitingHelp.find((help) => help.id === answeringId)?.reason}
          />
        )}
        <ComputerWaitingHelp
          requests={waitingHelp}
          threadId={threadId}
          disabled={ownControl || control.busy || closing}
          onOpen={onOpenHelp}
        />
        {problem && (
          <p role="alert" className="text-sm text-destructive">
            {problem}
          </p>
        )}
      </div>
    </ComputerPanelShell>
  );
}
