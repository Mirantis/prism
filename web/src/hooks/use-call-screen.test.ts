// @vitest-environment jsdom
import { describe, it, expect, vi, beforeEach } from 'vitest';
import { act, renderHook } from '@testing-library/react';
import type { VoiceCall } from './use-voice-call';

const { screenOptions, viewer, share, recorder } = vi.hoisted(() => ({
  screenOptions: [] as { enabled: boolean; computerId?: string; preview?: boolean; onRecordingStarted?: () => void }[],
  viewer: { clientId: null as string | null },
  share: {
    sharing: false,
    stream: null as MediaStream | null,
    error: null as string | null,
    start: vi.fn(),
    stop: vi.fn(),
  },
  recorder: {
    recording: false,
    elapsedMs: 0,
    error: null as string | null,
    start: vi.fn(),
    stop: vi.fn(),
    abandon: vi.fn(),
  },
}));
vi.mock('./use-computer-screen', () => ({
  useComputerScreen: (options: (typeof screenOptions)[number]) => {
    screenOptions.push(options);
    return { clientId: viewer.clientId, message: null, sendInput: vi.fn() };
  },
}));
vi.mock('./use-screen-share', () => ({ useScreenShare: () => share }));
vi.mock('./use-screen-recording', () => ({ useScreenRecording: () => recorder }));

const { useCallScreen } = await import('./use-call-screen');

const stream = {} as MediaStream;

function call(over: Partial<VoiceCall> = {}): VoiceCall {
  return {
    status: 'live',
    isSpeaking: false,
    isMuted: true,
    error: null,
    captions: {},
    start: vi.fn(),
    stop: vi.fn(),
    toggleMute: vi.fn(),
    setMuted: vi.fn(),
    handleEvent: vi.fn(),
    handleAudio: vi.fn(),
    ...over,
  };
}

const lastScreen = () => screenOptions.at(-1)!;

