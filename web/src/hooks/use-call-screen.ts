import { useCallback, useEffect, useRef, useState } from 'react';
import { LOCAL_COMPUTER_ID } from '@/types';
import { useComputerScreen, type PageFrame } from './use-computer-screen';
import { useScreenRecording } from './use-screen-recording';
import { useScreenShare } from './use-screen-share';
import type { VoiceCall } from './use-voice-call';

/**
 * Sharing and recording the user's own screen in a call from the chat.
 *
 * The pictures go to the runtime's own desktop over its viewer socket, which is opened at
 * the press and closed when the share and the recording end. It opens as a preview, the
 * cheapest stream the desktop sends, and nothing of the desktop is drawn.
 */
export function useCallScreen(call: VoiceCall) {
  // Set from the press until the picker answers, so the socket is opening while it is open.
  const [picking, setPicking] = useState(false);
  // A recording waits for the socket, which answers its start on that socket.
  const [pendingRecording, setPendingRecording] = useState<MediaStream | null>(null);
  // Set when the runtime answers that it has begun recording. From then on the recording
  // takes what the user says, and the model hears it with the pictures when it stops.
  const [micOpen, setMicOpen] = useState(false);

  // The share and the recording are made before the socket they send on.
  const sendRef = useRef<(frame: PageFrame) => void>(() => {});
  const send = useCallback((frame: PageFrame) => sendRef.current(frame), []);
  const share = useScreenShare(send);
  // The share is opened to be recorded, so it closes however the recording ends.
  const recorder = useScreenRecording(send, share.stop);
  const { recording } = recorder;
  // An answer that arrives after its recording ended opens nothing.
  const recordingRef = useRef(recording);
  recordingRef.current = recording;
  const ignoreAudio = useCallback(() => {}, []);
  const screen = useComputerScreen({
    enabled: picking || share.sharing || recording || pendingRecording !== null,
    computerId: LOCAL_COMPUTER_ID,
    preview: true,
    onAudio: ignoreAudio,
    onRecordingStarted: () => {
      if (recordingRef.current) setMicOpen(true);
    },
  });
  sendRef.current = screen.sendInput;
  const clientId = screen.clientId;

  // The call as it stands now, for a handler that reads it after the picker's await.
  const callRef = useRef(call);
  callRef.current = call;

  const { start: startRecording } = recorder;
  useEffect(() => {
    if (!pendingRecording) return;
    // A share ended from the browser's own bar leaves nothing to record.
    if (share.stream !== pendingRecording) {
      setPendingRecording(null);
      return;
    }
    if (!clientId) return;
    setPendingRecording(null);
    startRecording(pendingRecording);
  }, [pendingRecording, share.stream, clientId, startRecording]);

  // A recording holds the microphone open for as long as it runs, and gives it back at the
  // end however the recording ended. The runtime puts those frames in the recording. A call
  // that ended has dropped its mute already, and the next call starts unmuted.
  const mutedBeforeRecording = useRef(false);
  const { setMuted } = call;
  useEffect(() => {
    if (!micOpen) return;
    // Read as the microphone is taken, so a mute pressed while the recording waited stays.
    mutedBeforeRecording.current = callRef.current.isMuted;
    setMuted(false);
    return () => {
      if (callRef.current.status !== 'idle') setMuted(mutedBeforeRecording.current);
    };
  }, [micOpen, setMuted]);

  useEffect(() => {
    if (!recording) setMicOpen(false);
  }, [recording]);

  // A recording that outlives its socket has nowhere to go. The socket comes back as a new
  // client, and the runtime dropped the old one's recording.
  const { abandon } = recorder;
  useEffect(() => {
    if (!recording || clientId) return;
    abandon('The connection to the computer dropped, so that recording was not sent.');
  }, [recording, clientId, abandon]);

  // Both show the agent something, so both end with the call. A picker still open when the
  // call ends belongs to that call, and what it returns is closed at once.
  const { stop: stopShare } = share;
  const { stop: stopRecording } = recorder;
  const callsEnded = useRef(0);
  useEffect(() => {
    if (call.status !== 'idle') return;
    callsEnded.current += 1;
    setPendingRecording(null);
    if (recording) stopRecording();
    stopShare();
  }, [call.status, recording, stopRecording, stopShare]);

  const toggleShare = async () => {
    if (share.sharing) {
      share.stop();
      return;
    }
    const pickedIn = callsEnded.current;
    setPicking(true);
    const stream = await share.start();
    setPicking(false);
    if (stream && callsEnded.current !== pickedIn) share.stop();
  };

  // Whether the share was opened for the recording that waits, which a cancel closes too.
  const shareForRecording = useRef(false);
  const toggleRecording = async () => {
    if (recording) {
      recorder.stop();
      return;
    }
    if (pendingRecording) {
      setPendingRecording(null);
      if (shareForRecording.current) share.stop();
      return;
    }
    // Recording the screen means sharing it, so a first press opens the picker.
    shareForRecording.current = !share.stream;
    const pickedIn = callsEnded.current;
    setPicking(true);
    const stream = share.stream ?? (await share.start());
    setPicking(false);
    if (!stream) return;
    if (callsEnded.current !== pickedIn) {
      share.stop();
      return;
    }
    setPendingRecording(stream);
  };

  return {
    sharing: share.sharing,
    stream: share.stream,
    recording,
    picking,
    starting: picking || pendingRecording !== null,
    elapsedMs: recorder.elapsedMs,
    error: share.error || recorder.error || (screen.message && (share.sharing || recording) ? screen.message : null),
    toggleShare,
    toggleRecording,
  };
}
