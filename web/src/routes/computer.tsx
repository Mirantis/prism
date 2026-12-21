import { createFileRoute, redirect } from '@tanstack/react-router';
import { computerLinkDestination, type ComputerLinkSearch } from '@/lib/computer-link';

/**
 * The address help requests link to. A request opens in its conversation, and a bare link
 * opens the named computer, or the agent's own, beside the chat.
 */
export const Route = createFileRoute('/computer')({
  validateSearch: (search: Record<string, unknown>): ComputerLinkSearch => ({
    ...(typeof search.help === 'string' ? { help: search.help } : {}),
    ...(typeof search.computer === 'string' ? { computer: search.computer } : {}),
  }),
  beforeLoad: async ({ search }) => {
    const target = await computerLinkDestination(search);
    if (target.threadId) {
      throw redirect({
        to: '/chat/$threadId',
        params: { threadId: target.threadId },
        search: target.search,
        replace: true,
      });
    }
    throw redirect({ to: '/chat', search: target.search, replace: true });
  },
});
