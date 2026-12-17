/** What a viewer knows about one computer, for its status line. */
export interface ComputerStatusFacts {
  /** The agent's name, as the reader knows it. */
  agentName: string;
  /** The computer's name, for a person at a remote computer. */
  computerName: string;
  connected: boolean;
  /** Whether the computer sends its screen. */
  sharing: boolean;
  hasScreen: boolean;
  ownControl: boolean;
  anotherController: boolean;
  secure?: boolean;
  controller?: string | null;
  paused?: boolean;
  /** Whether the agent uses the computer now. */
  working: boolean;
  /** Whether a help request waits for the reader. */
  waitingForYou: boolean;
}

export type ComputerStatusTone = 'off' | 'connecting' | 'live' | 'attention';

/** The status line under a computer's screen, and the colour of its dot. */
export function computerStatus(facts: ComputerStatusFacts): { label: string; tone: ComputerStatusTone } {
  const tone: ComputerStatusTone = !facts.sharing
    ? 'off'
    : facts.paused || (facts.waitingForYou && !facts.working)
      ? 'attention'
      : facts.hasScreen
        ? 'live'
        : 'connecting';
  const label = !facts.connected
    ? 'Not connected'
    : !facts.hasScreen
      ? facts.sharing
        ? 'Preparing your computer'
        : 'Screen not shared'
      : facts.ownControl
        ? facts.secure
          ? `You have control · ${facts.agentName} is stopped`
          : 'You have control'
        : facts.controller === 'local'
          ? `The person at ${facts.computerName} has control`
          : facts.anotherController
            ? 'Another viewer has control'
            : facts.paused
              ? 'Paused · Waiting for hand-back'
              : facts.working
                ? `${facts.agentName} is working`
                : facts.waitingForYou
                  ? 'Waiting for you'
                  : 'Ready';
  return { label, tone };
}

/** The dot's classes for each tone. */
export const STATUS_DOT: Record<ComputerStatusTone, string> = {
  off: 'bg-muted-foreground',
  connecting: 'bg-muted-foreground animate-pulse',
  live: 'bg-emerald-500',
  attention: 'bg-amber-500',
};
