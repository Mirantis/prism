/**
 * `/clear`, `/context`, `/diff` and `/feedback` in the CLI, against a runtime that
 * exports product telemetry to a collector this file runs, as the Prism team's.
 * No scenario calls the LLM.
 */

import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import os from 'node:os';
import { join } from 'node:path';
import { expect } from 'vitest';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, startPrism, KEYS, type TuiSession } from '../harness';
import { setupRuntime, webThreadCount, type RuntimeTestEnv } from '../setup';
import { startCollector, waitForEvents, type Collector } from '../otlp-collector';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/conversation-commands.feature'), 'utf8'),
);

let collector: Collector;
let env: RuntimeTestEnv;
let session: TuiSession | undefined;
let repo: string | undefined;

async function launch(opts: { terminal?: 'kitty'; cwd?: string } = {}): Promise<TuiSession> {
  session = startPrism({ env: env.prismEnv, runtime: env.runtime, ...opts });
  await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
  // The composer is ready once the launch conversation is open.
  await expect.poll(() => session!.screen(), { timeout: BOOT_FRAME_TIMEOUT_MS }).toMatch(/^ ›/m);
  return session;
}

/**
 * Press `key` and wait until the TUI redraws the row holding `row`. Keys written
 * back to back can reach the TUI in one read, which it takes as pasted text.
 */
async function pressUntilRedrawn(key: string, row: string): Promise<void> {
  const before = session!.output().length;
  session!.send(key);
  await expect.poll(() => session!.output().slice(before), { timeout: 5_000 }).toContain(row);
}

/** Type a command, accept it from the popup, and run it. */
async function run(command: string): Promise<void> {
  session!.send(`${command} `);
  await session!.waitForFrame(new RegExp(`›\\s*${command}`), 5_000);
  session!.send(KEYS.ENTER);
}

