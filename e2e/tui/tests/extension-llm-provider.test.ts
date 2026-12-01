/**
 * `LLM_PROVIDER` naming an extension's provider: the runtime boots with
 * `LLM_PROVIDER=extension:openai-compatible`, the example `openai-chat` extension is
 * installed with `prism extension install`, and a chat turn is answered through
 * it, at Bedrock's OpenAI-compatible endpoint.
 *
 * The reply is asserted against stored AGENT rows rather than the frame, for the
 * reason chat.test.ts documents. Requires `AWS_BEARER_TOKEN_BEDROCK`, which the
 * endpoint takes as its API key.
 */

import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import stripAnsi from 'strip-ansi';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, KEYS, type TuiSession } from '../harness';
import { setupRuntime, waitForStoredMessage, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/extension-llm-provider.feature'), 'utf8'),
);

const OPENAI_CHAT_WASM = join(
  import.meta.dirname,
  '../../../extensions/target/wasm32-wasip2/release/openai_chat.wasm',
);

/** A model Bedrock serves over Chat Completions, with tool calling and a long context. */
const MODEL = 'deepseek.v3.2';

let env: RuntimeTestEnv;
let dataDir: string;
let session: TuiSession;
let command: TuiSession | null = null;

describeFeature(
  feature,
  ({ BeforeAllScenarios, AfterAllScenarios, AfterEachScenario, Scenario }) => {
    BeforeAllScenarios(async () => {
      if (!existsSync(OPENAI_CHAT_WASM)) {
        throw new Error(
          `${OPENAI_CHAT_WASM} is missing. Build it with \`cargo build --release\` in extensions/.`,
        );
      }
      dataDir = mkdtempSync(join(tmpdir(), 'tui-e2e-extension-llm-'));
      env = await setupRuntime({
        runtimeEnvOverrides: {
          PRISM_DATA_DIR: dataDir,
          LLM_PROVIDER: 'extension:openai-compatible',
          OPENAI_COMPATIBLE_BASE_URL: 'https://bedrock-mantle.us-east-1.api.aws/v1',
          OPENAI_COMPATIBLE_API_KEY: process.env.AWS_BEARER_TOKEN_BEDROCK,
          OPENAI_COMPATIBLE_MODELS: MODEL,
          // The call goes through the extension, which the e2e cache does not record.
          AGENTIC_EVALS_CACHE_MODE: 'off',
        },
      });
      session = startPrism({ env: env.prismEnv, runtime: env.runtime });
      await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });
    AfterAllScenarios(async () => {
      await session.stop();
      await env.cleanup();
      rmSync(dataDir, { recursive: true, force: true });
    });
    AfterEachScenario(async () => {
      if (command) await command.stop();
      command = null;
    });

    Scenario(
      "Answers a chat turn through an extension's LLM provider",
      ({ When, Then, And }) => {
        When('I install the openai-chat example with {string}', (_ctx, line: string) => {
          command = startPrism({
            env: env.prismEnv,
            runtime: env.runtime,
            args: [...line.split(' ').slice(1), OPENAI_CHAT_WASM],
          });
        });
        Then(
          'the command prints {string} and exits {int}',
          async (_ctx, text: string, code: number) => {
            await command!.waitForFrame(text, 30_000);
            expect(await command!.waitForExit(10_000)).toBe(code);
          },
        );
        When('I send the prompt {string}', async (_ctx, prompt: string) => {
          session.send(prompt);
          // Let the text input commit the appended chars before Enter.
          await new Promise((r) => setTimeout(r, 200));
          session.send(KEYS.ENTER);
        });
        Then('the agent reply contains {string}', async (_ctx, sentinel: string) => {
          await waitForStoredMessage(env.dbPath, 'AGENT', sentinel, 120_000);
        });
        And('the startup log reports provider {string}', (_ctx, provider: string) => {
          const log = stripAnsi(env.runtime.logTail(400_000));
          expect(log).toMatch(new RegExp(`provider:\\s*"?${provider}"?`));
        });
      },
    );
  },
);
