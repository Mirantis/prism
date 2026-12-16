/**
 * End-to-end coverage for `LLM_PROVIDER=llama-cpp` against an in-process
 * `llama-server`-compatible HTTP server (`/v1/models`, `/props`, `/v1/messages`).
 *
 * Lives in the TUI e2e suite (like `bedrock-mantle.test.ts`) because each TUI
 * spec boots its own isolated `prism-server` on a free port with its own
 * `LLM_PROVIDER`, database, and workspace.
 */

import http from 'node:http';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import Database from 'better-sqlite3';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import stripAnsi from 'strip-ansi';
import { BOOT_FRAME_TIMEOUT_MS, CONTEXT_PATTERN, startPrism, KEYS, type TuiSession } from '../harness';
import {
  setupRuntime,
  resetThread,
  runtimeRequest,
  waitForStoredMessage,
  type RuntimeTestEnv,
} from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/llama-cpp.feature'), 'utf8'),
);

const SERVED_MODEL = 'local-qwen3.gguf';
/** The thinking of the reply to `THINK_ONLY`, with a pair of asterisks a Markdown pass would drop. */
const THOUGHT = '13*17 = 221 … 221 = 13*17';
const DISCOVERED_N_CTX = 32768;

interface MessageRequest {
  model?: string;
  messages?: { role: string; content: unknown }[];
}

interface StubState {
  server: http.Server;
  baseUrl: string;
  probePaths: string[];
  overflowTriggered: boolean;
  reset(): void;
  close(): Promise<void>;
}

function messageText(content: unknown): string {
  if (typeof content === 'string') return content;
  if (!Array.isArray(content)) return '';
  return content
    .map((part) => {
      if (!part || typeof part !== 'object') return '';
      const record = part as Record<string, unknown>;
      if (typeof record.text === 'string') return record.text;
      if (typeof record.content === 'string') return record.content;
      if (Array.isArray(record.content)) return messageText(record.content);
      return '';
    })
    .join('\n');
}

