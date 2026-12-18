/**
 * Why a link to the computer landed in the chat without opening it: the agent has no
 * computer, the help request it named is not one the chat can open, or the runtime could
 * not be asked.
 */
export type ComputerNotice = 'no-computers' | 'no-conversation' | 'help-gone' | 'unreachable';

/**
 * The chat's search: `?computer=<id>` opens that computer beside the chat, `?help=<id>` opens
 * that help request of the conversation, and `?notice=` says why neither could open.
 */
export interface ChatComputerSearch {
  computer?: string;
  help?: string;
  notice?: ComputerNotice;
}

const NOTICES: ComputerNotice[] = ['no-computers', 'no-conversation', 'help-gone', 'unreachable'];

export function chatComputerSearch(search: Record<string, unknown>): ChatComputerSearch {
  const text = (value: unknown) => (typeof value === 'string' && value ? value : undefined);
  const notice = NOTICES.find((item) => item === search.notice);
  return {
    ...(text(search.computer) ? { computer: text(search.computer) } : {}),
    ...(text(search.help) ? { help: text(search.help) } : {}),
    ...(notice ? { notice } : {}),
  };
}

/** What the chat says for a notice. */
export function computerNoticeText(notice: ComputerNotice, agentName: string): string {
  switch (notice) {
    case 'no-computers':
      return `No computers yet. A computer appears here when its computer client adds it. Run the published container image to give ${agentName} a desktop of its own.`;
    case 'no-conversation':
      return 'That help request belongs to a call with no conversation. Answer it in that call.';
    case 'help-gone':
      return 'That help request is no longer open.';
    case 'unreachable':
      return "Couldn't reach the computer to open that link. Try it again in a moment.";
  }
}
