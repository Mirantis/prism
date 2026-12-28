/**
 * A group's voice call. The steps play the two services around the runtime: the delivery
 * service, which posts the group and its messages, and the call server, which connects the
 * agent to the call. Both send the token id that the ingress would name. An app is a chat
 * socket with the headers the ingress writes for a signed-in person, as in
 * `live-sync.steps.ts`.
 *
 * `support/mock-realtime-server.ts` is the voice model: it hears a fixed question in every
 * `MOCK_UTTERANCE_MS` of sound.
 */

import { randomUUID } from 'node:crypto';
import WebSocket from 'ws';
import { createBdd } from 'playwright-bdd';
import { expect } from '@playwright/test';
import { AGENT_MESSAGES_TOKEN_ID, DEFAULT_AGENT_ID, DEFAULT_AGENT_SEED } from '../fixtures/test-data';
import { AGENT_MESSAGES_PORT } from '../support/agent-messages-port';
import { MOCK_SPOKEN_ANSWER, MOCK_SPOKEN_QUESTION, MOCK_UTTERANCE_MS } from '../support/mock-call-words';
import { RUNTIME_PORT } from '../support/runtime-port';
import {
  EXCHANGE_TIMEOUT_MS,
  addressNextTurn,
  describeExchange,
  getBaseline,
  readState,
  takeBaseline,
  waitForModel,
} from '../support/voice-model';

const { Given, When, Then, After } = createBdd();

const SERVICE_HEADERS = { 'x-forwarded-token-id': AGENT_MESSAGES_TOKEN_ID };
/** One frame of sound is 20 ms of mono pcm16 at 24 kHz. */
const FRAME_MS = 20;
const FRAME_SAMPLES = 480;
/** How long the agent stays quiet before a step takes it as silent. */
const SILENT_MS = 1_500;

type Frame = { type: string; re?: string; payload?: Record<string, unknown> };
type Author = { kind: 'person' | 'agent'; id: string; name: string };

const THIS_AGENT: Author = { kind: 'agent', id: DEFAULT_AGENT_ID, name: DEFAULT_AGENT_SEED.name };

/** The id of a person or an agent. A person's has the colons of a federated account. */
const idOf = (name: string) => `f:e2e:${name.toLowerCase()}`;

/** A socket to the runtime, with the text frames it got and how it ended. */
class Socket {
  readonly frames: Frame[] = [];
  soundBytes = 0;
  closeCode: number | undefined;

  private constructor(readonly ws: WebSocket) {
    ws.on('message', (data: Buffer, isBinary: boolean) => {
      if (isBinary) this.soundBytes += data.length;
      else this.frames.push(JSON.parse(data.toString()) as Frame);
    });
    ws.on('close', (code) => (this.closeCode = code));
  }

  static async open(url: string, headers: Record<string, string>): Promise<Socket> {
    const ws = new WebSocket(url, { headers });
    const socket = new Socket(ws);
    await new Promise<void>((resolve, reject) => {
      ws.once('open', resolve);
      ws.once('error', reject);
    });
    return socket;
  }

  send(frame: Record<string, unknown>): void {
    this.ws.send(JSON.stringify(frame));
  }

  all(type: string): Record<string, unknown>[] {
    return this.frames.filter((frame) => frame.type === type).map((frame) => frame.payload ?? {});
  }

  /** Wait for a frame, and fail with every frame that came when it does not. */
  async next(what: string, match: (frame: Frame) => boolean): Promise<Frame> {
    await expect
      .poll(() => (this.frames.some(match) ? 'arrived' : JSON.stringify(this.frames)), {
        message: what,
        timeout: EXCHANGE_TIMEOUT_MS,
      })
      .toBe('arrived');
    return this.frames.find(match)!;
  }
}

/** The call server's side of one call: it sends sound without a gap, and names who speaks. */
class Call {
  private speech = 0;
  private readonly clock: NodeJS.Timeout;

  constructor(
    readonly callId: string,
    readonly socket: Socket,
  ) {
    const started = Date.now();
    let sent = 0;
    this.clock = setInterval(() => {
      // By the clock, so a late timer leaves no gap in the sound.
      for (; sent * FRAME_MS < Date.now() - started; sent += 1) this.sendSound();
    }, FRAME_MS);
  }

