// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { ChatComputerWatchPanel } from './chat-computer-watch-panel';

vi.mock('@/hooks/use-computer-screen', () => ({
  useComputerScreen: () => ({
    clientId: '00000000-0000-4000-8000-000000000001',
    state: null,
    screenRef: { current: null },
    hasScreen: true,
    lastFrame: null,
    message: null,
    sendInput: vi.fn(),
  }),
}));

const { screenViewProps } = vi.hoisted(() => ({ screenViewProps: vi.fn() }));
vi.mock('@/components/voice/screen-view', () => ({
  ScreenView: (props: { controllable: boolean; canTakeControl: boolean }) => {
    screenViewProps(props);
    return <div>Screen</div>;
  },
}));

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
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    screenViewProps.mockClear();
  });

  it('opens beside the chat view-only, and reports closed after it slides out', () => {
    const onClosed = vi.fn();
    const onLayoutChange = vi.fn();
    render(
      <ChatComputerWatchPanel
        computerId="local"
        agentName="Prism"
        onClosed={onClosed}
        onLayoutChange={onLayoutChange}
        onResizingChange={vi.fn()}
      />,
    );

    const panel = screen.getByLabelText('Computer panel');
    expect(panel.getAttribute('data-state')).toBe('open');
    expect(document.activeElement).toBe(screen.getByRole('button', { name: 'Close computer panel' }));
    expect(onLayoutChange).toHaveBeenLastCalledWith('50vw');
    expect(screen.getByText("Prism's screen, live")).toBeTruthy();
    expect(screenViewProps).toHaveBeenLastCalledWith(
      expect.objectContaining({ controllable: false, canTakeControl: false }),
    );

    fireEvent.click(screen.getByRole('button', { name: 'Close computer panel' }));
    expect(panel.getAttribute('data-state')).toBe('closed');
    expect(onLayoutChange).toHaveBeenLastCalledWith(null);
    act(() => vi.advanceTimersByTime(1199));
    expect(onClosed).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(1));
    expect(onClosed).toHaveBeenCalledOnce();
  });
});
