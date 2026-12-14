// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from 'vitest';
import { act, cleanup, render, screen } from '@testing-library/react';
import { focusManager, QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@testing-library/jest-dom/vitest';
import { ApiError } from '@/api/errors';
import { extensionPageQueryKey } from '@/lib/extensions';
import type { GeneratedUiBlock } from '@/types';

const { api, pages } = vi.hoisted(() => ({
  pages: vi.fn<() => unknown[]>(() => []),
  api: { getExtensionPage: vi.fn(), pressExtensionPageButton: vi.fn() },
}));
vi.mock('@/api/runtime-client', () => ({ runtimeApi: api }));
vi.mock('@/hooks/use-extension-pages', () => ({ useExtensionPages: pages }));

import { ExtensionPageView } from './extension-page-view';

const ui: GeneratedUiBlock = {
  type: 'generated_ui',
  version: 1,
  id: 'tool-activity:activity',
  root: 'card',
  elements: {
    card: { type: 'Card', props: {}, children: ['text'] },
    text: { type: 'Text', props: { text: 'Three tool calls' } },
  },
};

afterEach(() => {
  cleanup();
  focusManager.setFocused(undefined);
  vi.useRealTimers();
  pages.mockReset();
  vi.clearAllMocks();
});

describe('ExtensionPageView', () => {
  it('pauses hidden and slow reads, backs off after an error and stops on unmount', async () => {
    vi.useFakeTimers();
    pages.mockReturnValue([{ extensionId: 'tool-activity', name: 'activity', refreshSeconds: 1 }]);
    const client = new QueryClient({
      defaultOptions: { queries: { refetchOnWindowFocus: false } },
    });
    let fail!: (error: Error) => void;
    const slow = new Promise((_, reject) => {
      fail = reject;
    });
    api.getExtensionPage.mockResolvedValueOnce({ ui }).mockReturnValueOnce(slow).mockResolvedValueOnce({ ui });
    const view = render(
      <QueryClientProvider client={client}>
        <ExtensionPageView extensionId="tool-activity" page="activity" />
      </QueryClientProvider>,
    );
    const advance = (ms: number) =>
      act(async () => {
        await vi.advanceTimersByTimeAsync(ms);
      });
    focusManager.setFocused(false);
    await advance(3000);
    expect(api.getExtensionPage).toHaveBeenCalledTimes(1);
    focusManager.setFocused(true);
    await advance(3000);
    expect(api.getExtensionPage).toHaveBeenCalledTimes(2);
    fail(new Error('Offline'));
    await advance(2000);
    expect(screen.getByText('Three tool calls')).toBeVisible();
    expect(screen.getByRole('alert')).toHaveTextContent('Offline');
    expect(api.getExtensionPage).toHaveBeenCalledTimes(2);
    await advance(9100);
    expect(api.getExtensionPage).toHaveBeenCalledTimes(3);
    expect(screen.queryByRole('alert')).toBeNull();
    view.unmount();
    await advance(3000);
    expect(api.getExtensionPage).toHaveBeenCalledTimes(3);
  });

  it('lists the broken catalog rules under the banner of a page with an interval', async () => {
    pages.mockReturnValue([{ extensionId: 'tool-activity', name: 'activity', refreshSeconds: 60 }]);
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    api.getExtensionPage.mockResolvedValueOnce({ ui });
    render(
      <QueryClientProvider client={client}>
        <ExtensionPageView extensionId="tool-activity" page="activity" />
      </QueryClientProvider>,
    );
    expect(await screen.findByText('Three tool calls')).toBeInTheDocument();

    api.getExtensionPage.mockRejectedValueOnce(
      new ApiError('The extension drew a page that breaks the UI catalog’s rules.', {}, 422, {
        issues: ['elements.text.props.text: must be at least 1 character, not 0'],
      }),
    );
    await client.invalidateQueries({ queryKey: extensionPageQueryKey('tool-activity', 'activity') });

    expect(await screen.findByRole('alert')).toHaveTextContent('Showing the last update. The extension drew a page');
    expect(screen.getByText('elements.text.props.text: must be at least 1 character, not 0')).toBeInTheDocument();
    expect(screen.getByText('Three tool calls')).toBeInTheDocument();
  });

  it('reads a page no enabled extension declares again when the tab is shown', async () => {
    pages.mockReturnValue([{ extensionId: 'tool-activity', name: 'activity', refreshSeconds: 1 }]);
    const client = new QueryClient({
      defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } },
    });
    api.getExtensionPage
      .mockRejectedValueOnce(new ApiError('No enabled extension has this page.', {}, 404))
      .mockResolvedValueOnce({ ui });
    render(
      <QueryClientProvider client={client}>
        <ExtensionPageView extensionId="tool-activity" page="activity" />
      </QueryClientProvider>,
    );
    expect(await screen.findByRole('alert')).toHaveTextContent('No enabled extension has this page.');

    act(() => focusManager.setFocused(false));
    act(() => focusManager.setFocused(true));

    expect(await screen.findByText('Three tool calls')).toBeInTheDocument();
    expect(api.getExtensionPage).toHaveBeenCalledTimes(2);
  });

  it('shows a failed read in place of the page it read before', async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    api.getExtensionPage.mockResolvedValueOnce({ ui });
    render(
      <QueryClientProvider client={client}>
        <ExtensionPageView extensionId="tool-activity" page="activity" />
      </QueryClientProvider>,
    );
    expect(await screen.findByText('Three tool calls')).toBeInTheDocument();

    api.getExtensionPage.mockRejectedValueOnce(
      new ApiError('The extension drew a page that breaks the UI catalog’s rules.', {}, 422, {
        issues: ['elements.text.props.text: must be at least 1 character, not 0'],
      }),
    );
    await client.invalidateQueries({ queryKey: extensionPageQueryKey('tool-activity', 'activity') });

    expect(await screen.findByRole('alert')).toHaveTextContent('breaks the UI catalog’s rules');
    expect(screen.getByText('elements.text.props.text: must be at least 1 character, not 0')).toBeInTheDocument();
    expect(screen.queryByText('Three tool calls')).not.toBeInTheDocument();
  });
});
