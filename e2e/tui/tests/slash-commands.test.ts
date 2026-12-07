/**
 * Slash-command UI: popup visibility on '/', and dispatch with Enter. Enter on a
 * partial name completes the highlighted row and closes the popup; Enter on a
 * name that matches the highlighted row runs the command, unless the command
 * needs an argument. None of these
 * scenarios call the LLM — slash commands run locally inside `prism`.
 * A Ctrl+O chord leaking into the composer is covered by tool-calls.feature.
 */

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, KEYS, type TuiSession } from '../harness';
import { setupRuntime, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/slash-commands.feature'), 'utf8'),
);

let env: RuntimeTestEnv;
let session: TuiSession;

/**
 * Enter completed `name`: one screen holds `name ` in the composer with the
 * popup closed, and that screen and the ones after it show no sign that the
 * command ran (`ranNotice`).
 */
async function expectCompleted(name: string, ranNotice: RegExp): Promise<void> {
  const composer = new RegExp(`› ${name}\\s`);
  const row = new RegExp(`▸\\s*${name}`);
  await expect
    .poll(
      () => {
        const screen = session.screen();
        return composer.test(screen) && !row.test(screen) && !ranNotice.test(screen);
      },
      { timeout: 5_000 },
    )
    .toBe(true);
  // A dispatched command answers locally within a few frames; give it time to show.
  await new Promise((r) => setTimeout(r, 1_000));
  expect(session.screen()).not.toMatch(ranNotice);
}

describeFeature(feature, ({ BeforeAllScenarios, AfterAllScenarios, BeforeEachScenario, AfterEachScenario, Scenario }) => {
  BeforeAllScenarios(async () => {
    env = await setupRuntime();
  });
  AfterAllScenarios(async () => {
    await env.cleanup();
  });
  BeforeEachScenario(async () => {
    session = startPrism({ env: env.prismEnv, runtime: env.runtime });
    await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
  });
  AfterEachScenario(async () => {
    await session.stop();
  });

  Scenario('Typing a slash shows the command popup', ({ When, Then, And }) => {
    When('I type a forward slash', () => {
      session.send('/');
    });
    Then('the popup lists the available commands', async () => {
      // Assert on the top of the list (stable as commands are added) rather
      // than a command that may scroll past the window.
      await session.waitForFrame(/\/copy/, 5_000);
      await session.waitForFrame(/\/schedules/, 5_000);
    });
    And('the first command is highlighted', async () => {
      await session.waitForFrame(/▸\s*\/copy/, 2_000);
    });
  });

  Scenario('Enter completes a partial command name and a second Enter runs it', ({ When, Then }) => {
    When('I type "/cop" and press Enter', async () => {
      session.send('/cop');
      await session.waitForFrame(/▸\s*\/copy/, 5_000);
      session.send(KEYS.ENTER);
    });
    Then('the composer holds "/copy " with the popup closed', async () => {
      await expectCompleted('/copy', /No message to copy yet/);
    });
    When('I press Enter again', () => {
      session.send(KEYS.ENTER);
    });
    Then('I see the "no message to copy" notice', async () => {
      await session.waitForFrame(/No message to copy yet/, 5_000);
    });
  });

  Scenario('Enter runs a command whose full name I typed', ({ When, Then }) => {
    When('I type "/copy" and press Enter once', async () => {
      session.send('/copy');
      await session.waitForFrame(/▸\s*\/copy/, 5_000);
      session.send(KEYS.ENTER);
    });
    Then('I see the "no message to copy" notice', async () => {
      await session.waitForFrame(/No message to copy yet/, 5_000);
    });
  });

  Scenario('Enter completes the full name of a command that needs an argument', ({ When, Then }) => {
    When('I type "/heartbeat" and press Enter once', async () => {
      session.send('/heartbeat');
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/▸\s*\/heartbeat\s+Control the heartbeat/);
      session.send(KEYS.ENTER);
    });
    Then('the composer holds "/heartbeat " with the popup closed and no usage notice', async () => {
      await expectCompleted('/heartbeat', /Usage: \/heartbeat/);
    });
  });

  Scenario('The arrow keys move the highlight and Tab completes the command', ({ When, Then }) => {
    When('I type "/he" and press the down arrow', async () => {
      session.send('/he');
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/▸\s*\/heartbeat\s+Control the heartbeat/);
      session.send(KEYS.DOWN);
    });
    Then('the second matching command is highlighted', async () => {
      // "/heartbeat", "/heartbeat-model" and "/help" match "/he", in that order: one per group.
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/▸\s*\/heartbeat-model\s+Set the heartbeat model/);
    });
    When('I press the up arrow, Tab and then Enter', async () => {
      session.send(KEYS.UP);
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/▸\s*\/heartbeat\s+Control the heartbeat/);
      session.send(KEYS.TAB);
      // Tab leaves "/heartbeat " in the composer, whose trailing space closes the popup.
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/› \/heartbeat\s/);
      session.send(KEYS.ENTER);
    });
    Then('I see the "/heartbeat" usage notice', async () => {
      await session.waitForFrame('Usage: /heartbeat <status|start|stop|trigger|every Nm|Nh>.', 5_000);
    });
  });

  Scenario('The up arrow recalls the last line I submitted', ({ Given, When, Then }) => {
    Given('I ran the "/help" command', async () => {
      session.send('/help ');
      await session.waitForFrame(/›\s*\/help/, 5_000);
      session.send(KEYS.ENTER);
      await session.waitForFrame('/exit — Shut down the TUI', 5_000);
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/^ ›$/m);
    });
    When('I press the up arrow in the empty composer', () => {
      session.send(KEYS.UP);
    });
    Then('the composer holds "/help" again', async () => {
      await expect.poll(() => session.screen(), { timeout: 5_000 }).toMatch(/^ › \/help/m);
    });
  });
});
