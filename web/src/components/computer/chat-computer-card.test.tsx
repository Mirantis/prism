// @vitest-environment jsdom
import { cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import type { ComputerSummary } from '@/types';
import { ChatComputerCard } from './chat-computer-card';

const { useComputerScreen } = vi.hoisted(() => ({
  useComputerScreen: vi.fn((_options: { enabled: boolean; computerId?: string }) => ({
    clientId: null,
    state: null,
    screenRef: { current: null },
    hasScreen: true,
    lastFrame: null,
    message: null,
    sendInput: vi.fn(),
  })),
}));

vi.mock('@/hooks/use-computer-screen', () => ({ useComputerScreen }));

function computer(overrides: Partial<ComputerSummary> = {}): ComputerSummary {
  return {
    id: 'local',
    kind: 'local',
    name: 'Prism computer',
    connection: 'connected',
    platform: 'linux',
    clientVersion: null,
    display: { width: 1280, height: 800 },
    capabilities: [],
    problems: [],
    lastConnectedAt: null,
    lastSeenAt: null,
    owner: { threadId: 'thread-1', mode: 'chat' },
    controller: null,
    ...overrides,
  };
}

describe('chat computer card', () => {
  afterEach(() => {
    cleanup();
    useComputerScreen.mockClear();
  });

  it('streams the computer and opens it when pressed', () => {
    const onOpen = vi.fn();
    render(<ChatComputerCard computer={computer()} agentName="Prism" beside={null} onOpen={onOpen} />);

    expect(screen.getByText('Prism is using its computer')).toBeTruthy();
    expect(useComputerScreen).toHaveBeenLastCalledWith(
      expect.objectContaining({ enabled: true, computerId: 'local', preview: true }),
    );
    expect(screen.getByTestId('chat-computer-card-screen').getAttribute('data-has-screen')).toBe('true');

    fireEvent.click(screen.getByRole('button', { name: 'Open computer' }));
    expect(onOpen).toHaveBeenCalledWith('local');
  });

  it('names a remote computer by its name', () => {
    render(
      <ChatComputerCard
        computer={computer({ id: 'remote-1', kind: 'remote', name: 'Work laptop' })}
        agentName="Prism"
        beside={null}
        onOpen={vi.fn()}
      />,
    );
    expect(screen.getByText('Prism is using Work laptop')).toBeTruthy();
    expect(useComputerScreen).toHaveBeenLastCalledWith(expect.objectContaining({ computerId: 'remote-1' }));
  });

  it('leaves the stream to the panel while the panel shows the same computer', () => {
    render(<ChatComputerCard computer={computer()} agentName="Prism" beside="watch" onOpen={vi.fn()} />);
    expect(useComputerScreen).toHaveBeenLastCalledWith(expect.objectContaining({ enabled: false }));
    expect(screen.queryByTestId('chat-computer-card-screen')).toBeNull();
    expect(screen.getByText('Shown beside the chat')).toBeTruthy();
    expect((screen.getByRole('button', { name: 'Shown beside the chat' }) as HTMLButtonElement).disabled).toBe(true);
  });

  it('leaves the side of the window to a help request, and cannot open while it has it', () => {
    const onOpen = vi.fn();
    render(<ChatComputerCard computer={computer()} agentName="Prism" beside="help" onOpen={onOpen} />);
    expect(useComputerScreen).toHaveBeenLastCalledWith(expect.objectContaining({ enabled: false }));
    expect(screen.getByText('Computer help is open beside the chat')).toBeTruthy();
    const open = screen.getByRole('button', { name: 'Computer help is open beside the chat' }) as HTMLButtonElement;
    expect(open.disabled).toBe(true);
    fireEvent.click(open);
    expect(onOpen).not.toHaveBeenCalled();
  });
});
