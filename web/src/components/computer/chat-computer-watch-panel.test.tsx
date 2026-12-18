// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen, within } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ComputerHelp, ComputerStatus, ComputerSummary } from '@/types';
import { removeComputer } from '@/api/computer';
import { ChatComputerWatchPanel } from './chat-computer-watch-panel';

const CLIENT_ID = '00000000-0000-4000-8000-000000000001';

const { computerAction, computerRequest, viewer, audioOptions, screenViewProps } = vi.hoisted(() => ({
  computerAction: vi.fn(async (): Promise<unknown> => ({})),
  computerRequest: vi.fn(async (): Promise<unknown> => ({})),
  viewer: {
    state: null as ComputerStatus | null,
    computers: [] as ComputerSummary[] | undefined,
    hasScreen: true,
  },
  audioOptions: [] as boolean[],
  screenViewProps: vi.fn(),
}));

vi.mock('@/api/computer', () => ({
  computerAction,
  computerRequest,
  removeComputer: vi.fn(async () => undefined),
  renameComputer: vi.fn(async () => ({})),
}));
vi.mock('@tanstack/react-router', () => ({
  Link: ({
    params,
    search,
    children,
  }: {
    params: { threadId: string };
    search?: Record<string, string>;
    children: React.ReactNode;
  }) => <a href={`/chat/${params.threadId}${search ? `?${new URLSearchParams(search)}` : ''}`}>{children}</a>,
}));
vi.mock('@/hooks/use-computer-status', () => ({ useComputerStatus: () => ({ data: viewer.state }) }));
vi.mock('@/hooks/use-computers', () => ({ useComputers: () => ({ data: viewer.computers }) }));
vi.mock('@/hooks/use-computer-audio', () => ({
  useComputerAudio: (startMuted?: boolean) => {
    audioOptions.push(Boolean(startMuted));
    return { enabled: !startMuted, error: null, toggle: vi.fn(), enqueue: vi.fn() };
  },
}));
vi.mock('@/hooks/use-computer-screen', () => ({
  useComputerScreen: () => ({
    clientId: CLIENT_ID,
    state: viewer.state,
    screenRef: { current: null },
    hasScreen: viewer.hasScreen,
    lastFrame: null,
    message: null,
    sendInput: vi.fn(),
  }),
}));
vi.mock('@/components/voice/screen-view', () => ({
  ScreenView: (props: {
    controllable: boolean;
    canTakeControl: boolean;
    onTakeControl: () => Promise<boolean>;
    onRelease: () => void;
  }) => {
    screenViewProps(props);
    return (
      <div>
        <button onClick={() => void props.onTakeControl()}>Take control</button>
        <button onClick={props.onRelease}>Esc</button>
      </div>
    );
  },
}));

const idle: ComputerStatus = {
  available: true,
  running: true,
  starting: false,
  paused: false,
  secure: false,
  controller: null,
  owner: null,
  waiting: [],
  help: [],
};

const local: ComputerSummary = {
  id: 'local',
  kind: 'local',
  name: 'Agent computer',
  connection: 'connected',
  platform: 'linux',
  clientVersion: null,
  display: { width: 1920, height: 1080 },
  capabilities: ['screen', 'input', 'stream'],
  problems: [],
  lastConnectedAt: null,
  lastSeenAt: null,
  owner: null,
  controller: null,
};

const laptop: ComputerSummary = {
  ...local,
  id: 'laptop',
  kind: 'remote',
  name: 'Work laptop',
  platform: 'macos',
};

const onSelectComputer = vi.fn();
const onOpenHelp = vi.fn();

