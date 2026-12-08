// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { render, screen, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import '@testing-library/jest-dom/vitest';
import type { SpendTotals, ThreadSpendDetail } from '@/types';

const { mockThread } = vi.hoisted(() => ({ mockThread: vi.fn() }));

vi.mock('@/api/runtime-client', () => ({ runtimeApi: { spendingThread: mockThread } }));
vi.mock('@/lib/agent-context', () => ({
  useAgent: () => ({ agentId: 'agent-1', userId: 'user-1', name: 'Test Agent' }),
}));

import { SpendingThreadSheet } from './spending-thread-sheet';

function totals(costUsd: number, calls: number): SpendTotals {
  return { costUsd, calls, unpricedCalls: 0, inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheWriteTokens: 0 };
}

function detail(unattributed: SpendTotals | null): ThreadSpendDetail {
  return {
    threadId: 'thread-1',
    title: 'Nightly report',
    opensInChat: false,
    ...totals(66.28, 124),
    byKind: [],
    byCategory: [],
    byModel: [],
    byPurpose: [],
    requests: [
      { requestId: 'run-1', kind: 'cron', preview: null, firstCallAt: '2026-12-08T02:00:00.000Z', ...totals(0.44, 4) },
    ],
    unattributed,
  };
}

function renderSheet() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  render(
    <QueryClientProvider client={client}>
      <SpendingThreadSheet threadId="thread-1" onClose={() => {}} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  mockThread.mockReset();
});

describe('SpendingThreadSheet', () => {
  it('shows the cost no request is recorded for as a row of its own, so the rows add up to the header', async () => {
    mockThread.mockResolvedValue(detail(totals(65.84, 120)));
    renderSheet();

    expect(await screen.findByText('$66.28 across 1 request')).toBeInTheDocument();
    const row = screen.getByTestId('spending-unattributed');
    expect(within(row).getByText('Not linked to a request')).toBeInTheDocument();
    expect(within(row).getByText('120 calls')).toBeInTheDocument();
    expect(within(row).getByText('$65.84')).toBeInTheDocument();
    expect(within(screen.getByTestId('spending-request')).getByText('$0.44')).toBeInTheDocument();
  });

  it('counts the calls with no price in that row', async () => {
    mockThread.mockResolvedValue(detail({ ...totals(0, 3), unpricedCalls: 3 }));
    renderSheet();

    const row = await screen.findByTestId('spending-unattributed');
    expect(within(row).getByText('3 calls · 3 with no price')).toBeInTheDocument();
  });

  it('shows no such row when every call has a request', async () => {
    mockThread.mockResolvedValue({ ...detail(null), ...totals(0.44, 4) });
    renderSheet();

    expect(await screen.findByText('$0.44 across 1 request')).toBeInTheDocument();
    expect(screen.queryByTestId('spending-unattributed')).not.toBeInTheDocument();
  });
});
