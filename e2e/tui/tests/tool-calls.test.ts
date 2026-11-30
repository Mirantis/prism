/**
 * Ctrl+O tool-call expansion. Prompts the real agent (via prism-cli over WS)
 * to issue a `shell_exec` call against an explicit, identifiable command so we
 * can assert on the input/output blocks once expanded. Also verifies that the
 * Ctrl+O keypress does not leak an `o` into the composer: the composer ignores
 * every Ctrl chord (`cli/src/ui/text_input.rs`).
 */

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, KEYS, type TuiSession } from '../harness';
import { setupRuntime, resetThread, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/tool-calls.feature'), 'utf8'),
);

let env: RuntimeTestEnv;
let session: TuiSession;
// The echoed command sentinel, captured from the prompt for the later asserts.
let sentinel = '';

function sleep(ms: number): Promise<void> {
  return new Promise((r) => setTimeout(r, ms));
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

  Scenario('Ctrl+O shows the latest tool calls in full and again hides them', ({ When, Then, And }) => {
    When('I ask the agent to run a shell command echoing {string}', async (_ctx, echoed: string) => {
      sentinel = echoed;
      const prompt =
        `You MUST call the shell_exec tool with command: echo ${echoed}` +
        `. After it returns, briefly summarize the output.`;
      session.send(prompt);
      await sleep(200);
      session.send(KEYS.ENTER);
    });
    Then('the tool call shows as a row with its command', async () => {
      await session.waitForFrame(new RegExp(`✓ Ran\\s+echo ${sentinel}`), 120_000);
      await expect.poll(() => session.screen(), { timeout: 30_000 }).toMatch(/ctrl\+o tool details/);
    });
    When('I press Ctrl+O', () => {
      session.send(KEYS.CTRL_O);
    });
    Then('the command and its output are shown', async () => {
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(new RegExp(`\\$ echo ${sentinel}`));
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(new RegExp(`│ ${sentinel}`));
    });
    And('the footer offers to collapse them', async () => {
      await expect.poll(() => session.screen(), { timeout: 2_000 }).toMatch(/ctrl\+o collapse/);
    });
    When('I press Ctrl+O again', () => {
      session.send(KEYS.CTRL_O);
    });
    Then('the footer offers the tool details again', async () => {
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/ctrl\+o tool details/);
      expect(session.screen()).not.toMatch(new RegExp(`\\$ echo ${sentinel}`));
    });
    And('the composer is still empty', () => {
      // Two Ctrl+O presses must leave no trace in the draft: the prompt shows its placeholder.
      const composer = session
        .screen()
        .split('\n')
        .reverse()
        .find((line) => line.startsWith(' › '));
      expect(composer?.replace(/ › |Message \S+|\s/g, '')).toBe('');
    });
  });
});
