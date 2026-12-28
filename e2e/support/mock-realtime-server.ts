/**
 * A local stand-in for OpenAI's Realtime API, so a voice call can be tested with
 * no OpenAI account and no metered socket.
 *
 * The runtime discovers its managed Azure endpoint from environment variables. It speaks only the part of the protocol the runtime uses: the session is
 * created, the audio the runtime appends is counted, a turn boundary is announced
 * once enough of it has arrived, with a fixed transcript, and a requested response
 * answers with a steady tone and a fixed transcript of it. Nothing here is a model —
 * the words are never read.
 *
 * A session configured with no turn detection is a dictation. It announces no turns, and
 * a commit answers with a transcript that states how much speech the buffer held, so a
 * scenario can tell the runtime's audio reached it from the text alone.
 *
 * `POST /next-tool-call` with `{ name, arguments }` makes the next answer call that tool.
 * The answer to the tool's result then waits for `POST /release-answer`, so a scenario
 * can check the page while the agent holds what the tool started. Until then the
 * microphone starts no new turn. A `/next-tool-call` set while an answer waits makes that
 * answer call the tool when it is released. `POST /reset-steering` clears both.
 *
 * On a call where the agent waits to be spoken to, the runtime asks beside the conversation
 * whether an utterance was meant for the agent. The answer is NO, and YES once after
 * `POST /address-next-turn`.
 *
 * `GET /state` reports what it has seen, so a failing scenario can name the step
 * that did not complete: a `sessions` of zero means the runtime has no socket open,
 * an `inboundMs` of zero means the browser's microphone did not reach it, and a
 * `deltasSent` of zero means the runtime never asked for an answer. `sessions` is a
 * count rather than a flag, so a second session opening while one is still up is
 * visible instead of hidden behind the first one's close.
 *
 * Run by Playwright as a `webServer`; `GET /health` is what it waits for.
 */

import http from 'http';
import { WebSocketServer, type WebSocket } from 'ws';
import { MOCK_REALTIME_PORT } from './mock-realtime-port';
import { MANAGED_VOICE_KEY, MANAGED_VOICE_PATH } from './managed-voice';
import { MOCK_SPOKEN_ANSWER, MOCK_SPOKEN_QUESTION, MOCK_UTTERANCE_MS } from './mock-call-words';

/** pcm16 mono at the rate the Realtime API speaks, in both directions. */
const SAMPLE_RATE = 24_000;
/** A sample this small is background noise, not speech. */
const SILENCE_FLOOR = 500;
/** The answer: a plain 440 Hz tone, long enough for the browser to measure it. */
const TONE_HZ = 440;
const TONE_MS = 2_000;
/** One delta carries this much of it, as the real API streams rather than dumps. */
const DELTA_MS = 200;

const state = {
  /** How many sockets are open right now. */
  sessions: 0,
  managedHandshakes: 0,
  inboundMs: 0,
  responsesRequested: 0,
  deltasSent: 0,
  /** Windows of a handed-over recording, and what each held. */
  recordingSegments: 0,
  recordingImages: 0,
  recordingAudioMs: 0,
  /** Dictation buffers committed and answered with a transcript. */
  dictationsTranscribed: 0,
  /** The text-only items the newest session was given, joined by newlines. */
  contextText: '',
  /** The voice the newest session asked to speak with, or empty when it named none. */
  voice: '',
  /** The tools the newest session declared. */
  declaredTools: [] as string[],
  /** The results the runtime sent back for steered calls, in order. */
  toolOutputs: [] as { name: string; output: string }[],
  /** Whether an answer waits for `POST /release-answer`. */
  answerHeld: false,
  /** The questions whether an utterance was meant for the agent, answered so far. */
  addressedAsked: 0,
};

/** The call the next answer makes, set by `POST /next-tool-call`. */
let nextToolCall: { name: string; arguments: string } | null = null;
/** Sends the rest of the answer held after a tool's result. */
let heldAnswer: (() => void) | null = null;
/** Set from a steered call until its answer is released: the microphone starts no turn. */
let steering = false;
/** Set by `POST /address-next-turn`: the next utterance is meant for the agent. */
let addressNextTurn = false;

/** Clear what `/next-tool-call` set, so a failed scenario leaves the next one a plain model. */
function resetSteering(): void {
  nextToolCall = null;
  heldAnswer = null;
  steering = false;
  addressNextTurn = false;
  state.answerHeld = false;
}