async function startLlamaServerStub(): Promise<StubState> {
  const probePaths: string[] = [];
  let overflowTriggered = false;

  const server = http.createServer((req, res) => {
    let rawBody = '';
    req.on('data', (chunk) => {
      rawBody += chunk;
    });
    req.on('end', () => {
      res.setHeader('content-type', 'application/json');

      if (req.method === 'GET' && req.url === '/v1/models') {
        probePaths.push(req.url);
        res.end(
          JSON.stringify({
            object: 'list',
            data: [{ id: SERVED_MODEL, object: 'model' }],
          }),
        );
        return;
      }

      if (req.method === 'GET' && req.url?.startsWith('/props')) {
        probePaths.push(req.url);
        res.end(
          JSON.stringify({
            default_generation_settings: { n_ctx: DISCOVERED_N_CTX },
            total_slots: 1,
          }),
        );
        return;
      }

      if (req.method === 'POST' && req.url === '/v1/messages') {
        const body = JSON.parse(rawBody) as MessageRequest;
        const messages = body.messages ?? [];
        const last = messages[messages.length - 1];
        const lastText = messageText(last?.content);
        const allText = messages.map((m) => messageText(m.content)).join('\n');

        // Compaction summary request.
        if (lastText.includes('Summarize this conversation so the summary can replace the full history')) {
          res.end(
            JSON.stringify({
              id: 'msg_compact',
              type: 'message',
              role: 'assistant',
              content: [{ type: 'text', text: '## Goal\n- Earlier exchange summarized.' }],
              model: SERVED_MODEL,
              stop_reason: 'end_turn',
              stop_sequence: null,
              usage: { cache_read_input_tokens: 0, input_tokens: 200, output_tokens: 20 },
            }),
          );
          return;
        }

        // Overflow scenario: reject TRIGGER_OVERFLOW with llama-server's
        // exceed_context_size_error so Prism triggers recovery compaction.
        if (lastText.includes('TRIGGER_OVERFLOW')) {
          overflowTriggered = true;
          res.statusCode = 400;
          res.end(
            JSON.stringify({
              error: {
                code: 400,
                message: `request (40000 tokens) exceeds the available context size (${DISCOVERED_N_CTX} tokens)`,
                type: 'exceed_context_size_error',
              },
            }),
          );
          return;
        }

        if (lastText.includes('AFTER_OVERFLOW')) {
          res.end(
            JSON.stringify({
              id: 'msg_recovered',
              type: 'message',
              role: 'assistant',
              content: [{ type: 'text', text: 'OVERFLOW_RECOVERED' }],
              model: SERVED_MODEL,
              stop_reason: 'end_turn',
              stop_sequence: null,
              usage: { cache_read_input_tokens: 100, input_tokens: 300, output_tokens: 10 },
            }),
          );
          return;
        }

        // Thinking scenario: a reply that thinks and calls no tool.
        if (lastText.includes('THINK_ONLY')) {
          res.end(
            JSON.stringify({
              id: 'msg_thought',
              type: 'message',
              role: 'assistant',
              content: [
                { type: 'thinking', thinking: THOUGHT, signature: '' },
                { type: 'text', text: 'THOUGHT_REPLY' },
              ],
              model: SERVED_MODEL,
              stop_reason: 'end_turn',
              stop_sequence: null,
              usage: { cache_read_input_tokens: 0, input_tokens: 400, output_tokens: 10 },
            }),
          );
          return;
        }

        // Chat + tool exchange scenario: step 1 invokes shell_exec, step 2
        // verifies the tool_result and returns the final answer.
        if (allText.includes('Run a quick shell check')) {
          const hasToolResult =
            Array.isArray(last?.content) &&
            last.content.some(
              (part) =>
                part &&
                typeof part === 'object' &&
                (part as Record<string, unknown>).type === 'tool_result',
            );
          if (!hasToolResult) {
            res.end(
              JSON.stringify({
                id: 'msg_tool_call',
                type: 'message',
                role: 'assistant',
                content: [
                  { type: 'thinking', thinking: 'Running shell_exec', signature: '' },
                  {
                    type: 'tool_use',
                    id: 'toolu_llama_1',
                    name: 'shell_exec',
                    input: { command: 'echo LLAMA_TOOL_OK' },
                  },
                ],
                model: SERVED_MODEL,
                stop_reason: 'tool_use',
                stop_sequence: null,
                usage: { cache_read_input_tokens: 500, input_tokens: 1500, output_tokens: 25 },
              }),
            );
            return;
          }
          const sawToolOutput = lastText.includes('LLAMA_TOOL_OK');
          res.end(
            JSON.stringify({
              id: 'msg_tool_done',
              type: 'message',
              role: 'assistant',
              content: [
                {
                  type: 'text',
                  text: sawToolOutput ? 'Tool finished: LLAMA_TOOL_OK' : 'Tool output missing',
                },
              ],
              model: SERVED_MODEL,
              stop_reason: 'end_turn',
              stop_sequence: null,
              usage: { cache_read_input_tokens: 1000, input_tokens: 2277, output_tokens: 40 },
            }),
          );
          return;
        }

        // Default single-turn reply (e.g. seeding a prior turn or title generation).
        res.end(
          JSON.stringify({
            id: 'msg_default',
            type: 'message',
            role: 'assistant',
            content: [{ type: 'text', text: 'PRIOR_TURN_OK' }],
            model: SERVED_MODEL,
            stop_reason: 'end_turn',
            stop_sequence: null,
            usage: { cache_read_input_tokens: 0, input_tokens: 400, output_tokens: 10 },
          }),
        );
        return;
      }

      res.statusCode = 404;
      res.end(JSON.stringify({ error: 'not found' }));
    });
  });

  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  if (!address || typeof address === 'string') {
    throw new Error('Failed to bind llama-server stub');
  }
  const baseUrl = `http://127.0.0.1:${address.port}`;
  return {
    server,
    baseUrl,
    probePaths,
    get overflowTriggered() {
      return overflowTriggered;
    },
    reset() {
      overflowTriggered = false;
    },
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

function latestThreadRow(dbPath: string): {
  id: string;
  contextTokens: number | null;
  compactionSummary: string | null;
} | undefined {
  const db = new Database(dbPath, { readonly: true });
  try {
    return db
      .prepare(
        'SELECT id, contextTokens, compactionSummary FROM conversation_threads ORDER BY updatedAt DESC LIMIT 1',
      )
      .get() as
      | { id: string; contextTokens: number | null; compactionSummary: string | null }
      | undefined;
  } finally {
    db.close();
  }
}

async function waitForContextTokens(dbPath: string, timeoutMs = 30_000): Promise<string> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const row = latestThreadRow(dbPath);
    if (row?.contextTokens && row.contextTokens > 0) return row.id;
    await sleep(200);
  }
  throw new Error('Timed out waiting for contextTokens to be recorded');
}

