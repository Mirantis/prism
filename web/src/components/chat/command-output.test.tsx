// @vitest-environment jsdom
import { afterEach, describe, expect, it, vi } from 'vitest';
import { cleanup, render } from '@testing-library/react';
import type { TranscriptMessage } from '@/lib/chat-socket/transcript';

const { mockGetThreadGoal, mockListGoals } = vi.hoisted(() => ({
  mockGetThreadGoal: vi.fn(),
  mockListGoals: vi.fn(),
}));

vi.mock('@/api/runtime-client', () => ({
  runtimeApi: { getThreadGoal: mockGetThreadGoal, listGoals: mockListGoals },
}));

import { COMMANDS, findExact } from './commands';
import ChatMessage from './ChatMessage';

const GOAL = {
  id: 'g1',
  threadId: 't1',
  objective: 'make the tests pass',
  status: 'active',
  tokenBudget: null,
  tokensUsed: 12,
  turnCount: 3,
  maxTurns: 100,
  stallCount: 0,
  lastReason: 'In progress.',
  originChannel: 'websocket',
  originChannelId: null,
  createdAt: '2026-06-23T00:00:00.000Z',
  updatedAt: '2026-06-23T00:00:00.000Z',
  completedAt: null,
};

/** Runs a command and renders its result as the chat shows a command's output: a SYSTEM note. */
async function renderOutput(name: string, args: string[]): Promise<string[]> {
  const content = await findExact(name)!.run({ args, rawArgs: args.join(' '), threadId: 't1' });
  const note: TranscriptMessage = {
    id: 'cmd-1',
    threadId: 't1',
    role: 'SYSTEM',
    content,
    triggeredBy: 'USER_INPUT',
    toolCalls: null,
    blocks: null,
    isCompacted: false,
    createdAt: '2026-06-23T00:00:00.000Z',
    attachments: null,
  };
  const { container } = render(
    <ChatMessage message={note} agentName="Prism" viewer={undefined} onOpenComputerHelp={vi.fn()} onRetry={vi.fn()} onEdit={vi.fn()} />,
  );
  return [...container.querySelectorAll('li')].map((li) => li.textContent ?? '');
}

describe('command output in the chat', () => {
  afterEach(cleanup);

  it('shows /help as one list item per command', async () => {
    const items = await renderOutput('/help', []);
    expect(items).toEqual(COMMANDS.map((c) => `${c.name} — ${c.description}`));
  });

  it('shows /goal status as one list item per field', async () => {
    mockGetThreadGoal.mockResolvedValue(GOAL);
    expect(await renderOutput('/goal', ['status'])).toEqual([
      'Goal: make the tests pass',
      'Status: active',
      'Turns: 3/100',
      'Tokens: 12 tokens',
      'Last: In progress.',
    ]);
  });

  it('shows /goal list as one list item per goal', async () => {
    mockListGoals.mockResolvedValue([GOAL, { ...GOAL, id: 'g2', objective: 'write the docs', status: 'stopped' }]);
    expect(await renderOutput('/goal', ['list'])).toEqual([
      '▶ [active] make the tests pass (3/100 turns)',
      '[stopped] write the docs (3/100 turns)',
    ]);
  });
});
