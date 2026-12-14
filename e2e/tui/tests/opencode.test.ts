/**
 * End-to-end coverage for `LLM_PROVIDER=opencode` against an in-process
 * OpenCode-compatible HTTP server (`/v1/models`, `/openai/v1/responses`).
 *
 * Lives in the TUI e2e suite (like `llama-cpp.test.ts`) because each TUI spec
 * boots its own isolated `prism-server` with its own `LLM_PROVIDER`.
 */

import http from 'node:http';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import stripAnsi from 'strip-ansi';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, KEYS, type TuiSession } from '../harness';
import {
  setupRuntime,
  resetThread,
  runtimeRequest,
  waitForStoredMessage,
  webThreadCount,
  type RuntimeTestEnv,
} from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/opencode.feature'), 'utf8'),
);

const CHAT_MODEL = 'kimi-k3';
const UNSERVED_CLASSIFICATION_MODEL = 'gate-model-not-served';

interface ResponsesRequest {
  input?: { role?: string; content?: unknown }[];
  tools?: unknown[];
}

/** One request to the Responses endpoint, as the stub saw it. */
interface SeenRequest {
  lastUserText: string;
  isChat: boolean;
  session: string | undefined;
  authorization: string | undefined;
}

interface StubState {
  baseUrl: string;
  requests: SeenRequest[];
  userAgents: (string | undefined)[];
  close(): Promise<void>;
}

function inputText(content: unknown): string {
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return '';
  return content
    .map((part) =>
      part && typeof part === 'object' && typeof (part as { text?: unknown }).text === 'string'
        ? (part as { text: string }).text
        : '',
    )
    .join('\n');
}

function reply(text: string): string {
  return JSON.stringify({
    id: 'resp_opencode',
    created_at: 1_795_443_342,
    model: CHAT_MODEL,
    output: [
      {
        type: 'message',
        id: 'msg_opencode',
        role: 'assistant',
        content: [{ type: 'output_text', text, annotations: [] }],
      },
    ],
    usage: { input_tokens: 400, output_tokens: 10 },
  });
}

async function startOpenCodeStub(): Promise<StubState> {
  const requests: SeenRequest[] = [];
  const userAgents: (string | undefined)[] = [];

  const server = http.createServer((req, res) => {
    let rawBody = '';
    req.on('data', (chunk) => {
      rawBody += chunk;
    });
    req.on('end', () => {
      userAgents.push(req.headers['user-agent']);
      res.setHeader('content-type', 'application/json');

      if (req.method === 'GET' && req.url === '/v1/models') {
        res.end(JSON.stringify({ object: 'list', data: [{ id: CHAT_MODEL, object: 'model' }] }));
        return;
      }

      if (req.method === 'POST' && req.url === '/openai/v1/responses') {
        const body = JSON.parse(rawBody) as ResponsesRequest;
        const userItems = (body.input ?? []).filter((item) => item.role === 'user');
        const lastUserText = inputText(userItems[userItems.length - 1]?.content);
        const session = req.headers['x-opencode-session'];
        requests.push({
          lastUserText,
          // Only the chat turn sends the agent's tools; gates and titles send none.
          isChat: Array.isArray(body.tools) && body.tools.length > 0,
          session: typeof session === 'string' ? session : undefined,
          authorization: req.headers.authorization,
        });
        const marker = /(FIRST_ONE|FIRST_TWO|SECOND_ONE)/.exec(lastUserText)?.[1];
        res.end(reply(marker ? `OPENCODE_OK ${marker}` : 'OPENCODE_OK'));
        return;
      }

      res.statusCode = 404;
      res.end(JSON.stringify({ error: 'not found' }));
    });
  });

  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  if (!address || typeof address === 'string') {
    throw new Error('Failed to bind the OpenCode stub');
  }
  return {
    baseUrl: `http://127.0.0.1:${address.port}`,
    requests,
    userAgents,
    close() {
      return new Promise((resolve, reject) => {
        server.close((err) => (err ? reject(err) : resolve()));
      });
    },
  };
}

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

let stub: StubState;
let env: RuntimeTestEnv;
let session: TuiSession;

function logText(): string {
  return stripAnsi(env.runtime.logTail(400_000));
}

async function sendPrompt(prompt: string): Promise<void> {
  session.send(prompt);
  await sleep(200);
  session.send(KEYS.ENTER);
}

async function run(command: string): Promise<void> {
  session.send(`${command} `);
  await session.waitForFrame(new RegExp(`›\\s*${command}`), 5_000);
  session.send(KEYS.ENTER);
}

/** The sessions of the chat requests whose newest user message holds `marker`. */
function chatSessions(marker: string): (string | undefined)[] {
  return stub.requests
    .filter((request) => request.isChat && request.lastUserText.includes(marker))
    .map((request) => request.session);
}