async function waitForCompactionSummary(dbPath: string, timeoutMs = 30_000): Promise<string> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    const row = latestThreadRow(dbPath);
    if (row?.compactionSummary) return row.compactionSummary;
    await sleep(200);
  }
  throw new Error('Timed out waiting for compactionSummary');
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

async function waitForStartupDiscovery(timeoutMs = 15_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (logText().includes('discovered llama-server context window')) return;
    await sleep(100);
  }
  throw new Error(`Startup context discovery did not log:\n${logText()}`);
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
      stub = await startLlamaServerStub();
      env = await setupRuntime({
        runtimeEnvOverrides: {
          LLM_PROVIDER: 'llama-cpp',
          LLAMA_CPP_BASE_URL: stub.baseUrl,
          LLAMA_CPP_MODEL_ID: 'default',
          LLAMA_CPP_CLASSIFICATION_MODEL_ID: 'default',
          LLAMA_CPP_API_KEY: '',
          CONTEXT_WINDOW_TOKENS: '',
          COMPACTION_TAIL_MESSAGES: '1',
          AGENTIC_EVALS_CACHE_MODE: 'off',
        },
      });
      await waitForStartupDiscovery();
    });

    AfterAllScenarios(async () => {
      if (env) await env.cleanup();
      if (stub) await stub.close();
    });

    BeforeEachScenario(async () => {
      stub.reset();
      resetThread(env.dbPath);
      session = startPrism({ env: env.prismEnv, runtime: env.runtime });
      await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });

    AfterEachScenario(async () => {
      if (session) await session.stop();
    });

    Scenario('Boots with llama-cpp and discovers the context window from /props', ({ Then, And }) => {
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

      And('llama-server received the startup model and props probes', () => {
        expect(stub.probePaths).toContain('/v1/models');
        expect(stub.probePaths).toContain(`/props?model=${encodeURIComponent(SERVED_MODEL)}`);
      });
    });

    Scenario(
      'Completes a chat and tool exchange and reports the discovered context window',
      ({ When, Then, And }) => {
        When('I send the prompt {string}', async (_ctx, prompt: string) => {
          await sendPrompt(prompt);
        });

        Then('the agent reply contains {string}', async (_ctx, expected: string) => {
          await waitForStoredMessage(env.dbPath, 'AGENT', expected, 60_000);
        });

        And('the threads endpoint reports a 32768-token context window', async () => {
          const threadId = await waitForContextTokens(env.dbPath);
          const threads = await runtimeRequest<
            {
              id: string;
              contextUsage: { usedTokens: number; windowTokens: number; usedPercent: number } | null;
            }[]
          >(env.port, 'GET', '/threads');
          const summary = threads.find((t) => t.id === threadId);
          expect(summary?.contextUsage).not.toBeNull();
          expect(summary!.contextUsage!.windowTokens).toBe(DISCOVERED_N_CTX);
          expect(summary!.contextUsage!.usedPercent).toBeGreaterThan(0);
        });

        And('the status bar shows a context percentage', async () => {
          await session.waitForFrame(CONTEXT_PATTERN, 15_000);
          expect(session.output()).toMatch(CONTEXT_PATTERN);
        });
      },
    );

    Scenario("Folds the model's thinking above each reply and Ctrl+O opens it", ({ Given, When, Then }) => {
      const screen = () => session.screen();
      const footer = (hint: string) =>
        expect.poll(screen, { timeout: 5_000 }).toMatch(new RegExp(hint.replace('+', '\\+')));

      Given('a reply that thought and ran a shell command is in the conversation', async () => {
        await sendPrompt('Run a quick shell check');
        await waitForStoredMessage(env.dbPath, 'AGENT', 'LLAMA_TOOL_OK', 60_000);
        await expect.poll(screen, { timeout: 15_000 }).toMatch(/✓ Ran\s+echo LLAMA_TOOL_OK/);
        expect(screen()).toMatch(/✻ Thinking/);
        await footer('ctrl+o details');
      });

      When('I send the prompt {string}', async (_ctx, prompt: string) => {
        await sendPrompt(prompt);
        await waitForStoredMessage(env.dbPath, 'AGENT', 'THOUGHT_REPLY', 60_000);
      });

      Then(
        'the newest reply shows a folded thinking row and the footer reads {string}',
        async (_ctx, hint: string) => {
          await expect.poll(screen, { timeout: 15_000 }).toMatch(/THOUGHT_REPLY/);
          await footer(hint);
          expect(screen().match(/✻ Thinking/g)).toHaveLength(2);
          expect(screen()).not.toContain(THOUGHT);
        },
      );

      When('I press Ctrl+O', () => {
        session.send(KEYS.CTRL_O);
      });

      Then("the newest reply's thinking is shown and the footer reads {string}", async (_ctx, hint: string) => {
        await expect.poll(screen, { timeout: 5_000 }).toContain(THOUGHT);
        await footer(hint);
        expect(screen()).not.toMatch(/\$ echo LLAMA_TOOL_OK/);
      });

      When('I press Ctrl+O again', () => {
        session.send(KEYS.CTRL_O);
      });

      Then(
        "the earlier reply's command is shown, the newest thinking is folded, and the footer reads {string}",
        async (_ctx, hint: string) => {
          await expect.poll(screen, { timeout: 5_000 }).toMatch(/\$ echo LLAMA_TOOL_OK/);
          expect(screen()).toContain('Running shell_exec');
          expect(screen()).not.toContain(THOUGHT);
          await footer(hint);
        },
      );

      When('I press Ctrl+O a third time', () => {
        session.send(KEYS.CTRL_O);
      });

      Then(
        'every detail is folded, the footer reads {string}, and the composer is empty',
        async (_ctx, hint: string) => {
          await footer(hint);
          expect(screen()).not.toMatch(/\$ echo LLAMA_TOOL_OK/);
          expect(screen()).not.toContain(THOUGHT);
          // The Ctrl+O presses leave no trace in the draft.
          expect(screen()).toMatch(/^ ›$/m);
        },
      );
    });

    Scenario(
      'Recovers from a llama-server context overflow error by compacting the thread',
      ({ Given, When, Then, And }) => {
        Given('a prior exchange is in the conversation', async () => {
          await sendPrompt('Seed earlier context');
          await waitForStoredMessage(env.dbPath, 'AGENT', 'PRIOR_TURN_OK', 60_000);
        });

        When('I send the prompt {string}', async (_ctx, prompt: string) => {
          await sendPrompt(prompt);
        });

        Then('the thread stores a compaction summary', async () => {
          const summary = await waitForCompactionSummary(env.dbPath);
          expect(stub.overflowTriggered).toBe(true);
          expect(summary).toContain('Earlier exchange summarized');
        });

        And(
          'a follow-up prompt {string} receives {string}',
          async (_ctx, prompt: string, expected: string) => {
            await sendPrompt(prompt);
            await waitForStoredMessage(env.dbPath, 'AGENT', expected, 60_000);
          },
        );
      },
    );
  },
);
