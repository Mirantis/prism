// @vitest-environment jsdom
import { describe, it, expect, vi } from 'vitest';
import { createElement, type ReactNode } from 'react';
import { renderHook, waitFor } from '@testing-library/react';
import { QueryClient, QueryClientProvider, useQuery } from '@tanstack/react-query';
import type { ChatConnection, ChatListener } from '@/lib/chat-socket/chat-connection';
import { EXTENSIONS_QUERY_KEY, extensionPageQueryKey } from '@/lib/extensions';

const { writeComputerStatus } = vi.hoisted(() => ({ writeComputerStatus: vi.fn() }));
vi.mock('@/lib/agent-context', () => ({ useAgent: () => ({ agentId: 'agent-1', userId: 'user-1' }) }));
vi.mock('./use-computer-status', () => ({ useComputerStatusFeed: () => writeComputerStatus }));

const { useConversationFeed } = await import('./use-conversation-feed');
const { recentThreadsQueryKey } = await import('./use-recent-threads');

const never = () => new Promise<never>(() => {});

describe('the resync after a lost replay', () => {
  it('lets the chat events go once the chat is read again, while an extension page still renders', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    let listener: ChatListener | undefined;
    const connection = {
      listen: (l: ChatListener) => {
        listener = l;
        return () => {};
      },
    } as unknown as ChatConnection;
    const readRecents = vi.fn().mockResolvedValue([]);
    const readExtensions = vi.fn().mockResolvedValueOnce([]).mockImplementation(never);
    const renderPage = vi.fn().mockResolvedValueOnce({ title: 'Overview' }).mockImplementation(never);

    const { result } = renderHook(
      () => {
        useConversationFeed(connection);
        return [
          useQuery({ queryKey: recentThreadsQueryKey('agent-1'), queryFn: readRecents }),
          useQuery({ queryKey: EXTENSIONS_QUERY_KEY, queryFn: readExtensions }),
          useQuery({ queryKey: extensionPageQueryKey('charts', 'overview'), queryFn: renderPage }),
        ];
      },
      {
        wrapper: ({ children }: { children: ReactNode }) => createElement(QueryClientProvider, { client }, children),
      },
    );
    await waitFor(() => expect(result.current.every((query) => query.isSuccess)).toBe(true));

    const held = Symbol('held');
    const settled = await Promise.race([
      listener?.resync?.(),
      new Promise((resolve) => setTimeout(() => resolve(held), 100)),
    ]);

    expect(settled).not.toBe(held);
    expect(readRecents).toHaveBeenCalledTimes(2);
    expect(readExtensions).toHaveBeenCalledTimes(2);
    expect(renderPage).toHaveBeenCalledTimes(2);
  });
});

describe('a page event', () => {
  it('lets the read in flight finish, then reads the page once more for every event during it', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    let listener: ChatListener | undefined;
    const connection = {
      listen: (l: ChatListener) => {
        listener = l;
        return () => {};
      },
    } as unknown as ChatConnection;
    let finishSecondRead: (value: { title: string }) => void = () => {};
    const renderPage = vi
      .fn()
      .mockResolvedValueOnce({ title: 'first' })
      .mockImplementationOnce(() => new Promise((resolve) => (finishSecondRead = resolve)))
      .mockResolvedValue({ title: 'third' });

    const { result } = renderHook(
      () => {
        useConversationFeed(connection);
        return useQuery({ queryKey: extensionPageQueryKey('feed', 'inbox'), queryFn: renderPage });
      },
      {
        wrapper: ({ children }: { children: ReactNode }) => createElement(QueryClientProvider, { client }, children),
      },
    );
    await waitFor(() => expect(result.current.data).toEqual({ title: 'first' }));

    listener?.page?.({ extensionId: 'feed', page: 'inbox' });
    await waitFor(() => expect(renderPage).toHaveBeenCalledTimes(2));
    for (let i = 0; i < 3; i++) listener?.page?.({ extensionId: 'feed', page: 'inbox' });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(renderPage).toHaveBeenCalledTimes(2);

    finishSecondRead({ title: 'second' });
    await waitFor(() => expect(result.current.data).toEqual({ title: 'third' }));
    expect(renderPage).toHaveBeenCalledTimes(3);
  });

  it('waits for the read of a page the user left, then reads the page again when it opens', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    let listener: ChatListener | undefined;
    const connection = {
      listen: (l: ChatListener) => {
        listener = l;
        return () => {};
      },
    } as unknown as ChatConnection;
    let finishSecondRead: (value: { title: string }) => void = () => {};
    const renderPage = vi
      .fn()
      .mockResolvedValueOnce({ title: 'first' })
      .mockImplementationOnce(() => new Promise((resolve) => (finishSecondRead = resolve)))
      .mockResolvedValue({ title: 'third' });
    const wrapper = ({ children }: { children: ReactNode }) => createElement(QueryClientProvider, { client }, children);
    const openPage = () =>
      renderHook(() => useQuery({ queryKey: extensionPageQueryKey('feed', 'inbox'), queryFn: renderPage }), { wrapper });

    renderHook(() => useConversationFeed(connection), { wrapper });
    const page = openPage();
    await waitFor(() => expect(page.result.current.data).toEqual({ title: 'first' }));
    listener?.page?.({ extensionId: 'feed', page: 'inbox' });
    await waitFor(() => expect(renderPage).toHaveBeenCalledTimes(2));
    page.unmount();

    // `invalidateQueries` resolves at once for a page nobody shows, so a refresher that awaits it here loops in
    // microtasks and freezes the tab. The stop after 20 calls ends such a loop, so the test fails instead.
    const invalidate = client.invalidateQueries.bind(client);
    const invalidations = vi
      .spyOn(client, 'invalidateQueries')
      .mockImplementation((...args) => (invalidations.mock.calls.length > 20 ? new Promise(() => {}) : invalidate(...args)));
    listener?.page?.({ extensionId: 'feed', page: 'inbox' });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(invalidations).not.toHaveBeenCalled();

    // The page opens again before the read ends, and shows the read the event asked for.
    finishSecondRead({ title: 'second' });
    const reopened = openPage();
    await waitFor(() => expect(reopened.result.current.data).toEqual({ title: 'third' }));
    expect(renderPage).toHaveBeenCalledTimes(3);
  });
});