const server = http.createServer((req, res) => {
  if (req.method === 'POST' && req.url === '/next-tool-call') {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      let call: { name?: string; arguments?: string };
      try {
        call = JSON.parse(body || '{}');
      } catch {
        res.writeHead(400);
        res.end();
        return;
      }
      nextToolCall = { name: call.name ?? '', arguments: call.arguments ?? '{}' };
      res.writeHead(204);
      res.end();
    });
    return;
  }
  if (req.method === 'POST' && req.url === '/address-next-turn') {
    addressNextTurn = true;
    res.writeHead(204);
    res.end();
    return;
  }
  if (req.method === 'POST' && req.url === '/reset-steering') {
    resetSteering();
    res.writeHead(204);
    res.end();
    return;
  }
  if (req.method === 'POST' && req.url === '/release-answer') {
    const send = heldAnswer;
    heldAnswer = null;
    state.answerHeld = false;
    steering = false;
    send?.();
    res.writeHead(send ? 204 : 409);
    res.end();
    return;
  }
  if (req.url === '/health') {
    res.writeHead(200, { 'content-type': 'text/plain' });
    res.end('ok');
    return;
  }
  if (req.url === '/state') {
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify(state));
    return;
  }
  res.writeHead(404);
  res.end();
});

const wss = new WebSocketServer({
  server,
  path: `${MANAGED_VOICE_PATH}/realtime`,
  verifyClient: ({ req }: { req: http.IncomingMessage }) => req.headers.authorization === `Bearer ${MANAGED_VOICE_KEY}`,
});

wss.on('connection', (ws: WebSocket) => {
  state.sessions += 1;
  state.managedHandshakes += 1;
  state.contextText = '';
  state.voice = '';
  state.declaredTools = [];
  state.toolOutputs = [];
  log(`session opened (${state.sessions} open)`);
  let turns = 0;
  // Both counted for this socket only. The turn boundary is a property of one
  // conversation, so a second session must not inherit the first one's audio.
  let heardMs = 0;
  let announcedMs = 0;
  let responses = 0;
  // Set by a `session.update` with turn detection off, which is how a dictation asks.
  let dictation = false;
  // Set when a tool's result arrives, so the answer to it waits for `/release-answer`.
  let toolAnswered = false;
  // The tool each call id on this socket named, to name the results that come back.
  const callNames = new Map<string, string>();

  send(ws, { type: 'session.created', session: { id: 'sess_mock' } });

  ws.on('message', (data) => {
    let event: {
      type?: string;
      audio?: string;
      event_id?: string;
      item?: unknown;
      response?: { tool_choice?: string; conversation?: string; metadata?: Record<string, string> };
      session?: {
        audio?: {
          input?: { turn_detection?: unknown; transcription?: { model?: string; keywords?: unknown } };
          output?: { voice?: string };
        };
        tools?: { name?: string }[];
      };
    };
    try {
      event = JSON.parse(data.toString());
    } catch {
      return;
    }

    // The real API rejects a whole update that gives `keywords` to a transcriber outside the
    // `gpt-live-transcribe` family, and applies none of it.
    const transcription = event.type === 'session.update' ? event.session?.audio?.input?.transcription : undefined;
    if (transcription?.keywords !== undefined && !transcription.model?.startsWith('gpt-live-transcribe')) {
      send(ws, {
        type: 'error',
        error: {
          type: 'invalid_request_error',
          message: "The 'keywords' parameter is not supported for this model.",
          param: 'session.audio.input.transcription.keywords',
          event_id: event.event_id,
        },
      });
      return;
    }

    // The real API confirms every update it applies, and a dictation waits for the confirmation.
    if (event.type === 'session.update') {
      dictation = event.session?.audio?.input?.turn_detection === null;
      if (event.session?.audio?.output?.voice) state.voice = event.session.audio.output.voice;
      if (Array.isArray(event.session?.tools)) {
        state.declaredTools = event.session.tools.map((tool) => tool.name ?? '');
      }
      send(ws, { type: 'session.updated', session: { id: 'sess_mock' } });
      return;
    }

    if (event.type === 'input_audio_buffer.commit' && dictation) {
      transcribe(ws, `item_mock_${++turns}`, heardMs);
      heardMs = 0;
      return;
    }

    if (event.type === 'conversation.item.create') {
      const output = event.item as { type?: string; call_id?: string; output?: unknown } | undefined;
      if (output?.type === 'function_call_output') {
        const name = callNames.get(output.call_id ?? '');
        if (name === undefined) return;
        const text = typeof output.output === 'string' ? output.output : JSON.stringify(output.output ?? '');
        state.toolOutputs.push({ name, output: text });
        toolAnswered = true;
        return;
      }
      countRecordingSegment(event.item);
      recordContext(event.item);
      return;
    }

    if (event.type === 'input_audio_buffer.append' && typeof event.audio === 'string') {
      const arrivedMs = speechMs(Buffer.from(event.audio, 'base64'));
      heardMs += arrivedMs;
      state.inboundMs += arrivedMs;
      if (dictation) return;
      if (steering) {
        announcedMs = heardMs;
        return;
      }
      // One turn per `MOCK_UTTERANCE_MS` of speech. The runtime answers a turn
      // boundary, so this is what makes the agent talk back.
      if (heardMs - announcedMs >= MOCK_UTTERANCE_MS) {
        announcedMs = heardMs;
        announceTurn(ws, `item_mock_${++turns}`, heardMs);
      }
      return;
    }

    if (event.type === 'response.create') {
      state.responsesRequested += 1;
      const responseId = `resp_mock_${++responses}`;
      if (event.response?.conversation === 'none') {
        answerAddressed(ws, responseId, event.response.metadata);
        return;
      }
      // A probe asks with `tool_choice: 'none'` and is never the answer a scenario steers.
      const probe = event.response?.tool_choice === 'none';
      if (nextToolCall && !probe) {
        const call = nextToolCall;
        nextToolCall = null;
        steering = true;
        callTool(ws, responseId, call, callNames);
        return;
      }
      if (toolAnswered && !probe) {
        toolAnswered = false;
        state.answerHeld = true;
        // Confirm the response now, so the runtime holds its one answer slot for it.
        send(ws, { type: 'response.created', response: { id: responseId } });
        heldAnswer = () => {
          const call = nextToolCall;
          if (!call) {
            answerWithTone(ws, responseId, { created: true });
            return;
          }
          nextToolCall = null;
          steering = true;
          callTool(ws, responseId, call, callNames, { created: true });
        };
        return;
      }
      answerWithTone(ws, responseId);
      return;
    }
  });

  ws.on('close', () => {
    resetSteering();
    state.sessions = Math.max(0, state.sessions - 1);
    log(`session closed (${state.sessions} open)`);
  });
});

