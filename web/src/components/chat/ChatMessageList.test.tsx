// @vitest-environment jsdom
import { describe, it, expect, vi, beforeAll } from 'vitest';
import { render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@testing-library/jest-dom/vitest';
import ChatMessageList from './ChatMessageList';

beforeAll(() => {
  globalThis.ResizeObserver ??= class {
    observe() {}
    unobserve() {}
    disconnect() {}
  } as unknown as typeof ResizeObserver;
  Element.prototype.scrollIntoView ??= vi.fn();
});

const list = {
  messages: [],
  agentName: 'Prism',
  viewer: undefined,
  turnState: 'idle' as const,
  isLoading: false,
  hasOlder: false,
  isLoadingOlder: false,
  olderRetries: 0,
  onLoadOlder: vi.fn(),
  onOpenComputerHelp: vi.fn(),
  onOpenComputer: vi.fn(),
  helpPanelOpen: false,
  onRetry: vi.fn(),
  onEdit: vi.fn(),
};

describe('ChatMessageList', () => {
  it('shows the first words of a call on a conversation with no messages', () => {
    render(
      <QueryClientProvider client={new QueryClient()}>
        <ChatMessageList {...list} captions={{ user: { role: 'user', text: 'What time' } }} />
      </QueryClientProvider>,
    );
    expect(screen.getByTestId('voice-caption-user')).toHaveTextContent('What time');
  });
});
