import { ComputerWaiting } from '@/components/computer/computer-waiting';
import { ChatComputerPanel } from '@/components/computer/chat-computer-panel';
import { ChatComputerWatchPanel } from '@/components/computer/chat-computer-watch-panel';
import { ComputerHeaderButton } from '@/components/computer/computer-header-button';
import { useState, useEffect, useCallback, useMemo, useRef, type FormEvent } from 'react';
import { useQuery } from '@tanstack/react-query';
import { useNavigate } from '@tanstack/react-router';
import { runtimeApi } from '@/api/runtime-client';
import { ApiError } from '@/api/errors';
import { useAgent } from '@/lib/agent-context';
import { useSidePanelSetters } from '@/lib/side-panel-context';
import { EXTENSION_COMMANDS_QUERY_KEY } from '@/lib/extensions';
import { computerNoticeText, type ChatComputerSearch } from '@/lib/chat-computer-search';
import { buildTranscript, compareMessages, type TranscriptNote } from '@/lib/chat-socket/transcript';
import { useChatSocket } from '@/hooks/use-chat-socket';
import { useOlderMessages, useThread } from '@/hooks/use-thread';
import { useDictation, type Dictation } from '@/hooks/use-dictation';
import { useVoiceCall, type VoiceCall } from '@/hooks/use-voice-call';
import { HeaderActions } from '@/components/layout/header-actions';
import {
  MAX_ATTACHMENTS_PER_MESSAGE,
  type Attachment,
  type CompactionEvent,
  type ComputerHelp,
  type ContextUsage,
  computerHelpBlocks,
  LOCAL_COMPUTER_ID,
} from '@/types';
import { fetchComputerStatus } from '@/api/computer';
import ChatMessageList from './ChatMessageList';
import ChatInput from './ChatInput';
import VoiceCallBar from './voice-call-bar';
import VoiceCallControl from './voice-call-control';
import FeedbackDialog from './feedback-dialog';
import ContextBreakdownDialog from './context-breakdown-dialog';
import type { PendingAttachment } from './ChatAttachmentChip';
import {
  findExact,
  parseCommandLine,
  withExtensionCommands,
  type CommandDialog,
  type SlashCommand,
} from './commands';

let attachmentSeq = 0;
let noteSeq = 0;

