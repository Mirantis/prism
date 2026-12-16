/** A runtime that names every web chat sender (`CHAT_SENDER_NAMES=always`) and has its own channel rules. */

import { createBdd } from 'playwright-bdd';
import { test } from '@playwright/test';

const { Given } = createBdd();

/**
 * Gated here for the reason `single-thread.steps.ts` gives: the runtime reads both
 * settings at boot, so this feature is its own invocation, which sets them —
 *   npm run test:e2e:sender-names --workspace=prism-agent-e2e
 */
Given("the agent reads every sender's name and follows the operator's channel rules", async () => {
  test.skip(
    process.env.CHAT_SENDER_NAMES !== 'always' || !process.env.CHANNEL_PROMPT,
    'Needs a runtime started with CHAT_SENDER_NAMES=always and a CHANNEL_PROMPT.',
  );
});