describeFeature(feature, ({ BeforeAllScenarios, AfterAllScenarios, AfterEachScenario, Scenario }) => {
  BeforeAllScenarios(async () => {
    collector = await startCollector();
    env = await setupRuntime({
      runtimeEnvOverrides: {
        OTEL_EXPORTER_OTLP_ENDPOINT: collector.url,
        OTEL_EXPORTER_OTLP_API_KEY: undefined,
        PRISM_TEAM_OTLP_ENDPOINT: collector.url,
      },
    });
  });
  AfterAllScenarios(async () => {
    await env.cleanup();
    await collector.close();
  });
  AfterEachScenario(async () => {
    await session?.stop();
    session = undefined;
    if (repo) rmSync(repo, { recursive: true, force: true });
    repo = undefined;
  });

  Scenario('/clear starts a new conversation with empty context', ({ Given, When, Then, And }) => {
    let before = 0;
    Given('I launched the CLI and ran "/help"', async () => {
      await launch();
      await run('/help');
      await session!.waitForFrame('/exit — Shut down the TUI', 5_000);
      before = webThreadCount(env.dbPath);
    });
    When('I run "/clear"', async () => {
      await run('/clear');
    });
    Then('the help text is gone from the screen', async () => {
      await expect.poll(() => session!.screen(), { timeout: 10_000 }).not.toContain('/exit — Shut down the TUI');
    });
    And('the agent has two conversations', async () => {
      await expect.poll(() => webThreadCount(env.dbPath), { timeout: 10_000 }).toBe(before + 1);
    });
  });

  Scenario('/context draws a grid of cells in a terminal without pictures', ({ Given, When, Then, And }) => {
    Given('I launched the CLI', async () => {
      await launch();
    });
    When('I run "/context"', async () => {
      await run('/context');
    });
    Then('the CLI shows the context breakdown as a grid', async () => {
      await session!.waitForFrame('Context usage', 30_000);
      // The grid's first row starts with the used cells, and free space fills the rest.
      expect(session!.screen()).toMatch(/^\s+⛁ [⛁⛶ ]+Context usage/m);
      expect(session!.screen()).toMatch(/^\s+(⛶ ){9}⛶/m);
    });
    And('the breakdown lists "Messages" and "Free space"', async () => {
      await session!.waitForFrame(/Messages: \S+ \(/, 5_000);
      await session!.waitForFrame(/Free space: \S+ \(/, 5_000);
    });
  });

  Scenario('/context draws a pie chart in a kitty terminal', ({ Given, When, Then, And }) => {
    Given('I launched the CLI in a kitty terminal', async () => {
      await launch({ terminal: 'kitty' });
    });
    When('I run "/context"', async () => {
      await run('/context');
    });
    Then('the CLI stores a picture in the terminal', async () => {
      await session!.waitForFrame('Context usage', 30_000);
      await expect.poll(() => session!.rawOutput(), { timeout: 10_000 }).toMatch(/\x1b_Ga=T,U=1,i=\d+,c=\d+,r=\d+,f=32,/);
      expect(session!.screen()).not.toContain('⛁');
    });
    And('the breakdown lists "Messages" and "Free space"', async () => {
      await session!.waitForFrame(/Messages: \S+ \(/, 5_000);
      await session!.waitForFrame(/Free space: \S+ \(/, 5_000);
    });
  });

  Scenario('/diff shows the uncommitted changes beside the chat', ({ Given, When, Then }) => {
    Given('I launched the CLI in a git repository with a changed file', async () => {
      repo = mkdtempSync(join(os.tmpdir(), 'tui-diff-'));
      const git = (...args: string[]) =>
        execFileSync('git', ['-c', 'user.email=e2e@example.com', '-c', 'user.name=e2e', ...args], { cwd: repo });
      git('init', '-q');
      writeFileSync(join(repo, 'notes.txt'), 'first line\n');
      git('add', 'notes.txt');
      git('commit', '-q', '-m', 'notes');
      writeFileSync(join(repo, 'notes.txt'), 'first line\ndiff-e2e-added-line\n');
      await launch({ cwd: repo });
    });
    When('I run "/diff"', async () => {
      await run('/diff');
    });
    Then('the panel shows the changed file and its added line', async () => {
      await session!.waitForFrame('Uncommitted changes', 10_000);
      await session!.waitForFrame(/notes\.txt \+1 −0/, 10_000);
      await session!.waitForFrame(/\+diff-e2e-added-line/, 10_000);
    });
    When('I run "/diff" again', async () => {
      await run('/diff');
    });
    Then('the panel is gone', async () => {
      await expect.poll(() => session!.screen(), { timeout: 10_000 }).not.toContain('Uncommitted changes');
    });
  });

  Scenario('/feedback sends what I write to the Prism team', ({ Given, When, And, Then }) => {
    Given('I launched the CLI', async () => {
      await launch();
    });
    When('I run "/feedback"', async () => {
      await run('/feedback');
      await session!.waitForFrame('Send feedback to the Prism team', 10_000);
    });
    And('I choose "Bug report" and send {string}', async (_ctx, text: string) => {
      await pressUntilRedrawn(KEYS.TAB, 'Kind');
      await pressUntilRedrawn(KEYS.TAB, 'Kind');
      session!.send(text);
      await session!.waitForFrame(text, 5_000);
      session!.send(KEYS.ENTER);
    });
    Then('the CLI says the feedback was sent', async () => {
      await session!.waitForFrame('Feedback sent to the Prism team.', 30_000);
    });
    And('a {string} feedback event from the form holds {string}', async (_ctx, kind: string, marker: string) => {
      const [event] = await waitForEvents(collector, 'feedback sent', 1, 30_000);
      expect(event!.attributes['feedback.kind']).toBe(kind);
      expect(event!.attributes['feedback.source']).toBe('form');
      expect(event!.attributes['feedback.text']).toContain(marker);
    });
  });
});
