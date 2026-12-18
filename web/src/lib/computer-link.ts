import { fetchComputerStatus, listComputers } from '@/api/computer';
import type { ChatComputerSearch } from '@/lib/chat-computer-search';
import { LOCAL_COMPUTER_ID, webThreadId, type ComputerSummary } from '@/types';

/** The search of a link to the computer, as agent messages and other clients write it. */
export interface ComputerLinkSearch {
  help?: string;
  computer?: string;
}

/**
 * Where a link to the computer opens in the chat: a waiting help request in its web
 * conversation, or beside the latest one when it has none, else the named computer, the agent's own, or the first listed, with a notice when the link
 * cannot open what it names. A failed read gives the `unreachable` notice, so only a real
 * miss reads as gone.
 */
export async function computerLinkDestination({
  help,
  computer,
}: ComputerLinkSearch): Promise<{ threadId?: string; search: ChatComputerSearch }> {
  let computers: ComputerSummary[];
  try {
    computers = (await listComputers()).computers;
  } catch {
    return { search: { notice: 'unreachable' } };
  }
  if (computers.length === 0) return { search: { notice: 'no-computers' } };
  const shown =
    computers.find((item) => item.id === computer) ??
    computers.find((item) => item.id === LOCAL_COMPUTER_ID) ??
    computers[0];
  if (!help) return { search: { computer: shown.id } };

  // Each computer lists its own requests; the named one is read first.
  let unread = false;
  for (const item of [shown, ...computers.filter((other) => other !== shown)]) {
    const status = await fetchComputerStatus(item.id).catch(() => {
      unread = true;
      return undefined;
    });
    const request = status?.help?.find((entry) => entry.id === help && entry.status === 'waiting');
    if (!request) continue;
    // A request with no web conversation opens beside the latest one.
    const threadId = webThreadId(request);
    return threadId ? { threadId, search: { help, computer: item.id } } : { search: { help, computer: item.id } };
  }
  return { search: { computer: shown.id, notice: unread ? 'unreachable' : 'help-gone' } };
}
