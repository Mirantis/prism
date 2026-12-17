import type { VoiceCaptions as Captions } from '@/hooks/use-voice-call';
import AgentCaption from './agent-caption';

/**
 * The words of a call still being said, at the end of the conversation they will join.
 * The agent's words show dark as the person hears them and faint before that.
 */
export default function VoiceCaptions({ captions, agentName }: { captions: Captions; agentName: string }) {
  const { user, agent } = captions;
  return (
    <>
      {user?.text && (
        <div className="flex justify-end" data-testid="voice-caption-user">
          <div className="max-w-[85%] rounded-2xl rounded-br-md bg-primary/60 px-4 py-2.5 text-[15px] text-primary-foreground">
            {user.text}
          </div>
        </div>
      )}
      {agent?.text && <AgentCaption text={agent.text} heard={agent.heard} agentName={agentName} />}
    </>
  );
}
