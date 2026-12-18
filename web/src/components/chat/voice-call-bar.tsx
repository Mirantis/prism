import { useEffect, useRef, useState } from 'react';
import { AudioLines, Bot, Mic, MicOff, PhoneOff } from 'lucide-react';
import { Button } from '@/components/ui/button';
import { RecordButton } from '@/components/voice/record-button';
import { ShareButton } from '@/components/voice/share-button';
import { SharePreview } from '@/components/voice/share-preview';
import { useCallScreen } from '@/hooks/use-call-screen';
import { useComputers } from '@/hooks/use-computers';
import { canShareScreen } from '@/hooks/use-screen-share';
import type { VoiceCall } from '@/hooks/use-voice-call';
import ElapsedTime from './elapsed-time';

/**
 * A call in progress, at the top of the conversation it was placed from: who is on the
 * other end, for how long, whether they are speaking or listening, and its controls: mute
 * and hang up, and, where the runtime has a desktop of its own and the browser can share a
 * screen, sharing and recording the user's screen. Nothing when there is no call.
 */
export default function VoiceCallBar({ call, agentName }: { call: VoiceCall; agentName: string }) {
  const { status } = call;
  const { data: computers } = useComputers();
  const screen = useCallScreen(call);
  const canShowScreen = canShareScreen() && (computers?.some((computer) => computer.kind === 'local') ?? false);

  // When the call became audible, for the timer. From `live` rather than the press, so it
  // counts time somebody could hear rather than time spent connecting.
  const [liveSince, setLiveSince] = useState<number | null>(null);
  useEffect(() => {
    setLiveSince(status === 'live' ? Date.now() : null);
  }, [status]);

  // The header's call button goes away as the call connects, so a keyboard user's focus
  // lands here, on the control that ends it — unless they already moved it themselves.
  const endRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (status !== 'idle' && document.activeElement === document.body) endRef.current?.focus();
  }, [status]);

  if (status === 'idle') return null;
  const isLive = status === 'live';

  return (
    // The bottom gap and the frame around the preview keep the bar apart from the conversation
    // that scrolls under it.
    <div className="mx-auto w-full max-w-3xl shrink-0 px-4 pt-3 pb-2" data-testid="voice-call-bar">
      <div className="rounded-2xl border border-success/25 bg-success/10">
        <div
          className="flex items-center gap-3 py-2 pr-2 pl-2.5"
          // Present only on a live call, which is what the page's own tests wait for.
          data-testid={isLive ? 'voice-call-indicator' : undefined}
        >
          <span
            className={`flex size-9 shrink-0 items-center justify-center rounded-full bg-background/60 text-success transition-shadow ${
              call.isSpeaking ? 'ring-2 ring-success/60' : 'ring-0'
            }`}
            aria-hidden="true"
          >
            <Bot className="size-4" />
          </span>

          <div className="min-w-0 flex-1">
            <p className="truncate text-sm font-medium text-foreground">
              {isLive ? `On a call with ${agentName}` : `Calling ${agentName}…`}
            </p>
            <p className="flex items-center gap-1.5 text-xs text-muted-foreground">
              {isLive && liveSince !== null && <ElapsedTime startedAt={liveSince} />}
              {isLive && <span aria-hidden="true">·</span>}
              {!isLive ? (
                <span>Connecting</span>
              ) : call.isMuted ? (
                <span className="text-destructive">You're muted</span>
              ) : call.isSpeaking ? (
                <span className="flex items-center gap-1 text-success" data-testid="voice-call-speaking">
                  <AudioLines className="size-3.5 animate-pulse" aria-hidden="true" />
                  Speaking
                </span>
              ) : (
                <span>Listening</span>
              )}
            </p>
          </div>

          {isLive && canShowScreen && (
            <>
              <ShareButton
                sharing={screen.sharing}
                disabled={screen.recording || screen.starting}
                onToggle={() => void screen.toggleShare()}
              />
              <RecordButton
                recording={screen.recording}
                elapsedMs={screen.elapsedMs}
                // A recording waiting for the computer can still be called off.
                disabled={screen.picking}
                onToggle={() => void screen.toggleRecording()}
              />
            </>
          )}
          {isLive && (
            <Button
              type="button"
              variant="ghost"
              size="icon"
              disabled={screen.recording}
              className={`size-9 rounded-full ${
                call.isMuted
                  ? 'bg-destructive/15 text-destructive hover:bg-destructive/25'
                  : 'bg-background/60 hover:bg-background'
              }`}
              onClick={call.toggleMute}
              title={call.isMuted ? 'Unmute your microphone' : 'Mute your microphone'}
              aria-label={call.isMuted ? 'Unmute microphone' : 'Mute microphone'}
              aria-pressed={call.isMuted}
              data-testid="voice-mute-button"
            >
              {call.isMuted ? <MicOff className="size-4" /> : <Mic className="size-4" />}
            </Button>
          )}
          <Button
            ref={endRef}
            type="button"
            size="icon"
            className="size-9 rounded-full bg-destructive text-white hover:bg-destructive/90"
            onClick={call.stop}
            title={isLive ? 'End the call' : 'Cancel the call'}
            aria-label={isLive ? 'End voice call' : 'Cancel voice call'}
            data-testid="voice-call-end"
          >
            <PhoneOff className="size-4" />
          </Button>
        </div>
        {(screen.stream || screen.error) && (
          <div className="flex flex-wrap items-start gap-3 px-2.5 pb-2.5">
            {screen.stream && <SharePreview stream={screen.stream} />}
            {screen.error && (
              <p role="alert" className="text-sm text-destructive">
                {screen.error}
              </p>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
