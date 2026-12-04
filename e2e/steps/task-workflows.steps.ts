/**
 * Step definitions for scheduled tasks that run a workflow (web).
 *
 * The task runs every minute. Its code step reads a file in the runtime's
 * workspace and ends the run while the file is empty, so the first runs make no
 * model call; a line in the file sends the run on to the agent step.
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

async function findTask(name: string) {
  return dbHelper.getPrisma().cronTask.findFirst({ where: { agentId: getCurrentAgentId(), name } });
}

Given('the workspace file {string} is empty', async ({}, file: string) => {
  // A chat turn, then two runs a minute apart: longer than the default test timeout.
  test.setTimeout(480_000);
  fs.mkdirSync(E2E_WORKSPACE, { recursive: true });
  fs.writeFileSync(path.join(E2E_WORKSPACE, file), '');
});

When('the line {string} is added to the workspace file {string}', async ({}, line: string, file: string) => {
  fs.appendFileSync(path.join(E2E_WORKSPACE, file), `${line}\n`);
});

Then(
  'the task {string} has the code step {string} and the agent step {string}',
  async ({}, name: string, codeStep: string, agentStep: string) => {
    await expect
      .poll(
        async () => {
          const task = await findTask(name);
          if (!task) return null;
          // Read raw, so the step works with a Prisma client generated before the column.
          const rows = await dbHelper
            .getPrisma()
            .$queryRaw<{ workflow: string | null }[]>`SELECT "workflow" FROM "cron_tasks" WHERE "id" = ${task.id}`;
          const workflow = JSON.parse(rows[0]?.workflow ?? 'null');
          return workflow?.steps?.map((step: { id: string; kind: string }) => `${step.id}:${step.kind}`) ?? null;
        },
        { timeout: 120_000, intervals: [1500] },
      )
      .toEqual([`${codeStep}:code`, `${agentStep}:agent`]);
  },
);

When('I open the workflow of the task {string}', async ({ page }, name: string) => {
  const row = new ScheduledTasksPage(page).taskRow(name);
  await row.getByRole('button', { name: 'View workflow' }).click();
  await expect(page.getByRole('dialog')).toContainText(`Workflow: ${name}`);
});

Then(
  'the workflow shows the code step {string} and the agent step {string}',
  async ({ page }, codeStep: string, agentStep: string) => {
    const steps = page.getByRole('dialog').getByRole('list', { name: 'Steps' });
    await expect(steps.getByRole('button', { name: `${codeStep} (Code step)` })).toBeVisible();
    await expect(steps.getByRole('button', { name: `${agentStep} (Agent step)` })).toBeVisible();
  },
);

Then('the step {string} goes to {string}', async ({ page }, from: string, to: string) => {
  const dialog = page.getByRole('dialog');
  await dialog.getByRole('button', { name: `${from} (Code step)` }).click();
  await expect(dialog.getByTestId('workflow-step-detail')).toContainText(`Goes to ${to}, or ends the run`);
});

Then('the task {string} runs with no model call', async ({}, name: string) => {
  await expect
    .poll(async () => (await findTask(name))?.lastRunAt ?? null, { timeout: 150_000, intervals: [2000] })
    .not.toBeNull();
  const task = await findTask(name);
  const calls = await dbHelper.getPrisma().llmCall.count({ where: { sourceId: task!.id } });
  expect(calls).toBe(0);
});
