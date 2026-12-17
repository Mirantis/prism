// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ComputerStatus, ComputerSummary } from '@/types';
import { ChatComputerWatchPanel } from './chat-computer-watch-panel';

const CLIENT_ID = '00000000-0000-4000-8000-000000000001';

const { computerAction, viewer, audioOptions, screenViewProps } = vi.hoisted(() => ({
  computerAction: vi.fn(async (): Promise<unknown> => ({})),
  viewer: {
    state: null as ComputerStatus | null,
    computers: [] as ComputerSummary[] | undefined,
    hasScreen: true,
  },
  audioOptions: [] as boolean[],
  screenViewProps: vi.fn(),
}));

vi.mock('@/api/computer', () => ({ computerAction, computerRequest: vi.fn() }));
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

function renderPanel(onClosed = vi.fn(), onLayoutChange = vi.fn()) {
  const client = new QueryClient();
  const onResizingChange = vi.fn();
  const panel = () => (
    <QueryClientProvider client={client}>
      <ChatComputerWatchPanel
        computerId="local"
        agentName="Prism"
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
    viewer.state = { ...idle };
    viewer.computers = [local];
    viewer.hasScreen = true;
    audioOptions.length = 0;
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
});
