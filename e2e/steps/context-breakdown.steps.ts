/**
 * The `/context` breakdown dialog.
 */
import { createBdd } from 'playwright-bdd';
import { expect, type Page } from '@playwright/test';
import * as dbHelper from '../support/db-helper';
import { DEFAULT_AGENT_ID } from '../fixtures/test-data';

const { Then } = createBdd();

function breakdown(page: Page) {
  return page.getByRole('dialog', { name: 'Context usage' });
}

Then("the context breakdown names the thread's model", async ({ page }) => {
  const thread = await dbHelper.getPrisma().conversationThread.findFirst({
    where: { agentId: DEFAULT_AGENT_ID },
    orderBy: { updatedAt: 'desc' },
  });
  expect(thread?.contextModel).toBeTruthy();
  // The dialog shows the model's short name, with its id as the title.
  await expect(breakdown(page).getByTitle(thread!.contextModel!, { exact: true })).toBeVisible({ timeout: 30_000 });
});

Then('the context breakdown lists {string}', async ({ page }, label: string) => {
  await expect(breakdown(page).getByRole('listitem').filter({ hasText: `${label}:` })).toBeVisible();
});
