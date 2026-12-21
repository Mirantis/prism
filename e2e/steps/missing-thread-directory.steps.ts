/**
 * A conversation rooted in a directory the runtime's machine does not have: the
 * client runs on another machine, or the directory was renamed since. Its
 * commands run in the agent's workspace, and the conversation keeps the
 * directory it recorded, which is how its client finds it again.
 */

import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { createBdd } from 'playwright-bdd';
import { expect } from '@playwright/test';
import * as dbHelper from '../support/db-helper';
import { getCurrentAgentId } from './common.steps';
import { E2E_WORKSPACE } from '../fixtures/test-data';

const { Given, Then, After } = createBdd();

let threadId = '';
let missingRoot = '';
/** The files a scenario's agent wrote, removed again after it. */
let written: string[] = [];

After(async () => {
  for (const file of written) fs.rmSync(file, { force: true });
  written = [];
});

Given('the newest conversation is rooted at a directory this machine does not have', async () => {
  // Under the temp dir, so it is a path this machine could have, but never created.
  missingRoot = path.join(os.tmpdir(), `prism-e2e-renamed-${Date.now()}`, 'example-product');
  expect(fs.existsSync(missingRoot)).toBe(false);
  // The chat page follows the newest conversation, which this one is.
  threadId = await dbHelper.createThread(getCurrentAgentId(), { workspaceRoot: missingRoot });
});

Then(
  "the agent's workspace has a file {string} holding {string}",
  async ({}, name: string, expected: string) => {
    const file = path.join(E2E_WORKSPACE, name);
    written.push(file);
    await expect
      .poll(() => (fs.existsSync(file) ? fs.readFileSync(file, 'utf8') : ''), {
        message: `${file} should hold what the agent wrote`,
      })
      .toContain(expected);
  },
);

Then('the conversation is still rooted at that directory', async () => {
  const db = dbHelper.getPrisma();
  const thread = await db.conversationThread.findUnique({
    where: { id: threadId },
    select: { workspaceRoot: true },
  });
  expect(thread?.workspaceRoot).toBe(missingRoot);
  // The reply is in that conversation, not in one the turn started elsewhere.
  expect(await db.conversationMessage.count({ where: { threadId, role: 'AGENT' } })).toBeGreaterThan(0);
});
