// @vitest-environment jsdom
import { describe, it, expect, vi, afterEach } from 'vitest';
import { cleanup, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@testing-library/jest-dom/vitest';
import { ApiError } from '@/api/errors';
import { extensionPageQueryKey } from '@/lib/extensions';
import type { GeneratedUiBlock } from '@/types';

const { api } = vi.hoisted(() => ({
  api: { getExtensionPage: vi.fn(), pressExtensionPageButton: vi.fn() },
}));
vi.mock('@/api/runtime-client', () => ({ runtimeApi: api }));
vi.mock('@/hooks/use-extension-pages', () => ({ useExtensionPages: () => [] }));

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
  vi.clearAllMocks();
});

describe('ExtensionPageView', () => {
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
