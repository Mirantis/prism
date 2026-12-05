/**
 * Step definitions for scheduled tasks triggered by event (web).
 *
 * The check is a command that reads a JSON-lines file in the runtime's
 * workspace, so a step adds an item by appending a line. A resumed task checks
 * at once, which is how the scenario reaches a check without waiting for the
 * first one, five minutes out.
 */

import fs from 'node:fs';
import path from 'node:path';
import { createBdd } from 'playwright-bdd';
import { expect, test } from '@playwright/test';
import { ScheduledTasksPage } from '../pages/scheduled-tasks.page';
import * as dbHelper from '../support/db-helper';
import { E2E_WORKSPACE } from '../fixtures/test-data';
import { getCurrentAgentId } from './common.steps';

const { Given, When, Then } = createBdd();

const orderLine = (id: string) => `${JSON.stringify({ id, customer: 'example-customer' })}\n`;

Given('the workspace file {string} lists the order {string}', async ({}, file: string, id: string) => {
  // A chat turn, a check, then a scheduled run: longer than the default test timeout.
  test.setTimeout(420_000);
  fs.mkdirSync(E2E_WORKSPACE, { recursive: true });
  fs.writeFileSync(path.join(E2E_WORKSPACE, file), orderLine(id));
});

When('the order {string} is added to the workspace file {string}', async ({}, id: string, file: string) => {
  fs.appendFileSync(path.join(E2E_WORKSPACE, file), orderLine(id));
});

Then(
  'the task {string} is triggered by event with the check command {string}',
  async ({}, name: string, command: string) => {
    const agentId = getCurrentAgentId();
    await expect
      .poll(
        async () => {
          const task = await dbHelper.getPrisma().cronTask.findFirst({ where: { agentId, name } });
          return task ? { trigger: task.trigger, check: JSON.parse(task.eventCheck ?? 'null') } : null;
        },
        { timeout: 120_000, intervals: [1500] },
      )
      .toEqual({ trigger: 'event', check: { kind: 'command', command } });
  },
);

Then('the task {string} shows the check command {string}', async ({ page }, name: string, command: string) => {
  const row = new ScheduledTasksPage(page).taskRow(name);
  await expect(row.getByTestId('event-trigger')).toHaveText(`Event-triggered task:${command}`);
});

When('I pause and resume the task {string}', async ({ page }, name: string) => {
  const row = new ScheduledTasksPage(page).taskRow(name);
  await row.getByRole('button', { name: `Pause ${name}` }).click();
  await expect(row).toContainText('Paused');
  await row.getByRole('button', { name: `Resume ${name}` }).click();
  await expect(row).toContainText('Active');
});

/** The scheduled-task message of the current agent that contains `marker`. */
async function cronMessage(marker: string) {
  return dbHelper.getPrisma().conversationMessage.findFirst({
    where: {
      role: 'AGENT',
      triggeredBy: 'CRON_TASK',
      internalStep: false,
      content: { contains: marker },
      thread: { agentId: getCurrentAgentId() },
    },
  });
}

Then('the {string} message names {string}', async ({}, marker: string, named: string) => {
  expect((await cronMessage(marker))?.content).toContain(named);
});

Then(
  'the {string} message names {string} and not {string}',
  async ({}, marker: string, named: string, notNamed: string) => {
    const message = await cronMessage(marker);
    expect(message?.content).toContain(named);
    expect(message?.content).not.toContain(notNamed);
  },
);