  /** One utterance, as the voice model takes it. */
  speak(id: string): void {
    this.socket.send({ type: 'voice_speaking', payload: { speaking: [id] } });
    this.speech = MOCK_UTTERANCE_MS / FRAME_MS;
  }

  said(): Record<string, unknown>[] {
    return this.socket.all('voice_said');
  }

  stopSound(): void {
    clearInterval(this.clock);
  }

  private sendSound(): void {
    if (this.socket.ws.readyState !== WebSocket.OPEN) return;
    const loud = this.speech > 0;
    this.socket.ws.send(Buffer.from(new Int16Array(FRAME_SAMPLES).fill(loud ? 8_000 : 0).buffer));
    if (loud && --this.speech === 0) {
      this.socket.send({ type: 'voice_speaking', payload: { speaking: [] } });
    }
  }
}

// Scenarios run one at a time (workers: 1), so module state belongs to the current scenario.
let groupId: string | undefined;
let call: Call | undefined;
const apps = new Map<string, Socket>();
/** The deliveries, one after another, as the delivery service sends them. */
let deliveries: Promise<void> = Promise.resolve();
let seq = 0;

function onCall(): Call {
  if (!call) throw new Error('The agent is on no call');
  return call;
}

async function deliver(delivery: Record<string, unknown>): Promise<void> {
  const response = await fetch(`http://localhost:${AGENT_MESSAGES_PORT}/agents/groups`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...SERVICE_HEADERS },
    body: JSON.stringify(delivery),
  });
  expect(response.status, await response.text()).toBe(202);
}

/** Bring what was said on the call back to the agent, as a message of the group. */
function deliverWords(said: Record<string, unknown>, author: Author): void {
  const message = {
    id: said.id,
    seq: ++seq,
    author,
    text: said.text,
    mentions: [],
    everyone: false,
    replyTo: null,
    createdAt: new Date().toISOString(),
  };
  deliveries = deliveries.then(() => deliver({ kind: 'message', groupId, message, history: true }));
}

const describeCall = async () => `call: ${JSON.stringify(call?.socket.frames ?? [])}`;

After(async () => {
  call?.stopSound();
  call?.socket.ws.close();
  call = undefined;
  for (const app of apps.values()) app.ws.close();
  apps.clear();
  await deliveries.catch(() => {});
  deliveries = Promise.resolve();
  seq = 0;
  // The runtime keeps its groups in memory, so deleting the rows is not enough.
  if (groupId) await deliver({ kind: 'deleted', groupId });
  groupId = undefined;
});

Given('the agent is in the group {string} with the agent {string}', async ({}, name: string, other: string) => {
  const id = randomUUID();
  const members = [
    { id: THIS_AGENT.id, name: THIS_AGENT.name },
    { id: idOf(other), name: other },
  ];
  await deliver({ kind: 'members', group: { id, name, you: THIS_AGENT.id, members } });
  groupId = id;
});

Given('{string} follows the group in an app', async ({}, name: string) => {
  const app = await Socket.open(`ws://localhost:${RUNTIME_PORT}/api/ws`, {
    'x-forwarded-user': `${name.toLowerCase()}@example.com`,
    'x-forwarded-user-id': idOf(name),
    'x-forwarded-user-display-name': encodeURIComponent(name),
  });
  apps.set(name, app);
  const payload = { protocol: 2, client: { name: 'e2e' }, groups: true };
  app.send({ type: 'hello', id: 'hello', payload });
  const welcome = await app.next('the welcome', (frame) => frame.type === 'welcome');
  expect(welcome.payload?.calls).toBe(true);
});

When(
  'the call server puts the agent on a call with {string}, {string} and the agent {string}',
  async ({}, one: string, two: string, other: string) => {
    await takeBaseline();
    const socket = await Socket.open(`ws://localhost:${AGENT_MESSAGES_PORT}/agents/calls`, SERVICE_HEADERS);
    const callId = randomUUID();
    const participants = [
      { id: idOf(one), kind: 'person', name: one },
      { id: idOf(two), kind: 'person', name: two },
      { id: idOf(other), kind: 'agent', name: other },
    ];
    socket.send({ type: 'voice_start', payload: { groupId, callId, screenShare: false, participants } });
    const state = await socket.next(
      'the agent on the call',
      (frame) => frame.type === 'voice_state' || frame.type === 'voice_error',
    );
    expect(state.payload).toMatchObject({ state: 'live' });
    call = new Call(callId, socket);
  },
);

