// @vitest-environment jsdom
import { beforeEach, describe, it, expect, vi } from 'vitest';
import { cleanup, render, screen, fireEvent } from '@testing-library/react';
import '@testing-library/jest-dom/vitest';
import type { VoiceCall } from '@/hooks/use-voice-call';
import type { ComputerSummary } from '@/types';

const { computers, callScreen } = vi.hoisted(() => ({
  computers: { data: [] as Pick<ComputerSummary, 'id' | 'kind'>[] | undefined },
  callScreen: {
    sharing: false,
    stream: null as MediaStream | null,
    recording: false,
    picking: false,
    starting: false,
    elapsedMs: 0,
    error: null as string | null,
    toggleShare: vi.fn(async () => {}),
    toggleRecording: vi.fn(async () => {}),
  },
}));
vi.mock('@/hooks/use-computers', () => ({ useComputers: () => ({ data: computers.data }) }));
vi.mock('@/hooks/use-call-screen', () => ({ useCallScreen: () => callScreen }));

const { default: VoiceCallBar } = await import('./voice-call-bar');

function fakeCall(overrides: Partial<VoiceCall> = {}): VoiceCall {
  return {
    status: 'idle',
    isSpeaking: false,
    isMuted: false,
    error: null,
    captions: {},
    start: vi.fn(),
    stop: vi.fn(),
    toggleMute: vi.fn(),
    setMuted: vi.fn(),
    handleEvent: vi.fn(),
    handleAudio: vi.fn(),
    ...overrides,
  };
}

describe('VoiceCallBar', () => {
  beforeEach(() => {
    cleanup();
    Object.defineProperty(navigator, 'mediaDevices', { value: { getDisplayMedia: vi.fn() }, configurable: true });
    computers.data = [];
    Object.assign(callScreen, { sharing: false, stream: null, recording: false, picking: false, starting: false, error: null });
    callScreen.toggleShare.mockClear();
    callScreen.toggleRecording.mockClear();
  });

  it('offers sharing and recording on a live call where the runtime has its own desktop', () => {
    computers.data = [{ id: 'local', kind: 'local' }];
    render(<VoiceCallBar call={fakeCall({ status: 'live' })} agentName="Prism" />);

    fireEvent.click(screen.getByRole('button', { name: 'Share your screen' }));
    fireEvent.click(screen.getByRole('button', { name: 'Record your screen' }));
    expect(callScreen.toggleShare).toHaveBeenCalledTimes(1);
    expect(callScreen.toggleRecording).toHaveBeenCalledTimes(1);
  });

  it('offers neither while the call connects, or where the computers are all remote', () => {
    computers.data = [{ id: 'local', kind: 'local' }];
    const { unmount } = render(<VoiceCallBar call={fakeCall({ status: 'starting' })} agentName="Prism" />);
    expect(screen.queryByRole('button', { name: 'Share your screen' })).toBeNull();
    unmount();

    computers.data = [{ id: 'laptop', kind: 'remote' }];
    render(<VoiceCallBar call={fakeCall({ status: 'live' })} agentName="Prism" />);
    expect(screen.queryByRole('button', { name: 'Share your screen' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Record your screen' })).toBeNull();
  });

  it('offers neither in a browser that cannot share a screen', () => {
    Object.defineProperty(navigator, 'mediaDevices', { value: {}, configurable: true });
    computers.data = [{ id: 'local', kind: 'local' }];
    render(<VoiceCallBar call={fakeCall({ status: 'live' })} agentName="Prism" />);
    expect(screen.queryByRole('button', { name: 'Share your screen' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Record your screen' })).toBeNull();
  });

  it('holds the microphone and the share while a recording runs, and shows its length', () => {
    computers.data = [{ id: 'local', kind: 'local' }];
    Object.assign(callScreen, { sharing: true, recording: true, elapsedMs: 7_000 });
    render(<VoiceCallBar call={fakeCall({ status: 'live' })} agentName="Prism" />);

    expect(screen.getByTestId('voice-mute-button')).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Stop sharing your screen' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Stop recording your screen' })).toHaveTextContent('0:07');
  });

  it('says why the screen could not be shown', () => {
    computers.data = [{ id: 'local', kind: 'local' }];
    callScreen.error = 'Could not share the screen.';
    render(<VoiceCallBar call={fakeCall({ status: 'live' })} agentName="Prism" />);
    expect(screen.getByRole('alert')).toHaveTextContent('Could not share the screen.');
  });

  it('shows nothing without a call', () => {
    render(<VoiceCallBar call={fakeCall()} agentName="Prism" />);
    expect(screen.queryByTestId('voice-call-bar')).toBeNull();
  });

  it('says who is being called while the call connects, and lets it be cancelled', () => {
    const c = fakeCall({ status: 'starting' });
    render(<VoiceCallBar call={c} agentName="Prism" />);

    expect(screen.getByTestId('voice-call-bar')).toHaveTextContent('Calling Prism…');
    expect(screen.queryByTestId('voice-call-indicator')).toBeNull();
    fireEvent.click(screen.getByRole('button', { name: 'Cancel voice call' }));
    expect(c.stop).toHaveBeenCalledTimes(1);
  });

  it('shows a live call with its timer, whether the agent is heard, mute and hang up', () => {
    const c = fakeCall({ status: 'live' });
    render(<VoiceCallBar call={c} agentName="Prism" />);

    const bar = screen.getByTestId('voice-call-indicator');
    expect(bar).toHaveTextContent('On a call with Prism');
    expect(bar).toHaveTextContent('0:00');
    expect(bar).toHaveTextContent('Listening');

    fireEvent.click(screen.getByTestId('voice-mute-button'));
    expect(c.toggleMute).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole('button', { name: 'End voice call' }));
    expect(c.stop).toHaveBeenCalledTimes(1);
  });

  it('says the agent is speaking while it is heard', () => {
    render(<VoiceCallBar call={fakeCall({ status: 'live', isSpeaking: true })} agentName="Prism" />);
    expect(screen.getByTestId('voice-call-speaking')).toHaveTextContent('Speaking');
  });

  it('says the microphone is muted, and marks mute as pressed', () => {
    render(<VoiceCallBar call={fakeCall({ status: 'live', isMuted: true })} agentName="Prism" />);

    expect(screen.getByTestId('voice-call-indicator')).toHaveTextContent("You're muted");
    const mute = screen.getByTestId('voice-mute-button');
    expect(mute).toHaveAttribute('aria-pressed', 'true');
    expect(mute).toHaveAttribute('aria-label', 'Unmute microphone');
  });

  it('takes focus that the header button dropped as the call connected', () => {
    const { rerender } = render(<VoiceCallBar call={fakeCall()} agentName="Prism" />);

    rerender(<VoiceCallBar call={fakeCall({ status: 'live' })} agentName="Prism" />);

    expect(screen.getByRole('button', { name: 'End voice call' })).toHaveFocus();
  });
});
