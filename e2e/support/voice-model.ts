/**
 * What the mock voice model has seen, and the waits the voice steps are built from.
 *
 * Every voice surface, the chat header's call and the composer's voice message, is driven
 * through the real SPA against
 * `support/mock-realtime-server.ts`, and all of them read the same counters to tell what
 * crossed the wire from what is merely on screen. The counters run
 * for the life of the mock process, so a scenario takes a baseline and asserts on growth
 * from it. Tests run one at a time (`workers: 1`), which is why one module variable holds
 * that baseline.
 *
 * Every wait here reports the exchange when it gives up, so a failure names the step that
 * did not complete instead of only the assertion that ran. What the page itself showed is
 * the caller's to describe, since the two surfaces show it differently.
 */

import { expect, type Locator, type Page } from '@playwright/test';
import { MOCK_REALTIME_PORT } from './mock-realtime-port';

const MOCK_URL = `http://127.0.0.1:${MOCK_REALTIME_PORT}`;
const STATE_URL = `${MOCK_URL}/state`;

/** How much of the microphone counts as the browser reaching the model. */
export const MICROPHONE_MS = 500;
/** Long enough for a slow runner to open a socket and pass audio through it. */
export const EXCHANGE_TIMEOUT_MS = 30_000;

export interface MockState {
  /** How many voice sessions the model has open right now. */
  sessions: number;
  managedHandshakes: number;
  inboundMs: number;
  responsesRequested: number;
  deltasSent: number;
  /** Windows of a handed-over screen recording, and what each held. */
  recordingSegments: number;
  recordingImages: number;
  recordingAudioMs: number;
  dictationsTranscribed: number;
  /** The text-only items the newest session was given, joined by newlines. */
  contextText: string;
  /** The voice the newest session asked to speak with, or empty when it named none. */
  voice: string;
  /** The tools the newest session declared. */
  declaredTools: string[];
  /** The results the runtime sent back for steered calls, in order. */
  toolOutputs: { name: string; output: string }[];
  /** Whether an answer waits for `releaseAnswer`. */
  answerHeld: boolean;
  /** The questions whether an utterance was meant for the agent, answered so far. */
  addressedAsked: number;
}

/** What the page showed and complained about, for the same failure message. */
export type DescribeScreen = () => Promise<string>;

let baseline: MockState = {
  sessions: 0,
  managedHandshakes: 0,
  inboundMs: 0,
  responsesRequested: 0,
  deltasSent: 0,
  recordingSegments: 0,
  recordingImages: 0,
  recordingAudioMs: 0,
  dictationsTranscribed: 0,
  contextText: '',
  voice: '',
  declaredTools: [],
  toolOutputs: [],
  answerHeld: false,
  addressedAsked: 0,
};

export async function readState(): Promise<MockState> {
  const response = await fetch(STATE_URL);
  if (!response.ok) {
    throw new Error(`the voice model answered ${response.status} at ${STATE_URL}`);
  }
  return (await response.json()) as MockState;
}

/** Take the baseline every later assertion is growth on, and hand it back. */
export async function takeBaseline(): Promise<MockState> {
  // A scenario that failed mid-steer leaves a tool call or a held answer behind.
  const reset = await fetch(`${MOCK_URL}/reset-steering`, { method: 'POST' });
  if (!reset.ok) throw new Error(`the voice model answered ${reset.status} to a reset`);
  baseline = await readState();
  return baseline;
}

export function getBaseline(): MockState {
  return baseline;
}

/** The whole exchange in one line, for a failure message. */
export function describeExchange(state: MockState): string {
  return (
    `voice model: sessions open=${state.sessions}, ` +
    `microphone=${Math.round(state.inboundMs - baseline.inboundMs)}ms, ` +
    `answers requested=${state.responsesRequested - baseline.responsesRequested}, ` +
    `audio frames sent=${state.deltasSent - baseline.deltasSent}, ` +
    `recording windows=${state.recordingSegments - baseline.recordingSegments} ` +
    `(${state.recordingImages - baseline.recordingImages} pictures, ` +
    `${Math.round(state.recordingAudioMs - baseline.recordingAudioMs)}ms of narration), ` +
    `dictations transcribed=${state.dictationsTranscribed - baseline.dictationsTranscribed}, ` +
    `utterances judged=${state.addressedAsked - baseline.addressedAsked}, ` +
    `voice=${state.voice || 'none'} ` +
    `(counted since this scenario started)`
  );
}

/**
 * Wait for something the mock can report, and name the step of the exchange that did not
 * complete when it never arrives.
 */
export async function waitForModel(
  what: string,
  ok: (state: MockState) => boolean,
  describeScreen: DescribeScreen,
): Promise<void> {
  const deadline = Date.now() + EXCHANGE_TIMEOUT_MS;
  let state = await readState();
  while (!ok(state) && Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, 250));
    state = await readState();
  }
  if (ok(state)) return;
  throw new Error(
    `${what} did not happen within ${EXCHANGE_TIMEOUT_MS}ms. ` +
      `${describeExchange(state)}. ${await describeScreen()}`,
  );
}

/** Wait for something on screen, and report the same exchange when it is absent. */
export async function waitForScreen(
  what: string,
  locator: Locator,
  describeScreen: DescribeScreen,
): Promise<void> {
  try {
    await expect(locator).toBeVisible({ timeout: EXCHANGE_TIMEOUT_MS });
  } catch {
    throw new Error(
      `${what} did not appear within ${EXCHANGE_TIMEOUT_MS}ms. ` +
        `${describeExchange(await readState())}. ${await describeScreen()}`,
    );
  }
}

/**
 * Console errors and uncaught page errors seen since the scenario's baseline.
 *
 * A page can only say that the audio path did not open; which of the microphone, the
 * audio context and the worklet module refused is in the console. Collected here so a
 * failure names itself from the report instead of needing the browser reopened.
 */
let pageProblems: string[] = [];
const watchedPages = new WeakSet<Page>();

export function watchPage(page: Page): void {
  pageProblems = [];
  if (watchedPages.has(page)) return;
  watchedPages.add(page);
  page.on('console', (message) => {
    if (message.type() === 'error') pageProblems.push(`console: ${message.text()}`);
  });
  page.on('pageerror', (error) => pageProblems.push(`page error: ${error.message}`));
}

export function describeBrowser(): string {
  return `browser: ${pageProblems.length === 0 ? 'nothing on the console' : pageProblems.join(' | ')}`;
}

/** Make the model's next answer call `name`; the answer to its result then waits. */
export async function callToolNext(name: string, args: Record<string, unknown> = {}): Promise<void> {
  const response = await fetch(`${MOCK_URL}/next-tool-call`, {
    method: 'POST',
    body: JSON.stringify({ name, arguments: JSON.stringify(args) }),
  });
  if (!response.ok) throw new Error(`the voice model answered ${response.status} to a tool call`);
}

/** Make the model take the next utterance as meant for the agent. It takes every other one as not. */
export async function addressNextTurn(): Promise<void> {
  const response = await fetch(`${MOCK_URL}/address-next-turn`, { method: 'POST' });
  if (!response.ok) throw new Error(`the voice model answered ${response.status} to an addressed turn`);
}

/** Send the answer that waits after a tool's result. */
export async function releaseAnswer(): Promise<void> {
  const response = await fetch(`${MOCK_URL}/release-answer`, { method: 'POST' });
  if (!response.ok) throw new Error(`the voice model held no answer (${response.status})`);
}
