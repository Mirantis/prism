/**
 * The product telemetry notice in the web UI. The suite's collector stands in
 * for the Prism team's, so the runtime asks the clients to show the notice.
 */

import { createBdd } from 'playwright-bdd';
import { expect } from '@playwright/test';
import { getPrisma, TELEMETRY_NOTICE_SEEN } from '../support/db-helper';

const { Given, When, Then } = createBdd();

Given('no client has shown the telemetry notice', async () => {
  await getPrisma().runtimeState.deleteMany({ where: { key: TELEMETRY_NOTICE_SEEN } });
});

Then('the telemetry notice links to what is sent', async ({ page }) => {
  const notice = page.getByRole('region', { name: 'Usage data' });
  await expect(notice).toBeVisible();
  await expect(notice.getByRole('link', { name: 'What is sent' })).toHaveAttribute(
    'href', 'https://github.com/Mirantis/prism/blob/main/docs/configuration.md#observability',
  );
});

When('I dismiss the telemetry notice', async ({ page }) => {
  await page.getByRole('region', { name: 'Usage data' }).getByRole('button', { name: 'Got it' }).click();
  await expect(page.getByRole('region', { name: 'Usage data' })).toHaveCount(0);
});

When('I open the overview page again', async ({ page }) => {
  const [answer] = await Promise.all([
    page.waitForResponse(
      (res) => res.request().method() === 'GET' && new URL(res.url()).pathname === '/agents/telemetry/notice',
    ),
    page.reload(),
  ]);
  expect(await answer.json()).toEqual({ show: false });
});

Then('the telemetry notice is not shown', async ({ page }) => {
  await expect(page.getByRole('region', { name: 'Usage data' })).toHaveCount(0);
});