/**
 * Count one window of a recording the runtime handed over.
 *
 * A window carries its label beside its audio, which is what tells it from a turn
 * somebody spoke — the real API's own items for those hold audio and nothing else.
 */
function countRecordingSegment(item: unknown): void {
  const content = (item as { content?: { type?: string; audio?: string }[] } | undefined)?.content;
  if (!Array.isArray(content)) return;
  const audio = content.filter((part) => part.type === 'input_audio');
  if (audio.length === 0 || audio.length === content.length) return;

  state.recordingSegments += 1;
  state.recordingImages += content.filter((part) => part.type === 'input_image').length;
  for (const part of audio) {
    state.recordingAudioMs += (Buffer.from(part.audio ?? '', 'base64').length / 2 / SAMPLE_RATE) * 1000;
  }
  log(`recording window ${state.recordingSegments}: ${content.length} parts`);
}

/** Keep the text of an item the runtime wrote, as opposed to a recording or a spoken turn. */
function recordContext(item: unknown): void {
  const content = (item as { content?: { type?: string; text?: string }[] } | undefined)?.content;
  if (!Array.isArray(content) || content.length === 0) return;
  if (!content.every((part) => part.type === 'input_text')) return;
  const text = content.map((part) => part.text ?? '').join('\n');
  state.contextText = state.contextText ? `${state.contextText}\n${text}` : text;
}

/** How much of a pcm16 buffer is loud enough to count as somebody speaking. */
function speechMs(pcm: Buffer): number {
  let loud = 0;
  for (let offset = 0; offset + 1 < pcm.length; offset += 2) {
    if (Math.abs(pcm.readInt16LE(offset)) > SILENCE_FLOOR) loud += 1;
  }
  return (loud / SAMPLE_RATE) * 1000;
}

/** The four frames the runtime reads as "somebody finished a sentence". */
function announceTurn(ws: WebSocket, itemId: string, heardMs: number): void {
  send(ws, { type: 'input_audio_buffer.speech_started', item_id: itemId });
  send(ws, { type: 'input_audio_buffer.speech_stopped', item_id: itemId });
  send(ws, { type: 'input_audio_buffer.committed', item_id: itemId });
  send(ws, {
    type: 'conversation.item.added',
    item: {
      id: itemId,
      type: 'message',
      role: 'user',
      content: [{ type: 'input_audio' }],
    },
  });
  send(ws, {
    type: 'conversation.item.input_audio_transcription.completed',
    item_id: itemId,
    transcript: MOCK_SPOKEN_QUESTION,
  });
  log(`turn ${itemId} committed after ${Math.round(heardMs)}ms of speech on this session`);
}