describeFeature(
  feature,
  ({
    BeforeAllScenarios,
    AfterAllScenarios,
    BeforeEachScenario,
    AfterEachScenario,
    Scenario,
  }) => {
    BeforeAllScenarios(async () => {
      stub = await startOpenCodeStub();
      env = await setupRuntime({
        runtimeEnvOverrides: {
          LLM_PROVIDER: 'opencode',
          OPENCODE_BASE_URL: stub.baseUrl,
          OPENCODE_API_KEY: 'oc_sk_e2e',
          OPENCODE_MODEL_ID: CHAT_MODEL,
          OPENCODE_CLASSIFICATION_MODEL_ID: UNSERVED_CLASSIFICATION_MODEL,
          OPENCODE_EMBEDDING_MODEL_ID: '',
          OPENAI_API_KEY: 'sk-must-not-reach-opencode',
          AGENTIC_EVALS_CACHE_MODE: 'off',
        },
      });
    });

    AfterAllScenarios(async () => {
      if (env) await env.cleanup();
      if (stub) await stub.close();
    });

    BeforeEachScenario(async () => {
      resetThread(env.dbPath);
      session = startPrism({ env: env.prismEnv, runtime: env.runtime });
      await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });

    AfterEachScenario(async () => {
      if (session) await session.stop();
    });

    Scenario('Boots with opencode and names the models OpenCode serves', ({ Then, And }) => {
      Then(
        'the startup log reports provider {string} routing {string}',
        (_ctx, provider: string, routing: string) => {
          const log = logText();
          expect(log).toMatch(new RegExp(`provider:\\s*"?${provider}"?`));
          expect(log).toMatch(new RegExp(`routing:\\s*"?${routing}"?`));
        },
      );

      And(
        'the llm-provider endpoint reports {string} with no missing settings',
        async (_ctx, provider: string) => {
          const status = await runtimeRequest<{ provider: string; missingSettings: string[] }>(
            env.port,
            'GET',
            '/agents/llm-provider',
          );
          expect(status).toEqual({ provider, missingSettings: [] });
        },
      );

      And('the startup log names the served models for the unserved classification model', async () => {
        await expect
          .poll(logText, { timeout: 15_000 })
          .toContain(
            `OpenCode does not serve ${UNSERVED_CLASSIFICATION_MODEL}; set OPENCODE_CLASSIFICATION_MODEL_ID to one of the models it serves`,
          );
        expect(logText()).toMatch(new RegExp(`served: \\[\\s*"${CHAT_MODEL}"`));
      });
    });

    Scenario(
      'Each conversation sends its own stable OpenCode session as Prism Agent',
      ({ Given, When, Then, And }) => {
        Given('I sent "FIRST_ONE" and "FIRST_TWO" in one conversation', async () => {
          await sendPrompt('FIRST_ONE');
          await waitForStoredMessage(env.dbPath, 'AGENT', 'OPENCODE_OK FIRST_ONE', 60_000);
          await sendPrompt('FIRST_TWO');
          await waitForStoredMessage(env.dbPath, 'AGENT', 'OPENCODE_OK FIRST_TWO', 60_000);
        });

        When('I start a new conversation and send "SECOND_ONE"', async () => {
          const before = webThreadCount(env.dbPath);
          await run('/clear');
          await expect.poll(() => webThreadCount(env.dbPath), { timeout: 10_000 }).toBe(before + 1);
          await expect.poll(() => session.screen(), { timeout: 10_000 }).not.toContain('OPENCODE_OK FIRST_TWO');
          await sendPrompt('SECOND_ONE');
          await waitForStoredMessage(env.dbPath, 'AGENT', 'OPENCODE_OK SECOND_ONE', 60_000);
        });

        Then('both chat requests of the first conversation sent one session', () => {
          const sessions = [...chatSessions('FIRST_ONE'), ...chatSessions('FIRST_TWO')];
          expect(sessions.length).toBeGreaterThanOrEqual(2);
          expect(new Set(sessions).size).toBe(1);
          expect(sessions[0]).toMatch(/^ses_[0-9a-f]{32}$/);
        });

        And('the chat request of the second conversation sent another session', () => {
          const first = chatSessions('FIRST_ONE')[0];
          const second = chatSessions('SECOND_ONE');
          expect(second.length).toBeGreaterThanOrEqual(1);
          expect(new Set(second).size).toBe(1);
          expect(second[0]).toMatch(/^ses_[0-9a-f]{32}$/);
          expect(second[0]).not.toBe(first);
        });

        And('every request to OpenCode named Prism Agent as its user agent', () => {
          expect(stub.userAgents.length).toBeGreaterThan(0);
          for (const userAgent of stub.userAgents) {
            expect(userAgent).toMatch(/^Prism-Agent(\/\S+)?$/);
          }
        });

        And('every model request sent the OpenCode key', () => {
          for (const request of stub.requests) {
            expect(request.authorization).toBe('Bearer oc_sk_e2e');
          }
        });
      },
    );
  },
);
