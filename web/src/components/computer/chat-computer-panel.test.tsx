// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { StrictMode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ComputerHelp, ComputerStatus } from '@/types';
import { ChatComputerPanel } from './chat-computer-panel';

const { computerRequest, computerAction, state } = vi.hoisted(() => ({
  computerRequest: vi.fn(async () => ({})),
  computerAction: vi.fn(async () => ({})),
  state: { status: null as ComputerStatus | null },
}));

vi.mock('@/api/computer', () => ({ computerRequest, computerAction }));
vi.mock('@/hooks/use-computer-status', () => ({
  useComputerStatus: () => ({ data: state.status }),
  useCurrentHelp: (requests: ComputerHelp[]) =>
    requests.map((request) => state.status?.help?.find((item) => item.id === request.id) ?? request),
}));
vi.mock('@/hooks/use-computer-screen', () => ({
  useComputerScreen: () => ({
    clientId: '00000000-0000-4000-8000-000000000001',
    state: state.status,
    screenRef: { current: null },
    hasScreen: true,
    lastFrame: null,
    message: null,
    sendInput: vi.fn(),
  }),
}));
vi.mock('@/components/voice/screen-view', () => ({
  ScreenView: ({
    onTakeControl,
    onRelease,
  }: {
    onTakeControl: () => Promise<boolean>;
    onRelease: () => void;
  }) => (
    <div>
      <button onClick={() => void onTakeControl()}>Take control</button>
      <button onClick={onRelease}>Release control</button>
    </div>
  ),
}));
vi.mock('./computer-help-card', () => ({
  ComputerHelpCard: ({ help }: { help: ComputerHelp }) => (
    <div aria-label="Computer help">Help {help.id}</div>
  ),
}));

const help: ComputerHelp = {
  type: 'computer_help',
  id: '00000000-0000-4000-8000-000000000002',
  reason: 'Sign in',
  status: 'waiting',
};

function status(helpStatus: ComputerHelp['status']): ComputerStatus {
  return {
    available: true,
    running: true,
    starting: false,
    paused: false,
    secure: false,
    controller: null,
    owner: null,
    waiting: [],
    help: [{ ...help, status: helpStatus }],
  };
}

