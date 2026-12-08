/**
 * prism against a runtime whose product telemetry goes to the Prism team: the
 * notice shows at the first start, and the runtime records it as shown once a
 * chat view has drawn it, so a `--resume` picker left with Escape does not count.
 * The endpoint answers nothing, since this test reads no event.
 */

import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { expect } from 'vitest';
import Database from 'better-sqlite3';
import { loadFeatureFromText, describeFeature } from '@amiceli/vitest-cucumber';
import { BOOT_FRAME_TIMEOUT_MS, KEYS, startPrism, type TuiSession } from '../harness';
import { runtimeRequest, setupRuntime, type RuntimeTestEnv } from '../setup';

const feature = loadFeatureFromText(
  readFileSync(join(import.meta.dirname, '../features/telemetry-notice.feature'), 'utf8'),
);

const TEAM_ENDPOINT = 'http://127.0.0.1:9';
const NOTICE = /Prism sends usage data to Mirantis/;

function noticeSeen(dbPath: string): boolean {
  const db = new Database(dbPath, { readonly: true });
  try {
    return Boolean(db.prepare("SELECT 1 FROM runtime_state WHERE key = 'telemetryNoticeSeen'").get());
  } finally {
    db.close();
  }
}

/** Wait until the runtime has recorded that a client showed the notice. */
async function waitForNoticeSeen(dbPath: string, timeoutMs: number): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (noticeSeen(dbPath)) return;
    await new Promise((r) => setTimeout(r, 250));
  }
  throw new Error(`runtime_state has no telemetryNoticeSeen row after ${timeoutMs}ms`);
}

const TEAM_RUNTIME = {
  runtimeEnvOverrides: {
    OTEL_EXPORTER_OTLP_ENDPOINT: TEAM_ENDPOINT,
    PRISM_TEAM_OTLP_ENDPOINT: TEAM_ENDPOINT,
    OTEL_EXPORTER_OTLP_API_KEY: undefined,
    DO_NOT_TRACK: undefined,
  },
};

let env: RuntimeTestEnv | undefined;
let session: TuiSession | undefined;

describeFeature(feature, ({ AfterEachScenario, Scenario }) => {
  AfterEachScenario(async () => {
    await session?.stop();
    await env?.cleanup();
    session = undefined;
    env = undefined;
  });

  Scenario('prism shows the telemetry notice at its first start only', ({ When, Then }) => {
    When('I start prism against a runtime whose telemetry goes to the Prism team', async () => {
      env = await setupRuntime(TEAM_RUNTIME);
      session = startPrism({ env: env.prismEnv, runtime: env.runtime });
      await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });
    Then('prism shows the telemetry notice with a link to the docs', async () => {
      await session!.waitForFrame(NOTICE, 20_000);
      await session!.waitForFrame(/configuration\.md#observability/, 5_000);
      await waitForNoticeSeen(env!.dbPath, 10_000);
    });
    When('I start prism again', async () => {
      await session!.stop();
      session = startPrism({ env: env!.prismEnv, runtime: env!.runtime });
      await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });
    Then('prism does not show the telemetry notice', async () => {
      // The notice is asked for at start, beside the provider check, so it would be on screen by now.
      await new Promise((r) => setTimeout(r, 3_000));
      expect(session!.output()).not.toMatch(NOTICE);
    });
  });

  Scenario('leaving the --resume picker does not count as showing the notice', ({ Given, When, And, Then }) => {
    Given('a prior conversation thread exists', async () => {
      env = await setupRuntime(TEAM_RUNTIME);
      await runtimeRequest(env.port, 'POST', '/threads', { workspaceRoot: env.tempDir });
    });
    When('I start prism with --resume against a runtime whose telemetry goes to the Prism team', async () => {
      session = startPrism({ env: env!.prismEnv, runtime: env!.runtime, args: ['--resume'] });
      await session.waitForFrame(/Resume session/, BOOT_FRAME_TIMEOUT_MS);
      // The notice is asked for at start, so it has been queued behind the picker by now.
      await new Promise((r) => setTimeout(r, 3_000));
    });
    And('I press Escape in the picker', async () => {
      // A lost first ESC leaves the picker up, so retry on a short exit wait.
      for (let attempt = 1; ; attempt++) {
        session!.send(KEYS.ESC);
        try {
          await session!.waitForExit(10_000);
          return;
        } catch (err) {
          if (attempt >= 3) throw err;
        }
      }
    });
    Then('the runtime has not recorded the notice as shown', () => {
      expect(noticeSeen(env!.dbPath)).toBe(false);
    });
    When('I start prism again', async () => {
      session = startPrism({ env: env!.prismEnv, runtime: env!.runtime });
      await session.waitForFrame(/Prism/, BOOT_FRAME_TIMEOUT_MS);
    });
    Then('prism shows the telemetry notice with a link to the docs', async () => {
      await session!.waitForFrame(NOTICE, 20_000);
      await session!.waitForFrame(/configuration\.md#observability/, 5_000);
      await waitForNoticeSeen(env!.dbPath, 10_000);
    });
  });
});