function renderPanel(onClosed = vi.fn(), onLayoutChange = vi.fn()) {
  const client = new QueryClient();
  const onResizingChange = vi.fn();
  const panel = () => (
    <QueryClientProvider client={client}>
      <ChatComputerWatchPanel
        computerId="local"
        agentName="Prism"
        threadId="thread-1"
        onSelectComputer={onSelectComputer}
        onOpenHelp={onOpenHelp}
        onClosed={onClosed}
        onLayoutChange={onLayoutChange}
        onResizingChange={onResizingChange}
      />
    </QueryClientProvider>
  );
  const { rerender, unmount } = render(panel());
  return { onClosed, onLayoutChange, unmount, rerender: () => rerender(panel()) };
}

async function settle() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(0);
  });
}

describe('chat computer watch panel', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(window, 'requestAnimationFrame').mockImplementation((callback) => {
      callback(0);
      return 1;
    });
    vi.spyOn(window, 'cancelAnimationFrame').mockImplementation(() => {});
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe() {}
        disconnect() {}
      },
    );
    computerAction.mockReset();
    computerAction.mockResolvedValue({});
    vi.mocked(removeComputer).mockClear();
    viewer.state = { ...idle };
    viewer.computers = [local];
    viewer.hasScreen = true;
    audioOptions.length = 0;
    onSelectComputer.mockClear();
    onOpenHelp.mockClear();
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    screenViewProps.mockClear();
  });

  it('opens beside the chat with sound off, and reports closed after it slides out', () => {
    const { onClosed, onLayoutChange } = renderPanel();

    const panel = screen.getByLabelText('Computer panel');
    expect(panel.getAttribute('data-state')).toBe('open');
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close computer panel' }));
    expect(onLayoutChange).toHaveBeenLastCalledWith('50vw');
    expect(screen.getByText("Prism's screen, live")).toBeTruthy();
    expect(screen.getByRole('status').textContent).toBe('Ready');
    expect(audioOptions.at(-1)).toBe(true);
    expect(screen.getByRole('button', { name: 'Play sound' }).getAttribute('aria-pressed')).toBe('false');
    expect(screenViewProps).toHaveBeenLastCalledWith(
      expect.objectContaining({ controllable: false, canTakeControl: true }),
    );

    fireEvent.click(screen.getByRole('button', { name: 'Close computer panel' }));
    expect(panel.getAttribute('data-state')).toBe('closed');
    expect(onLayoutChange).toHaveBeenLastCalledWith(null);
    expect(computerAction).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(1199));
    expect(onClosed).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(1));
    expect(onClosed).toHaveBeenCalledOnce();
  });

  it('answers a waiting request with a takeover, as its own Help does', async () => {
    const waiting: ComputerHelp = {
      type: 'computer_help',
      id: 'help-1',
      reason: 'Type the password',
      credentials: true,
      threadId: 'thread-1',
      status: 'waiting',
    };
    viewer.state = { ...idle, help: [waiting] };
    const { rerender } = renderPanel();

    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    await settle();
    expect(computerAction).toHaveBeenLastCalledWith('local', 'control', { clientId: CLIENT_ID, helpId: 'help-1' });

    viewer.state = { ...idle, help: [waiting], paused: true, secure: true, controller: CLIENT_ID };
    rerender();
    expect(screen.getByText(/You're helping with: Type the password$/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Esc' }));
    await settle();
    expect(computerRequest).toHaveBeenLastCalledWith('/help/help-1', { action: 'continue', clientId: CLIENT_ID });
  });

  it('answers the request of this conversation, not one of another web conversation', async () => {
    const elsewhere: ComputerHelp = {
      type: 'computer_help',
      id: 'help-2',
      reason: 'Approve the payment',
      threadId: 'thread-2',
      status: 'waiting',
    };
    const own: ComputerHelp = {
      type: 'computer_help',
      id: 'help-3',
      reason: 'Accept the cookie banner',
      threadId: 'thread-1',
      status: 'waiting',
    };
    viewer.state = { ...idle, help: [elsewhere, own] };
    const { rerender } = renderPanel();

    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    await settle();
    expect(computerAction).toHaveBeenLastCalledWith('local', 'control', { clientId: CLIENT_ID, helpId: 'help-3' });

    viewer.state = { ...idle, help: [elsewhere, own], paused: true, controller: CLIENT_ID };
    rerender();
    expect(screen.getByText(/You're helping with: Accept the cookie banner$/)).toBeTruthy();
    fireEvent.click(screen.getByRole('button', { name: 'Esc' }));
    await settle();
    expect(computerRequest).toHaveBeenLastCalledWith('/help/help-3', { action: 'continue', clientId: CLIENT_ID });
  });

  it('leaves a request of another web conversation to be answered there', async () => {
    const elsewhere: ComputerHelp = {
      type: 'computer_help',
      id: 'help-2',
      reason: 'Approve the payment',
      threadId: 'thread-2',
      status: 'waiting',
    };
    viewer.state = { ...idle, help: [elsewhere] };
    const { rerender } = renderPanel();

    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    await settle();
    expect(computerAction).toHaveBeenLastCalledWith('local', 'control', { clientId: CLIENT_ID });

    viewer.state = { ...idle, help: [elsewhere], paused: true, controller: CLIENT_ID };
    rerender();
    fireEvent.click(screen.getByRole('button', { name: 'Esc' }));
    await settle();
    expect(computerAction).toHaveBeenLastCalledWith('local', 'continue', { clientId: CLIENT_ID });
    expect(computerRequest).not.toHaveBeenCalledWith('/help/help-2', expect.anything());
  });

  it('takes the mouse and keyboard from the screen and hands them back with Esc', async () => {
    const { rerender } = renderPanel();

    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    await settle();
    expect(computerAction).toHaveBeenLastCalledWith('local', 'control', { clientId: CLIENT_ID });

    viewer.state = { ...idle, paused: true, controller: CLIENT_ID };
    rerender();
    expect(screen.getByRole('status').textContent).toBe('You have control');
    expect(screenViewProps).toHaveBeenLastCalledWith(expect.objectContaining({ controllable: true }));

    fireEvent.click(screen.getByRole('button', { name: 'Esc' }));
    await settle();
    expect(computerAction).toHaveBeenLastCalledWith('local', 'continue', { clientId: CLIENT_ID });
  });

  it('leaves the screen alone while someone else has control', () => {
    viewer.state = { ...idle, paused: true, controller: 'someone-else' };
    renderPanel();

    expect(screenViewProps).toHaveBeenLastCalledWith(
      expect.objectContaining({ controllable: false, canTakeControl: false }),
    );
    expect(screen.queryByRole('button', { name: /Return control/ })).toBeNull();
  });

  it('stops the agent’s task', async () => {
    viewer.state = { ...idle, owner: { id: 'chat-1', mode: 'chat' } };
    renderPanel();

    fireEvent.click(screen.getByRole('button', { name: 'Stop current task' }));
    await settle();
    expect(computerAction).toHaveBeenLastCalledWith('local', 'stop', { clientId: CLIENT_ID });
  });

  it('gives a paused computer back to the agent', async () => {
    viewer.state = { ...idle, paused: true };
    renderPanel();

    fireEvent.click(screen.getByRole('button', { name: /Return control/ }));
    await settle();
    expect(computerAction).toHaveBeenLastCalledWith('local', 'continue', { clientId: CLIENT_ID });
  });

  it('hands control back before it closes', async () => {
    viewer.state = { ...idle, paused: true, controller: CLIENT_ID };
    const { onLayoutChange } = renderPanel();
    const panel = screen.getByLabelText('Computer panel');

    fireEvent.click(screen.getByRole('button', { name: 'Close computer panel' }));
    await settle();
    expect(computerAction).toHaveBeenCalledWith('local', 'continue', { clientId: CLIENT_ID });
    expect(panel.getAttribute('data-state')).toBe('closed');
    expect(onLayoutChange).toHaveBeenLastCalledWith(null);
  });

  it('stays open with the reason when the hand-back fails', async () => {
    viewer.state = { ...idle, paused: true, controller: CLIENT_ID };
    computerAction.mockRejectedValueOnce(new Error('The computer did not answer.'));
    renderPanel();
    const panel = screen.getByLabelText('Computer panel');

    fireEvent.click(screen.getByRole('button', { name: 'Close computer panel' }));
    await settle();
    expect(panel.getAttribute('data-state')).toBe('open');
    expect(screen.getByRole('alert').textContent).toBe('The computer did not answer.');
  });

  it('hands control back when it goes without its close button', async () => {
    viewer.state = { ...idle, paused: true, controller: CLIENT_ID };
    const { unmount } = renderPanel();

    unmount();
    await settle();
    expect(computerAction).toHaveBeenCalledOnce();
    expect(computerAction).toHaveBeenCalledWith('local', 'continue', { clientId: CLIENT_ID });
  });

  it('hands back a takeover the screen has not reported yet', async () => {
    const { unmount } = renderPanel();

    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    await settle();
    unmount();
    await settle();
    expect(computerAction).toHaveBeenLastCalledWith('local', 'continue', { clientId: CLIENT_ID });
  });

  it('leaves the computer alone on the way out when the reader did not hold it', async () => {
    const { unmount } = renderPanel();

    unmount();
    await settle();
    expect(computerAction).not.toHaveBeenCalled();
  });

  it('keeps the screen from taking control while it slides out', () => {
    renderPanel();

    fireEvent.click(screen.getByRole('button', { name: 'Close computer panel' }));
    expect(screenViewProps).toHaveBeenLastCalledWith(
      expect.objectContaining({ controllable: false, canTakeControl: false }),
    );
  });

  it('shows sound only once the list says the computer is the agent’s own', () => {
    viewer.computers = [];
    const { rerender } = renderPanel();
    expect(screen.queryByRole('button', { name: /sound/i })).toBeNull();

    viewer.computers = [local];
    rerender();
    expect(screen.getByRole('button', { name: 'Play sound' })).toBeTruthy();
  });

  it('closes when a takeover the screen never reported cannot be handed back', async () => {
    renderPanel();
    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    await settle();
    computerAction.mockRejectedValueOnce(new Error('Another viewer has control.'));

    fireEvent.click(screen.getByRole('button', { name: 'Close computer panel' }));
    await settle();
    expect(screen.getByLabelText('Computer panel').getAttribute('data-state')).toBe('closed');
  });

  it('shows the screen coming while the list of computers loads', () => {
    viewer.computers = undefined;
    viewer.hasScreen = false;
    renderPanel();
    expect(screen.getByRole('status').textContent).toBe('Preparing your computer');
  });

  it('lists a lone remote computer, so it can be renamed or removed', () => {
    viewer.computers = [{ ...laptop, id: 'local' }];
    renderPanel();
    expect(screen.getByRole('button', { name: 'Remove Work laptop' })).toBeTruthy();
  });

  it('gives back a computer the reader holds before removing it, and closes once none is left', async () => {
    viewer.computers = [{ ...laptop, id: 'local' }];
    viewer.state = { ...idle, paused: true, controller: CLIENT_ID };
    renderPanel();
    const panel = screen.getByLabelText('Computer panel');

    fireEvent.click(screen.getByRole('button', { name: 'Remove Work laptop' }));
    await settle();
    fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
    await settle();
    await settle();
    expect(computerAction).toHaveBeenCalledWith('local', 'continue', { clientId: CLIENT_ID });
    expect(removeComputer).toHaveBeenCalledWith('local');
    expect(computerAction.mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(removeComputer).mock.invocationCallOrder[0]!);
    expect(panel.getAttribute('data-state')).toBe('closed');
  });

  it('keeps a held computer when it cannot be given back', async () => {
    viewer.computers = [{ ...laptop, id: 'local' }];
    viewer.state = { ...idle, paused: true, controller: CLIENT_ID };
    computerAction.mockRejectedValueOnce(new Error('The computer did not answer.'));
    renderPanel();

    fireEvent.click(screen.getByRole('button', { name: 'Remove Work laptop' }));
    await settle();
    fireEvent.click(screen.getByRole('button', { name: 'Delete' }));
    await settle();
    expect(removeComputer).not.toHaveBeenCalled();
    expect(screen.getByLabelText('Computer panel').getAttribute('data-state')).toBe('open');
  });

  it('lists the computers to choose from when there is more than one', () => {
    const { rerender } = renderPanel();
    expect(screen.queryByLabelText('Computers')).toBeNull();

    viewer.computers = [local, laptop];
    rerender();
    fireEvent.click(screen.getByRole('button', { name: /^Work laptop/ }));
    expect(onSelectComputer).toHaveBeenCalledWith('laptop');
    expect(screen.getByRole('button', { name: 'Rename Work laptop' })).toBeTruthy();
    expect(screen.getByRole('button', { name: 'Remove Work laptop' })).toBeTruthy();
  });

  it('keeps the shown computer while the reader holds it', () => {
    viewer.computers = [local, laptop];
    viewer.state = { ...idle, paused: true, controller: CLIENT_ID };
    renderPanel();

    const other = screen.getByRole('button', { name: /^Work laptop/ });
    expect((other as HTMLButtonElement).disabled).toBe(true);
  });

  it('counts the runs waiting for the computer, and links to the conversation using it', () => {
    viewer.state = {
      ...idle,
      owner: { id: 'chat-2', threadId: 'thread-2', mode: 'chat' },
      waiting: [
        { id: 'goal-1', mode: 'goal' },
        { id: 'chat-3', threadId: 'thread-3', mode: 'chat' },
      ],
    };
    renderPanel();

    expect(screen.getByRole('status').textContent).toContain('2 waiting');
    expect(screen.getByRole('link', { name: 'Open conversation' }).getAttribute('href')).toBe('/chat/thread-2');
  });

  it('has no conversation link while this conversation uses the computer', () => {
    viewer.state = { ...idle, owner: { id: 'chat-1', threadId: 'thread-1', mode: 'chat' } };
    renderPanel();
    expect(screen.queryByRole('link', { name: 'Open conversation' })).toBeNull();
  });

  it('lists the waiting help requests: another web conversation’s open there, the rest here', () => {
    const help = (over: Partial<ComputerHelp>): ComputerHelp => ({
      type: 'computer_help',
      id: 'help-1',
      reason: 'Sign in to the mail site',
      threadId: 'thread-1',
      status: 'waiting',
      ...over,
    });
    viewer.state = {
      ...idle,
      help: [
        help({}),
        help({ id: 'help-2', reason: 'Approve the device', threadId: 'thread-2' }),
        help({ id: 'help-3', reason: 'Type the password', credentials: true }),
        help({ id: 'help-4', reason: 'Answered already', status: 'continued' }),
        help({ id: 'help-5', reason: 'Confirm the export', threadId: 'slack-thread', originChannel: 'slack' }),
      ],
    };
    renderPanel();

    const list = within(screen.getByLabelText('Waiting help requests'));
    expect(list.getByText('Waiting for you · 4')).toBeTruthy();
    expect(list.getByRole('link', { name: 'Open conversation' }).getAttribute('href')).toBe(
      '/chat/thread-2?help=help-2&computer=local',
    );
    // This conversation's, its sign-in and a channel's all open beside this chat.
    const buttons = list.getAllByRole('button', { name: 'Help' });
    expect(buttons).toHaveLength(3);
    for (const button of buttons) fireEvent.click(button);
    expect(onOpenHelp.mock.calls.map(([opened]) => opened.id)).toEqual(['help-1', 'help-3', 'help-5']);
    expect(list.queryByText('Answered already')).toBeNull();
  });
});