describe('chat computer panel', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    computerRequest.mockClear();
    computerAction.mockClear();
    state.status = status('waiting');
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
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it('opens at 50% width, controls the request, and closes after 1.2 seconds', async () => {
    const queryClient = new QueryClient();
    const view = render(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[help]} />
      </QueryClientProvider>,
    );

    const panel = screen.getByLabelText('Computer help panel');
    expect(panel.getAttribute('data-state')).toBe('open');
    expect(panel.style.width).toBe('50vw');
    expect(panel.className).toContain('transition-transform');
    expect(panel.style.transitionDuration).toBe('1200ms');
    expect(panel.className).not.toContain('opacity');

    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    await act(async () => {});
    expect(computerAction).toHaveBeenCalledWith('local', 'control', {
      clientId: '00000000-0000-4000-8000-000000000001',
      helpId: help.id,
    });

    fireEvent.click(screen.getByRole('button', { name: 'Release control' }));
    await act(async () => {});
    expect(computerRequest).toHaveBeenCalledWith(`/help/${help.id}`, {
      action: 'continue',
      clientId: '00000000-0000-4000-8000-000000000001',
    });

    state.status = status('continued');
    view.rerender(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[help]} />
      </QueryClientProvider>,
    );
    expect(panel.getAttribute('data-state')).toBe('closed');
    expect(panel.style.width).toBe('50vw');
    expect(panel.className).toContain('translate-x-full');
    act(() => vi.advanceTimersByTime(1199));
    expect(screen.queryByLabelText('Computer help panel')).not.toBeNull();
    act(() => vi.advanceTimersByTime(1));
    expect(screen.queryByLabelText('Computer help panel')).toBeNull();
  });

  it('supports keyboard resizing', () => {
    const queryClient = new QueryClient();
    render(
      <div style={{ width: 1000 }}>
        <QueryClientProvider client={queryClient}>
          <ChatComputerPanel requests={[help]} />
        </QueryClientProvider>
      </div>,
    );
    const panel = screen.getByLabelText('Computer help panel');
    Object.defineProperty(panel, 'offsetWidth', { configurable: true, value: 600 });
    vi.spyOn(panel.parentElement!, 'getBoundingClientRect').mockReturnValue({
      width: 1000,
    } as DOMRect);

    fireEvent.keyDown(screen.getByRole('button', { name: 'Resize computer panel' }), {
      key: 'ArrowLeft',
    });
    expect(panel.style.width).toBe('632px');
  });

  it('closes from the header and reopens from history', () => {
    const queryClient = new QueryClient();
    const view = render(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[help]} />
      </QueryClientProvider>,
    );

    fireEvent.click(screen.getByRole('button', { name: 'Close computer panel' }));
    expect(screen.getByLabelText('Computer help panel').getAttribute('data-state')).toBe(
      'closed',
    );
    act(() => vi.advanceTimersByTime(1200));
    expect(screen.queryByLabelText('Computer help panel')).toBeNull();

    view.rerender(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel
          requests={[help]}
          reopenRequest={{ id: help.id, token: 1 }}
        />
      </QueryClientProvider>,
    );
    expect(screen.getByLabelText('Computer help panel').getAttribute('data-state')).toBe(
      'open',
    );
  });

  it('hands control back before closing and reopens despite a stale screen frame', async () => {
    const queryClient = new QueryClient();
    const view = render(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[help]} />
      </QueryClientProvider>,
    );

    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    await act(async () => {});
    state.status = {
      ...status('waiting'),
      paused: true,
      controller: '00000000-0000-4000-8000-000000000001',
    };
    view.rerender(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[help]} />
      </QueryClientProvider>,
    );

    fireEvent.click(screen.getByRole('button', { name: 'Close computer panel' }));
    await act(async () => {});
    expect(computerAction).toHaveBeenCalledWith('local', 'continue', {
      clientId: '00000000-0000-4000-8000-000000000001',
    });
    expect(screen.getByLabelText('Computer help panel').getAttribute('data-state')).toBe('closed');
    act(() => vi.advanceTimersByTime(1200));
    expect(screen.queryByLabelText('Computer help panel')).toBeNull();

    view.rerender(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[help]} reopenRequest={{ id: help.id, token: 1 }} />
      </QueryClientProvider>,
    );
    expect(screen.getByLabelText('Computer help panel').getAttribute('data-state')).toBe('open');
  });

  it('keeps the panel open when hand-back fails', async () => {
    const queryClient = new QueryClient();
    const view = render(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[help]} />
      </QueryClientProvider>,
    );
    state.status = {
      ...status('waiting'),
      paused: true,
      controller: '00000000-0000-4000-8000-000000000001',
    };
    view.rerender(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[help]} />
      </QueryClientProvider>,
    );
    computerAction.mockRejectedValueOnce(new Error('Could not return control'));

    fireEvent.click(screen.getByRole('button', { name: 'Close computer panel' }));
    await act(async () => {});
    expect(screen.getByLabelText('Computer help panel').getAttribute('data-state')).toBe('open');
    expect(screen.getByRole('alert').textContent).toContain('Could not return control');
  });

  it('reports pointer resizing so the composer can follow without a transition', () => {
    const onResizingChange = vi.fn();
    const queryClient = new QueryClient();
    render(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[help]} onResizingChange={onResizingChange} />
      </QueryClientProvider>,
    );
    const handle = screen.getByRole('button', { name: 'Resize computer panel' });
    Object.defineProperty(handle, 'setPointerCapture', { value: vi.fn() });
    fireEvent.pointerDown(handle, { pointerId: 1, clientX: 500 });
    expect(onResizingChange).toHaveBeenCalledWith(true);
    fireEvent.pointerUp(handle, { pointerId: 1 });
    expect(onResizingChange).toHaveBeenLastCalledWith(false);
  });

  it('reopens an older waiting request from its history marker', () => {
    const older = { ...help, id: '00000000-0000-4000-8000-000000000003' };
    const newer = { ...help, id: '00000000-0000-4000-8000-000000000004' };
    state.status = { ...status('waiting'), help: [older, newer] };
    const queryClient = new QueryClient();
    const view = render(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[older, newer]} />
      </QueryClientProvider>,
    );

    expect(screen.getByLabelText('Computer help').textContent).toContain(newer.id);
    view.rerender(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel
          requests={[older, newer]}
          reopenRequest={{ id: older.id, token: 1 }}
        />
      </QueryClientProvider>,
    );

    expect(screen.getByLabelText('Computer help').textContent).toContain(older.id);
    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    expect(computerAction).toHaveBeenCalledWith('local', 'control', {
      clientId: '00000000-0000-4000-8000-000000000001',
      helpId: older.id,
    });
  });

  it('keeps the next waiting request open when the displayed request finishes', () => {
    const older = { ...help, id: '00000000-0000-4000-8000-000000000003' };
    const newer = { ...help, id: '00000000-0000-4000-8000-000000000004' };
    state.status = { ...status('waiting'), help: [older, newer] };
    const queryClient = new QueryClient();
    const view = render(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[older, newer]} />
      </QueryClientProvider>,
    );

    expect(screen.getByLabelText('Computer help').textContent).toContain(newer.id);
    state.status = {
      ...state.status,
      help: [older, { ...newer, status: 'continued' }],
    };
    view.rerender(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[older, newer]} />
      </QueryClientProvider>,
    );

    act(() => vi.advanceTimersByTime(1200));
    expect(screen.getByLabelText('Computer help').textContent).toContain(older.id);
    expect(screen.getByLabelText('Computer help panel').getAttribute('data-state')).toBe('open');
  });

  it('keeps control and release on the request that took control', async () => {
    const older = { ...help, id: '00000000-0000-4000-8000-000000000003' };
    const newer = { ...help, id: '00000000-0000-4000-8000-000000000004' };
    state.status = { ...status('waiting'), help: [older, newer] };
    const queryClient = new QueryClient();
    const view = render(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel requests={[older, newer]} />
      </QueryClientProvider>,
    );

    fireEvent.click(screen.getByRole('button', { name: 'Take control' }));
    await act(async () => {});
    state.status = {
      ...state.status,
      controller: '00000000-0000-4000-8000-000000000001',
    };
    view.rerender(
      <QueryClientProvider client={queryClient}>
        <ChatComputerPanel
          requests={[older, newer]}
          reopenRequest={{ id: older.id, token: 1 }}
        />
      </QueryClientProvider>,
    );

    expect(screen.getByLabelText('Computer help').textContent).toContain(newer.id);
    fireEvent.click(screen.getByRole('button', { name: 'Release control' }));
    await act(async () => {});
    expect(computerRequest).toHaveBeenCalledWith(`/help/${newer.id}`, {
      action: 'continue',
      clientId: '00000000-0000-4000-8000-000000000001',
    });
  });

  it('opens when Strict Mode cancels the first animation frame', () => {
    const frames = new Map<number, FrameRequestCallback>();
    let frameId = 0;
    vi.mocked(window.requestAnimationFrame).mockImplementation((callback) => {
      frameId += 1;
      frames.set(frameId, callback);
      return frameId;
    });
    vi.mocked(window.cancelAnimationFrame).mockImplementation((id) => {
      frames.delete(id);
    });
    const queryClient = new QueryClient();

    render(
      <StrictMode>
        <QueryClientProvider client={queryClient}>
          <ChatComputerPanel requests={[help]} />
        </QueryClientProvider>
      </StrictMode>,
    );

    expect(frames.size).toBe(1);
    act(() => frames.forEach((callback) => callback(0)));
    expect(screen.getByLabelText('Computer help panel').getAttribute('data-state')).toBe(
      'open',
    );
  });
});
