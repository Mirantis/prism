import AgentAvatar from './agent-avatar';

/** The agent's words in progress in a call: dark as the person hears them, faint before. */
export default function AgentCaption({ text, heard, agentName }: { text: string; heard?: number; agentName: string }) {
  // Counted in code points, as the runtime counts them.
  const characters = Array.from(text);
  const split = Math.min(heard ?? characters.length, characters.length);
  return (
    <div className="flex gap-3" data-testid="voice-caption-agent">
      <AgentAvatar className="mt-0.5" />
      <div className="min-w-0 flex-1 space-y-2">
        <div className="flex h-7 items-center">
          <span className="text-sm font-medium text-strong">{agentName}</span>
        </div>
        <div className="rounded-2xl rounded-tl-md bg-muted px-4 py-3 text-[15px] leading-relaxed break-words">
          <span className="text-foreground">{characters.slice(0, split).join('')}</span>
          <span className="text-muted-foreground" data-testid="voice-caption-unheard">
            {characters.slice(split).join('')}
          </span>
        </div>
      </div>
    </div>
  );
}