/**
 * Answer the question whether an utterance was meant for the agent. The runtime finds the
 * answer by the `metadata` it asked with.
 */
function answerAddressed(ws: WebSocket, responseId: string, metadata?: Record<string, string>): void {
  const text = addressNextTurn ? 'YES' : 'NO';
  addressNextTurn = false;
  send(ws, { type: 'response.created', response: { id: responseId, metadata } });
  send(ws, {
    type: 'response.done',
    response: { id: responseId, status: 'completed', metadata, output: [{ content: [{ text }] }] },
  });
  state.addressedAsked += 1;
  log(`said that an utterance was ${text === 'YES' ? '' : 'not '}meant for the agent`);
}

/** Answer a committed dictation with a transcript of how much speech it held. */
function transcribe(ws: WebSocket, itemId: string, heardMs: number): void {
  const transcript = `Mock dictation of ${Math.round(heardMs / 100) * 100} ms.`;
  send(ws, { type: 'input_audio_buffer.committed', item_id: itemId });
  send(ws, { type: 'conversation.item.input_audio_transcription.delta', item_id: itemId, delta: 'Mock dictation ' });
  send(ws, { type: 'conversation.item.input_audio_transcription.completed', item_id: itemId, transcript });
  state.dictationsTranscribed += 1;
  log(`dictation ${itemId} transcribed after ${Math.round(heardMs)}ms of speech`);
}

/**
 * Answer a `response.create` with a tone, streamed as the real API streams audio, and a
 * word of its transcript beside each of the first deltas.
 */
function answerWithTone(ws: WebSocket, responseId: string, { created = false } = {}): void {
  if (!created) send(ws, { type: 'response.created', response: { id: responseId } });

  const itemId = `${responseId}_item`;
  const chunkSamples = (SAMPLE_RATE * DELTA_MS) / 1000;
  const totalChunks = TONE_MS / DELTA_MS;
  const words = MOCK_SPOKEN_ANSWER.split(' ');
  for (let chunk = 0; chunk < totalChunks; chunk += 1) {
    send(ws, {
      type: 'response.output_audio.delta',
      response_id: responseId,
      item_id: itemId,
      delta: tone(chunk * chunkSamples, chunkSamples).toString('base64'),
    });
    if (chunk < words.length) {
      send(ws, {
        type: 'response.output_audio_transcript.delta',
        response_id: responseId,
        item_id: itemId,
        delta: chunk === 0 ? words[chunk] : ` ${words[chunk]}`,
      });
    }
    state.deltasSent += 1;
  }

  send(ws, { type: 'response.output_audio.done', response_id: responseId, item_id: itemId });
  send(ws, { type: 'response.done', response: { id: responseId, status: 'completed' } });
  log(`answered ${responseId} with ${TONE_MS}ms of tone`);
}

/** Answer a `response.create` with one call of `call.name`, as the real API streams one. */
function callTool(
  ws: WebSocket,
  responseId: string,
  call: { name: string; arguments: string },
  callNames: Map<string, string>,
  { created = false } = {},
): void {
  const callId = `call_${responseId}`;
  callNames.set(callId, call.name);
  if (!created) send(ws, { type: 'response.created', response: { id: responseId } });
  send(ws, {
    type: 'response.function_call_arguments.done',
    response_id: responseId,
    item_id: `${responseId}_item`,
    call_id: callId,
    name: call.name,
    arguments: call.arguments,
  });
  send(ws, {
    type: 'response.done',
    response: {
      id: responseId,
      status: 'completed',
      output: [{ type: 'function_call', call_id: callId, name: call.name }],
    },
  });
  log(`answered ${responseId} with a call of ${call.name}`);
}

/** `sampleCount` samples of a continuous sine, starting at sample `from`. */
function tone(from: number, sampleCount: number): Buffer {
  const pcm = Buffer.alloc(sampleCount * 2);
  for (let sample = 0; sample < sampleCount; sample += 1) {
    const t = (from + sample) / SAMPLE_RATE;
    pcm.writeInt16LE(Math.round(Math.sin(2 * Math.PI * TONE_HZ * t) * 20_000), sample * 2);
  }
  return pcm;
}

function send(ws: WebSocket, event: Record<string, unknown>): void {
  if (ws.readyState === ws.OPEN) ws.send(JSON.stringify(event));
}

function log(message: string): void {
  console.log(`[MockRealtime] ${message}`);
}

server.listen(MOCK_REALTIME_PORT, '127.0.0.1', () =>
  log(`listening on ws://127.0.0.1:${MOCK_REALTIME_PORT}${MANAGED_VOICE_PATH}/realtime`),
);
