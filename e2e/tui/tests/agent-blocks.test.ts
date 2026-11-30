/**
 * Question cards and generated UI in the terminal. The real agent is asked to
 * use its question-card tool and its `show_ui` tool; the test answers with the
 * keys the TUI offers and reads the answer back from the stored conversation.
 */

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, KEYS, type TuiSession } from '../harness';
import { setupRuntime, resetThread, waitForStoredMessage, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/agent-blocks.feature'), 'utf8'),
);

const TURN_TIMEOUT_MS = 180_000;

let env: RuntimeTestEnv;
let session: TuiSession;

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
}

async function prompt(text: string): Promise<void> {
  session.send(text);
  await sleep(200);
  session.send(KEYS.ENTER);
}

async function cardOpens(): Promise<void> {
  await expect.poll(() => session.screen(), { timeout: TURN_TIMEOUT_MS }).toMatch(/asks/);
  await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/esc answer in chat/);
}

describeFeature(feature, ({ BeforeAllScenarios, AfterAllScenarios, BeforeEachScenario, AfterEachScenario, Scenario }) => {
  BeforeAllScenarios(async () => {
    env = await setupRuntime();
  });
  AfterAllScenarios(async () => {
    await env.cleanup();
  });
  BeforeEachScenario(async () => {
    resetThread(env.dbPath);
    session = startPrism({ env: env.prismEnv, runtime: env.runtime });
    await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
  });
  AfterEachScenario(async () => {
    await session.stop();
  });

  Scenario('A question card is answered with the number keys', ({ When, Then, And }) => {
    When('I ask the agent to ask me a question card about {string} and {string}', async (_ctx, a: string, b: string) => {
      await prompt(
        `Use your question card tool now to ask me one question: "Which name should the project get?" ` +
          `with exactly two options, "${a}" and "${b}", in that order. Ask nothing else and do nothing else.`,
      );
    });
    Then('the card opens in place of the composer', cardOpens);
    When('I press Escape', () => {
      session.send(KEYS.ESC);
    });
    Then('the footer offers to answer the card', async () => {
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/tab answer/);
    });
    When('I press Tab', () => {
      session.send(KEYS.TAB);
    });
    Then('the card opens again', cardOpens);
    When('I press 2', () => {
      session.send('2');
    });
    Then('my answer {string} is stored as my message', async (_ctx, answer: string) => {
      await waitForStoredMessage(env.dbPath, 'USER', answer, 30_000);
    });
    And('the conversation shows the answer', async () => {
      await session.waitForFrame(/✓ meadow/, 30_000);
    });
  });

  Scenario('A button of a generated UI is pressed with Tab and Enter', ({ When, Then, And }) => {
    When('I ask the agent to show a UI with the buttons {string} and {string}', async (_ctx, a: string, b: string) => {
      await prompt(
        `Use show_ui now to show a card titled "Orchid" with one Actions element holding two buttons, ` +
          `"${a}" and then "${b}". Do nothing else.`,
      );
    });
    Then('the footer offers the buttons', async () => {
      await expect.poll(() => session.screen(), { timeout: TURN_TIMEOUT_MS }).toMatch(/tab buttons/);
    });
    When('I press Tab, Right and Enter', async () => {
      session.send(KEYS.TAB);
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/enter press/);
      session.send(KEYS.RIGHT);
      await sleep(200);
      session.send(KEYS.ENTER);
    });
    Then('my answer {string} is stored as my message', async (_ctx, answer: string) => {
      await waitForStoredMessage(env.dbPath, 'USER', answer, 30_000);
    });
    And('the UI shows the pressed button', async () => {
      await session.waitForFrame(/✓ Drop orchid · pressed/, 30_000);
    });
  });
});