describe('useCallScreen', () => {
  beforeEach(() => {
    vi.clearAllMocks();
    screenOptions.length = 0;
    viewer.clientId = null;
    Object.assign(share, { sharing: false, stream: null, error: null });
    Object.assign(recorder, { recording: false, elapsedMs: 0, error: null });
  });

  it('keeps the desktop’s socket closed until the user shares, and opens it as a preview', async () => {
    let picked: (value: MediaStream) => void = () => {};
    share.start.mockReturnValue(new Promise<MediaStream>((resolve) => (picked = resolve)));
    const { result, rerender } = renderHook(({ c }) => useCallScreen(c), { initialProps: { c: call() } });
    expect(lastScreen()).toMatchObject({ enabled: false, computerId: 'local', preview: true });

    // The socket opens while the picker is open, so the share's first frames have it.
    let pressed: Promise<void> = Promise.resolve();
    act(() => {
      pressed = result.current.toggleShare();
    });
    expect(lastScreen().enabled).toBe(true);
    await act(async () => {
      picked(stream);
      await pressed;
    });
    expect(share.start).toHaveBeenCalledTimes(1);

    Object.assign(share, { sharing: true, stream });
    rerender({ c: call() });
    expect(lastScreen().enabled).toBe(true);
  });

  it('closes a share picked after the call ended, for sharing and for recording', async () => {
    for (const press of ['toggleShare', 'toggleRecording'] as const) {
      vi.clearAllMocks();
      let picked: (value: MediaStream) => void = () => {};
      share.start.mockReturnValue(new Promise<MediaStream>((resolve) => (picked = resolve)));
      const { result, rerender, unmount } = renderHook(({ c }) => useCallScreen(c), {
        initialProps: { c: call() },
      });
      let pressed: Promise<void> = Promise.resolve();
      act(() => {
        pressed = result.current[press]();
      });
      // The user hangs up while the picker is still open.
      rerender({ c: call({ status: 'idle' }) });
      share.stop.mockClear();
      await act(async () => {
        picked(stream);
        await pressed;
      });
      expect(share.stop).toHaveBeenCalledTimes(1);
      expect(recorder.start).not.toHaveBeenCalled();
      expect(result.current.starting).toBe(false);
      unmount();
    }
  });

  const pickedForRecording = () =>
    share.start.mockImplementation(async () => {
      Object.assign(share, { sharing: true, stream });
      return stream;
    });

  it('keeps a mute pressed while the recording waited for its socket', async () => {
    pickedForRecording();
    const setMuted = vi.fn();
    const { result, rerender } = renderHook(({ c }) => useCallScreen(c), {
      initialProps: { c: call({ setMuted, isMuted: false }) },
    });
    await act(() => result.current.toggleRecording());
    // The user mutes before the socket is up.
    rerender({ c: call({ setMuted, isMuted: true }) });
    viewer.clientId = 'viewer-1';
    rerender({ c: call({ setMuted, isMuted: true }) });
    recorder.recording = true;
    rerender({ c: call({ setMuted, isMuted: true }) });
    act(() => lastScreen().onRecordingStarted?.());
    expect(setMuted).toHaveBeenLastCalledWith(false);
    recorder.recording = false;
    rerender({ c: call({ setMuted, isMuted: false }) });
    expect(setMuted).toHaveBeenLastCalledWith(true);
  });

  it('starts a recording once the socket is up, and opens the microphone when the runtime says so', async () => {
    pickedForRecording();
    const setMuted = vi.fn();
    const { result, rerender } = renderHook(({ c }) => useCallScreen(c), {
      initialProps: { c: call({ setMuted }) },
    });

    await act(() => result.current.toggleRecording());
    expect(recorder.start).not.toHaveBeenCalled();
    expect(result.current.starting).toBe(true);

    viewer.clientId = 'viewer-1';
    rerender({ c: call({ setMuted }) });
    expect(recorder.start).toHaveBeenCalledWith(stream);

    recorder.recording = true;
    rerender({ c: call({ setMuted }) });
    act(() => lastScreen().onRecordingStarted?.());
    expect(setMuted).toHaveBeenLastCalledWith(false);

    // The recording ends, and the microphone goes back to how it was before.
    recorder.recording = false;
    rerender({ c: call({ setMuted }) });
    expect(setMuted).toHaveBeenLastCalledWith(true);
  });

  it('drops a recording whose socket went', () => {
    viewer.clientId = null;
    recorder.recording = true;
    renderHook(() => useCallScreen(call()));
    expect(recorder.abandon).toHaveBeenCalledTimes(1);
  });

  it('ends the share and the recording with the call', () => {
    viewer.clientId = 'viewer-1';
    Object.assign(share, { sharing: true, stream });
    recorder.recording = true;
    const { rerender } = renderHook(({ c }) => useCallScreen(c), { initialProps: { c: call() } });

    rerender({ c: call({ status: 'idle' }) });
    expect(recorder.stop).toHaveBeenCalled();
    expect(share.stop).toHaveBeenCalled();
  });

  it('leaves the next call unmuted when a call ends during a recording', () => {
    viewer.clientId = 'viewer-1';
    Object.assign(share, { sharing: true, stream });
    const setMuted = vi.fn();
    const { result, rerender } = renderHook(({ c }) => useCallScreen(c), {
      initialProps: { c: call({ setMuted, isMuted: true }) },
    });
    act(() => void result.current.toggleRecording());
    recorder.recording = true;
    rerender({ c: call({ setMuted }) });
    act(() => lastScreen().onRecordingStarted?.());
    expect(setMuted).toHaveBeenLastCalledWith(false);

    recorder.recording = false;
    rerender({ c: call({ setMuted, status: 'idle' }) });
    expect(setMuted).toHaveBeenLastCalledWith(false);
  });

  it('opens nothing for an answer that arrives after its recording ended', () => {
    const setMuted = vi.fn();
    renderHook(() => useCallScreen(call({ setMuted })));
    act(() => lastScreen().onRecordingStarted?.());
    expect(setMuted).not.toHaveBeenCalled();
  });

  it('calls off a recording that waits for the socket, and one whose share ended', async () => {
    pickedForRecording();
    const { result, rerender } = renderHook(({ c }) => useCallScreen(c), { initialProps: { c: call() } });

    await act(() => result.current.toggleRecording());
    expect(result.current.starting).toBe(true);
    await act(() => result.current.toggleRecording());
    expect(result.current.starting).toBe(false);
    // The share was opened for that recording, so it closes with it.
    expect(share.stop).toHaveBeenCalledTimes(1);

    await act(() => result.current.toggleRecording());
    expect(result.current.starting).toBe(true);
    // Ended from the browser's own bar.
    Object.assign(share, { sharing: false, stream: null });
    rerender({ c: call() });
    expect(result.current.starting).toBe(false);
    viewer.clientId = 'viewer-1';
    rerender({ c: call() });
    expect(recorder.start).not.toHaveBeenCalled();
  });
});