export default function AgentChat({
  threadId,
  computerSearch,
}: {
  threadId?: string;
  /** A link's request to open a computer or a help request, or to say why neither opened. */
  computerSearch?: ChatComputerSearch;
}) {
  const agent = useAgent();
  const navigate = useNavigate();
  const [message, setMessage] = useState('');
  const [activeThreadId, setActiveThreadId] = useState<string | undefined>(undefined);
  // Client-only SYSTEM lines: a slash-command result, the stop marker, a failed turn.
  // Never stored, so they stay out of the history fed back to the model.
  const [notes, setNotes] = useState<TranscriptNote[]>([]);
  const [attachments, setAttachments] = useState<PendingAttachment[]>([]);
  const [contextUsage, setContextUsage] = useState<ContextUsage | null>(null);
  const [isCompacting, setIsCompacting] = useState(false);
  const [computerPanelRequest, setComputerPanelRequest] = useState<{
    id: string;
    token: number;
  }>();
  const [computerPanelWidth, setComputerPanelWidth] = useState<string | null>(null);
  const [computerPanelResizing, setComputerPanelResizing] = useState(false);
  // The computer opened from its card, and how wide its panel is while open.
  // A new token on each open, so a reopen during the slide-out mounts a new panel.
  const [watchRequest, setWatchRequest] = useState<{ computerId: string; token: number }>();
  const watchedComputerId = watchRequest?.computerId;
  const [watchPanelWidth, setWatchPanelWidth] = useState<string | null>(null);
  // Terminal compaction event pending a SYSTEM note. Staged as state (not appended
  // directly in the socket handler) so the note goes through appendSystemMessage,
  // which is declared further down.
  const [compactionNotice, setCompactionNotice] = useState<CompactionEvent | null>(null);
  // A failed turn on the thread on screen, pending its note, for the same reason.
  const [turnError, setTurnError] = useState<string | null>(null);
  const [dialog, setDialog] = useState<CommandDialog | null>(null);

  // The socket hands out the senders and the call and the dictation hand back the
  // handlers, so one of the two is read late, through refs.
  const voiceRef = useRef<VoiceCall | null>(null);
  const dictationRef = useRef<Dictation | null>(null);

  const { status, you, turns, pending, connection } = useChatSocket({
    // Context-window occupancy is thread-scoped: an off-screen goal or cron turn reports
    // for its own thread and must not overwrite the reading for the thread on screen.
    context: (usage) => {
      if (usage.threadId === activeThreadId) setContextUsage(usage);
    },
    // Compaction progress for the on-screen thread: an indicator while it runs, a SYSTEM
    // note when it ends. Auto compactions of other threads stay quiet.
    compaction: (event) => {
      if (event.threadId !== activeThreadId) return;
      setIsCompacting(event.status === 'started');
      if (event.status !== 'started') setCompactionNotice(event);
    },
    turn: (event) => {
      if (event.threadId !== activeThreadId || event.outcome !== 'failed') return;
      setTurnError(event.error ?? 'The agent could not finish its reply.');
    },
    voice: (event) => voiceRef.current?.handleEvent(event),
    voiceAudio: (frame) => voiceRef.current?.handleAudio(frame),
    dictation: (event) => dictationRef.current?.handleEvent(event),
  });

  const turnState = (activeThreadId && turns[activeThreadId]) || 'idle';
  const isWorking = turnState !== 'idle';

  const voice = useVoiceCall({
    sendVoiceStart: connection.voiceStart,
    sendVoiceStop: connection.voiceStop,
    sendVoiceAudio: connection.sendAudio,
    threadId: activeThreadId,
    isConnected: status === 'connected',
  });
  voiceRef.current = voice;

  // The command list is fetched again each time the popup opens. The last result stays
  // for filtering while the user types, and for a command line sent without the popup.
  const { data: extensionCommands, refetch: refetchExtensionCommands } = useQuery({
    queryKey: EXTENSION_COMMANDS_QUERY_KEY,
    queryFn: () => runtimeApi.listExtensionCommands(),
  });
  // /feedback is listed only once the runtime says it sends feedback.
  const { data: feedbackAvailability } = useQuery({
    queryKey: ['feedback-availability'],
    queryFn: () => runtimeApi.getFeedbackAvailability(),
  });
  const feedback = feedbackAvailability?.available === true;
  const commands = useMemo(
    () => withExtensionCommands(extensionCommands ?? [], { feedback }),
    [extensionCommands, feedback],
  );
  const handleCommandListOpen = useCallback(() => void refetchExtensionCommands(), [refetchExtensionCommands]);

  // Only resolve/create the latest thread when no specific thread is in the URL
  // — deep-linking to /chat/<id> must not create a fresh thread.
  const { data: latestThread, refetch: refetchLatest } = useQuery({
    queryKey: ['threads', agent.agentId, 'latest'],
    queryFn: () => runtimeApi.getOrCreateLatestThread(agent.agentId, agent.userId),
    enabled: !threadId,
  });

  // Drive the active thread from the route: the path thread when /chat/<id>,
  // else the latest. Reacts to navigation between threads.
  useEffect(() => {
    if (threadId) {
      setActiveThreadId(threadId);
    } else if (latestThread?.id) {
      setActiveThreadId(latestThread.id);
    }
  }, [threadId, latestThread]);

  // The thread's stored reading is where the meter starts, once per thread. The thread's
  // data changes with every message, and the socket's reading is the newer one by then.
  const seededUsageFor = useRef<string | undefined>(undefined);

  // The previous thread's notes and readings belong to a different conversation.
  useEffect(() => {
    setNotes([]);
    setContextUsage(null);
    setIsCompacting(false);
    setCompactionNotice(null);
    setTurnError(null);
    setDialog((open) => (open?.kind === 'context' ? null : open));
    // The computer panel belongs to the conversation its card was in.
    setWatchRequest(undefined);
    seededUsageFor.current = undefined;
  }, [activeThreadId]);

  const { data: thread, isLoading: isLoadingThread, error: threadError } = useThread(activeThreadId);
  const { loadOlder, isLoadingOlder, retries: olderRetries } = useOlderMessages(activeThreadId);

  // A thread the runtime no longer serves → the latest conversation. A deep link leaves
  // for bare /chat. Bare /chat asks for the latest one again: after a restart in
  // single-thread mode, the thread it showed can be hidden.
  useEffect(() => {
    if (!(threadError instanceof ApiError)) return;
    if (threadId) navigate({ to: '/chat', replace: true });
    else void refetchLatest();
  }, [threadId, threadError, navigate, refetchLatest]);

  useEffect(() => {
    if (!thread || seededUsageFor.current === thread.id) return;
    seededUsageFor.current = thread.id;
    setContextUsage(thread.contextUsage ?? null);
  }, [thread]);

  // Read by `appendNote` when it writes a note, without rebuilding it on every message.
  const storedRef = useRef(thread?.messages);
  storedRef.current = thread?.messages;

  const threadPending = useMemo(
    () => pending.filter((m) => m.threadId === activeThreadId),
    [pending, activeThreadId],
  );
  const transcript = useMemo(
    () => buildTranscript(thread?.messages ?? [], notes, threadPending),
    [thread?.messages, notes, threadPending],
  );

  const computerHelp = transcript.flatMap(computerHelpBlocks);
  const computerHelpRef = useRef(computerHelp);
  computerHelpRef.current = computerHelp;
  // Requests opened from the computer panel or a link that the loaded messages leave out:
  // older ones, a channel's, one with no conversation, and a sign-in to finish on the desktop.
  const [openedHelp, setOpenedHelp] = useState<ComputerHelp[]>([]);
  useEffect(() => setOpenedHelp([]), [activeThreadId]);
  // A sign-in is answered in the message itself, so it opens the live desktop beside the
  // chat only when the reader asks for it.
  const ownDesktopHelp = computerHelp.filter((help) => !help.credentials);
  const desktopHelp = [
    ...ownDesktopHelp,
    ...openedHelp.filter((help) => !ownDesktopHelp.some((item) => item.id === help.id)),
  ];
  const openComputerPanel = useCallback((id: string) => {
    setComputerPanelRequest((current) => ({ id, token: (current?.token ?? 0) + 1 }));
  }, []);
  const openHelpRequest = useCallback(
    (help: ComputerHelp) => {
      setOpenedHelp((current) => (current.some((item) => item.id === help.id) ? current : [...current, help]));
      openComputerPanel(help.id);
    },
    [openComputerPanel],
  );
  // A help request takes the side of the window over from a computer opened to watch.
  const changeHelpPanelWidth = useCallback((width: string | null) => {
    setComputerPanelWidth(width);
    if (width) setWatchRequest(undefined);
  }, []);
  const openWatchedComputer = useCallback(
    (computerId: string) => {
      if (computerPanelWidth) return;
      setWatchRequest((current) =>
        // An open panel showing this computer stays as it is.
        current?.computerId === computerId && watchPanelWidth !== null
          ? current
          : { computerId, token: (current?.token ?? 0) + 1 },
      );
    },
    [computerPanelWidth, watchPanelWidth],
  );
  const closeWatchedComputer = useCallback(() => setWatchRequest(undefined), []);
  const selectWatchedComputer = useCallback(
    (computerId: string) => setWatchRequest((current) => current && { ...current, computerId }),
    [],
  );
  // The layout follows a drag of either panel's edge without easing.
  const setSidePanelResizing = useSidePanelSetters()?.setResizing;
  useEffect(() => setSidePanelResizing?.(computerPanelResizing), [setSidePanelResizing, computerPanelResizing]);
  useEffect(() => () => setSidePanelResizing?.(false), [setSidePanelResizing]);

  const appendNote = useCallback(
    (kind: 'cmd' | 'stopped' | 'error', content: string) => {
      noteSeq++;
      const last = [...(storedRef.current ?? [])].sort(compareMessages).at(-1);
      setNotes((prev) => [
        ...prev,
        {
          after: last?.id ?? null,
          id: `${kind}-${noteSeq}`,
          threadId: activeThreadId ?? '',
          role: 'SYSTEM',
          content,
          triggeredBy: 'USER_INPUT',
          toolCalls: null,
          blocks: null,
          isCompacted: false,
          createdAt: new Date().toISOString(),
        },
      ]);
    },
    [activeThreadId],
  );
  const appendSystemMessage = useCallback((content: string) => appendNote('cmd', content), [appendNote]);

  // Any client may stop a thread's work, a queued thread's included. The marker confirms it.
  const handleCancel = useCallback(() => {
    if (!activeThreadId || !isWorking) return;
    if (connection.cancel(activeThreadId)) appendNote('stopped', 'Response stopped');
  }, [activeThreadId, isWorking, connection, appendNote]);

  // A linked request is read from its computer when the loaded messages leave it out. An
  // answer that arrives after the reader moved to another conversation opens nothing.
  const shownThreadId = useRef(activeThreadId);
  shownThreadId.current = activeThreadId;
  const openLinkedHelp = useCallback(
    async (helpId: string, computerId?: string) => {
      const known = computerHelpRef.current.find((help) => help.id === helpId);
      if (known) {
        openHelpRequest(known);
        return;
      }
      const linkedIn = shownThreadId.current;
      const status = await fetchComputerStatus(computerId ?? LOCAL_COMPUTER_ID).catch(() => undefined);
      if (shownThreadId.current !== linkedIn) return;
      const help = status?.help?.find((item) => item.id === helpId && item.status === 'waiting');
      if (help) openHelpRequest(help);
      else appendSystemMessage(computerNoticeText(status ? 'help-gone' : 'unreachable', agent.name));
    },
    [openHelpRequest, appendSystemMessage, agent.name],
  );

  // A link's request is applied once the conversation it names is on screen, after the
  // switch to it has closed the panels, and then taken out of the address.
  const linkedComputer = computerSearch?.computer;
  const linkedHelp = computerSearch?.help;
  const linkedNotice = computerSearch?.notice;
  const routeThreadId = threadId ?? latestThread?.id;
  const threadLoaded = Boolean(activeThreadId) && thread?.id === activeThreadId && routeThreadId === activeThreadId;
  const appliedLink = useRef<string | null>(null);
  useEffect(() => {
    if (!(linkedComputer || linkedHelp || linkedNotice)) {
      appliedLink.current = null;
      return;
    }
    if (!threadLoaded) return;
    const link = JSON.stringify([activeThreadId, linkedComputer, linkedHelp, linkedNotice]);
    if (appliedLink.current === link) return;
    appliedLink.current = link;
    if (linkedHelp) void openLinkedHelp(linkedHelp, linkedComputer);
    else if (linkedComputer) openWatchedComputer(linkedComputer);
    if (linkedNotice) appendSystemMessage(computerNoticeText(linkedNotice, agent.name));
    void navigate({ to: '.', search: {}, replace: true });
  }, [
    threadLoaded,
    activeThreadId,
    linkedComputer,
    linkedHelp,
    linkedNotice,
    openLinkedHelp,
    openWatchedComputer,
    appendSystemMessage,
    agent.name,
    navigate,
  ]);

  useEffect(() => {
    if (!turnError) return;
    setTurnError(null);
    appendNote('error', turnError);
  }, [turnError, appendNote]);

  const handleFilesSelected = useCallback(
    (files: File[]) => {
      // Cap staged files per message (the runtime re-enforces this at link
      // time; this is the UX guard so the user isn't surprised by silently
      // dropped files server-side).
      const remaining = Math.max(0, MAX_ATTACHMENTS_PER_MESSAGE - attachments.length);
      const accepted = files.slice(0, remaining);
      const rejectedCount = files.length - accepted.length;
      if (rejectedCount > 0) {
        setAttachments((prev) => [
          ...prev,
          {
            localId: `att-limit-${Date.now()}-${attachmentSeq++}`,
            filename: `${rejectedCount} file(s) not added`,
            mediaType: '',
            sizeBytes: 0,
            category: 'unreadable',
            status: 'error',
            error: `Max ${MAX_ATTACHMENTS_PER_MESSAGE} files per message`,
          },
        ]);
      }
      for (const file of accepted) {
        const localId = `att-${Date.now()}-${attachmentSeq++}`;
        setAttachments((prev) => [
          ...prev,
          {
            localId,
            filename: file.name,
            mediaType: file.type || 'application/octet-stream',
            sizeBytes: file.size,
            category: 'unreadable',
            status: 'uploading',
          },
        ]);

        runtimeApi
          .uploadAttachment(file, activeThreadId)
          .then((res) => {
            setAttachments((prev) =>
              prev.map((a) =>
                a.localId === localId
                  ? {
                      ...a,
                      id: res.id,
                      filename: res.filename,
                      mediaType: res.mediaType,
                      sizeBytes: res.sizeBytes,
                      category: res.category,
                      status: 'ready',
                    }
                  : a,
              ),
            );
          })
          .catch((err: unknown) => {
            setAttachments((prev) =>
              prev.map((a) =>
                a.localId === localId
                  ? { ...a, status: 'error', error: err instanceof Error ? err.message : 'Upload failed' }
                  : a,
              ),
            );
          });
      }
    },
    [activeThreadId, attachments.length],
  );

  const handleRemoveAttachment = useCallback((localId: string) => {
    setAttachments((prev) => {
      const target = prev.find((a) => a.localId === localId);
      // Best-effort delete of the unlinked server row; ignore failures.
      if (target?.id) runtimeApi.deleteAttachment(target.id).catch(() => {});
      return prev.filter((a) => a.localId !== localId);
    });
  }, []);

  // A failed message goes back into the composer, attachments included, and out of the thread.
  // Read through a ref so the handler stays the same as messages come and go, and the
  // memoized rows do not render again for it.
  const pendingRef = useRef(threadPending);
  pendingRef.current = threadPending;
  const handleEditFailed = useCallback(
    (id: string) => {
      const failed = pendingRef.current.find((m) => m.id === id);
      if (!failed) return;
      setMessage(failed.content);
      setAttachments((prev) => [
        ...prev,
        ...(failed.attachments ?? []).map(
          (a): PendingAttachment => ({ ...a, localId: `att-${Date.now()}-${attachmentSeq++}`, status: 'ready' }),
        ),
      ]);
      connection.discard(id);
    },
    [connection],
  );

  // Surface the pending compaction result as a SYSTEM note. Auto-compaction
  // failures stay silent (server logs carry them) — the user never asked, so
  // there is nothing actionable to show.
  useEffect(() => {
    if (!compactionNotice) return;
    setCompactionNotice(null);
    if (compactionNotice.status === 'completed') {
      const n = compactionNotice.messagesCompacted ?? 0;
      const when = compactionNotice.idle ? ' while idle' : '';
      appendSystemMessage(`Conversation compacted${when} — ${n} older message${n === 1 ? '' : 's'} summarized.`);
    } else if (compactionNotice.status === 'skipped') {
      // A no-op, not an error: only worth saying when the user asked for it.
      if (compactionNotice.trigger === 'manual') {
        appendSystemMessage(compactionNotice.detail ?? 'Nothing to compact yet.');
      }
    } else if (compactionNotice.trigger === 'manual') {
      appendSystemMessage(`Compaction failed: ${compactionNotice.error ?? 'unknown error'}`);
    }
  }, [compactionNotice, appendSystemMessage]);

  // Run a slash command locally and surface its result as a SYSTEM message. The
  // command itself calls the runtime's REST endpoints (e.g. /skills run streams
  // the agent's reply back over WebSocket); we never send the slash text to the
  // engine as chat.
  const runSlashCommand = useCallback(
    async (cmd: SlashCommand, args: string[], rawArgs: string) => {
      let result: string;
      try {
        result = await cmd.run({ args, rawArgs, threadId: activeThreadId, openDialog: setDialog });
      } catch (err) {
        result = err instanceof Error ? err.message : String(err);
      }
      if (result) appendSystemMessage(result);
    },
    [activeThreadId, appendSystemMessage],
  );

  // Set while a slash line waits for the extension commands, so a second submit sends or runs nothing.
  const slashLookupRef = useRef(false);

  const handleSend = (e: FormEvent) => {
    e.preventDefault();
    if (slashLookupRef.current) return;
    const userMessage = message.trim();

    // Slash-command dispatch: a registered leading command runs locally instead
    // of being sent to the agent. Staged attachments are untouched (only a chat
    // send consumes them), matching the TUI.
    if (userMessage.startsWith('/')) {
      void dispatchSlashLine(userMessage);
      return;
    }

    setMessage('');
    sendChat(userMessage);
  };

  /**
   * Run a line that starts with '/' as a command, or send it as chat when no command has
   * its name. A name the registry lacks waits for the extension commands to load again,
   * since they can still be loading, or an extension can be installed since they loaded.
   * The draft stays in the composer when that lookup fails.
   */
  const dispatchSlashLine = async (line: string) => {
    const { headWord, args, rawArgs } = parseCommandLine(line);
    // Clear the draft only while it still holds this line, so text typed during the lookup stays.
    const clearDraft = () => setMessage((current) => (current.trim() === line ? '' : current));

    const known = findExact(headWord, commands);
    if (known) {
      clearDraft();
      void runSlashCommand(known, args, rawArgs);
      return;
    }

    // refetch reports a failure in its result and never rejects, so the flag is always cleared.
    slashLookupRef.current = true;
    const fresh = await refetchExtensionCommands({ cancelRefetch: false });
    slashLookupRef.current = false;
    if (fresh.error) {
      appendSystemMessage(`Could not load the extension commands: ${fresh.error.message}`);
      return;
    }
    const cmd = findExact(headWord, withExtensionCommands(fresh.data ?? [], { feedback }));
    clearDraft();
    if (cmd) {
      void runSlashCommand(cmd, args, rawArgs);
      return;
    }
    sendChat(line);
  };

  /**
   * Send text as the user's message, with whatever is attached and ready. A dictated
   * message goes out here too, so it is drawn and steers a running turn the same way.
   *
   * No guard on a running turn: a message sent then goes to the turn that owns the
   * thread, which reads it at its next step.
   */
  const sendChat = (userMessage: string) => {
    if (!activeThreadId) return;
    const ready = attachments.filter((a) => a.status === 'ready' && a.id);
    if (!userMessage && ready.length === 0) return;

    setAttachments([]);
    const sent: Attachment[] = ready.map((a) => ({
      id: a.id!,
      filename: a.filename,
      mediaType: a.mediaType,
      sizeBytes: a.sizeBytes,
      category: a.category,
    }));
    connection.send(activeThreadId, userMessage, sent);
  };

  const dictation = useDictation({
    sendDictationStart: connection.dictationStart,
    sendDictationStop: connection.dictationStop,
    sendAudio: connection.sendAudio,
    isConnected: status === 'connected',
    onTranscript: sendChat,
  });
  dictationRef.current = dictation;

  // One microphone per socket: the runtime refuses a call while this page dictates, and
  // a dictation while it calls. The controls say so before the user finds out that way.
  // A call also waits for the thread, so the agent's tools in it have one.
  const callBlockedReason =
    status !== 'connected' || !activeThreadId
      ? 'Not connected'
      : dictation.status !== 'idle'
        ? 'Finish the voice message first'
        : null;
  const dictationBlockedReason = voice.status !== 'idle' ? 'End the call to record a voice message' : null;

  return (
    <div className="flex h-full flex-col">
      <HeaderActions>
        <ComputerHeaderButton
          threadId={activeThreadId}
          blockedReason={computerPanelWidth ? 'Computer help is open' : null}
          onOpen={openWatchedComputer}
        />
        <VoiceCallControl call={voice} blockedReason={callBlockedReason} />
      </HeaderActions>
      <VoiceCallBar call={voice} agentName={agent.name} />
      <ChatMessageList
        messages={transcript}
        agentName={agent.name}
        viewer={you}
        turnState={turnState}
        isLoading={isLoadingThread}
        hasOlder={thread?.hasOlder ?? false}
        isLoadingOlder={isLoadingOlder}
        olderRetries={olderRetries}
        onLoadOlder={loadOlder}
        threadId={activeThreadId}
        onSuggestion={status === 'connected' && activeThreadId ? sendChat : undefined}
        onOpenComputerHelp={openComputerPanel}
        onOpenComputer={openWatchedComputer}
        watchedComputerId={watchPanelWidth === null ? undefined : watchedComputerId}
        helpPanelOpen={computerPanelWidth !== null}
        onRetry={connection.retry}
        onEdit={handleEditFailed}
        captions={voice.status === 'live' && voice.callThreadId === activeThreadId ? voice.captions : undefined}
      />
      {desktopHelp.length > 0 && (
        <ChatComputerPanel
          requests={desktopHelp}
          reopenRequest={computerPanelRequest}
          onLayoutChange={changeHelpPanelWidth}
          onResizingChange={setComputerPanelResizing}
        />
      )}
      {watchRequest && (
        <ChatComputerWatchPanel
          key={watchRequest.token}
          computerId={watchRequest.computerId}
          agentName={agent.name}
          threadId={activeThreadId}
          onSelectComputer={selectWatchedComputer}
          onOpenHelp={openHelpRequest}
          onClosed={closeWatchedComputer}
          onLayoutChange={setWatchPanelWidth}
          onResizingChange={setComputerPanelResizing}
        />
      )}
      <div className="mx-auto w-full max-w-3xl px-4 empty:hidden">
        <ComputerWaiting threadId={activeThreadId} />
      </div>
      <ChatInput
        value={message}
        onChange={setMessage}
        onSend={handleSend}
        isPending={isWorking}
        onCancel={handleCancel}
        // Nothing is sent before a thread exists: a message needs one to belong to.
        connectionStatus={activeThreadId || status === 'update-required' ? status : 'connecting'}
        attachments={attachments}
        onFilesSelected={handleFilesSelected}
        onRemoveAttachment={handleRemoveAttachment}
        contextUsage={contextUsage}
        isCompacting={isCompacting}
        dictation={dictation}
        dictationBlockedReason={dictationBlockedReason}
        commands={commands}
        onCommandListOpen={handleCommandListOpen}
      />
      <FeedbackDialog
        isOpen={dialog?.kind === 'feedback'}
        onClose={() => setDialog(null)}
        onSent={() => {
          setDialog(null);
          appendSystemMessage('Sent to the Prism team.');
        }}
      />
      <ContextBreakdownDialog
        // An answer that arrives after a switch belongs to the conversation it was asked in.
        breakdown={dialog?.kind === 'context' && dialog.threadId === activeThreadId ? dialog.breakdown : null}
        onClose={() => setDialog(null)}
      />
    </div>
  );
}