When('the app of {string} says that its person is on the call', async ({}, name: string) => {
  const app = apps.get(name)!;
  app.send({ type: 'on_call', id: 'on-call', payload: { groupId, callId: onCall().callId } });
  const answer = await app.next('the answer to on_call', (frame) => frame.re === 'on-call');
  expect(answer.type).toBe('ack');
});

When('{string} asks this agent something on the call', async ({}, name: string) => {
  await addressNextTurn();
  onCall().speak(idOf(name));
});

When('{string} asks somebody else something on the call', async ({}, name: string) => {
  onCall().speak(idOf(name));
});

Then('the call server gets the question under the name of {string}', async ({}, name: string) => {
  const { socket } = onCall();
  const said = await socket.next(
    `the words of ${name}`,
    (frame) => frame.type === 'voice_said' && frame.payload?.participant === idOf(name),
  );
  expect(said.payload?.text).toBe(MOCK_SPOKEN_QUESTION);
  deliverWords(said.payload!, { kind: 'person', id: idOf(name), name });
});

Then(
  /^the agent knew that "([^"]*)" spoke, a person who is (signed in|not signed in)$/,
  async ({}, name: string, signedIn: string) => {
    const note = `Speaking now: "${name}", a person who is ${signedIn}.`;
    await waitForModel(`the note "${note}"`, (state) => state.contextText.includes(note), describeCall);
  },
);

Then("the call server gets the agent's voice and the words it said", async () => {
  const { socket } = onCall();
  const said = await socket.next(
    "the agent's words",
    (frame) => frame.type === 'voice_said' && frame.payload?.participant === null,
  );
  expect(said.payload?.text).toBe(MOCK_SPOKEN_ANSWER);
  expect(socket.soundBytes).toBeGreaterThan(0);
  deliverWords(said.payload!, THIS_AGENT);
});

Then('the agent says nothing to it', async () => {
  const { addressedAsked, deltasSent } = getBaseline();
  await waitForModel(
    'the question whether the second utterance was meant for the agent',
    (state) => state.addressedAsked === addressedAsked + 2,
    describeCall,
  );
  const answered = (await readState()).deltasSent;
  expect(answered).toBeGreaterThan(deltasSent);
  await new Promise((resolve) => setTimeout(resolve, SILENT_MS));
  const state = await readState();
  expect(state.deltasSent, describeExchange(state)).toBe(answered);
  expect(onCall().said().filter((said) => said.participant === null)).toHaveLength(1);
});

When('the call server ends the call', async () => {
  onCall().socket.send({ type: 'voice_stop', payload: {} });
});

Then('the agent has left the call', async () => {
  const { socket } = onCall();
  await socket.next(
    'the end of the call',
    (frame) => frame.type === 'voice_state' && frame.payload?.state === 'ended',
  );
  await expect.poll(() => socket.closeCode, { message: 'the close of the socket' }).toBe(1000);
  expect(socket.all('voice_error')).toEqual([]);
  await waitForModel('the end of the voice session', (state) => state.sessions === 0, describeCall);
});

Then(
  'the app of {string} shows what {string}, the agent and {string} said as messages of the group',
  async ({}, name: string, one: string, two: string) => {
    await deliveries;
    const expected = [
      ['USER', one, MOCK_SPOKEN_QUESTION, 1],
      ['AGENT', null, MOCK_SPOKEN_ANSWER, 2],
      ['USER', two, MOCK_SPOKEN_QUESTION, 3],
    ];
    await expect
      .poll(
        () =>
          apps
            .get(name)!
            .all('message')
            .filter((message) => message.groupId === groupId)
            .map((message) => [message.role, message.senderName, message.content, message.groupSeq]),
        { message: 'the messages of the group' },
      )
      .toEqual(expected);
  },
);
